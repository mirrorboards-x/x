//! The system's files on a real directory (x-spec, decision X-34): what the conformance suite
//! cannot say, because it knows no paths. A path is taken as given, with no globbing and no
//! `~`; a link is followed on a read and replaced, never written through, on a write; a write
//! leaves no temporary behind, also when its future is dropped.

mod directory;

use std::future::Future as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use directory::TestDirectory;
use futures::StreamExt as _;
use futures::stream;
use x_core::{CallContext, CallContextOptions, Cancellation};
use x_ports::files::{FileChunks, FileKind, Files, FilesRead};
use x_ports_system::{PartStore, SYNC_EVERY_BYTES, SystemFiles};

fn context() -> CallContext {
    CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: Cancellation::new(),
    })
}

fn chunks_of(bytes: &[u8]) -> FileChunks {
    Box::pin(stream::iter(vec![Ok(bytes.to_vec())]))
}

async fn write(path: &Path, bytes: &[u8]) -> Result<u64, x_core::Failure> {
    let written = SystemFiles::new()
        .write(&context(), path.to_str().unwrap(), chunks_of(bytes))
        .await?;

    Ok(written.bytes)
}

async fn read(path: &Path) -> Result<Vec<u8>, x_core::Failure> {
    let mut chunks = SystemFiles::new().read(path.to_str().unwrap()).await?;
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.next().await {
        bytes.extend(chunk?);
    }

    Ok(bytes)
}

/// The path from the working directory to `target`, with `..` as far up as it needs.
fn relative_to_the_working_directory(target: &Path) -> PathBuf {
    let working = std::env::current_dir().unwrap().canonicalize().unwrap();
    let target = target.canonicalize().unwrap();
    let common = working
        .components()
        .zip(target.components())
        .take_while(|(left, right)| left == right)
        .count();

    let mut relative = PathBuf::new();
    for _ in working.components().skip(common) {
        relative.push("..");
    }
    relative.extend(target.components().skip(common));

    relative
}

#[tokio::test(flavor = "current_thread")]
async fn a_relative_path_with_dot_dot_is_taken_as_given() {
    let directory = TestDirectory::new();
    let relative = relative_to_the_working_directory(directory.path());
    assert!(relative.starts_with(".."), "{relative:?}");

    write(&relative.join("a.txt"), b"relative").await.unwrap();

    assert_eq!(
        std::fs::read(directory.path().join("a.txt")).unwrap(),
        b"relative"
    );
    assert_eq!(read(&relative.join("a.txt")).await.unwrap(), b"relative");
}

#[tokio::test(flavor = "current_thread")]
async fn a_star_and_a_tilde_are_part_of_the_name() {
    let directory = TestDirectory::new();
    std::fs::write(directory.path().join("a.txt"), b"a").unwrap();

    write(&directory.path().join("*.txt"), b"star")
        .await
        .unwrap();
    write(&directory.path().join("~"), b"tilde").await.unwrap();

    assert_eq!(
        directory.names(),
        vec!["*.txt".to_owned(), "a.txt".to_owned(), "~".to_owned()]
    );
    assert_eq!(
        read(&directory.path().join("*.txt")).await.unwrap(),
        b"star"
    );
    assert_eq!(std::fs::read(directory.path().join("a.txt")).unwrap(), b"a");
}

