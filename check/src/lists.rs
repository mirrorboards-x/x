//! The closed lists the rules compare the repository with. A list changes by a decision of
//! x-spec, in the same commit as the code it allows. The one exception: a module's crates in
//! `ROUTER_MODULE_DEPENDENCIES` may name a router whose code is not yet written.

/// A layer of the repository (decision X-5): a directory under the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Framework,
    Routers,
    Ports,
    Hosts,
    /// The checker, `check/`: one crate rather than a directory of crates.
    Tools,
}

impl Layer {
    pub const ALL: [Layer; 5] = [
        Layer::Framework,
        Layer::Routers,
        Layer::Ports,
        Layer::Hosts,
        Layer::Tools,
    ];

    /// The directory under the root.
    pub fn directory(self) -> &'static str {
        match self {
            Layer::Framework => "framework",
            Layer::Routers => "routers",
            Layer::Ports => "ports",
            Layer::Hosts => "hosts",
            Layer::Tools => "check",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Layer::Framework => "the framework",
            Layer::Routers => "a router",
            Layer::Ports => "a port implementation",
            Layer::Hosts => "a host",
            Layer::Tools => "the checker",
        }
    }

    /// The layers whose crates a crate of this layer may depend on (decision X-5).
    pub fn may_depend_on(self, other: Layer) -> bool {
        match self {
            Layer::Framework | Layer::Routers | Layer::Ports => other == Layer::Framework,
            Layer::Hosts => other != Layer::Tools,
            Layer::Tools => false,
        }
    }
}

/// The routers of x (decision X-1): the scope of each, in the order the hosts mount them. The
/// crate is `x-router-<scope>`, the router type `X<Scope>Router`, its ports `<Scope>PortsRead`
/// and `<Scope>Ports`, its contract `contracts/<scope>.openapi.json`.
pub const ROUTERS: &[&str] = &[
    "chain", "key", "account", "identity", "service", "grant", "s3",
];

pub const ROUTER_CRATE_PREFIX: &str = "x-router-";

/// The test router of the framework (decision X-5, test T-26): `framework/x-fixture-router`, the
/// streams of x. It depends as a router does, no host mounts it outside its tests, and the
/// checker counts it among no router of the list.
pub const FIXTURE_ROUTER_CRATE: &str = "x-fixture-router";

/// The type of the test router, which a host's tests mount.
pub const FIXTURE_ROUTER_TYPE: &str = "XFixtureRouter";

/// The crate of a router's scope, `x-router-identity`.
pub fn router_crate(scope: &str) -> String {
    format!("{ROUTER_CRATE_PREFIX}{scope}")
}

/// The scope as a part of a type name: `identity` is `Identity`, `access-key` `AccessKey`.
pub fn scope_in_type(scope: &str) -> String {
    scope
        .split(['-', '_'])
        .map(|part| {
            let mut characters = part.chars();
            match characters.next() {
                Some(first) => first.to_uppercase().chain(characters).collect(),
                None => String::new(),
            }
        })
        .collect()
}

/// The router type of a scope, `XIdentityRouter`.
pub fn router_type(scope: &str) -> String {
    format!("X{}Router", scope_in_type(scope))
}

/// What a router takes as a normal dependency (decision X-5): the framework's crates that hold
/// no host's work, Korea, aura-chain-sdk and the short list of crates without surroundings.
pub const ROUTER_DEPENDENCIES: &[&str] = &[
    "x-core",
    "x-ports",
    "korea-core",
    "aura-chain-sdk",
    "serde",
    "serde_json",
    "utoipa",
    "prost",
    "futures",
    "async-trait",
    "hex",
    "sha2",
];

/// What only the router of a module takes besides the list above (decision X-5): the crates its
/// module gives, as the module's specification names them. The scope is the router's, and the
/// crates are allowed as a normal and as a development dependency of that router alone; no
/// other router takes them. A scope need not be in `ROUTERS` yet: it joins there with its code.
pub const ROUTER_MODULE_DEPENDENCIES: &[(&str, &[&str])] =
    &[("s3", &["xs3-format", "xs3-client", "xs3-hpke"])];

