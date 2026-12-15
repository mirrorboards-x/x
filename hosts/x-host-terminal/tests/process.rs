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

/// The `tls_roots` of a network in `networks.toml` are listed, each by its SHA-256 fingerprint,
/// lower-case hex of the DER, with its name constraints (`null` for a root without them), and the
/// certificates are never printed; a network without them lists `[]`. A network with two roots
/// lists both.
#[test]
fn the_terminal_lists_the_fingerprints_of_the_tls_roots_of_a_network() {
    use rcgen::{
        BasicConstraints, CertificateParams, CidrSubnet, GeneralSubtree, IsCa, KeyPair,
        NameConstraints,
    };

    let mut constrained = CertificateParams::new(Vec::<String>::new()).unwrap();
    constrained.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    constrained.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix(
            [192, 0, 2, 7],
            32,
        ))],
        excluded_subtrees: vec![GeneralSubtree::DnsName(String::new())],
    });
    let mut open = CertificateParams::new(Vec::<String>::new()).unwrap();
    open.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let constrained = constrained
        .self_signed(&KeyPair::generate().unwrap())
        .unwrap();
    let open = open.self_signed(&KeyPair::generate().unwrap()).unwrap();
    let fingerprint =
        |certificate: &rcgen::Certificate| x_core::tls_roots::fingerprint(certificate.der());
    let configuration = tempfile::tempdir().unwrap();
    std::fs::create_dir(configuration.path().join("x")).unwrap();
    let text = format!(
        "[[network]]\nname = \"lan\"\nchain_id = \"aura-lan-1\"\n\
         rpc = \"https://192.0.2.7:26657\"\nfee_denom = \"uakt\"\ngas_price = \"0.025\"\n\
         gas_adjustment = \"1.5\"\nkind = \"test\"\n\
         tls_roots = \"\"\"\n{}{}\"\"\"\n",
        constrained.pem(),
        open.pem()
    );
    std::fs::write(configuration.path().join("x/networks.toml"), text).unwrap();
    let data = tempfile::tempdir().unwrap();

    let listed = x()
        .args(["network", "list", "-o", "json"])
        .env("HOME", data.path())
        .env("XDG_DATA_HOME", data.path())
        .env("XDG_CONFIG_HOME", configuration.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert_eq!(listed.status.code(), Some(0), "{listed:?}");
    assert!(!String::from_utf8_lossy(&listed.stdout).contains("BEGIN CERTIFICATE"));
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["networks"][0]["tls_roots"], serde_json::json!([]));
    assert_eq!(listed["networks"][1]["name"], "lan", "{listed}");
    assert_eq!(
        listed["networks"][1]["tls_roots"],
        serde_json::json!([
            {
                "fingerprint": fingerprint(&constrained),
                "name_constraints": {
                    "permitted": [{"type": "ip_address", "value": "192.0.2.7/32"}],
                    "excluded": [{"type": "dns_name", "value": ""}],
                },
            },
            {"fingerprint": fingerprint(&open), "name_constraints": null},
        ]),
        "{listed}"
    );

    // The default text shows each root on a line, too.
    let shown = x()
        .args(["network", "list"])
        .env("HOME", data.path())
        .env("XDG_DATA_HOME", data.path())
        .env("XDG_CONFIG_HOME", configuration.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(shown.status.code(), Some(0), "{shown:?}");
    let shown = String::from_utf8(shown.stdout).unwrap();
    let line_of = |certificate: &rcgen::Certificate| {
        shown
            .lines()
            .find(|line| line.contains(&fingerprint(certificate)))
            .unwrap_or_else(|| panic!("a line of the root in {shown}"))
            .to_owned()
    };
    assert!(
        line_of(&constrained).contains("\"ip_address\" \"192.0.2.7/32\""),
        "{shown}"
    );
    assert!(line_of(&open).contains("no name constraints"), "{shown}");
}

/// A `[[key_service]]` of `networks.toml` gives the built-in localnet its keys (X-10), and
/// `x network list` shows where its key service is; a half table refuses the file.
#[test]
fn the_terminal_reads_a_key_service_for_the_localnet() {
    let configuration = tempfile::tempdir().unwrap();
    std::fs::create_dir(configuration.path().join("x")).unwrap();
    let file = configuration.path().join("x/networks.toml");
    let table = format!(
        "[[key_service]]\nnetwork = \"localnet\"\nurl = \"http://localhost:8443\"\n\
         sealing_key = \"{}\"\npublic_key = \"02{}\"\n",
        "11".repeat(32),
        "aa".repeat(32)
    );
    let data = tempfile::tempdir().unwrap();
    let list = || {
        x().args(["network", "list", "-o", "json"])
            .env("HOME", data.path())
            .env("XDG_DATA_HOME", data.path())
            .env("XDG_CONFIG_HOME", configuration.path())
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    std::fs::write(&file, &table).unwrap();
    let listed = list();
    assert_eq!(listed.status.code(), Some(0), "{listed:?}");
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["networks"][0]["name"], "localnet", "{listed}");
    assert_eq!(
        listed["networks"][0]["key_service"], "http://localhost:8443",
        "{listed}"
    );

    std::fs::write(&file, table.replace("url = ", "address = ")).unwrap();
    let half = list();
    assert_eq!(half.status.code(), Some(1), "{half:?}");
    assert!(String::from_utf8_lossy(&half.stderr).contains("networks.toml"));
}