#[tokio::test(flavor = "current_thread")]
async fn a_directory_is_no_file_to_read_or_to_replace() {
    let directory = TestDirectory::new();
    std::fs::create_dir(directory.path().join("folder")).unwrap();
    let folder = directory.path().join("folder");

    let read_failure = read(&folder).await.unwrap_err();
    let write_failure = write(&folder, b"bytes").await.unwrap_err();

    assert_eq!(read_failure.code, "file_not_regular");
    assert_eq!(write_failure.code, "file_not_regular");
    assert_eq!(directory.names(), vec!["folder".to_owned()]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_write_into_a_missing_directory_is_file_not_found_and_creates_nothing() {
    let directory = TestDirectory::new();

    let failure = write(&directory.path().join("missing").join("a.txt"), b"bytes")
        .await
        .unwrap_err();

    assert_eq!(failure.code, "file_not_found");
    assert!(directory.names().is_empty());
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};

    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn a_read_follows_a_link() {
        let directory = TestDirectory::new();
        std::fs::write(directory.path().join("real.txt"), b"real").unwrap();
        symlink("real.txt", directory.path().join("link.txt")).unwrap();

        assert_eq!(
            read(&directory.path().join("link.txt")).await.unwrap(),
            b"real"
        );
    }

    /// A write replaces the link itself: the file the link pointed at keeps its bytes.
    #[tokio::test(flavor = "current_thread")]
    async fn a_write_replaces_a_link_and_never_writes_through_it() {
        let directory = TestDirectory::new();
        std::fs::write(directory.path().join("real.txt"), b"real").unwrap();
        symlink("real.txt", directory.path().join("link.txt")).unwrap();

        write(&directory.path().join("link.txt"), b"written")
            .await
            .unwrap();

        assert_eq!(
            std::fs::read(directory.path().join("real.txt")).unwrap(),
            b"real"
        );
        let link = std::fs::symlink_metadata(directory.path().join("link.txt")).unwrap();
        assert!(link.file_type().is_file(), "the link is now a file");
        assert_eq!(
            std::fs::read(directory.path().join("link.txt")).unwrap(),
            b"written"
        );
        assert_eq!(
            directory.names(),
            vec!["link.txt".to_owned(), "real.txt".to_owned()]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_replaced_file_keeps_its_permissions() {
        let directory = TestDirectory::new();
        let target = directory.path().join("kept.txt");
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();

        write(&target, b"new").await.unwrap();

        assert_eq!(std::fs::metadata(&target).unwrap().mode() & 0o777, 0o640);
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_file_the_system_refuses_is_file_access_denied() {
        let directory = TestDirectory::new();
        let target = directory.path().join("secret.txt");
        std::fs::write(&target, b"secret").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000)).unwrap();
        // A process that may read anything is no test of the refusal.
        if std::fs::read(&target).is_ok() {
            return;
        }

        let failure = read(&target).await.unwrap_err();

        assert_eq!(failure.code, "file_access_denied");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_write_into_a_directory_the_system_refuses_is_file_access_denied() {
        let directory = TestDirectory::new();
        let locked = directory.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        if std::fs::write(locked.join("probe"), b"").is_ok() {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
            return;
        }

        let failure = write(&locked.join("a.txt"), b"bytes").await.unwrap_err();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert_eq!(failure.code, "file_access_denied");
        assert!(std::fs::read_dir(&locked).unwrap().next().is_none());
    }
}

#[cfg(unix)]
fn make_fifo(path: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
}

#[cfg(unix)]
mod unix_targets {
    use std::cell::RefCell;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    use std::rc::Rc;

    use super::*;

    /// The temporary of a write over a private file is private from the moment it exists: seen
    /// from inside the source, while the write runs, no bit of group or others is set.
    #[tokio::test(flavor = "current_thread")]
    async fn the_temporary_of_a_private_target_is_never_readable_by_others() {
        let directory = TestDirectory::new();
        let target = directory.path().join("private.txt");
        std::fs::write(&target, b"secret").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        let modes: Rc<RefCell<Vec<u32>>> = Rc::default();
        let (watching, looking_in) = (modes.clone(), directory.path().to_path_buf());
        let chunks: FileChunks = Box::pin(stream::unfold(0_u8, move |index| {
            let (watching, looking_in) = (watching.clone(), looking_in.clone());
            async move {
                for entry in std::fs::read_dir(&looking_in).unwrap().flatten() {
                    if entry.file_name() != "private.txt" {
                        watching.borrow_mut().push(entry.metadata().unwrap().mode());
                    }
                }

                (index < 5).then(|| (Ok(vec![index; 4096]), index + 1))
            }
        }));

        SystemFiles::new()
            .write(&context(), target.to_str().unwrap(), chunks)
            .await
            .unwrap();

        let modes = modes.borrow();
        assert!(!modes.is_empty(), "the temporary was never seen");
        for mode in modes.iter() {
            assert_eq!(mode & 0o077, 0, "the temporary had the mode {mode:o}");
        }
        assert_eq!(std::fs::metadata(&target).unwrap().mode() & 0o777, 0o600);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_fifo_is_no_file_to_read_and_the_read_does_not_wait_for_a_writer() {
        let directory = TestDirectory::new();
        let fifo = directory.path().join("pipe");
        make_fifo(&fifo);

        let failure = tokio::time::timeout(Duration::from_secs(5), read(&fifo))
            .await
            .expect("the read waited for a writer")
            .unwrap_err();

        assert_eq!(failure.code, "file_not_regular");
    }

    /// A FIFO is refused on the open handle by a read from an offset too, and never waited for;
    /// as a part file it is no file to write to.
    #[tokio::test(flavor = "current_thread")]
    async fn a_fifo_is_refused_by_a_read_from_an_offset_and_as_a_part_file() {
        let directory = TestDirectory::new();
        let fifo = directory.path().join("pipe");
        make_fifo(&fifo);
        let part = directory.path().join("pipe.x-part");
        make_fifo(&part);

        let from = SystemFiles::new()
            .read_from(fifo.to_str().unwrap(), 0)
            .await;
        let write = tokio::time::timeout(
            Duration::from_secs(5),
            SystemFiles::new().write_from(
                &context(),
                part.to_str().unwrap(),
                0,
                chunks_of(b"bytes"),
            ),
        )
        .await
        .expect("the write waited for a reader");
        let promote = SystemFiles::new()
            .promote(&context(), part.to_str().unwrap(), fifo.to_str().unwrap())
            .await;

        assert_eq!(from.err().unwrap().code, "file_not_regular");
        assert_eq!(write.unwrap_err().code, "file_not_regular");
        assert_eq!(promote.unwrap_err().code, "file_not_regular");
        assert_eq!(
            directory.names(),
            vec!["pipe".to_owned(), "pipe.x-part".to_owned()]
        );
    }

    /// A link as the part file is replaced by nothing and written through to nothing: it is
    /// refused, and what it points at is not touched.
    #[tokio::test(flavor = "current_thread")]
    async fn a_link_as_the_part_file_is_refused_and_not_written_through() {
        let directory = TestDirectory::new();
        let outside = directory.path().join("outside");
        std::fs::write(&outside, b"outside").unwrap();
        let part = directory.path().join("target.x-part");
        std::os::unix::fs::symlink(&outside, &part).unwrap();

        let write = SystemFiles::new()
            .write_from(&context(), part.to_str().unwrap(), 0, chunks_of(b"bytes"))
            .await;
        let promote = SystemFiles::new()
            .promote(
                &context(),
                part.to_str().unwrap(),
                directory.path().join("target").to_str().unwrap(),
            )
            .await;

        assert_eq!(write.unwrap_err().code, "file_not_regular");
        assert_eq!(promote.unwrap_err().code, "file_not_regular");
        assert_eq!(std::fs::read(&outside).unwrap(), b"outside");
        assert!(!directory.path().join("target").exists());
    }

    /// A read from an offset follows a link, as a read does.
    #[tokio::test(flavor = "current_thread")]
    async fn a_read_from_an_offset_follows_a_link() {
        let directory = TestDirectory::new();
        let real = directory.path().join("real.txt");
        std::fs::write(&real, b"0123456789").unwrap();
        let link = directory.path().join("link.txt");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let mut chunks = SystemFiles::new()
            .read_from(link.to_str().unwrap(), 6)
            .await
            .unwrap();

        assert_eq!(chunks.next().await.unwrap().unwrap(), b"6789");
        assert!(chunks.next().await.is_none());
    }

    /// A socket cannot be opened as a file: macOS says `EOPNOTSUPP`, Linux `ENXIO`.
    #[tokio::test(flavor = "current_thread")]
    async fn a_socket_is_no_file_to_read_or_to_replace() {
        let directory = TestDirectory::new();
        let socket = directory.path().join("s");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();

        let read_failure = read(&socket).await.unwrap_err();
        let write_failure = write(&socket, b"bytes").await.unwrap_err();

        assert_eq!(read_failure.code, "file_not_regular");
        assert_eq!(write_failure.code, "file_not_regular");
        assert_eq!(directory.names(), vec!["s".to_owned()]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_target_that_is_a_fifo_is_not_replaced() {
        let directory = TestDirectory::new();
        let fifo = directory.path().join("pipe");
        make_fifo(&fifo);

        let failure = write(&fifo, b"bytes").await.unwrap_err();

        assert_eq!(failure.code, "file_not_regular");
        assert_eq!(directory.names(), vec!["pipe".to_owned()]);
        assert!(!std::fs::metadata(&fifo).unwrap().is_file());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_read_only_target_is_file_access_denied_and_stays() {
        let directory = TestDirectory::new();
        let target = directory.path().join("locked.txt");
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o444)).unwrap();

        let failure = write(&target, b"new").await.unwrap_err();

        assert_eq!(failure.code, "file_access_denied");
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(directory.names(), vec!["locked.txt".to_owned()]);
    }
}

/// Errors before the file is open are the path's, not a failure of reading it.
#[tokio::test(flavor = "current_thread")]
async fn a_path_the_file_system_cannot_take_is_file_path_invalid() {
    let directory = TestDirectory::new();
    std::fs::write(directory.path().join("plain.txt"), b"x").unwrap();
    let below_a_file = directory.path().join("plain.txt").join("inner");
    let too_long = directory.path().join("n".repeat(300));

    for path in [&below_a_file, &too_long] {
        assert_eq!(read(path).await.unwrap_err().code, "file_path_invalid");
        assert_eq!(
            write(path, b"x").await.unwrap_err().code,
            "file_path_invalid"
        );
    }
    #[cfg(unix)]
    {
        let looping = directory.path().join("loop");
        std::os::unix::fs::symlink("loop", &looping).unwrap();

        assert_eq!(read(&looping).await.unwrap_err().code, "file_path_invalid");
    }
    // Nothing was made but the link the test itself made.
    let made: Vec<String> = directory
        .names()
        .into_iter()
        .filter(|name| name != "loop")
        .collect();
    assert_eq!(made, vec!["plain.txt".to_owned()]);
}

/// The temporary borrows the target's name, so a name of the longest size a file system takes,
/// 255 bytes, is written as well as a short one.
#[tokio::test(flavor = "current_thread")]
async fn a_name_of_255_bytes_is_written() {
    let directory = TestDirectory::new();
    let target = directory.path().join("n".repeat(255));

    write(&target, b"long name").await.unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"long name");
    assert_eq!(directory.names(), vec!["n".repeat(255)]);
}

/// A write whose future is dropped half way, as a call that ends does, leaves the target as it
/// was and no temporary behind.
#[tokio::test(flavor = "current_thread")]
async fn a_write_that_is_dropped_leaves_no_temporary() {
    let directory = TestDirectory::new();
    let target = directory.path().join("kept.txt");
    std::fs::write(&target, b"kept").unwrap();
    let stalled: FileChunks =
        Box::pin(stream::iter(vec![Ok(vec![1_u8; 1000])]).chain(stream::pending()));
    let files = SystemFiles::new();
    let call = context();

    let outcome = tokio::time::timeout(
        Duration::from_millis(100),
        files.write(&call, target.to_str().unwrap(), stalled),
    )
    .await;

    assert!(
        outcome.is_err(),
        "the write waits for a source that never gives"
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"kept");
    assert_eq!(directory.names(), vec!["kept.txt".to_owned()]);
    assert!(call.effects().is_empty());
}

/// A write future dropped after any one of its polls, as a call that ends drops it, leaves the
/// old target and no effect, or the whole new target and exactly one `file_written`, and nothing
/// else in the directory: no temporary, and no rename that the effect did not follow.
#[tokio::test(flavor = "current_thread")]
async fn a_write_dropped_after_any_poll_is_the_old_target_or_the_whole_new_one() {
    const LONGEST: usize = 2_000;

    for polls in 0..LONGEST {
        let directory = TestDirectory::new();
        let target = directory.path().join("target.txt");
        std::fs::write(&target, b"old").unwrap();
        let call = context();
        let chunks: FileChunks =
            Box::pin(stream::iter((0..6_u8).map(|index| Ok(vec![index; 10_000]))));
        let files = SystemFiles::new();
        let mut write = Box::pin(files.write(&call, target.to_str().unwrap(), chunks));

        let mut completed = false;
        for _ in 0..=polls {
            let outcome =
                std::future::poll_fn(|task| std::task::Poll::Ready(write.as_mut().poll(task)))
                    .await;
            if let std::task::Poll::Ready(written) = outcome {
                written.unwrap();
                completed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
        drop(write);
        tokio::time::sleep(Duration::from_millis(50)).await;

        let content = std::fs::read(&target).unwrap();
        let effects = call.effects_as_json();
        if content == b"old" {
            assert!(
                effects.is_empty(),
                "polls {polls}: old target, effects {effects:?}"
            );
        } else {
            assert_eq!(
                content.len(),
                60_000,
                "polls {polls}: a half written target"
            );
            assert_eq!(
                effects.len(),
                1,
                "polls {polls}: the new target came without its effect: {effects:?}"
            );
            assert_eq!(effects[0]["kind"], "file_written");
        }
        assert_eq!(
            directory.names(),
            vec!["target.txt".to_owned()],
            "polls {polls}: something was left in the directory"
        );

        if completed {
            assert_eq!(content.len(), 60_000);
            assert!(polls > 0, "the write was never dropped half way");
            return;
        }
    }

    panic!("the write did not complete in {LONGEST} polls");
}

/// A stat takes no link, a list shows a link as a link, and the name of an entry that is no
/// UTF-8 is a failure of reading the directory, not a name changed silently.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_list_gives_a_link_as_other_and_refuses_a_name_that_is_no_utf8() {
    use std::os::unix::ffi::OsStrExt as _;

    let directory = TestDirectory::new();
    std::fs::write(directory.path().join("file"), b"12345").unwrap();
    std::os::unix::fs::symlink("file", directory.path().join("link")).unwrap();

    let entries = SystemFiles::new()
        .list(directory.path().to_str().unwrap())
        .await
        .unwrap();
    let kinds: Vec<(&str, FileKind, u64)> = entries
        .iter()
        .map(|entry| (entry.name.as_str(), entry.stat.kind, entry.stat.size))
        .collect();
    assert_eq!(
        kinds,
        vec![("file", FileKind::File, 5), ("link", FileKind::Other, 0)]
    );

    // macOS (APFS) refuses to make a name that is no UTF-8, so the check below runs on Linux
    // only; elsewhere the write fails and the test has nothing to look at.
    let odd = std::ffi::OsStr::from_bytes(b"odd-\xff-name");
    if std::fs::write(directory.path().join(odd), b"x").is_ok() {
        let failure = SystemFiles::new()
            .list(directory.path().to_str().unwrap())
            .await
            .unwrap_err();

        assert_eq!(failure.code, "file_read_failed");
    }
}

/// A promotion refuses a target without the owner's write permission, as a write does, and
/// leaves both files as they were.
#[tokio::test(flavor = "current_thread")]
async fn a_promotion_over_a_read_only_target_is_file_access_denied_and_both_stay() {
    let directory = TestDirectory::new();
    let target = directory.path().join("target");
    std::fs::write(&target, b"old").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o444)).unwrap();
    }
    let part = directory.path().join("target.x-part");
    std::fs::write(&part, b"new").unwrap();

    let failure = SystemFiles::new()
        .promote(&context(), part.to_str().unwrap(), target.to_str().unwrap())
        .await
        .unwrap_err();

    assert_eq!(failure.code, "file_access_denied");
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert_eq!(std::fs::read(&part).unwrap(), b"new");
}

// ---- The durability policy, the privacy of a part, and a write that is dropped ----

/// A store that does what the file system does and records what it was asked: the calls in
/// order, as text, and the bytes stored. A test may also have it look at the file system at a
/// call.
type StoreHook = Box<dyn Fn(&std::fs::File) + Send>;

#[derive(Default)]
struct Recording {
    calls: Mutex<Vec<String>>,
    stored_bytes: AtomicU64,
    fail_sync: AtomicBool,
    after_open: Mutex<Option<StoreHook>>,
    on_sync: Mutex<Option<Box<dyn Fn() + Send>>>,
    on_store: Mutex<Option<StoreHook>>,
    before_open: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Recording {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn count(&self, call: &str) -> usize {
        self.calls().iter().filter(|seen| *seen == call).count()
    }
}

impl PartStore for Recording {
    fn open(&self, options: &std::fs::OpenOptions, path: &Path) -> std::io::Result<std::fs::File> {
        if let Some(before) = &*self.before_open.lock().unwrap() {
            before();
        }
        self.calls.lock().unwrap().push("open".to_owned());
        let file = options.open(path)?;
        if let Some(after_open) = &*self.after_open.lock().unwrap() {
            after_open(&file);
        }

        Ok(file)
    }

    fn store(&self, file: &std::fs::File, at: u64, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::{Seek as _, Write as _};

        self.calls.lock().unwrap().push("store".to_owned());
        let mut handle = file;
        handle.seek(std::io::SeekFrom::Start(at))?;
        handle.write_all(bytes)?;
        self.stored_bytes
            .fetch_add(bytes.len() as u64, Ordering::SeqCst);
        if let Some(on_store) = &*self.on_store.lock().unwrap() {
            on_store(file);
        }

        Ok(())
    }

    fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
        self.calls.lock().unwrap().push("sync".to_owned());
        if let Some(on_sync) = &*self.on_sync.lock().unwrap() {
            on_sync();
        }
        if self.fail_sync.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("the test's sync failed"));
        }

        file.sync_all()
    }
}

