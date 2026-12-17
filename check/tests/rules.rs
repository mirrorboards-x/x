//! Every rule this tool checks, against fixture trees: the good tree keeps every rule, and each
//! overlay breaks one. An overlay holds only what differs from the good tree;
//! `fixture-removes.txt` lists the files it takes away. The tree is put together in a temporary
//! mirror, `fixtures/mirror` with the tree at x's place in it, and the real binary runs on it with
//! every rule it checks itself, the lists' own rules R-15 and R-16 aside: they compare this
//! repository with x-spec, and run in CI on both.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
const REMOVALS: &str = "fixture-removes.txt";
/// The mirror around the tree: the stand-ins of x's dependencies and the mirror's configuration.
const MIRROR: &str = "mirror";
/// Where the tree lies in the mirror, as x lies in the real one.
const X_IN_MIRROR: &str = "mirrorboards/mirrorboards-x/x";

/// The rules a fixture tree can keep: every rule the tool checks but its lists' own.
const TREE_RULES: &[u16] = &[
    2, 3, 4, 7, 9, 10, 11, 12, 13, 14, 17, 18, 19, 20, 21, 22, 23, 24,
];

/// Tells the copies of the tests, which run in parallel, apart.
static COPIES: AtomicUsize = AtomicUsize::new(0);

struct Run {
    findings: Vec<String>,
    output: String,
    exit_code: Option<i32>,
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("the copy's directory is created");

    for entry in fs::read_dir(from).expect("the fixture is readable") {
        let entry = entry.expect("the fixture is readable");
        let target = to.join(entry.file_name());

        if entry.file_type().expect("the entry has a type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else if entry.file_name() != REMOVALS {
            fs::copy(entry.path(), &target).expect("the file is copied");
        }
    }
}

/// A mirror of its own, and in it the good tree with the overlay laid over it.
struct Assembled {
    mirror: PathBuf,
    tree: PathBuf,
}

fn assemble(overlay: Option<&str>) -> Assembled {
    let name = overlay.unwrap_or("good");
    let copy = COPIES.fetch_add(1, Ordering::Relaxed);
    let mirror = std::env::temp_dir().join(format!("x-check-{name}-{}-{copy}", std::process::id()));
    if mirror.exists() {
        fs::remove_dir_all(&mirror).expect("an old copy is removed");
    }

    let fixtures = Path::new(FIXTURES);
    copy_tree(&fixtures.join(MIRROR), &mirror);
    let tree = mirror.join(X_IN_MIRROR);
    copy_tree(&fixtures.join("good"), &tree);

    if let Some(overlay) = overlay {
        copy_tree(&fixtures.join(overlay), &tree);

        let removals =
            fs::read_to_string(fixtures.join(overlay).join(REMOVALS)).unwrap_or_default();
        for path in removals.lines().filter(|line| !line.trim().is_empty()) {
            fs::remove_file(tree.join(path)).expect("a listed file exists in the good tree");
        }
    }

    Assembled { mirror, tree }
}

