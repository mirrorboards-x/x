//! A directory of its own for a test, under the system's temporary directory and removed with
//! the test: no two tests share one. Each test file uses part of it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT: AtomicU64 = AtomicU64::new(0);

pub struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    pub fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "x-ports-system-files-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir(&path).unwrap();

        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The names in the directory, sorted: files, links, directories and temporaries.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();

        names
    }

    /// The names with their sizes in bytes; a link counts as itself.
    pub fn sizes(&self) -> Vec<(String, u64)> {
        self.names()
            .into_iter()
            .map(|name| {
                let size = std::fs::symlink_metadata(self.path.join(&name))
                    .unwrap()
                    .len();

                (name, size)
            })
            .collect()
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        // Directories a test made unreadable are put back first, so they can go.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for entry in std::fs::read_dir(&self.path)
                .into_iter()
                .flatten()
                .flatten()
            {
                let _ =
                    std::fs::set_permissions(entry.path(), std::fs::Permissions::from_mode(0o700));
            }
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