fn counted() -> (SystemFiles, Arc<Recording>) {
    let store = Arc::new(Recording::default());

    (SystemFiles::with_part_store(store.clone()), store)
}

fn chunks_of_sizes(sizes: &[usize]) -> FileChunks {
    let sizes = sizes.to_vec();

    Box::pin(stream::iter(
        sizes.into_iter().map(|size| Ok(vec![7_u8; size])),
    ))
}

async fn write_part(
    files: &SystemFiles,
    part: &Path,
    offset: u64,
    chunks: FileChunks,
) -> Result<u64, x_core::Failure> {
    let written = files
        .write_from(&context(), part.to_str().unwrap(), offset, chunks)
        .await?;

    Ok(written.bytes)
}

/// A write from an offset makes what it stored durable at least every [`SYNC_EVERY_BYTES`] and
/// at the end of the call, whether it ended well or not, and once after a cut: not once per
/// chunk. A call that stored nothing and cut nothing syncs nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_write_from_syncs_every_8_mib_and_at_the_end_not_every_chunk() {
    let directory = TestDirectory::new();
    let part = directory.path().join("big.x-part");
    let small = [CHUNK, CHUNK, 5];
    let (files, store) = counted();

    write_part(&files, &part, 0, chunks_of_sizes(&small))
        .await
        .unwrap();
    assert_eq!(store.count("store"), 3);
    assert_eq!(
        store.count("sync"),
        1,
        "once, at the end: {:?}",
        store.calls()
    );

    // 20 MiB in chunks: a sync at 8 MiB, one at 16 MiB and one at the end.
    std::fs::remove_file(&part).unwrap();
    let (files, store) = counted();
    let chunks = 20 * 1024 * 1024 / CHUNK;
    write_part(&files, &part, 0, chunks_of_sizes(&vec![CHUNK; chunks]))
        .await
        .unwrap();
    assert_eq!(store.count("store"), chunks);
    assert_eq!(store.count("sync"), 3, "{}", store.count("sync"));

    // Exactly the bound: the sync at the bound is the one of the end.
    std::fs::remove_file(&part).unwrap();
    let (files, store) = counted();
    let chunks = SYNC_EVERY_BYTES as usize / CHUNK;
    write_part(&files, &part, 0, chunks_of_sizes(&vec![CHUNK; chunks]))
        .await
        .unwrap();
    assert_eq!(store.count("sync"), 1);

    // A cut alone is made durable once; a cut and an append twice; an append of nothing, never.
    let length = std::fs::metadata(&part).unwrap().len();
    let (files, store) = counted();
    write_part(&files, &part, length, chunks_of_sizes(&[]))
        .await
        .unwrap();
    assert_eq!(store.count("sync"), 0, "nothing was changed");
    write_part(&files, &part, 400, chunks_of_sizes(&[]))
        .await
        .unwrap();
    assert_eq!(store.count("sync"), 1, "the cut");
    write_part(&files, &part, 100, chunks_of_sizes(&[50]))
        .await
        .unwrap();
    assert_eq!(store.count("sync"), 3, "a cut and the end");

    // A source that fails after a chunk: what was stored is synced before the failure is told.
    std::fs::remove_file(&part).unwrap();
    let (files, store) = counted();
    let failing: FileChunks = Box::pin(stream::iter(vec![
        Ok(vec![1_u8; 10]),
        Err(x_core::Failure::new(
            x_core::ErrorKind::Internal,
            "source_failed",
            "the test's source failed",
        )),
    ]));
    let failure = write_part(&files, &part, 0, failing).await.unwrap_err();
    assert_eq!(failure.code, "source_failed");
    assert_eq!(store.count("sync"), 1);
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 10);
}