/// A `[[key_service]]` whose `public_key` has the form of a compressed key but is no point of the
/// curve (CR-4) refuses the whole file, with its reason, before any call is made: `02` and an x of
/// 5, for which the curve has no point.
#[test]
fn the_terminal_refuses_a_key_service_key_that_is_no_point_of_the_curve() {
    let configuration = tempfile::tempdir().unwrap();
    std::fs::create_dir(configuration.path().join("x")).unwrap();
    let file = configuration.path().join("x/networks.toml");
    let table = format!(
        "[[key_service]]\nnetwork = \"localnet\"\nurl = \"http://localhost:8443\"\n\
         sealing_key = \"{}\"\npublic_key = \"02{}05\"\n",
        "11".repeat(32),
        "00".repeat(31)
    );
    let data = tempfile::tempdir().unwrap();
    std::fs::write(&file, table).unwrap();

    let listed = x()
        .args(["network", "list", "-o", "json"])
        .env("HOME", data.path())
        .env("XDG_DATA_HOME", data.path())
        .env("XDG_CONFIG_HOME", configuration.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert_eq!(listed.status.code(), Some(1), "{listed:?}");
    assert!(listed.stdout.is_empty(), "{listed:?}");
    let stderr = String::from_utf8_lossy(&listed.stderr);
    assert!(stderr.contains("networks.toml"), "{stderr}");
    assert!(stderr.contains("not on the curve"), "{stderr}");
}

/// With `X_DELEGATED_KEY_FILE` the terminal signs with the file's delegated key alone (X-32): the
/// list of keys is that key, with its chain and scope, and no vault is asked; a file open to
/// others makes every call that reaches the signer `delegated_key_file_invalid`.
#[test]
fn a_delegated_key_s_file_is_the_terminal_s_one_key() {
    use std::os::unix::fs::PermissionsExt as _;

    let data = tempfile::tempdir().unwrap();
    let file = data.path().join("ci-demo.json");
    let json = serde_json::json!({
        "format": "xvault/delegated-key/v3",
        "chain_id": "aura-local-1",
        "label": "ci-demo",
        "address": "aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye",
        "identity": "demo-7",
        "messages": ["/aura.service.v1.MsgCreateService"],
        "hosting_exec_messages": [],
        "mesh": null,
        "delegation": null,
        "private_key": "66".repeat(32),
    });
    std::fs::write(&file, serde_json::to_vec(&json).unwrap()).unwrap();
    let list = |mode: u32| {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        x().args(["key", "list", "-o", "json"])
            .env("X_DELEGATED_KEY_FILE", &file)
            .env("XDG_CONFIG_HOME", data.path().join("config"))
            .env("XDG_DATA_HOME", data.path().join("data"))
            .env("XDG_RUNTIME_DIR", data.path().join("no-vault-here"))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    let listed = list(0o600);
    assert_eq!(listed.status.code(), Some(0), "{listed:?}");
    let keys: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(
        keys,
        serde_json::json!({"keys": [{
            "label": "ci-demo",
            "public_key": keys["keys"][0]["public_key"],
            "address": "aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye",
            "signs_for": {"kind": "chain", "chain_id": "aura-local-1"},
            "delegation": {
                "identity": "demo-7",
                "messages": ["/aura.service.v1.MsgCreateService"],
                "hosting_exec_messages": [],
            },
        }]})
    );

    let refused = list(0o644);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    let error: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(
        error["error"]["code"], "delegated_key_file_invalid",
        "{error}"
    );
}

/// The substitute node `node` behind a minimal HTTP server on `listener`, for the program `x`
/// that `child` runs: one request a connection, answered and closed, until the program ends.
fn serve_until_it_ends(
    listener: &std::net::TcpListener,
    node: &x_ports_substitute::SubstituteNode,
    child: &mut Child,
) -> ExitStatus {
    use std::io::{BufRead as _, BufReader, Write as _};
    use x_ports_substitute::network::{ReceivedCall, ServerAnswer, SubstituteServer as _};

    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "x still runs after {PATIENCE:?}");
        let Ok((stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        stream.set_nonblocking(false).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut length = 0;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            if header.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        std::io::Read::read_exact(&mut reader, &mut body).unwrap();
        let method: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let call = ReceivedCall {
            method: request_line
                .split(' ')
                .next()
                .unwrap_or_default()
                .to_owned(),
            address: String::new(),
            content_type: "application/json".to_owned(),
            headers: Vec::new(),
            changing: method["method"] == "broadcast_tx_sync",
            body,
            tls_roots: None,
        };
        let ServerAnswer::Answer(answer) = node.answer(&call) else {
            panic!("the substitute node answers every call");
        };
        let mut stream = stream;
        let head = format!(
            "HTTP/1.1 {} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             connection: close\r\n\r\n",
            answer.status,
            answer.body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&answer.body).unwrap();
    }
}

/// With `X_DELEGATED_KEY_FILE` the terminal signs with the file's key alone (X-32): the delegated
/// key of `demo-7` creates a service as its identity's active key, which the flow reads from the
/// node, through that key's grant, its fee paid by that key's allowance; no vault is asked.
#[test]
fn the_terminal_signs_with_the_delegated_key_s_file_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    use x_ports_substitute::chain_node::NodeAccount;
    use x_ports_substitute::signer::substitute_public_key;
    use x_ports_substitute::{SubstituteAura, SubstituteNode};

    let data = tempfile::tempdir().unwrap();
    let delegated = x_core::Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
    let file = data.path().join("ci-demo.json");
    let json = serde_json::json!({
        "format": "xvault/delegated-key/v3",
        "chain_id": "aura-local-1",
        "label": "ci-demo",
        "address": delegated.to_string(),
        "identity": "demo-7",
        "messages": ["/aura.service.v1.MsgCreateService"],
        "hosting_exec_messages": [],
        "mesh": null,
        "delegation": null,
        "private_key": "66".repeat(32),
    });
    std::fs::write(&file, serde_json::to_vec(&json).unwrap()).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();

    let node = SubstituteNode::new("aura-local-1", 100);
    let active = substitute_public_key("demo-7-active").address();
    node.set_account(
        &active,
        NodeAccount::base(1, 0, vec![("uakt".to_owned(), 100_000_000)]),
    );
    let aura = SubstituteAura::mount_on(&node);
    aura.add_identity(
        "demo-7",
        &substitute_public_key("demo-7-control").address(),
        &active,
    );
    // The deposit of the service comes from the hosting account of the identity (SV-9).
    node.set_account(
        &x_ports::chain::identity::hosting_account(1),
        NodeAccount::base(2, 0, vec![("uakt".to_owned(), 10_000_000)]),
    );
    node.set_grant(
        &active,
        &delegated,
        "/aura.service.v1.MsgCreateService",
        None,
    );
    node.set_allowance(
        &active,
        &delegated,
        &[("uakt", 1_000_000)],
        None,
        &["/cosmos.authz.v1beta1.MsgExec".to_owned()],
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let configuration = data.path().join("config");
    std::fs::create_dir_all(configuration.join("x")).unwrap();
    std::fs::write(
        configuration.join("x/networks.toml"),
        format!(
            "[[network]]\nname = \"substitute\"\nchain_id = \"aura-local-1\"\n\
             rpc = \"http://127.0.0.1:{port}\"\nfee_denom = \"uakt\"\ngas_price = \"0.025\"\n\
             gas_adjustment = \"1.5\"\nkind = \"local\"\n"
        ),
    )
    .unwrap();

    let mut child = x()
        .args([
            "service",
            "create",
            "demo-7:agent",
            "--kind",
            "xmcp",
            "--capabilities-hash",
            &"ab".repeat(32),
            "--key",
            "ci-demo",
            "--network",
            "substitute",
            "--yes",
            "-o",
            "json",
        ])
        .env("X_DELEGATED_KEY_FILE", &file)
        .env("XDG_CONFIG_HOME", &configuration)
        .env("XDG_DATA_HOME", data.path().join("data"))
        .env("XDG_RUNTIME_DIR", data.path().join("no-vault-here"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let status = serve_until_it_ends(&listener, &node, &mut child);

    let mut output = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    assert_eq!(status.code(), Some(0), "{output}");
    let created: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(created["address"], "demo-7:agent", "{created}");
    let fee = node.delivered_fees().pop().unwrap();
    assert_eq!(fee.granter, active.to_string());
    assert_eq!(node.account(&delegated).unwrap().sequence, 1);
}
