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
use x_ports_conformance::files::{FilesUnderTest, Storage, check_files};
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