const CHUNK: usize = 64 * 1024;

/// A promotion makes the part durable before it renames it: at the sync the part is still
/// named as a part and the target is not there.
#[tokio::test(flavor = "current_thread")]
async fn a_promote_syncs_the_part_and_only_then_renames_it() {
    let directory = TestDirectory::new();
    let target = directory.path().join("done");
    let part = directory.path().join("done.x-part");
    std::fs::write(&part, b"the bytes").unwrap();
    let (files, store) = counted();
    let seen: Arc<Mutex<Vec<(bool, bool)>>> = Arc::default();
    let (looking, in_part, in_target) = (seen.clone(), part.clone(), target.clone());
    *store.on_sync.lock().unwrap() = Some(Box::new(move || {
        looking
            .lock()
            .unwrap()
            .push((in_part.exists(), in_target.exists()));
    }));

    files
        .promote(&context(), part.to_str().unwrap(), target.to_str().unwrap())
        .await
        .unwrap();

    assert_eq!(store.count("sync"), 1);
    assert_eq!(*seen.lock().unwrap(), vec![(true, false)]);
    assert!(!part.exists());
    assert_eq!(std::fs::read(&target).unwrap(), b"the bytes");
}

/// A promotion renames the part itself: the target is the part's file, not a copy of it.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_promotion_gives_the_target_the_very_file_of_the_part() {
    use std::os::unix::fs::MetadataExt as _;

    let directory = TestDirectory::new();
    let target = directory.path().join("done");
    let part = directory.path().join("done.x-part");
    std::fs::write(&target, b"old").unwrap();
    std::fs::write(&part, b"new bytes").unwrap();
    let before = std::fs::metadata(&part).unwrap();

    SystemFiles::new()
        .promote(&context(), part.to_str().unwrap(), target.to_str().unwrap())
        .await
        .unwrap();

    let after = std::fs::metadata(&target).unwrap();
    assert_eq!((after.dev(), after.ino()), (before.dev(), before.ino()));
}