/// What only the router of a module takes in its tests: the module's crates that make a server
/// inside the process of a test, for the scope's router alone and as a development dependency
/// alone. They are test crates (`TEST_CRATES`), which no release contains: the shipped binary has
/// one channel to a bucket, the mesh tunnel, and until it is built that channel answers
/// `tunnel_not_available` (decision X-48). R-3 refuses them as a normal dependency, R-14 as a part
/// of a build.
pub const ROUTER_MODULE_TEST_DEPENDENCIES: &[(&str, &[&str])] = &[(
    "s3",
    &["xs3-client-front", "xs3-server-front", "xs3-server-memory"],
)];

/// The crates the router of the package `name` takes as its module's, none for any other package.
pub fn module_dependencies(name: &str) -> &'static [&'static str] {
    let Some(scope) = name.strip_prefix(ROUTER_CRATE_PREFIX) else {
        return &[];
    };
    ROUTER_MODULE_DEPENDENCIES
        .iter()
        .find(|(module, _)| *module == scope)
        .map_or(&[], |(_, crates)| crates)
}

/// The crates the router of the package `name` takes as its module's test crates, in
/// `[dev-dependencies]` only, none for any other package.
pub fn module_test_dependencies(name: &str) -> &'static [&'static str] {
    let Some(scope) = name.strip_prefix(ROUTER_CRATE_PREFIX) else {
        return &[];
    };
    ROUTER_MODULE_TEST_DEPENDENCIES
        .iter()
        .find(|(module, _)| *module == scope)
        .map_or(&[], |(_, crates)| crates)
}

/// What a router's `build.rs` takes: Korea's build step, which reads the route tree.
pub const ROUTER_BUILD_DEPENDENCIES: &[&str] = &["korea-build"];

/// What a router's tests take besides its normal dependencies: the call flow, the substitute
/// ports and the scenarios natively and as WASM (decision X-19).
pub const ROUTER_TEST_DEPENDENCIES: &[&str] = &[
    "x-flow",
    "x-ports-substitute",
    "x-scenario",
    "wasm-bindgen-test",
];

/// A simple port of the closed list (decision X-6): its traits in x-ports and the entry of its
/// conformance suite in x-ports-conformance (decision X-18).
pub struct Port {
    pub traits: &'static [&'static str],
    pub suite: &'static str,
}

pub const PORTS: &[Port] = &[
    Port {
        traits: &["NetworkRead", "Network"],
        suite: "check_network",
    },
    Port {
        traits: &["Clock"],
        suite: "check_clock",
    },
    Port {
        traits: &["FilesRead", "Files"],
        suite: "check_files",
    },
    Port {
        traits: &["ConnectionRead", "Connection"],
        suite: "check_connection",
    },
    Port {
        traits: &["Randomness"],
        suite: "check_randomness",
    },
    Port {
        traits: &["SignerRead", "Signer"],
        suite: "check_signer",
    },
];

/// The crate of the port interfaces.
pub const PORT_INTERFACES: &str = "x-ports";

/// The port of a trait of the closed list.
pub fn port_of_trait(name: &str) -> Option<&'static Port> {
    PORTS.iter().find(|port| port.traits.contains(&name))
}

/// The framework's flags of the terminal (decision X-17): no request field takes their names.
pub const FRAMEWORK_FLAGS: &[&str] = &["network", "key", "output", "preview", "yes", "help"];

/// The terminal host, the program `x`.
pub const TERMINAL: &str = "x-host-terminal";

/// The program's own commands (decision X-17), as their words.
pub const PROGRAM_COMMANDS: &[&[&str]] = &[&["version"], &["completion"], &["network", "list"]];

/// The feature of the terminal that brings the localnet keys (decision X-13).
pub const LOCALNET_KEYS_FEATURE: &str = "localnet-keys";

/// The browser's host, which ships in a page and holds no test crate (R-14).
pub const BROWSER_HOST: &str = "x-host-browser";

