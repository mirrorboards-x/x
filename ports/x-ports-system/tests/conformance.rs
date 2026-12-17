//! The system's network, clock and randomness pass the conformance suites of their ports
//! (decision X-18). The network talks to the local test server of `x-ports-conformance`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use x_ports::clock::{Clock, UnixTime};
use x_ports::connection::{Connection, ConnectionRequest};
use x_ports::files::Files;
use x_ports::network::Network;
use x_ports::randomness::Randomness;
use x_ports_conformance::clock::{ClockUnderTest, check_clock};
use x_ports_conformance::connection::{
    ANSWER_LIMIT, CONNECT_LIMIT, ConnectionUnderTest, IDLE_LIMIT, Observed, Pauses,
    TestEndpoint as ConnectionEndpoint, check_connection,
};
use x_ports_conformance::connection_server::ConnectionServer;
use x_ports_conformance::files::{FilesUnderTest, Modes, Storage, check_files};
use x_ports_conformance::network::{
    ANSWER_LIMIT_BYTES, NetworkUnderTest, ReceivedCall, TestEndpoint, check_network,
};
use x_ports_conformance::randomness::{RandomnessUnderTest, check_randomness};
use x_ports_conformance::test_server::TestServer;
use x_ports_system::{
    SystemClock, SystemConnection, SystemConnectionOptions, SystemFiles, SystemNetwork,
    SystemNetworkOptions, SystemRandomness,
};

mod directory;

use directory::TestDirectory;

struct SystemClockUnderTest;

impl ClockUnderTest for SystemClockUnderTest {
    fn clock(&mut self) -> Arc<dyn Clock> {
        Arc::new(SystemClock::new())
    }

    fn advance(&mut self, _clock: &dyn Clock, duration: Duration) {
        std::thread::sleep(duration);
    }
}

#[test]
fn the_system_clock_conforms() {
    check_clock(&mut SystemClockUnderTest).unwrap();
}

struct SystemNetworkUnderTest {
    server: TestServer,
    start: Instant,
}

#[async_trait(?Send)]
impl NetworkUnderTest for SystemNetworkUnderTest {
    fn network(&mut self) -> Rc<dyn Network> {
        let options = SystemNetworkOptions {
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(2),
            answer_limit_bytes: ANSWER_LIMIT_BYTES,
        };

        Rc::new(SystemNetwork::new(options).unwrap())
    }

    async fn endpoint(&mut self, endpoint: TestEndpoint) -> String {
        self.server.endpoint(endpoint)
    }

    async fn unreachable_address(&mut self) -> String {
        TestServer::unreachable_address()
    }

    async fn received(&mut self, address: &str) -> Vec<ReceivedCall> {
        self.server.received(address)
    }

    fn monotonic(&self) -> Duration {
        self.start.elapsed()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_system_network_conforms() {
    let mut under_test = SystemNetworkUnderTest {
        server: TestServer::start(),
        start: Instant::now(),
    };

    check_network(&mut under_test).await.unwrap();
}

struct SystemRandomnessUnderTest;

impl RandomnessUnderTest for SystemRandomnessUnderTest {
    fn randomness(&mut self) -> Arc<dyn Randomness> {
        Arc::new(SystemRandomness::new())
    }

    fn seeded(&mut self, _seed: u64) -> Option<Arc<dyn Randomness>> {
        None
    }
}

#[test]
fn the_system_randomness_conforms() {
    check_randomness(&mut SystemRandomnessUnderTest).unwrap();
}

/// The system's files over a directory of their own, a fresh one for each port.
struct SystemFilesUnderTest {
    directory: Option<TestDirectory>,
}

impl SystemFilesUnderTest {
    fn directory(&self) -> &TestDirectory {
        self.directory
            .as_ref()
            .expect("the suite opened the port first")
    }
}

impl FilesUnderTest for SystemFilesUnderTest {
    fn files(&mut self) -> Rc<dyn Files> {
        self.directory = Some(TestDirectory::new());

        Rc::new(SystemFiles::new())
    }

    fn path(&mut self, name: &str) -> String {
        self.directory()
            .path()
            .join(name)
            .to_str()
            .unwrap()
            .to_owned()
    }

    fn storage(&mut self) -> Storage {
        let path = self.directory().path().to_path_buf();

        Rc::new(move || {
            let mut stored: Vec<(String, u64)> = std::fs::read_dir(&path)
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    let name = entry.file_name().into_string().unwrap();

                    (name, entry.metadata().unwrap().len())
                })
                .collect();
            stored.sort();

            stored
        })
    }

    fn path_in(&mut self, directory: &str, name: &str) -> String {
        std::path::Path::new(directory)
            .join(name)
            .to_str()
            .unwrap()
            .to_owned()
    }

    fn make_directory(&mut self, path: &str) {
        std::fs::create_dir(path).unwrap();
    }