/// The part of a private target is private from the moment it exists, while it is written, and
/// the target it becomes has the mode the old target had; a part made before the target was
/// there takes the target's mode at the promotion.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn the_part_of_a_private_target_is_never_readable_by_others() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let directory = TestDirectory::new();
    let target = directory.path().join("private.bin");
    let part = directory.path().join("private.bin.x-part");
    std::fs::write(&target, b"old").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (files, store) = counted();
    let modes: Arc<Mutex<Vec<u32>>> = Arc::default();
    let watching = modes.clone();
    *store.on_store.lock().unwrap() = Some(Box::new(move |file| {
        watching
            .lock()
            .unwrap()
            .push(file.metadata().unwrap().mode());
    }));
    // The mode a part has when it is opened, before anything sets it on the handle: the one it
    // was made with.
    let at_open: Arc<Mutex<Vec<u32>>> = Arc::default();
    let watching_open = at_open.clone();
    *store.after_open.lock().unwrap() = Some(Box::new(move |file| {
        watching_open
            .lock()
            .unwrap()
            .push(file.metadata().unwrap().mode());
    }));

    write_part(&files, &part, 0, chunks_of_sizes(&[100, 100]))
        .await
        .unwrap();
    // A second write opens the part that is there already, and sets the mode on its handle.
    std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o644)).unwrap();
    write_part(&files, &part, 200, chunks_of_sizes(&[10]))
        .await
        .unwrap();
    files
        .promote(&context(), part.to_str().unwrap(), target.to_str().unwrap())
        .await
        .unwrap();

    let at_open = at_open.lock().unwrap().clone();
    assert_eq!(
        at_open[0] & 0o077,
        0,
        "the part was made with {:o}",
        at_open[0]
    );
    let modes = modes.lock().unwrap().clone();
    assert_eq!(modes.len(), 3);
    for mode in modes.iter() {
        assert_eq!(mode & 0o077, 0, "the part had the mode {mode:o}");
    }
    assert_eq!(std::fs::metadata(&target).unwrap().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&target).unwrap().len(), 210);

    // A part made before its target existed has the default mode; the target that appeared
    // since is private, and the promotion gives the part its mode before the rename.
    let later = directory.path().join("later.bin");
    let later_part = directory.path().join("later.bin.x-part");
    std::fs::write(&later_part, b"part").unwrap();
    std::fs::set_permissions(&later_part, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&later, b"old").unwrap();
    std::fs::set_permissions(&later, std::fs::Permissions::from_mode(0o600)).unwrap();

    SystemFiles::new()
        .promote(
            &context(),
            later_part.to_str().unwrap(),
            later.to_str().unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(std::fs::metadata(&later).unwrap().mode() & 0o777, 0o600);
    assert_eq!(std::fs::read(&later).unwrap(), b"part");
}