/// The Flutter host, which takes the vault's protocol client and no other crate of the vault
/// (decision X-63).
pub const FLUTTER_HOST: &str = "x-host-flutter";

/// What names a crate of the vault: `xvault-client`, `xvault-core`, `xvault-host-test`.
pub const VAULT_CRATE_PREFIX: &str = "xvault-";

/// The vault's protocol client: the one crate of the vault the Flutter host takes, without the
/// feature that brings the daemon's socket (decisions X-63 and X-26).
pub const VAULT_CLIENT: &str = "xvault-client";

/// The feature of the client that brings the daemon's socket.
pub const VAULT_CLIENT_SOCKET_FEATURE: &str = "socket";

/// The vault's test vault, which the Flutter host's tests take as a development dependency (R-14
/// sees to it that no release contains it).
pub const VAULT_TEST_CRATE: &str = "xvault-host-test";

/// The crates of tests that a release never contains (decisions X-13, X-24 and X-26): x's own,
/// the vault's test vault, which only the tests of the vault's signer (x-ports-xvault), of the
/// Flutter host (x-host-flutter) and of the terminal's process (x-host-terminal) take, and the
/// three crates of XS3 that make a server inside the process of a test, which only the tests of
/// the router `s3` take: the shipped binary has one channel to a bucket, the mesh tunnel, and
/// until it is built that channel answers `tunnel_not_available` (decision X-48).
pub const TEST_CRATES: &[&str] = &[
    "x-fixture-router",
    "x-ports-substitute",
    "x-ports-conformance",
    "x-scenario",
    "x-ports-localnet-keys",
    "wasm-bindgen-test",
    "xvault-host-test",
    "xs3-client-front",
    "xs3-server-front",
    "xs3-server-memory",
];

/// The release workflow, which builds the terminal for a tag (decision X-24).
pub const RELEASE_WORKFLOW: &str = ".github/workflows/release.yml";

/// The pinned sources of a release (decision X-25): a configuration of mctl that pins every
/// repository of x's closure in the mirror but x itself to a commit.
pub const RELEASE_PINS: &str = "release/mirror.toml";

/// Where x lies in the mirror (decision X-4): the mirror's root is this many directories above.
pub const X_IN_MIRROR: &str = "mirrorboards/mirrorboards-x/x";

/// The configuration of mctl at the mirror's root, with the files it includes: the repository of
/// every path of the mirror.
pub const MIRROR_CONFIGURATION: &str = "mirror.toml";

/// The crates that make or carry chain types besides aura-chain-sdk (decision X-22) or talk gRPC
/// (decision X-9).
pub const CHAIN_TYPE_CRATES: &[&str] = &["prost-build", "tonic", "cosmos-sdk-proto", "cosmrs"];

/// Korea's registry: what calls an operation's handler. Only x-flow reaches it (decision X-14).
pub const KOREA_REGISTRY: &[&str] = &[
    "korea_core::neutral::query",
    "korea_core::neutral::command",
    "korea_core::neutral::subscribe",
    "korea_core::neutral::subscribe_command",
    "korea_core::neutral::ItemStream",
    "korea_core::neutral::StreamPart",
    "korea_core::neutral::encode_items",
    "korea_core::neutral::plan_of",
    "korea_core::neutral::decode_request",
    "korea_core::neutral::encode_response",
    "korea_core::neutral::Handler",
    "korea_core::neutral::NeutralRouter",
    "korea_core::neutral::RegisteredOperation",
    "korea_core::neutral::RouterOperation",
];

/// The lists of decision X-8 in the `clippy.toml` of the framework and the routers.
pub struct ClippyList {
    /// The key in `clippy.toml`, e.g. `disallowed-methods`.
    pub key: &'static str,
    /// The lint that the list feeds, which an `allow` would switch off.
    pub lint: &'static str,
    pub paths: &'static [&'static str],
}

