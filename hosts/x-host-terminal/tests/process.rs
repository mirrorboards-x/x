//! The program `x` as a process: Ctrl-C at a question under a pseudo-terminal, and the
//! commands that read no configuration without one. A pseudo-terminal is standard input and
//! standard error, so `x` has a person to ask; standard output is a pipe, which holds the one
//! result. Ctrl-C is the signal the terminal sends the process, SIGINT.
#![cfg(unix)]

use std::fs::{File, OpenOptions};
use std::io::Read as _;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use serde_json::Value;

/// How long the test waits for `x` to ask, or to end.
const PATIENCE: Duration = Duration::from_secs(30);

fn x() -> Command {
    Command::new(env!("CARGO_BIN_EXE_x"))
}

/// A pseudo-terminal: the side the test reads, and the terminal the program gets.
fn pseudo_terminal() -> (File, File) {
    let controller = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&controller).unwrap();
    unlockpt(&controller).unwrap();
    let name = ptsname(&controller, Vec::new()).unwrap();
    let terminal = OpenOptions::new()
        .read(true)
        .write(true)
        .open(name.to_str().unwrap())
        .unwrap();

    (File::from(controller), terminal)
}

/// Everything the program writes on the terminal, piece by piece, read on a thread of its own.
fn written_on(mut controller: File) -> mpsc::Receiver<Vec<u8>> {
    let (pieces, written) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        while let Ok(read) = controller.read(&mut buffer) {
            if read == 0 || pieces.send(buffer[..read].to_vec()).is_err() {
                break;
            }
        }
    });

    written
}

/// Waits until the terminal shows `text`.
fn wait_for(written: &mpsc::Receiver<Vec<u8>>, text: &str) -> String {
    let deadline = Instant::now() + PATIENCE;
    let mut shown = Vec::new();

    while !String::from_utf8_lossy(&shown).contains(text) {
        let left = deadline.saturating_duration_since(Instant::now());
        match written.recv_timeout(left) {
            Ok(piece) => shown.extend(piece),
            Err(_) => panic!(
                "x did not show {text:?}; it showed {:?}",
                String::from_utf8_lossy(&shown)
            ),
        }
    }

    String::from_utf8_lossy(&shown).into_owned()
}

/// How the program ended, within [`PATIENCE`]; a program still running is killed and fails the
/// test.
fn end_of(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + PATIENCE;

    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("x still runs {PATIENCE:?} after Ctrl-C");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn ctrl_c_at_the_question_for_a_field_is_the_error_cancelled() {
    let data = tempfile::tempdir().unwrap();
    let (controller, terminal) = pseudo_terminal();
    let written = written_on(controller);

    let mut child = x()
        .args(["identity", "show", "--network", "localnet", "-o", "json"])
        .env("XDG_CONFIG_HOME", data.path().join("config"))
        .env("XDG_DATA_HOME", data.path().join("data"))
        .stdin(terminal.try_clone().unwrap())
        .stderr(terminal)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    wait_for(&written, "name (");
    let pid = Pid::from_child(&child);
    kill_process(pid, Signal::INT).unwrap();
    let status = end_of(&mut child);

    let mut output = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    assert_eq!(
        status.code(),
        Some(1),
        "{status:?}, standard output {output:?}"
    );
    let error: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(error["error"]["code"], "cancelled", "{error}");
}

#[test]
fn help_version_and_completion_need_no_home_and_no_good_networks_toml() {
    let configuration = tempfile::tempdir().unwrap();
    std::fs::create_dir(configuration.path().join("x")).unwrap();
    std::fs::write(
        configuration.path().join("x/networks.toml"),
        "[[network]]\nname = 'broken'\n",
    )
    .unwrap();
    let without_home = |arguments: &[&str]| {
        x().args(arguments)
            .env_remove("HOME")
            .env_remove("XDG_DATA_HOME")
            .env("XDG_CONFIG_HOME", configuration.path())
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    for arguments in [
        &["--help"][..],
        &["identity", "show", "-h"],
        &["version"],
        &["completion", "bash"],
    ] {
        let output = without_home(arguments);

        assert_eq!(output.status.code(), Some(0), "x {arguments:?}: {output:?}");
        assert!(!output.stdout.is_empty(), "x {arguments:?}");
        assert!(output.stderr.is_empty(), "x {arguments:?}: {output:?}");
    }

    let networks = without_home(&["network", "list"]);
    assert_eq!(networks.status.code(), Some(1), "{networks:?}");
    let told = String::from_utf8_lossy(&networks.stderr);
    assert!(told.contains("networks.toml"), "{told}");
}