/// A promotion gives the part the mode of the file it replaces, or 0600 when it replaces nothing
/// (no target, a link), before the rename: seen at the `fsync` that comes before it, the part,
/// still under its own name, has the mode the target will have, so no moment shows the content
/// with another mode. A target of 0644 makes 0644; a part left open makes 0600 when nothing is
/// replaced; a link is replaced by a file that is 0600, not by the link's own bits.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_promotion_gives_the_part_its_final_mode_before_the_rename() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};

    let directory = TestDirectory::new();
    let (files, store) = counted();

    // (name, the mode of the target made before the promotion, the mode the part has before it,
    // the mode the part must have at the sync)
    for (name, replaced, part_mode, expected) in [
        ("over_a_file", Some(0o644), 0o600, 0o644),
        ("over_a_private_file", Some(0o640), 0o600, 0o640),
        ("over_nothing", None, 0o644, 0o600),
        ("over_a_link", None, 0o644, 0o600),
    ] {
        *store.on_sync.lock().unwrap() = None;
        let target = directory.path().join(name);
        let part = directory.path().join(format!("{name}.x-part"));
        if name == "over_a_link" {
            symlink("goal", &target).unwrap();
        } else if let Some(mode) = replaced {
            std::fs::write(&target, b"old").unwrap();
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        write_part(&files, &part, 0, chunks_of_sizes(&[100]))
            .await
            .unwrap();
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(part_mode)).unwrap();
        let at_sync: Arc<Mutex<Vec<(u32, bool)>>> = Arc::default();
        let (watching, looking_at) = (at_sync.clone(), part.clone());
        *store.on_sync.lock().unwrap() = Some(Box::new(move || {
            let mode = std::fs::metadata(&looking_at).unwrap().mode() & 0o777;
            watching.lock().unwrap().push((mode, looking_at.exists()));
        }));

        files
            .promote(&context(), part.to_str().unwrap(), target.to_str().unwrap())
            .await
            .unwrap();

        assert_eq!(
            *at_sync.lock().unwrap(),
            vec![(expected, true)],
            "the part of `{name}` at the sync before the rename"
        );
        assert_eq!(
            std::fs::metadata(&target).unwrap().mode() & 0o777,
            expected,
            "`{name}` after the promotion"
        );
        assert!(!part.exists());
    }
}

/// The temporary of a write is made owner-only: seen at the opening, before the file is given its
/// exact mode, it has no bit of group or others, over a file that is open to others and over
/// nothing, whatever the umask lets through.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn the_temporary_of_a_write_is_made_owner_only() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let directory = TestDirectory::new();
    let (files, store) = counted();
    let at_open: Arc<Mutex<Vec<u32>>> = Arc::default();
    let watching = at_open.clone();
    *store.after_open.lock().unwrap() = Some(Box::new(move |file| {
        watching
            .lock()
            .unwrap()
            .push(file.metadata().unwrap().mode());
    }));
    let open = directory.path().join("open.bin");
    std::fs::write(&open, b"old").unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o644)).unwrap();

    for target in [open.clone(), directory.path().join("new.bin")] {
        files
            .write(&context(), target.to_str().unwrap(), chunks_of(b"bytes"))
            .await
            .unwrap();
    }

    let at_open = at_open.lock().unwrap().clone();
    assert_eq!(
        at_open.len(),
        2,
        "the temporary of each write is opened by the store"
    );
    for mode in at_open {
        assert_eq!(mode & 0o077, 0, "the temporary was made with {mode:o}");
    }
    assert_eq!(std::fs::metadata(&open).unwrap().mode() & 0o777, 0o644);
}

/// A hard link named as a part would let a write from an offset change another file: it is
/// refused on the open handle, and the other file is as it was.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_hard_link_as_the_part_file_is_refused_and_the_other_file_is_not_written() {
    let directory = TestDirectory::new();
    let other = directory.path().join("other.txt");
    let part = directory.path().join("target.x-part");
    std::fs::write(&other, b"other's own bytes").unwrap();
    std::fs::hard_link(&other, &part).unwrap();

    let failure = write_part(&SystemFiles::new(), &part, 0, chunks_of_sizes(&[5]))
        .await
        .unwrap_err();

    assert_eq!(failure.code, "file_not_regular");
    assert_eq!(std::fs::read(&other).unwrap(), b"other's own bytes");
}