pub const CLIPPY_LISTS: &[ClippyList] = &[
    ClippyList {
        key: "disallowed-methods",
        lint: "disallowed_methods",
        paths: &[
            "std::time::SystemTime::now",
            "std::time::Instant::now",
            "std::thread::spawn",
            "std::thread::sleep",
            "std::thread::scope",
            "std::env::var",
            "std::env::var_os",
            "std::env::vars",
            "std::env::vars_os",
            "std::env::set_var",
            "std::env::remove_var",
            "std::env::args",
            "std::env::args_os",
            "std::env::current_dir",
            "std::env::current_exe",
            "std::env::home_dir",
            "std::env::temp_dir",
            "std::fs::read",
            "std::fs::read_to_string",
            "std::fs::read_dir",
            "std::fs::write",
            "std::fs::copy",
            "std::fs::rename",
            "std::fs::create_dir",
            "std::fs::create_dir_all",
            "std::fs::remove_file",
            "std::fs::remove_dir",
            "std::fs::remove_dir_all",
            "std::fs::metadata",
            "std::fs::symlink_metadata",
            "std::path::Path::exists",
            "std::path::Path::try_exists",
            "std::path::Path::is_file",
            "std::path::Path::is_dir",
            "std::path::Path::is_symlink",
            "std::path::Path::metadata",
            "std::path::Path::symlink_metadata",
            "std::path::Path::read_dir",
            "std::path::Path::read_link",
            "std::path::Path::canonicalize",
            "std::process::exit",
            "std::process::abort",
            "std::io::stdin",
            "std::io::stdout",
            "std::io::stderr",
        ],
    },
    ClippyList {
        key: "disallowed-types",
        lint: "disallowed_types",
        paths: &[
            "std::fs::File",
            "std::fs::OpenOptions",
            "std::process::Command",
            "std::thread::Builder",
            "std::net::TcpStream",
            "std::net::TcpListener",
            "std::net::UdpSocket",
            "std::time::SystemTime",
            "std::time::Instant",
        ],
    },
    ClippyList {
        key: "disallowed-macros",
        lint: "disallowed_macros",
        paths: &[
            "std::print",
            "std::println",
            "std::eprint",
            "std::eprintln",
            "std::dbg",
        ],
    },
];

/// The groups of clippy's lints: an `allow` of any switches the lints of the lists off with the
/// rest (decision X-8).
pub const CLIPPY_GROUPS: &[&str] = &[
    "all",
    "cargo",
    "complexity",
    "correctness",
    "nursery",
    "pedantic",
    "perf",
    "restriction",
    "style",
    "suspicious",
];

/// The group of rustc that holds every warning, clippy's included.
pub const WARNINGS_GROUP: &str = "warnings";

/// The layers whose `clippy.toml` carries the lists of decision X-8.
pub const CLIPPY_LAYERS: &[Layer] = &[Layer::Framework, Layer::Routers];

/// The crates that read the system's randomness (decision X-8): the framework and the routers
/// take none of them.
pub const SYSTEM_RANDOMNESS_CRATES: &[&str] = &["rand", "getrandom", "fastrand", "rand_os"];

/// The core of the `rand` crates: without a feature of the system's randomness it reads none.
pub const RANDOMNESS_CORE: &str = "rand_core";

/// The features of `rand_core` that read the system's randomness, each with the version it does
/// so in (the major and the minor of the version Cargo resolves, compared exactly, so `0.6` is not
/// `0.60`; empty for every version): `getrandom` and `os_rng` always, `std` only in 0.6, where it
/// turns `getrandom` on (in 0.9 it is only `getrandom?/std`).
pub const RANDOMNESS_CORE_SYSTEM_FEATURES: &[(&str, &str)] =
    &[("getrandom", ""), ("os_rng", ""), ("std", "0.6")];
/// What the operating system leaves in a directory; no rule looks at it.
pub const IGNORED_ENTRIES: &[&str] = &[".DS_Store"];

/// The directories a walk over the whole repository skips: builds, history and installed
/// packages.
pub const SKIPPED_DIRECTORIES: &[&str] = &["target", ".git", "node_modules"];
