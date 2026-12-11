//! Files kept in memory, for a test: the files port of a test that touches no disk (decisions
//! X-19 and X-34). A path is a name in one flat list, with no directories; a read gives chunks of
//! at most [`CHUNK_BYTES`]; a write is all or nothing, as the real port's: its chunks go to a
//! temporary entry that is put in the target's place once it is whole, and goes with a failure,
//! a cancellation or a dropped write. The test puts files in and reads them out beside the port.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use async_trait::async_trait;
use futures::StreamExt as _;
use futures::stream;
use x_core::{CallContext, Failure};
use x_ports::files::effects::report_file_written;
use x_ports::files::failures::{FILE_NOT_FOUND, FILE_PATH_INVALID};
use x_ports::files::{CHUNK_BYTES, FileChunks, FileWritten, Files, FilesRead};

#[derive(Default)]
struct State {
    files: BTreeMap<String, Rc<Vec<u8>>>,
    /// The writes in progress: what each holds so far, under the name `.<path>.<number>.tmp`.
    temporaries: BTreeMap<u64, (String, Vec<u8>)>,
    next_temporary: u64,
}

/// Files in memory. A clone shares them, so a test keeps one beside the port it hands out.
#[derive(Clone, Default)]
pub struct SubstituteFiles {
    state: Rc<RefCell<State>>,
}

impl SubstituteFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts a file there, as the test's setup does, not as a port's write.
    pub fn put(&self, path: &str, bytes: Vec<u8>) {
        self.state
            .borrow_mut()
            .files
            .insert(path.to_owned(), Rc::new(bytes));
    }

    /// Takes the file at `path` away, as the test's setup does.
    pub fn remove(&self, path: &str) {
        self.state.borrow_mut().files.remove(path);
    }

    /// The bytes of the file at `path`, if there is one.
    pub fn get(&self, path: &str) -> Option<Vec<u8>> {
        self.state
            .borrow()
            .files
            .get(path)
            .map(|bytes| bytes.as_ref().clone())
    }

    /// Everything stored, by name, with its size: the files, then the writes in progress under
    /// their temporary names, as a directory listing shows them.
    pub fn stored(&self) -> Vec<(String, u64)> {
        let state = self.state.borrow();
        let mut stored: Vec<(String, u64)> = state
            .files
            .iter()
            .map(|(path, bytes)| (path.clone(), bytes.len() as u64))
            .chain(state.temporaries.iter().map(|(number, (path, bytes))| {
                (format!(".{path}.{number}.tmp"), bytes.len() as u64)
            }))
            .collect();
        stored.sort();

        stored
    }

    fn check(path: &str) -> Result<(), Failure> {
        if path.is_empty() || path.contains('\0') {
            return Err(FILE_PATH_INVALID
                .failure(format!("{path:?} is no path: it is empty or holds a NUL")));
        }

        Ok(())
    }
}

/// A write in progress: its temporary entry goes when the write ends, however it ends.
struct Temporary {
    state: Rc<RefCell<State>>,
    number: u64,
}

impl Temporary {
    fn open(state: &Rc<RefCell<State>>, path: &str) -> Self {
        let mut inner = state.borrow_mut();
        let number = inner.next_temporary;
        inner.next_temporary += 1;
        inner
            .temporaries
            .insert(number, (path.to_owned(), Vec::new()));

        Self {
            state: state.clone(),
            number,
        }
    }

    fn append(&self, chunk: &[u8]) {
        if let Some((_, held)) = self.state.borrow_mut().temporaries.get_mut(&self.number) {
            held.extend_from_slice(chunk);
        }
    }

    /// Puts what the temporary holds in the target's place.
    fn put_in_place(&self) -> u64 {
        let mut state = self.state.borrow_mut();
        let (path, bytes) = state
            .temporaries
            .remove(&self.number)
            .expect("the temporary of a write in progress is there");
        let size = bytes.len() as u64;
        state.files.insert(path, Rc::new(bytes));

        size
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        self.state.borrow_mut().temporaries.remove(&self.number);
    }
}

#[async_trait(?Send)]
impl FilesRead for SubstituteFiles {
    async fn read(&self, path: &str) -> Result<FileChunks, Failure> {
        Self::check(path)?;

        let bytes = self
            .state
            .borrow()
            .files
            .get(path)
            .cloned()
            .ok_or_else(|| FILE_NOT_FOUND.failure(format!("no file lies at {path:?}")))?;

        let chunks = stream::unfold(0_usize, move |offset| {
            let bytes = bytes.clone();
            async move {
                let rest = bytes.get(offset..).filter(|rest| !rest.is_empty())?;
                let chunk = &rest[..rest.len().min(CHUNK_BYTES)];

                Some((Ok(chunk.to_vec()), offset + chunk.len()))
            }
        });

        Ok(Box::pin(chunks))
    }
}

#[async_trait(?Send)]
impl Files for SubstituteFiles {
    async fn write(
        &self,
        context: &CallContext,
        path: &str,
        mut chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        Self::check(path)?;

        let temporary = Temporary::open(&self.state, path);
        loop {
            if context.cancellation().is_cancelled() {
                return Err(Failure::cancelled());
            }

            let next = context
                .until_cancelled(async { chunks.next().await.transpose() })
                .await?;
            match next {
                Some(chunk) => temporary.append(&chunk),
                None => break,
            }
        }

        let bytes = temporary.put_in_place();
        report_file_written(context, path, bytes);

        Ok(FileWritten { bytes })
    }
}