/// A link that appears where the part is between the look and the open is a link, not a path
/// the file system cannot take.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_link_that_appears_before_the_open_is_file_not_regular() {
    let directory = TestDirectory::new();
    let outside = directory.path().join("outside");
    std::fs::write(&outside, b"outside").unwrap();
    let part = directory.path().join("target.x-part");
    let (files, store) = counted();
    let (link, to) = (part.clone(), outside.clone());
    *store.before_open.lock().unwrap() = Some(Box::new(move || {
        std::os::unix::fs::symlink(&to, &link).unwrap();
    }));

    let failure = write_part(&files, &part, 0, chunks_of_sizes(&[5]))
        .await
        .unwrap_err();

    assert_eq!(failure.code, "file_not_regular");
    assert_eq!(std::fs::read(&outside).unwrap(), b"outside");
}

/// A store that waits at one call until the test lets it go: for a write that is dropped while
/// the file system is busy with it.
struct Gated {
    /// The call to wait at: `open` or `store`.
    at: &'static str,
    entered: AtomicBool,
    stores: AtomicUsize,
    released: Mutex<bool>,
    release: Condvar,
}

impl Gated {
    fn new(at: &'static str) -> Arc<Self> {
        Arc::new(Self {
            at,
            entered: AtomicBool::new(false),
            stores: AtomicUsize::new(0),
            released: Mutex::new(false),
            release: Condvar::new(),
        })
    }

    fn wait(&self) {
        self.entered.store(true, Ordering::SeqCst);
        let mut released = self.released.lock().unwrap();
        while !*released {
            released = self.release.wait(released).unwrap();
        }
    }

    fn let_go(&self) {
        *self.released.lock().unwrap() = true;
        self.release.notify_all();
    }

    async fn entered(&self) {
        while !self.entered.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

/// Lets the store go when the test ends, however it ends: a store left waiting would keep the
/// runtime from closing.
struct LetGo(Arc<Gated>);

impl Drop for LetGo {
    fn drop(&mut self) {
        self.0.let_go();
    }
}

impl PartStore for Gated {
    fn open(&self, options: &std::fs::OpenOptions, path: &Path) -> std::io::Result<std::fs::File> {
        if self.at == "open" {
            self.wait();
        }

        options.open(path)
    }

    fn store(&self, file: &std::fs::File, at: u64, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::{Seek as _, Write as _};

        // The first store goes through; the second waits.
        if self.at == "store" && self.stores.fetch_add(1, Ordering::SeqCst) == 1 {
            self.wait();
        }
        let mut handle = file;
        handle.seek(std::io::SeekFrom::Start(at))?;
        handle.write_all(bytes)
    }
}

fn context_with_effects() -> CallContext {
    context()
}

/// A write that is dropped while the file system opens the part may have made it: the effect
/// says so, with the size it can hold at most.
#[tokio::test(flavor = "current_thread")]
async fn a_write_from_dropped_while_it_opens_reports_a_part_it_may_have_made() {
    let directory = TestDirectory::new();
    let part = directory.path().join("fresh.x-part");
    let gate = Gated::new("open");
    let _let_go = LetGo(gate.clone());
    let files = SystemFiles::with_part_store(gate.clone());
    let context = context_with_effects();

    let mut write =
        Box::pin(files.write_from(&context, part.to_str().unwrap(), 0, chunks_of_sizes(&[10])));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut write)
            .await
            .is_err()
    );
    gate.entered().await;
    drop(write);

    let effects = context.effects_as_json();
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0]["kind"], "file_written");
    assert_eq!(effects[0]["path"], part.to_str().unwrap());
    assert_eq!(effects[0]["bytes"], 0);
    gate.let_go();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// A write that is dropped while a chunk is being stored reports the most the part can hold
/// once the store ends: what it held, and the chunk.
#[tokio::test(flavor = "current_thread")]
async fn a_write_from_dropped_with_a_store_in_flight_reports_the_most_the_part_may_hold() {
    let directory = TestDirectory::new();
    let part = directory.path().join("busy.x-part");
    let gate = Gated::new("store");
    let _let_go = LetGo(gate.clone());
    let files = SystemFiles::with_part_store(gate.clone());
    let context = context_with_effects();

    let mut write = Box::pin(files.write_from(
        &context,
        part.to_str().unwrap(),
        0,
        chunks_of_sizes(&[100, 5000]),
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(300), &mut write)
            .await
            .is_err()
    );
    gate.entered().await;
    drop(write);

    let effects = context.effects_as_json();
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0]["kind"], "file_written");
    assert_eq!(effects[0]["path"], part.to_str().unwrap());
    assert_eq!(effects[0]["bytes"], 5100);
    gate.let_go();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// A write that follows a dropped one on the same part waits until the store in flight is done,
/// so a late chunk cannot land after the new write has cut the part; a promotion waits too.
#[tokio::test(flavor = "current_thread")]
async fn a_new_write_from_or_a_promote_waits_for_a_store_in_flight() {
    let directory = TestDirectory::new();
    let part = directory.path().join("busy.x-part");
    let target = directory.path().join("busy");
    let gate = Gated::new("store");
    let _let_go = LetGo(gate.clone());
    let files = SystemFiles::with_part_store(gate.clone());
    let context = context_with_effects();

    let mut dropped = Box::pin(files.write_from(
        &context,
        part.to_str().unwrap(),
        0,
        chunks_of_sizes(&[100, 5000]),
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(300), &mut dropped)
            .await
            .is_err()
    );
    gate.entered().await;
    drop(dropped);

    let mut promote =
        Box::pin(files.promote(&context, part.to_str().unwrap(), target.to_str().unwrap()));
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut promote)
            .await
            .is_err(),
        "a promotion went ahead of the store in flight"
    );
    assert!(part.exists() && !target.exists());
    drop(promote);

    let mut again =
        Box::pin(files.write_from(&context, part.to_str().unwrap(), 0, chunks_of_sizes(&[3])));
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut again)
            .await
            .is_err(),
        "a new write went ahead of the store in flight"
    );

    gate.let_go();
    again.await.unwrap();
    // The late chunk is stored before the new write cuts: nothing of it is left.
    assert_eq!(std::fs::read(&part).unwrap(), vec![7_u8; 3]);
}