    #[cfg(unix)]
    fn make_link(&mut self, path: &str, target: &str) {
        std::os::unix::fs::symlink(target, path).unwrap();
    }

    #[cfg(not(unix))]
    fn make_link(&mut self, _path: &str, _target: &str) {
        unimplemented!("the suite makes its links on a Unix system")
    }

    fn now(&mut self) -> UnixTime {
        let since_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();

        UnixTime {
            seconds: since_epoch.as_secs() as i64,
            nanoseconds: since_epoch.subsec_nanos(),
        }
    }

    #[cfg(unix)]
    fn set_mode(&mut self, path: &str, mode: u32) -> bool {
        use std::os::unix::fs::PermissionsExt as _;

        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();

        true
    }

    #[cfg(not(unix))]
    fn set_mode(&mut self, _path: &str, _mode: u32) -> bool {
        false
    }

    #[cfg(unix)]
    fn modes(&mut self) -> Modes {
        use std::os::unix::fs::MetadataExt as _;

        let directory = self.directory().path().to_path_buf();

        Rc::new(move |name| {
            std::fs::symlink_metadata(directory.join(name))
                .ok()
                .map(|metadata| metadata.mode() & 0o7777)
        })
    }

    #[cfg(not(unix))]
    fn modes(&mut self) -> Modes {
        Rc::new(|_| None)
    }

    /// A file system may tell the time of a change only to the second.
    fn pass_time(&mut self) {
        std::thread::sleep(Duration::from_millis(1_100));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_system_files_conform() {
    check_files(&mut SystemFilesUnderTest { directory: None })
        .await
        .unwrap();
}

/// The process's umask is the process's, and `unsafe` is forbidden here, so the rows of the modes
/// run again in a child process that a shell starts under the umask: the test re-runs itself
/// (`--exact`, marked by an environment variable) with `umask` set first. The child first checks
/// that the umask is in force, by the mode a plain creation gets, and then runs the whole files
/// suite, not only its rows of modes. The parent fails unless the child reports that it ran one
/// test, so a renamed test does not pass by running none.
#[cfg(unix)]
fn files_conform_under_the_umask(test: &str, umask: &str, plain_creation_gets: u32) {
    // A narrow umask (one that takes the owner's write) cannot be run: the test's own directories
    // would be made unwritable. Only the open one is.
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

    const MARK: &str = "X_FILES_CONFORMANCE_UMASK_CHILD";

    if std::env::var_os(MARK).is_some() {
        let probe = TestDirectory::new();
        let path = probe.path().join("probe");
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o666)
            .open(&path)
            .unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, plain_creation_gets, "the umask {umask} is in force");

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime
            .block_on(check_files(&mut SystemFilesUnderTest { directory: None }))
            .unwrap();

        return;
    }

    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "umask {umask} && exec \"$0\" --exact {test} --test-threads=1"
        ))
        .arg(std::env::current_exe().unwrap())
        .env(MARK, "1")
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && report.contains("1 passed"),
        "the files conform under the umask {umask} (the child ran one test):\n{report}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// With a umask that leaves everything open, no mode of the port is wider than the rule says.
#[cfg(unix)]
#[test]
fn the_system_files_conform_under_an_open_umask() {
    files_conform_under_the_umask("the_system_files_conform_under_an_open_umask", "000", 0o666);
}

/// The system's connection against the test server of `x-ports-conformance`: HTTP/2 over TLS 1.3
/// with the server's certificate pinned, on real time.
struct SystemConnectionUnderTest {
    server: ConnectionServer,
}

#[async_trait(?Send)]
impl ConnectionUnderTest for SystemConnectionUnderTest {
    fn connection(&mut self) -> Rc<dyn Connection> {
        let options = SystemConnectionOptions {
            connect_timeout: CONNECT_LIMIT,
            answer_timeout: ANSWER_LIMIT,
            idle_timeout: IDLE_LIMIT,
            ..SystemConnectionOptions::default()
        };

        Rc::new(SystemConnection::new(options).unwrap())
    }

    async fn endpoint(&mut self, endpoint: ConnectionEndpoint) -> ConnectionRequest {
        self.server.endpoint(endpoint)
    }

    async fn unreachable(&mut self) -> ConnectionRequest {
        self.server.unreachable()
    }

    async fn blackhole(&mut self) -> ConnectionRequest {
        self.server.blackhole()
    }

    async fn observed(&mut self, request: &ConnectionRequest) -> Observed {
        self.server.observed(request)
    }

    fn pauses(&mut self) -> Pauses {
        Rc::new(|duration| Box::pin(tokio::time::sleep(duration)))
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_system_connection_conforms() {
    let mut under_test = SystemConnectionUnderTest {
        server: ConnectionServer::start(),
    };

    check_connection(&mut under_test).await.unwrap();
}