/// Locks the tree's dependencies as the real tree has them locked: R-21 asks Cargo for the
/// resolution of each crate from the lock file. Only this lock is offline, against the stand-in
/// registry of the mirror (`mirror/.cargo/config.toml`); x-check itself never is.
fn lock(tree: &Path) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["generate-lockfile", "--offline"])
        .current_dir(tree)
        .output()
        .expect("cargo runs");

    assert!(
        output.status.success(),
        "{} does not lock:\n{}",
        tree.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_on(tree: &Path, rules: &[u16]) -> Run {
    lock(tree);
    let mut arguments = vec!["--root".to_owned(), tree.to_string_lossy().into_owned()];
    for rule in rules {
        arguments.push("--rule".to_owned());
        arguments.push(format!("R-{rule}"));
    }

    let output = Command::new(env!("CARGO_BIN_EXE_x-check"))
        .args(&arguments)
        .output()
        .expect("x-check runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let findings = stdout
        .lines()
        .filter(|line| line.starts_with("R-"))
        .map(str::to_owned)
        .collect();

    Run {
        findings,
        output: format!("{stdout}{}", String::from_utf8_lossy(&output.stderr)),
        exit_code: output.status.code(),
    }
}

/// The findings of the overlay, after `prepare` changed the assembled tree; every one must be
/// of `rule`, and each of `expected` must be in one.
fn refuses(overlay: &str, rule: u16, expected: &[&str], prepare: impl FnOnce(&Path)) {
    let assembled = assemble(Some(overlay));
    prepare(&assembled.tree);

    let run = run_on(&assembled.tree, TREE_RULES);
    let _ = fs::remove_dir_all(&assembled.mirror);

    assert_eq!(run.exit_code, Some(1), "{overlay}:\n{}", run.output);
    for finding in &run.findings {
        assert!(
            finding.starts_with(&format!("R-{rule} ")),
            "{overlay} broke another rule:\n{}",
            run.output
        );
    }
    for text in expected {
        assert!(
            run.findings.iter().any(|finding| finding.contains(text)),
            "{overlay} has no finding with `{text}`:\n{}",
            run.output
        );
    }
}

#[test]
fn the_good_tree_keeps_every_rule() {
    let assembled = assemble(None);
    let run = run_on(&assembled.tree, TREE_RULES);
    let _ = fs::remove_dir_all(&assembled.mirror);

    assert_eq!(run.exit_code, Some(0), "{}", run.output);
    assert!(run.findings.is_empty(), "{}", run.output);
}

#[test]
fn r2_refuses_the_framework_taking_a_port_implementation() {
    refuses(
        "r2-framework-takes-a-port-implementation",
        2,
        &[
            "framework/x-ports-conformance/Cargo.toml:",
            "takes `x-ports-system`",
        ],
        |_| {},
    );
}

#[test]
fn r3_refuses_a_router_taking_crates_off_its_list() {
    refuses(
        "r3-router-takes-surroundings",
        3,
        &[
            "takes `tokio` as a normal",
            "takes `reqwest` as a dev",
            "the router `x-fixture-router` takes `tokio` as a normal",
            "the router `x-fixture-router` takes `reqwest` as a dev",
        ],
        |_| {},
    );
}

/// A router of a module takes the crates its module gives, and no other router does (decision
/// X-5): the overlay's `x-router-s3` takes `xs3-format` and `xs3-client` and is not refused,
/// while `x-router-chain` taking them is. The router `s3` is not on the list of R-10 until its
/// code is written, so only R-3 looks at the tree.
#[test]
fn r3_lets_only_the_router_of_a_module_take_its_crates() {
    let assembled = assemble(Some("r3-module-crates-of-another-router"));
    let run = run_on(&assembled.tree, &[3]);
    let _ = fs::remove_dir_all(&assembled.mirror);

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    for text in [
        "the router `x-router-chain` takes `xs3-client` as a normal",
        "the router `x-router-chain` takes `xs3-format` as a dev",
        "the router `x-router-s3` takes `xs3-format` as a build",
        "`x-ports`, the framework, takes `xs3-format` as a normal",
    ] {
        assert!(
            run.findings.iter().any(|finding| finding.contains(text)),
            "no finding with `{text}`:\n{}",
            run.output
        );
    }
    assert_eq!(run.findings.len(), 4, "{}", run.output);
}

/// The overlay's `x-router-s3` takes the xs3 stand-in by path, so R-22 finds the repository the
/// fixture mirror lists unpinned.
#[test]
fn r22_sees_the_xs3_repository_a_router_takes() {
    let assembled = assemble(Some("r3-module-crates-of-another-router"));
    let run = run_on(&assembled.tree, &[22]);
    let _ = fs::remove_dir_all(&assembled.mirror);

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    assert!(
        run.findings.iter().any(|finding| finding.contains(
            "lies in `mirrorboards/mirrorboards-xs3/xs3`, which release/mirror.toml does not pin"
        )),
        "{}",
        run.output
    );
}

#[test]
fn r4_refuses_routers_and_hosts_out_of_their_layout() {
    refuses(
        "r4-layouts",
        4,
        &[
            "routers/x-router-chain/config.toml",
            "routers/x-router-chain/tests/another.rs",
            "routers/x-router-chain/src/lib.rs:7",
            "routers/x-router-key/build.rs",
            "hosts/notes.txt",
            "a host's tests/ has no test file",
            "hosts/x-host-terminal/dart: `dart` is not part of the layout of a host",
            "hosts/x-host-flutter/dart/android: `android` is not part of the layout of a host's \
             Dart package",
            "hosts/x-host-flutter/dart/lib/testing.dart: missing from the layout",
        ],
        |_| {},
    );
}

#[test]
fn r4_refuses_the_flutter_host_without_its_dart_package() {
    let assembled = assemble(None);
    fs::remove_dir_all(assembled.tree.join("hosts/x-host-flutter/dart"))
        .expect("the good tree has the Flutter host's Dart package");

    let run = run_on(&assembled.tree, &[4]);
    let _ = fs::remove_dir_all(&assembled.mirror);

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    assert!(
        run.findings
            .iter()
            .any(|finding| finding.starts_with("R-4 ")
                && finding.contains("hosts/x-host-flutter/dart: missing from the layout")),
        "{}",
        run.output
    );
}

/// Runs R-4 on the good tree after `prepare` changed it, and gives its findings.
fn r4_on_the_good_tree(prepare: impl FnOnce(&Path)) -> Run {
    let assembled = assemble(None);
    prepare(&assembled.tree);

    let run = run_on(&assembled.tree, &[4]);
    let _ = fs::remove_dir_all(&assembled.mirror);

    run
}

#[test]
fn r4_refuses_a_dart_package_that_is_a_plain_file() {
    let run = r4_on_the_good_tree(|tree| {
        let package = tree.join("hosts/x-host-flutter/dart");
        fs::remove_dir_all(&package).unwrap();
        fs::write(&package, "not a directory\n").unwrap();
    });

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    assert!(
        run.findings
            .iter()
            .any(|finding| finding.contains("hosts/x-host-flutter/dart: is not a directory")),
        "{}",
        run.output
    );
}

#[test]
fn r4_refuses_a_dart_package_whose_test_directory_has_no_test_file() {
    let run = r4_on_the_good_tree(|tree| {
        let tests = tree.join("hosts/x-host-flutter/dart/test");
        fs::remove_file(tests.join("x_host_flutter_test.dart")).unwrap();
        fs::write(tests.join("support.dart"), "void main() {}\n").unwrap();
    });

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    assert!(
        run.findings
            .iter()
            .any(|finding| finding.contains("a Dart package's test/ has no test file")),
        "{}",
        run.output
    );
}

#[test]
fn r4_lets_a_dart_package_keep_its_lock_its_build_artifacts_and_nested_tests() {
    let run = r4_on_the_good_tree(|tree| {
        let package = tree.join("hosts/x-host-flutter/dart");
        fs::remove_file(package.join("test/x_host_flutter_test.dart")).unwrap();
        for directory in [
            ".dart_tool",
            ".dart_tool/android",
            "build/out",
            "build/ios",
            "test/nested/deeper",
        ] {
            fs::create_dir_all(package.join(directory)).unwrap();
        }
        fs::write(package.join(".dart_tool/package_config.json"), "{}\n").unwrap();
        fs::write(package.join("build/out/artifact"), "x\n").unwrap();
        fs::write(
            package.join("test/nested/deeper/x_test.dart"),
            "void main() {}\n",
        )
        .unwrap();
    });

    assert_eq!(run.exit_code, Some(0), "{}", run.output);
}

#[test]
fn r4_refuses_platform_directories_anywhere_in_a_dart_package() {
    let run = r4_on_the_good_tree(|tree| {
        let package = tree.join("hosts/x-host-flutter/dart");
        for directory in ["lib/src/android", "test/ios/deep", "lib/windows"] {
            fs::create_dir_all(package.join(directory)).unwrap();
            fs::write(package.join(directory).join("file.dart"), "library;\n").unwrap();
        }
    });

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    for directory in ["lib/src/android", "test/ios", "lib/windows"] {
        assert!(
            run.findings.iter().any(|finding| finding.contains(&format!(
                "hosts/x-host-flutter/dart/{directory}: platform code in a pure Dart package"
            ))),
            "{directory}: {}",
            run.output
        );
    }
}

/// Build artifacts are skipped at the top of the package only: a directory called `build` or
/// `.dart_tool` deeper down is code, and platform code in it counts.
#[test]
fn r4_looks_for_platform_directories_inside_artifact_names_below_the_top() {
    let run = r4_on_the_good_tree(|tree| {
        let package = tree.join("hosts/x-host-flutter/dart");
        for directory in ["lib/build/android", "test/.dart_tool/ios"] {
            fs::create_dir_all(package.join(directory)).unwrap();
            fs::write(package.join(directory).join("file.dart"), "library;\n").unwrap();
        }
    });

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    for directory in ["lib/build/android", "test/.dart_tool/ios"] {
        assert!(
            run.findings.iter().any(|finding| finding.contains(&format!(
                "hosts/x-host-flutter/dart/{directory}: platform code in a pure Dart package"
            ))),
            "{directory}: {}",
            run.output
        );
    }
}

#[test]
fn r4_refuses_a_dart_test_that_is_a_plain_file() {
    let run = r4_on_the_good_tree(|tree| {
        let tests = tree.join("hosts/x-host-flutter/dart/test");
        fs::remove_dir_all(&tests).unwrap();
        fs::write(&tests, "not a directory\n").unwrap();
    });

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    assert!(
        run.findings
            .iter()
            .any(|finding| finding.contains("hosts/x-host-flutter/dart/test: is not a directory")),
        "{}",
        run.output
    );
}

#[test]
fn r7_refuses_an_operation_without_an_example_and_an_example_of_no_operation() {
    refuses(
        "r7-examples",
        7,
        &[
            "the operation `_query/status` has no example",
            "routers/x-router-key/examples/_query/lost/one.json",
        ],
        |_| {},
    );
}

#[test]
fn r23_refuses_a_stream_file_without_its_types_and_with_the_wrong_ports() {
    refuses(
        "r23-stream-files",
        23,
        &[
            "no_item.rs: the stream's file has no `Item`",
            "unplanned_ports.rs:6: the stream's handler takes `ServicePorts` and the stream needs \
             reading ports, because it has no plan (`ServicePortsRead`)",
            "wrong_ports.rs:6: the stream's handler takes `ServicePortsRead` and the stream \
             needs command ports, because a query of the same name is its plan (`ServicePorts`)",
        ],
        |_| {},
    );

    let assembled = assemble(Some("r23-stream-files"));
    let run = run_on(&assembled.tree, TREE_RULES);
    let _ = fs::remove_dir_all(&assembled.mirror);
    for kept in ["fine.rs", "planned.rs"] {
        assert!(
            run.findings.iter().all(|finding| !finding.contains(kept)),
            "{kept} is right: {}",
            run.output
        );
    }
}

#[test]
fn r9_refuses_a_field_named_like_a_flag() {
    refuses(
        "r9-field-named-like-a-flag",
        9,
        &["`chain.query.show` has the field `network`"],
        |_| {},
    );
}

#[test]
fn r10_refuses_routers_outside_the_list_and_misnamed() {
    refuses(
        "r10-routers-outside-the-list",
        10,
        &[
            "`x-router-chat` is no router of the list",
            "gives `router` as `XKeysRouter`, not `XKeyRouter`",
            "gives `namespace` as `\"keys\"`",
            "contracts/chat.openapi.json",
            "mounts `XChatRouter`",
        ],
        |_| {},
    );
}

/// The test router of the framework is no router of the list: a host mounts it only in its
/// tests, where no rule refuses it.
#[test]
fn r10_lets_a_host_test_mount_the_test_router_and_refuses_the_rest() {
    refuses(
        "r10-the-test-router",
        10,
        &["hosts/x-host-terminal/src/lib.rs:6: the host mounts `XFixtureRouter`"],
        |_| {},
    );

    let assembled = assemble(Some("r10-the-test-router"));
    let run = run_on(&assembled.tree, TREE_RULES);
    let _ = fs::remove_dir_all(&assembled.mirror);
    assert!(
        run.findings
            .iter()
            .all(|finding| !finding.contains("tests/streams.rs")),
        "a test of a host mounts the test router: {}",
        run.output
    );
}

#[test]
fn r11_refuses_state_unsafe_and_unread_files_in_a_router_and_a_crate_that_allows_unsafe() {
    refuses(
        "r11-state-and-unsafe",
        11,
        &[
            "a router has a `static`",
            "a router has a `static mut`",
            "a router has a `thread_local!`",
            "a router has an `unsafe` block",
            "show.rs:11: a router has a `static` inside a macro call",
            "show.rs:17: a router has `unsafe` inside a macro call",
            "show.rs:21: a router has an `include!`",
            "show.rs:23: a router has a `#[path]`",
            "show.rs:26: a router has a `#[path]`",
            "show.rs:31: a router has a `#[path]` inside a macro call",
            "show.rs:33: a router has an `include_str!`",
            "routers/x-router-chain/Cargo.toml: a router compiles the `[lib]` target at its own \
             `path` \"src/lib.rs\"",
            "routers/x-router-chain/Cargo.toml: a router compiles the build script \
             \"generate.rs\" instead of `build.rs`",
            "ports/x-ports-system/src/lib.rs: the crate does not forbid `unsafe_code`",
        ],
        |_| {},
    );
}

#[test]
fn r12_refuses_a_port_outside_the_list() {
    refuses(
        "r12-a-port-outside-the-list",
        12,
        &["implements `Printer` of `x-ports`, which is no port of the list"],
        |_| {},
    );
}

#[test]
fn r13_refuses_an_implementation_without_its_conformance_test() {
    refuses(
        "r13-implementation-without-its-suite",
        13,
        &["`SystemClock` implements `Clock`, and no test of the crate runs `check_clock` on it"],
        |_| {},
    );
}

#[test]
fn r14_refuses_a_release_with_test_crates_and_the_localnet_keys() {
    refuses(
        "r14-release-with-test-crates",
        14,
        &[
            "contains the test crate `x-ports-substitute`",
            "contains the test crate `x-fixture-router`",
            "turn `localnet-keys` on",
            "the release builds with `--all-features`",
        ],
        |_| {},
    );
}

#[test]
fn r14_refuses_a_test_crate_under_a_rename() {
    refuses(
        "r14-release-with-a-renamed-test-crate",
        14,
        &[
            "hosts/x-host-terminal/Cargo.toml:32: the release of `x-host-terminal` contains the \
             test crate `x-ports-substitute` (x-host-terminal → x-ports-substitute)",
        ],
        |_| {},
    );
}

/// The findings of `rule` alone in the overlay's tree: a test crate that is a normal dependency of
/// the router breaks R-3 as well as R-14, and each is asserted by itself.
fn refuses_by(overlay: &str, rule: u16, expected: &[&str]) {
    let assembled = assemble(Some(overlay));
    let run = run_on(&assembled.tree, &[rule]);
    let _ = fs::remove_dir_all(&assembled.mirror);

    assert_eq!(run.exit_code, Some(1), "{overlay}:\n{}", run.output);
    for finding in &run.findings {
        assert!(finding.starts_with(&format!("R-{rule} ")), "{}", run.output);
    }
    for text in expected {
        assert!(
            run.findings.iter().any(|finding| finding.contains(text)),
            "{overlay} has no finding with `{text}`:\n{}",
            run.output
        );
    }
}

/// The shipped binary has one channel to a bucket, and the in-process server of XS3 is for tests
/// only (X-48): the router `s3` takes its three crates as development dependencies, which the good
/// tree does and R-3 and R-14 allow, and never as normal ones, which this overlay does.
#[test]
fn r14_refuses_the_in_process_server_of_xs3_as_a_normal_dependency_of_the_router_s3() {
    refuses_by(
        "r14-release-with-xs3-test-crates",
        14,
        &[
            "contains the test crate `xs3-client-front` (x-host-terminal → x-router-s3 → \
             xs3-client-front)",
            "contains the test crate `xs3-server-front` (x-host-terminal → x-router-s3 → \
             xs3-server-front)",
            "contains the test crate `xs3-server-memory` (x-host-terminal → x-router-s3 → \
             xs3-server-memory)",
        ],
    );
}

#[test]
fn r3_lets_the_router_s3_take_the_in_process_server_of_xs3_only_as_a_development_dependency() {
    refuses_by(
        "r14-release-with-xs3-test-crates",
        3,
        &[
            "the router `x-router-s3` takes `xs3-client-front` as a normal dependency",
            "the router `x-router-s3` takes `xs3-server-front` as a normal dependency",
            "the router `x-router-s3` takes `xs3-server-memory` as a normal dependency",
        ],
    );
}

/// A feature of the router `s3` that turns the in-process server on, which only the browser's
/// host and the Flutter host turn on, puts it in their builds, which R-14 walks with every feature
/// as it walks the terminal's with the defaults.
#[test]
fn r14_refuses_the_in_process_server_of_xs3_behind_a_feature_another_host_turns_on() {
    refuses_by(
        "r14-xs3-test-crate-behind-a-feature-of-another-host",
        14,
        &[
            "the build of `x-host-flutter` with every feature contains the test crate \
             `xs3-server-memory` (x-host-flutter → x-router-s3 → xs3-server-memory)",
        ],
    );
}

/// The browser's host ships in an app as the Flutter host does: its build with every feature holds
/// no test crate, whatever feature of the router `s3` turns one on.
#[test]
fn r14_refuses_the_in_process_server_of_xs3_behind_a_feature_the_browser_host_turns_on() {
    refuses_by(
        "r14-xs3-test-crate-behind-a-feature-of-the-browser-host",
        14,
        &[
            "the build of `x-host-browser` with every feature contains the test crate \
             `xs3-server-memory` (x-host-browser → x-router-s3 → xs3-server-memory)",
        ],
    );
}

/// A tree without the browser's host or the Flutter host has no build to check, and says so, as
/// it does of the terminal: a release must not pass because a host is not there.
#[test]
fn r14_finds_a_host_that_ships_in_an_app_missing() {
    for host in ["x-host-browser", "x-host-flutter"] {
        let assembled = assemble(None);
        fs::remove_dir_all(assembled.tree.join("hosts").join(host))
            .expect("the good tree has the host");

        let run = run_on(&assembled.tree, &[14]);
        let _ = fs::remove_dir_all(&assembled.mirror);

        assert_eq!(run.exit_code, Some(1), "{host}:\n{}", run.output);
        assert!(
            run.findings
                .iter()
                .any(|finding| finding.starts_with("R-14 ")
                    && finding.contains(&format!("there is no `{host}`"))),
            "{host}:\n{}",
            run.output
        );
    }
}

/// A host that is missing does not end the rule: what is checked after it is still checked.
#[test]
fn r14_goes_on_after_a_missing_host_and_finds_the_next_one_wrong() {
    let assembled = assemble(Some("r14-xs3-test-crate-behind-a-feature-of-another-host"));
    fs::remove_dir_all(assembled.tree.join("hosts/x-host-browser"))
        .expect("the good tree has the browser host");

    let run = run_on(&assembled.tree, &[14]);
    let _ = fs::remove_dir_all(&assembled.mirror);

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    for text in [
        "there is no `x-host-browser`",
        "the build of `x-host-flutter` with every feature contains the test crate \
         `xs3-server-memory`",
    ] {
        assert!(
            run.findings.iter().any(|finding| finding.contains(text)),
            "no finding with `{text}`:\n{}",
            run.output
        );
    }
}

#[test]
fn r14_refuses_a_test_crate_a_feature_of_another_member_turns_on() {
    refuses(
        "r14-release-with-a-unified-feature",
        14,
        &["contains the test crate `x-scenario` (x-host-terminal → x-ports → x-scenario)"],
        |_| {},
    );
}

#[test]
fn r17_refuses_a_host_past_the_call_flow() {
    refuses(
        "r17-host-past-the-flow",
        17,
        &[
            "reach.rs:3: the host reaches an operation past the call flow: \
             `korea_core::neutral::query`",
            "reach.rs:12: the host reaches an operation past the call flow: \
             `korea_core::neutral::command`",
            "`x_router_chain::routes::_query::show::handler`",
        ],
        |_| {},
    );
}

#[test]
fn r18_refuses_chain_types_from_elsewhere() {
    refuses(
        "r18-chain-types-elsewhere",
        18,
        &["takes `tonic`", "framework/x-core/chain.proto"],
        |tree| {
            fs::write(
                tree.join("framework/x-core/chain.proto"),
                "syntax = \"proto3\";\n",
            )
            .expect("the .proto file is written");
        },
    );
}

#[test]
fn r19_refuses_a_command_outside_the_contracts() {
    refuses(
        "r19-command-outside-the-contract",
        19,
        &[
            "the command `vault`",
            "the command `add`",
            "the command `debug`",
            "the command `plugin`",
            "the command `doctor`",
            "with a word this tool cannot read: `name`",
        ],
        |_| {},
    );
}

#[test]
fn r20_refuses_incomplete_lists_hidden_lists_and_lints_switched_off() {
    refuses(
        "r20-clippy-lists",
        20,
        &[
            "routers/clippy.toml: `disallowed-methods` lacks `std::fs::write`",
            "framework/x-core/clippy.toml",
            "switches off `clippy::disallowed_methods` on the crate root",
            "switches off `clippy::style` on the function `by_a_group`",
            "switches off `clippy::disallowed_types` on the function `inside_cfg_attr`",
            "switches off `warnings` on the function `every_warning`",
            "switches off `clippy::restriction` on the module `restricted`",
        ],
        |_| {},
    );
}

#[test]
fn r21_refuses_the_systems_randomness_in_the_framework() {
    refuses(
        "r21-system-randomness",
        21,
        &[
            "framework/x-core/Cargo.toml:11: `x-core`, the framework, takes `getrandom`",
            "framework/x-ports/Cargo.toml:11: `x-ports`, the framework, takes `rand_core` with",
            "framework/x-flow/Cargo.toml:12: `x-flow`, the framework, takes `rand_core` with",
            "`x-scenario`, the framework, takes `fastrand`, the system's randomness, as a dev",
        ],
        |_| {},
    );
}

/// The normal build of a framework crate, with every feature, takes what its members take: a
/// crate of the system's randomness behind a member counts for the crate that builds the member.
#[test]
fn r21_refuses_the_systems_randomness_a_framework_crate_reaches_through_a_member() {
    refuses(
        "r21-getrandom-through-a-member",
        21,
        &[
            "framework/x-flow/Cargo.toml:10: `x-flow`, the framework, reaches `getrandom`, the \
             system's randomness, in its normal build (x-flow → x-core → getrandom v0.3.0)",
            "`x-core`, the framework, takes `getrandom`, the system's randomness, as a normal",
        ],
        |_| {},
    );
}

/// Features unify over a build: `rand_core` that one member takes with `os_rng` has it for the
/// crate that takes it plain, too.
#[test]
fn r21_refuses_the_system_feature_of_rand_core_a_member_turns_on_for_the_build() {
    refuses(
        "r21-rand-core-unified-through-a-member",
        21,
        &[
            "framework/x-flow/Cargo.toml:10: `x-flow`, the framework, builds `rand_core` with the \
             system's randomness (`os_rng`)",
            "`x-core`, the framework, takes `rand_core` with the system's randomness",
        ],
        |_| {},
    );
}

/// Runs R-21 alone on the overlay and gives its run: the fixtures below put a port beside the
/// framework, which R-2 refuses and which is not what they are about.
fn r21_alone(overlay: &str) -> Run {
    let assembled = assemble(Some(overlay));
    let run = run_on(&assembled.tree, &[21]);
    let _ = fs::remove_dir_all(&assembled.mirror);

    run
}

/// The findings of R-21 alone on the overlay are exactly `expected`: each text is in a finding of
/// its own, and there is no finding more.
fn refuses_r21_alone(overlay: &str, expected: &[&str]) {
    let run = r21_alone(overlay);

    assert_eq!(run.exit_code, Some(1), "{overlay}:\n{}", run.output);
    assert_eq!(
        run.findings.len(),
        expected.len(),
        "{overlay} has other findings than {expected:#?}:\n{}",
        run.output
    );
    let mut left: Vec<&String> = run.findings.iter().collect();
    for text in expected {
        let Some(position) = left.iter().position(|finding| finding.contains(text)) else {
            panic!(
                "{overlay} has no further finding with `{text}`:\n{}",
                run.output
            );
        };
        left.remove(position);
    }
}

/// R-21 alone on the overlay finds nothing.
fn lets_r21_alone(overlay: &str) {
    let run = r21_alone(overlay);

    assert_eq!(run.exit_code, Some(0), "{overlay}:\n{}", run.output);
    assert!(run.findings.is_empty(), "{overlay}:\n{}", run.output);
}

/// Every feature of the crate is on: a feature that is no default one brings in an optional port,
/// and the port takes `getrandom`.
#[test]
fn r21_refuses_the_systems_randomness_an_optional_member_a_feature_brings_in() {
    refuses_r21_alone(
        "r21-optional-port-through-a-feature",
        &[
            "framework/x-flow/Cargo.toml:15: `x-flow`, the framework, reaches `getrandom`, the \
             system's randomness, in its normal build (x-flow → x-ports-system → getrandom v0.3.0)",
        ],
    );
}

/// A feature of the crate that asks a feature of a member, which asks `rand_core/os_rng`: the
/// build has `rand_core` with it, though no dependency line of the crate says so, and with it
/// `getrandom`.
#[test]
fn r21_refuses_the_rand_core_feature_a_member_asks_through_its_own_features_table() {
    refuses_r21_alone(
        "r21-rand-core-through-a-members-feature",
        &[
            "framework/x-flow/Cargo.toml:13: `x-flow`, the framework, builds `rand_core` with the \
             system's randomness (`os_rng`), asked in its normal build (x-flow → rand_core v0.9.0)",
            "framework/x-flow/Cargo.toml:13: `x-flow`, the framework, reaches `getrandom`, the \
             system's randomness, in its normal build (x-flow → rand_core → getrandom v0.3.0)",
        ],
    );
}

/// `rand_core` 0.6 reads the system's randomness with its `std` feature.
#[test]
fn r21_refuses_the_std_feature_of_rand_core() {
    refuses(
        "r21-rand-core-06-std",
        21,
        &["`x-scenario`, the framework, takes `rand_core` with the system's randomness"],
        |_| {},
    );
}

/// `std` of `rand_core` 0.9 is only `getrandom?/std`: it reads nothing of the system, so it is no
/// finding, unlike the `std` of 0.6.
#[test]
fn r21_lets_the_framework_take_the_std_feature_of_rand_core_09() {
    lets_r21_alone("r21-rand-core-09-std");
}

/// The walk goes through crates from a registry too, as Cargo resolves them: `fixture-curve` is
/// no member of x, and its `getrandom` feature asks `rand_core` 0.6 for `getrandom`, which is the
/// system's randomness of `getrandom` 0.2.
#[test]
fn r21_refuses_the_systems_randomness_a_framework_crate_reaches_through_a_crate_outside_x() {
    refuses_r21_alone(
        "r21-getrandom-through-a-crate-outside-x",
        &[
            "framework/x-scenario/Cargo.toml:10: `x-scenario`, the framework, reaches `getrandom`, \
             the system's randomness, in its normal build (x-scenario → fixture-curve → rand_core \
             → getrandom v0.2.17)",
            "framework/x-scenario/Cargo.toml:10: `x-scenario`, the framework, builds `rand_core` \
             with the system's randomness (`getrandom`), asked in its normal build (x-scenario → \
             fixture-curve → rand_core v0.6.4)",
        ],
    );
}

/// `std` of `rand_core` 0.6 turns `getrandom` on, here through a crate outside x.
#[test]
fn r21_refuses_the_std_feature_of_rand_core_06_a_crate_outside_x_turns_on() {
    refuses_r21_alone(
        "r21-rand-core-06-std-through-a-crate-outside-x",
        &[
            "framework/x-scenario/Cargo.toml:10: `x-scenario`, the framework, builds `rand_core` \
             with the system's randomness (`getrandom`, `std`), asked in its normal build \
             (x-scenario → fixture-curve → rand_core v0.6.4)",
            "framework/x-scenario/Cargo.toml:10: `x-scenario`, the framework, reaches `getrandom`, \
             the system's randomness, in its normal build (x-scenario → fixture-curve → \
             rand_core → getrandom v0.2.17)",
        ],
    );
}

/// `std` of `rand_core` 0.9 is only `getrandom?/std`, also when a crate outside x turns it on.
#[test]
fn r21_lets_a_crate_outside_x_turn_on_the_std_feature_of_rand_core_09() {
    lets_r21_alone("r21-rand-core-09-std-through-a-crate-outside-x");
}

/// Features unify over the build of one crate, not over the workspace: a port that asks
/// `rand_core` for `os_rng` taints no framework crate whose build does not contain the port.
#[test]
fn r21_unifies_the_features_only_inside_the_build_of_the_crate() {
    lets_r21_alone("r21-unified-beyond-the-build");
}

/// A dependency of one target counts: a release builds for several.
#[test]
fn r21_refuses_the_systems_randomness_a_target_specific_dependency_reaches() {
    refuses_r21_alone(
        "r21-target-specific-dependency",
        &[
            "framework/x-flow/Cargo.toml:14: `x-flow`, the framework, reaches `getrandom`, the \
             system's randomness, in its normal build (x-flow → fixture-tls → getrandom v0.2.17)",
        ],
    );
}

/// A build dependency of a dependency is not in the normal build: its `getrandom` runs on the
/// machine that builds, not in the program.
#[test]
fn r21_lets_a_dependency_take_getrandom_for_its_build_script() {
    lets_r21_alone("r21-a-build-dependency-of-a-dependency");
}

/// Two versions of `rand_core` are in one build, each with the features Cargo gives it: the one
/// the crate takes plain is clean, and the other, which a crate outside x asks `os_rng` of, is
/// not.
#[test]
fn r21_judges_each_version_of_rand_core_in_a_build_by_its_own_features() {
    refuses_r21_alone(
        "r21-two-versions-of-rand-core",
        &[
            "`x-scenario`, the framework, builds `rand_core` with the system's randomness \
             (`os_rng`), asked in its normal build (x-scenario → fixture-curve → rand_core \
             v0.9.0)",
            "`x-scenario`, the framework, reaches `getrandom`, the system's randomness, in its \
             normal build (x-scenario → fixture-curve → rand_core → getrandom v0.3.0)",
        ],
    );
}

/// A direct normal or development dependency counts: a development dependency on `rand_core` 0.6
/// with `std`.
#[test]
fn r21_refuses_the_std_feature_of_rand_core_06_a_development_dependency_takes() {
    refuses_r21_alone(
        "r21-a-development-dependency-on-rand-core-06-std",
        &[
            "framework/x-scenario/Cargo.toml:10: `x-scenario`, the framework, takes `rand_core` with",
        ],
    );
}

/// A dependency is judged by the version it resolves to: `rand_core` 0.9 with `std` is clean
/// beside a renamed `rand_core` 0.6, which asks nothing.
#[test]
fn r21_judges_a_renamed_rand_core_by_its_own_version() {
    lets_r21_alone("r21-renamed-rand-core-versions");
}

/// A dependency is judged by the version of its own kind: a normal `rand_core` 0.9 beside a
/// development `rand_core` 0.6 with `std`, under the same key, is a finding for the second.
#[test]
fn r21_judges_a_development_dependency_by_its_own_version_beside_a_normal_one() {
    refuses_r21_alone(
        "r21-rand-core-09-with-a-development-dependency-on-06-std",
        &[
            "framework/x-scenario/Cargo.toml:13: `x-scenario`, the framework, takes `rand_core` with",
        ],
    );
}

/// The target a dependency is taken for is part of what it is: a development `rand_core` 0.9
/// beside a development `rand_core` 0.6 with `std` for `cfg(unix)` is a finding for the second,
/// at its own line.
#[test]
fn r21_judges_a_target_development_dependency_by_its_own_version() {
    refuses_r21_alone(
        "r21-rand-core-09-with-a-target-development-dependency-on-06-std",
        &[
            "framework/x-scenario/Cargo.toml:13: `x-scenario`, the framework, takes `rand_core` with",
        ],
    );
}

/// The same for a normal dependency: the finding about the dependency is at the `cfg(unix)` line
/// that brings the `std` of 0.6, not at the 0.9 line. The `getrandom` behind it is found as well,
/// at the first line that names `rand_core`: the tree names the crate, not the version.
#[test]
fn r21_names_the_target_dependency_that_brings_the_std_feature_of_rand_core_06() {
    refuses_r21_alone(
        "r21-rand-core-09-with-a-target-dependency-on-06-std",
        &[
            "framework/x-scenario/Cargo.toml:13: `x-scenario`, the framework, takes `rand_core` with",
            "framework/x-scenario/Cargo.toml:10: `x-scenario`, the framework, reaches `getrandom`, \
             the system's randomness, in its normal build (x-scenario → rand_core → getrandom \
             v0.2.17)",
        ],
    );
}

/// The `std` of a development `rand_core` 0.9 is no finding beside a target development 0.6
/// without features.
#[test]
fn r21_lets_a_development_rand_core_09_take_std_beside_a_target_development_06() {
    lets_r21_alone("r21-development-rand-core-09-std-with-a-target-development-dependency-on-06");
}

/// One `rand_core` 0.6, taken plain as a normal dependency and with `std` as a development
/// one: the development dependency is a finding, the same version notwithstanding.
#[test]
fn r21_judges_a_development_dependency_on_the_version_a_normal_one_takes_plain() {
    refuses_r21_alone(
        "r21-rand-core-06-plain-with-a-development-dependency-on-06-std",
        &[
            "framework/x-scenario/Cargo.toml:13: `x-scenario`, the framework, takes `rand_core` with",
        ],
    );
}

/// A build script is outside X-8 (it runs when the program is built), the crate's own included: a
/// build dependency on `rand_core` 0.6 with `std` is no finding, beside a normal `rand_core` 0.9.
#[test]
fn r21_lets_a_crate_take_the_std_feature_of_rand_core_06_for_its_build_script() {
    lets_r21_alone("r21-a-build-dependency-on-rand-core-06-std");
}

/// The version of a dependency is found by the key its manifest gives it, not by the package's
/// name: `rc6` is `rand_core` 0.6 and the normal `rand_core` is 0.9.
#[test]
fn r21_finds_the_version_of_a_renamed_dependency_by_its_key() {
    refuses_r21_alone(
        "r21-rand-core-09-with-a-renamed-development-dependency-on-06-std",
        &["`x-scenario`, the framework, takes `rand_core` with the system's randomness"],
    );
}

/// The compiler knows a key with a hyphen by its underscore name, which is what Cargo's
/// resolution lists.
#[test]
fn r21_finds_the_version_of_a_dependency_whose_key_has_a_hyphen() {
    refuses_r21_alone(
        "r21-rand-core-09-with-a-hyphenated-development-dependency-on-06-std",
        &["`x-scenario`, the framework, takes `rand_core` with the system's randomness"],
    );
}

/// A proc-macro runs in the compiler, not in the program (X-8): the `rand_core` 0.6 with `std`
/// it takes is no finding, and its host copy credits no feature to the plain `rand_core` 0.6 the
/// crate takes itself.
#[test]
fn r21_lets_a_proc_macro_take_the_std_feature_of_rand_core_06() {
    lets_r21_alone("r21-a-proc-macro-takes-rand-core-06-std");
}

/// The test server of x-ports-conformance takes the same dependency as `x-flow`, the certificate
/// maker `rcgen`, which reaches `getrandom` through `ring`: the exception allows the first, and
/// only the first.
#[test]
fn r21_excepts_the_tls_chain_of_x_ports_conformance_and_no_other_crate() {
    refuses_r21_alone(
        "r21-exception-of-the-test-server",
        &[
            "framework/x-flow/Cargo.toml:12: `x-flow`, the framework, reaches `getrandom`, the \
             system's randomness, in its normal build (x-flow → rcgen → ring → getrandom \
             v0.2.17)",
        ],
    );
}

/// The exception is for the chain of the TLS the test server speaks, `rcgen` and `ring`: a TLS
/// path through another crate is a finding.
#[test]
fn r21_does_not_except_a_tls_path_of_x_ports_conformance_through_another_crate() {
    refuses_r21_alone(
        "r21-exception-spares-a-tls-path-through-another-crate",
        &[
            "framework/x-ports-conformance/Cargo.toml:11: `x-ports-conformance`, the framework, \
             reaches `getrandom`, the system's randomness, in its normal build \
             (x-ports-conformance → fixture-tls → getrandom v0.2.17)",
        ],
    );
}

/// The exception is for `getrandom` 0.2 behind `ring`: a crate that is no TLS and takes
/// `getrandom` 0.3 is a finding in x-ports-conformance, whatever else the crate takes.
#[test]
fn r21_does_not_except_a_getrandom_03_a_crate_of_x_ports_conformance_takes() {
    refuses_r21_alone(
        "r21-exception-spares-a-getrandom-03",
        &[
            "framework/x-ports-conformance/Cargo.toml:12: `x-ports-conformance`, the framework, \
             reaches `getrandom`, the system's randomness, in its normal build \
             (x-ports-conformance → fixture-seed → getrandom v0.3.0)",
        ],
    );
}

/// The exception is for the one path `rcgen`, `ring`, `getrandom`: `getrandom` also reached
/// through another crate is a finding of its own, beside the excepted path.
#[test]
fn r21_does_not_except_a_tls_path_through_another_crate_beside_rcgen() {
    refuses_r21_alone(
        "r21-a-tls-path-behind-rcgen",
        &[
            "framework/x-ports-conformance/Cargo.toml:12: `x-ports-conformance`, the framework, \
             reaches `getrandom`, the system's randomness, in its normal build \
             (x-ports-conformance → tls-probe → fixture-tls → getrandom v0.2.17)",
        ],
    );
}

/// The exception is for `getrandom` 0.2 directly behind `ring`, whoever takes `ring`: a crate
/// sorted before `rcgen` that takes the same `ring` is excepted, as is one sorted after it, so the
/// result does not depend on which path Cargo prints.
#[test]
fn r21_excepts_a_path_through_ring_whatever_crate_takes_it() {
    lets_r21_alone("r21-a-ring-path-before-rcgen");
    lets_r21_alone("r21-a-ring-path-after-rcgen");
}

/// Two versions of `ring` are two parents of `getrandom`, each under a crate of its own: both
/// paths are findings outside the excepted crate, not one.
#[test]
fn r21_gives_each_version_of_a_parent_its_own_finding() {
    refuses_r21_alone(
        "r21-two-versions-of-ring-under-different-crates",
        &[
            "framework/x-flow/Cargo.toml:12: `x-flow`, the framework, reaches `getrandom`, the \
             system's randomness, in its normal build (x-flow → rcgen → ring → getrandom v0.2.17)",
            "framework/x-flow/Cargo.toml:13: `x-flow`, the framework, reaches `getrandom`, the \
             system's randomness, in its normal build (x-flow → z-old-tls → ring → getrandom \
             v0.2.17)",
        ],
    );
}

/// `rcgen` reaches `getrandom` 0.2 through `ring` and through a crate of its own: the second path
/// is not behind `ring`, and it is a finding beside the excepted one.
#[test]
fn r21_does_not_except_a_second_path_of_the_crate_that_takes_ring() {
    refuses_r21_alone(
        "r21-a-second-crate-under-rcgen-takes-getrandom",
        &[
            "framework/x-ports-conformance/Cargo.toml:11: `x-ports-conformance`, the framework, \
             reaches `getrandom`, the system's randomness, in its normal build \
             (x-ports-conformance → rcgen → z-seed → getrandom v0.2.17)",
        ],
    );
}

/// A development `rand_core` 0.6 with `std` does not hide the `std` that the normal build gets
/// from a crate outside x: the version is taken with the system's features by the development
/// dependency, but the normal build is judged on its own.
#[test]
fn r21_judges_the_normal_build_beside_a_development_dependency_on_the_same_version() {
    refuses_r21_alone(
        "r21-development-rand-core-06-std-beside-a-normal-asker",
        &[
            "framework/x-scenario/Cargo.toml:14: `x-scenario`, the framework, takes `rand_core` with",
            "framework/x-scenario/Cargo.toml:11: `x-scenario`, the framework, builds `rand_core` \
             with the system's randomness (`getrandom`, `std`), asked in its normal build \
             (x-scenario → rand_core v0.6.4)",
            "framework/x-scenario/Cargo.toml:10: `x-scenario`, the framework, reaches `getrandom`, \
             the system's randomness, in its normal build (x-scenario → fixture-curve → rand_core \
             → getrandom v0.2.17)",
        ],
    );
}

/// The exception names `getrandom` 0.2: the chain `rcgen`, `ring`, `getrandom` with a `getrandom`
/// 0.3 is a finding.
#[test]
fn r21_does_not_except_a_getrandom_03_behind_ring() {
    refuses_r21_alone(
        "r21-exception-spares-getrandom-03-behind-ring",
        &[
            "framework/x-ports-conformance/Cargo.toml:11: `x-ports-conformance`, the framework, \
             reaches `getrandom`, the system's randomness, in its normal build \
             (x-ports-conformance → rcgen → ring → getrandom v0.3.0)",
        ],
    );
}

/// The exception is for the TLS case, the `getrandom` the test server reaches in its build: a
/// `rand` the crate takes itself is a finding.
#[test]
fn r21_does_not_except_a_rand_the_test_server_takes_itself() {
    refuses_r21_alone(
        "r21-exception-spares-a-direct-rand",
        &[
            "framework/x-ports-conformance/Cargo.toml:11: `x-ports-conformance`, the framework, takes `rand`",
        ],
    );
}

#[test]
fn r22_refuses_a_repository_of_the_closure_the_pins_miss() {
    refuses(
        "r22-release-pins-missing-a-repository",
        22,
        &[
            "`korea-macros` (`lib/korea-macros`), which `korea-core` takes by path, lies in \
             `lib/korea-macros`, which release/mirror.toml does not pin",
            "the workspace of `korea-core` (`Cargo.toml`) lies in `.`, which \
             release/mirror.toml does not pin",
        ],
        |_| {},
    );
}

#[test]
fn r22_refuses_an_entry_without_a_full_commit() {
    refuses(
        "r22-release-pins-without-a-rev",
        22,
        &[
            "release/mirror.toml:15: the entry `lib/korea-build` has no rev",
            "release/mirror.toml:24: the rev `5555555` of the entry `chain/aura-chain-sdk` is \
             no full commit",
        ],
        |_| {},
    );
}

#[test]
fn r22_refuses_pins_of_x_itself_and_of_a_repository_x_does_not_take() {
    refuses(
        "r22-release-pins-beyond-the-closure",
        22,
        &[
            "the entry `mirrorboards/mirrorboards-x/x` pins x itself",
            "the entry `lib/notes` pins a repository x does not take",
        ],
        |_| {},
    );
}

#[test]
fn r22_refuses_a_release_laid_out_from_main() {
    refuses(
        "r22-release-from-main",
        22,
        &["the release does not lay the mirror out from release/mirror.toml"],
        |_| {},
    );
}

/// An x-spec with every decision the lists name, enforced by the tool and naming nothing, and
/// `broken`, a chapter that breaks the lists.
fn spec_with(broken: &str) -> PathBuf {
    let spec = std::env::temp_dir().join(format!("x-check-spec-{}", std::process::id()));
    let chapters = spec.join("chapters");
    fs::create_dir_all(&chapters).expect("the chapters' directory is created");

    let mut decisions = String::new();
    for number in 1..=25 {
        decisions.push_str(&format!(
            "#decision(\n  \"X-{number}\",\n  [Decyzja],\n  status: accepted-by-owner(\"2026-12-08\"),\n  enforced-by: [narzędzie. Sprawdzarka.],\n)[Treść.]\n\n"
        ));
    }
    fs::write(chapters.join("01-decyzje.typ"), decisions).expect("the chapter is written");
    fs::write(chapters.join("02-zlamane.typ"), broken).expect("the chapter is written");

    spec
}

#[test]
fn r15_and_r16_refuse_a_spec_that_differs_from_the_lists() {
    let spec = spec_with(
        "#decision(\n  \"X-26\",\n  [Decyzja bez testu z listy],\n  status: accepted-by-owner(\"2026-12-08\"),\n  enforced-by: [konstrukcja i test. Test sprawdza to (T-99), a sprawdzarka R-7.],\n)[Treść, która wspomina R-99.]\n",
    );
    let repository = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

    let output = Command::new(env!("CARGO_BIN_EXE_x-check"))
        .args([
            "--root", repository, "--rule", "R-15", "--rule", "R-16", "--spec",
        ])
        .arg(&spec)
        .output()
        .expect("x-check runs");
    let _ = fs::remove_dir_all(&spec);
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert_eq!(output.status.code(), Some(1), "{stdout}");
    for expected in [
        "R-15 x-spec/chapters/02-zlamane.typ:6: x-spec names R-99, which is not on the list",
        "R-15 check/src/rules.rs: `X-26` names R-7, which does not list it",
        "R-16 x-spec/chapters/02-zlamane.typ:1: a test enforces `X-26`, and it names no test of the list",
        "R-16 x-spec/chapters/02-zlamane.typ:5: x-spec names T-99, which is not on the list",
    ] {
        assert!(stdout.contains(expected), "no `{expected}`:\n{stdout}");
    }
}

/// The Flutter host takes the vault's protocol client and no other crate of the vault, in no kind
/// of its own dependencies, under no rename: the test vault only as a development dependency,
/// and the client without the daemon's socket (decisions X-63 and X-26). The good tree's host
/// takes exactly that.
#[test]
fn r24_refuses_the_flutter_host_taking_the_vault_beyond_its_client() {
    refuses_by(
        "r24-flutter-host-takes-the-vault",
        24,
        &[
            "hosts/x-host-flutter/Cargo.toml:11: `x-host-flutter` takes `xvault-client` with the \
             feature `socket`",
            "`x-host-flutter` takes `xvault-core` as a normal dependency, a crate of the vault \
             other than its protocol client",
            "`x-host-flutter` takes `xvault-host-test` as a normal dependency, a crate of the \
             vault other than its protocol client",
            "`x-host-flutter` takes `xvault-aura` as a normal dependency, a crate of the vault \
             other than its protocol client",
            "`x-host-flutter` takes `xvault-format` as a build dependency, a crate of the vault \
             other than its protocol client",
            "`x-host-flutter` takes `xvault-host-test` as a build dependency, a crate of the \
             vault other than its protocol client",
            "`x-host-flutter` takes `xvault-ports` as a dev dependency, a crate of the vault \
             other than its protocol client and its test vault",
        ],
    );
}

/// The socket comes in through a feature of the host as well as through the dependency.
#[test]
fn r24_refuses_the_socket_a_feature_of_the_flutter_host_turns_on() {
    refuses(
        "r24-socket-through-a-host-feature",
        24,
        &["`x-host-flutter` takes `xvault-client` with the feature `socket`"],
        |_| {},
    );
}

/// What the host's build reaches through a member of x counts as the host's: the vault's core
/// and the client's socket, taken by `x-ports-xvault`, which the host takes. The member's own
/// development dependency on the socket is not in the host's build.
#[test]
fn r24_refuses_the_vault_the_flutter_host_reaches_through_a_member_of_x() {
    refuses(
        "r24-vault-through-an-x-member",
        24,
        &[
            "ports/x-ports-xvault/Cargo.toml:11: `x-ports-xvault` takes `xvault-client` with the \
             feature `socket`",
            "`x-host-flutter` reaches `xvault-core`, a crate of the vault other than its \
             protocol client (x-host-flutter → x-ports-xvault → xvault-core)",
        ],
        |_| {},
    );
}

/// The walk takes every feature of the host: a feature that is not a default one brings in a
/// member, and that member the vault's aura crate.
#[test]
fn r24_refuses_the_vault_a_non_default_feature_of_the_flutter_host_brings_in() {
    refuses(
        "r24-vault-through-a-non-default-feature",
        24,
        &[
            "ports/x-ports-xvault/Cargo.toml:11: `x-host-flutter` reaches `xvault-aura`, a crate \
             of the vault other than its protocol client (x-host-flutter → x-ports-xvault → \
             xvault-aura)",
        ],
        |_| {},
    );
}

/// A member in the host's build takes no crate of the vault but the client in a build script's
/// dependencies either.
#[test]
fn r24_refuses_a_build_dependency_on_the_vault_in_a_member_of_the_flutter_hosts_build() {
    refuses(
        "r24-vault-through-a-member-build-dependency",
        24,
        &[
            "ports/x-ports-xvault/Cargo.toml:14: `x-ports-xvault` takes `xvault-format` as a \
             build dependency, a crate of the vault other than its protocol client (in the build \
             of `x-host-flutter`)",
        ],
        |_| {},
    );
}

/// A member that renames the vault's crate has its finding at the line of the rename.
#[test]
fn r24_gives_the_line_of_a_renamed_dependency_of_a_member() {
    refuses(
        "r24-vault-through-a-renamed-dependency",
        24,
        &[
            "ports/x-ports-xvault/Cargo.toml:11: `x-host-flutter` reaches `xvault-core`, a crate \
             of the vault other than its protocol client (x-host-flutter → x-ports-xvault → \
             xvault-core)",
        ],
        |_| {},
    );
}

/// The test vault is for the host's tests only: a member that takes it in the host's build is a
/// finding, as is the client's socket in a member's own feature and in the host's own
/// development dependency.
#[test]
fn r24_refuses_the_test_vault_and_the_socket_in_the_places_a_host_could_hide_them() {
    // The test vault in the host's build is a finding of R-14 too: R-24's alone is asserted.
    refuses_by(
        "r24-test-vault-through-a-member",
        24,
        &[
            "ports/x-ports-xvault/Cargo.toml:12: `x-host-flutter` reaches `xvault-host-test`, a \
             crate of the vault other than its protocol client",
        ],
    );
    refuses(
        "r24-socket-through-a-member-feature",
        24,
        &[
            "ports/x-ports-xvault/Cargo.toml:14: `x-ports-xvault` takes `xvault-client` with the \
             feature `socket`",
        ],
        |_| {},
    );
    refuses(
        "r24-socket-on-the-hosts-dev-dependency",
        24,
        &[
            "`x-host-flutter` takes `xvault-client` with the feature `socket`, the daemon's \
             socket, as a dev dependency",
        ],
        |_| {},
    );
}

/// A tree without the Flutter host has no host to check, and says so, as R-14 does of the
/// terminal.
#[test]
fn r24_finds_the_flutter_host_missing() {
    let assembled = assemble(None);
    fs::remove_dir_all(assembled.tree.join("hosts/x-host-flutter"))
        .expect("the good tree has the Flutter host");

    let run = run_on(&assembled.tree, &[24]);
    let _ = fs::remove_dir_all(&assembled.mirror);

    assert_eq!(run.exit_code, Some(1), "{}", run.output);
    assert!(
        run.findings
            .iter()
            .any(|finding| finding.starts_with("R-24 ")
                && finding.contains("there is no `x-host-flutter`")),
        "{}",
        run.output
    );
}