/// A failure after the cut, in the making of the cut durable, still reports the part: it changed.
#[tokio::test(flavor = "current_thread")]
async fn a_cut_whose_sync_fails_still_reports_the_part_it_changed() {
    let directory = TestDirectory::new();
    let part = directory.path().join("cut.x-part");
    std::fs::write(&part, [1_u8; 10]).unwrap();
    let (files, store) = counted();
    store.fail_sync.store(true, Ordering::SeqCst);
    let context = context();

    let failure = files
        .write_from(&context, part.to_str().unwrap(), 4, chunks_of_sizes(&[]))
        .await
        .unwrap_err();

    assert_eq!(failure.code, "file_write_failed");
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 4);
    let effects = context.effects_as_json();
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0]["kind"], "file_written");
    assert_eq!(effects[0]["path"], part.to_str().unwrap());
    assert_eq!(effects[0]["bytes"], 4);

    // A refusal before the opening changes nothing, and reports nothing.
    let context = self::context();
    let failure = files
        .write_from(&context, part.to_str().unwrap(), 5, chunks_of_sizes(&[]))
        .await
        .unwrap_err();
    assert_eq!(failure.code, "file_offset_invalid");
    assert!(context.effects().is_empty());
}

/// A target without the owner's write permission is refused before the part is made or a byte
/// is stored, as a promotion would refuse it after the whole download.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_write_from_for_a_read_only_target_is_file_access_denied_before_a_byte() {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = TestDirectory::new();
    let target = directory.path().join("locked");
    let part = directory.path().join("locked.x-part");
    std::fs::write(&target, b"old").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o444)).unwrap();
    let context = context();

    let failure = SystemFiles::new()
        .write_from(&context, part.to_str().unwrap(), 0, chunks_of_sizes(&[10]))
        .await
        .unwrap_err();

    assert_eq!(failure.code, "file_access_denied");
    assert!(!part.exists());
    assert!(context.effects().is_empty());
}

/// A chunk that crosses a multiple of the bound is split there, so what is not durable is never
/// more than the bound: the first sync comes when exactly 8 MiB are stored.
#[tokio::test(flavor = "current_thread")]
async fn a_chunk_that_crosses_the_bound_is_split_so_a_sync_comes_at_exactly_8_mib() {
    let directory = TestDirectory::new();
    let part = directory.path().join("crossing.x-part");
    let mib = 1024 * 1024;
    let (files, store) = counted();
    let at_sync: Arc<Mutex<Vec<u64>>> = Arc::default();
    let (watching, counting) = (at_sync.clone(), store.clone());
    *store.on_sync.lock().unwrap() = Some(Box::new(move || {
        watching
            .lock()
            .unwrap()
            .push(counting.stored_bytes.load(Ordering::SeqCst));
    }));

    let written = write_part(
        &files,
        &part,
        0,
        chunks_of_sizes(&[5 * mib, 5 * mib, 5 * mib]),
    )
    .await
    .unwrap();

    assert_eq!(written, 15 * mib as u64);
    assert_eq!(
        *at_sync.lock().unwrap(),
        vec![8 * mib as u64, 15 * mib as u64]
    );
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 15 * mib as u64);
}

/// Two spellings of one part are one lock: a store in flight under one holds a write and a
/// promotion that name the part by the other.
#[tokio::test(flavor = "current_thread")]
async fn two_spellings_of_one_part_share_the_lock_of_a_store_in_flight() {
    let directory = TestDirectory::new();
    let part = directory.path().join("busy.x-part");
    let other_way = directory.path().join(".").join("busy.x-part");
    let other_target = directory.path().join(".").join("busy");
    let gate = Gated::new("store");
    let _let_go = LetGo(gate.clone());
    let files = SystemFiles::with_part_store(gate.clone());
    let context = context_with_effects();

    let mut dropped = Box::pin(files.write_from(
        &context,
        part.to_str().unwrap(),
        0,
        chunks_of_sizes(&[100, 5000]),
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(300), &mut dropped)
            .await
            .is_err()
    );
    gate.entered().await;
    drop(dropped);

    let mut promote = Box::pin(files.promote(
        &context,
        other_way.to_str().unwrap(),
        other_target.to_str().unwrap(),
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut promote)
            .await
            .is_err(),
        "a promotion by another spelling went ahead of the store in flight"
    );
    drop(promote);
    let mut again = Box::pin(files.write_from(
        &context,
        other_way.to_str().unwrap(),
        0,
        chunks_of_sizes(&[3]),
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut again)
            .await
            .is_err(),
        "a write by another spelling went ahead of the store in flight"
    );

    gate.let_go();
    again.await.unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), vec![7_u8; 3]);
}

/// A directory or a FIFO named as a part is refused by the look at the open handle, though
/// nothing stands in the way of renaming it onto a target that is not there.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_directory_or_a_fifo_as_the_part_is_not_promoted() {
    let directory = TestDirectory::new();
    let dir_part = directory.path().join("dir.x-part");
    std::fs::create_dir(&dir_part).unwrap();
    let fifo_part = directory.path().join("pipe.x-part");
    make_fifo(&fifo_part);

    for (part, target) in [(dir_part, "dir"), (fifo_part, "pipe")] {
        let target = directory.path().join(target);
        let failure = SystemFiles::new()
            .promote(&context(), part.to_str().unwrap(), target.to_str().unwrap())
            .await
            .unwrap_err();

        assert_eq!(failure.code, "file_not_regular");
        assert!(part.exists() && !target.exists());
    }
}
