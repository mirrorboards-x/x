//! The system's files on a real directory (x-spec, decision X-34): what the conformance suite
//! cannot say, because it knows no paths. A path is taken as given, with no globbing and no
//! `~`; a link is followed on a read and replaced, never written through, on a write; a write
//! leaves no temporary behind, also when its future is dropped.

mod directory;

use std::future::Future as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use directory::TestDirectory;
use futures::StreamExt as _;
use futures::stream;
use x_core::{CallContext, CallContextOptions, Cancellation};
use x_ports::files::{FileChunks, Files, FilesRead};
use x_ports_system::SystemFiles;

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
