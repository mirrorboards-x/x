//! The one list of rules of x (x-spec, decision X-20) and its exceptions.
//!
//! Every rule R-n is an entry here, also a rule another mechanism enforces: its entry names the
//! mechanism and this tool does not repeat it. The table `x-spec/generated/rules-table.typ` is
//! written from this list (`cargo run -p x-check -- tables`), so a rule's sentence is the
//! specification's Polish sentence. What a builder reads, the fix, is in English, like every
//! message of x.
//!
//! An exception is an entry of this same file: the rule, the path of the finding it allows, a
//! text the finding's problem contains, the decision of x-spec that allows it and why. An
//! exception without a decision, with a decision x-spec does not have, or one that matches no
//! finding is itself a finding of R-15.

use crate::checks::{
    call_flow, chain_types, clippy_lists, conformance, examples, flutter_vault, layers, layout,
    port_interfaces, release, release_pins, request_fields, router_dependencies, router_list,
    router_state, stream_files, system_randomness, terminal_commands,
};
use crate::context::Context;
use crate::report::{Finding, ToolError};

/// A mechanism other than this tool that enforces a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    /// `bin/check-all.sh` builds the framework and the routers for wasm32-unknown-unknown.
    WasmBuild,
    /// Korea's build step, `korea_build::neutral_routes` in a router's `build.rs`.
    KoreaBuild,
    /// Korea's contract: `neutral_router!` and the contract it writes.
    KoreaContract,
    /// A router's `tests/contract.rs`, which compares the contract with its snapshot.
    ContractTest,
    /// `cargo clippy -- -D warnings` in `bin/check-all.sh`, with the `clippy.toml` of a layer.
    Clippy,
}

impl Mechanism {
    /// The name in the specification's table, in Polish.
    pub fn table_name(self) -> &'static str {
        match self {
            Mechanism::WasmBuild => "budowa do wasm32 w `bin/check-all.sh`",
            Mechanism::KoreaBuild => "`korea-build`",
            Mechanism::KoreaContract => "kontrakt Korei",
            Mechanism::ContractTest => "`tests/contract.rs` routera",
            Mechanism::Clippy => "`clippy` w `bin/check-all.sh`",
        }
    }

    /// The name in this tool's summary.
    pub fn english_name(self) -> &'static str {
        match self {
            Mechanism::WasmBuild => "the wasm32 build of bin/check-all.sh",
            Mechanism::KoreaBuild => "korea-build",
            Mechanism::KoreaContract => "Korea's contract",
            Mechanism::ContractTest => "the router's tests/contract.rs",
            Mechanism::Clippy => "clippy in bin/check-all.sh",
        }
    }
}

/// A check of this tool: it reads the repository through the context.
pub type CheckFunction = fn(&Context) -> Result<Vec<Finding>, ToolError>;

#[derive(Clone, Copy)]
pub enum Check {
    /// This tool checks the rule with this function.
    Tool(CheckFunction),
    /// This tool checks its own lists against x-spec after every other check (R-15, R-16).
    TheLists,
    /// Another mechanism enforces the rule.
    Elsewhere(Mechanism),
    /// Another mechanism enforces the rule, and this tool checks that the mechanism is in place.
    ElsewhereAndTool(Mechanism, CheckFunction),
}

pub struct Rule {
    /// `3` for R-3.
    pub number: u16,
    /// The specification's sentence, in Polish, as its table shows it.
    pub sentence: &'static str,
    /// The decisions the rule enforces.
    pub decisions: &'static [&'static str],
    /// What to do about a finding, in English, without a final period.
    pub fix: &'static str,
    pub check: Check,
}

pub const RULES: &[Rule] = &[
    Rule {
        number: 1,
        sentence: "Każda kratka frameworka i routerów buduje się do `wasm32-unknown-unknown`.",
        decisions: &["X-8"],
        fix: "make the crate build for wasm32-unknown-unknown: reach the surroundings through a \
              port",
        check: Check::Elsewhere(Mechanism::WasmBuild),
    },
    Rule {
        number: 2,
        sentence: "Zależności między kratkami `x` idą w jedną stronę warstw: framework, router \
                   i implementacja portów zależą tylko od frameworka, host od wszystkiego poza \
                   sprawdzarką, a sprawdzarka od żadnej kratki `x`.",
        decisions: &["X-5"],
        fix: "remove the dependency: the framework, a router and a port implementation take only \
              the framework, a host takes anything but the checker, and the checker takes no \
              crate of x (X-5)",
        check: Check::Tool(layers::check),
    },
    Rule {
        number: 3,
        sentence: "Router zależy tylko od `x-core`, `x-ports`, Korei, \
                   `aura-chain-sdk` i listy kratek bez otoczenia (`serde`, `serde_json`, \
                   `utoipa`, `prost`, `futures`, `async-trait`, `hex`, `sha2`), a w testach \
                   także od `x-flow`, `x-ports-substitute`, `x-scenario` i `wasm-bindgen-test`; \
                   router modułu zależy też od kratek swojego modułu i tylko on, żadna inna \
                   kratka `x` (`s3`: `xs3-format`, `xs3-client` i `xs3-hpke`), a router `s3` \
                   w testach i tylko w nich także od serwera XS3 w procesie testu \
                   (`xs3-client-front`, `xs3-server-front`, `xs3-server-memory`).",
        decisions: &["X-5", "X-8"],
        fix: "remove the dependency and reach the surroundings through a port; a router takes \
              x-core, x-ports, korea-core, aura-chain-sdk, serde, serde_json, utoipa, \
              prost, futures, async-trait, hex and sha2, its build.rs korea-build, and its tests \
              also x-flow, x-ports-substitute, x-scenario and wasm-bindgen-test, and the router \
              of a module also the crates of its module, which no other crate of x takes (s3: \
              xs3-format, xs3-client and xs3-hpke; X-5)",
        check: Check::Tool(router_dependencies::check),
    },
    Rule {
        number: 4,
        sentence: "Router ma stały układ: `Cargo.toml`, `build.rs` z \
                   `korea_build::neutral_routes()`, `src/lib.rs` tylko z deklaracją routera i \
                   modułów, `src/ports.rs`, `src/routes/`, `examples/`, `tests/contract.rs` i \
                   `tests/scenarios.rs`; host ma `Cargo.toml`, `src/lib.rs`, program także \
                   `src/main.rs`, i `tests/` z testami; host Fluttera ma też `dart/`, czysty \
                   pakiet Dart bez kodu platformy (`pubspec.yaml`, `analysis_options.yaml`, \
                   `README.md`, `lib/` z `x_host_flutter.dart` i `testing.dart`, `test/` \
                   z testami), a żaden inny host go nie ma.",
        decisions: &["X-5", "X-63"],
        fix: "lay the crate out as its layer's fixed layout says",
        check: Check::Tool(layout::check),
    },
    Rule {
        number: 5,
        sentence: "Drzewo tras routera zawiera tylko pliki operacji.",
        decisions: &["X-4"],
        fix: "move what is no operation out of src/routes",
        check: Check::Elsewhere(Mechanism::KoreaBuild),
    },
    Rule {
        number: 6,
        sentence: "Polecenie ma plan: zapytanie o tej samej nazwie i z tym samym żądaniem.",
        decisions: &["X-4"],
        fix: "write the query of the command's name with its request",
        check: Check::Elsewhere(Mechanism::KoreaContract),
    },
    Rule {
        number: 7,
        sentence: "Każda operacja ma co najmniej jeden przykład, a każdy przykład należy do \
                   operacji.",
        decisions: &["X-19"],
        fix: "write the example as examples/<groups…>/<_kind>/<name>/<example>.json beside the \
              operation src/routes/<groups…>/<_kind>/<name>.rs",
        check: Check::Tool(examples::check),
    },
    Rule {
        number: 8,
        sentence: "Migawka kontraktu routera zgadza się ze źródłami.",
        decisions: &["X-17"],
        fix: "write the snapshot with UPDATE_KOREA_CONTRACT_SNAPSHOT=1 cargo test -p \
              x-router-<scope>",
        check: Check::Elsewhere(Mechanism::ContractTest),
    },
    Rule {
        number: 9,
        sentence: "Żadne pole żądania nie nazywa się jak flaga frameworka (`network`, `key`, \
                   `output`, `preview`, `yes`, `help`).",
        decisions: &["X-17"],
        fix: "rename the field: the terminal gives the framework's flags network, key, output, \
              preview, yes and help to every command (X-17)",
        check: Check::Tool(request_fields::check),
    },
    Rule {
        number: 10,
        sentence: "Routery pochodzą z zamkniętej listy sprawdzarki (`chain`, `key`, `account`, \
                   `identity`, `service`, `grant`, `s3`) i mają nazwy z reguł: kratka \
                   `x-router-<zakres>`, typ `X<Zakres>Router`, porty `<Zakres>PortsRead` \
                   i `<Zakres>Ports`, migawka `contracts/<zakres>.openapi.json`; host montuje \
                   tylko routery z listy, a w swoich testach także router testowy frameworka \
                   (`XFixtureRouter`).",
        decisions: &["X-1"],
        fix: "name the router as the rules say, or add its scope to ROUTERS in check/src/lists.rs \
              with a decision of x-spec (X-1)",
        check: Check::Tool(router_list::check),
    },
    Rule {
        number: 11,
        sentence: "Router nie ma `static`, `static mut`, `thread_local!` ani `unsafe` i kompiluje \
                   tylko pliki `.rs` swoich stałych miejsc: bez `include!`, `include_str!`, \
                   `include_bytes!`, `#[path]` i celów manifestu pod inną ścieżką. Każda kratka \
                   frameworka, routera i implementacji portów zakazuje `unsafe_code`.",
        decisions: &["X-8"],
        fix: "keep state in the ports, never in the router, compile only the router's own .rs \
              files in their places, and take `[lints] workspace = true` or write \
              `#![forbid(unsafe_code)]` (X-8)",
        check: Check::Tool(router_state::check),
    },
    Rule {
        number: 12,
        sentence: "Cechy portów w `x-ports` pochodzą z zamkniętej listy (`NetworkRead`, \
                   `Network`, `Clock`, `FilesRead`, `Files`, `ConnectionRead`, `Connection`, \
                   `Randomness`, `SignerRead`, `Signer`); inna publiczna cecha `x-ports`, którą implementuje host albo \
                   implementacja portów, jest odrzucana.",
        decisions: &["X-6"],
        fix: "a new port needs a decision in x-spec's chapter on ports, its interface, an \
              implementation on every host, a substitute and a conformance suite (X-6)",
        check: Check::Tool(port_interfaces::check),
    },
    Rule {
        number: 13,
        sentence: "Każda implementacja portu prostego ma test, który woła zestaw zgodności tego \
                   portu (`check_<port>`).",
        decisions: &["X-6", "X-18"],
        fix: "write a test in the crate's tests/ that runs the port's suite of \
              x-ports-conformance on the implementation (X-18)",
        check: Check::Tool(conformance::check),
    },
    Rule {
        number: 14,
        sentence: "Wydanie nie ma portów zastępczych, kratek zgodności, scenariuszy ani testów, \
                   także skarbca testowego `xvault-host-test` i serwera XS3 w procesie testu \
                   (`xs3-client-front`, `xs3-server-front`, `xs3-server-memory`), ani cechy \
                   `localnet-keys`: nie zawiera ich zwykła budowa terminala bez cech ani budowa \
                   hosta przeglądarki i hosta Fluttera ze wszystkimi cechami, cecha jest \
                   domyślnie wyłączona, a `release.yml` buduje bez `--features`.",
        decisions: &["X-13", "X-24", "X-26"],
        fix: "keep the test crates, the test vault xvault-host-test and xs3-client-front, \
              xs3-server-front and xs3-server-memory included, in \
              dev-dependencies and the localnet keys behind the feature localnet-keys, off by \
              default, and build the release without features (X-13, X-24, X-26)",
        check: Check::Tool(release::check),
    },
    Rule {
        number: 15,
        sentence: "Każda reguła ma numer i decyzję z `x-spec`, każda reguła, którą nazywa \
                   `x-spec`, jest na liście, a każdy wyjątek nazywa decyzję i dopuszcza \
                   naruszenie, które istnieje.",
        decisions: &["X-20"],
        fix: "keep check/src/rules.rs and x-spec in step",
        check: Check::TheLists,
    },
    Rule {
        number: 16,
        sentence: "Każdy test z listy istnieje w swoim miejscu, a każda zbudowana decyzja, którą \
                   wymusza test, nazywa co najmniej jeden test z listy; decyzja z etapem budowy \
                   (`stage`) nazywa test dopiero po zbudowaniu.",
        decisions: &["X-20"],
        fix: "keep check/src/tests.rs, the tests and x-spec in step",
        check: Check::TheLists,
    },
    Rule {
        number: 17,
        sentence: "Host sięga do operacji tylko przez `x-flow` albo `x-engine`, nigdy przez \
                   rejestr Korei ani funkcję `handler`.",
        decisions: &["X-14"],
        fix: "hand the call to the call flow, x-flow, which builds the call's context and ports \
              and calls the operation through Korea's registry (X-14)",
        check: Check::Tool(call_flow::check),
    },
    Rule {
        number: 18,
        sentence: "Typy łańcucha pochodzą tylko z `aura-chain-sdk`: żadna kratka `x` nie zależy \
                   od `prost-build`, `tonic`, `cosmos-sdk-proto` ani `cosmrs`, a repozytorium \
                   nie ma plików `.proto`.",
        decisions: &["X-9", "X-22"],
        fix: "take the chain's types from aura-chain-sdk and talk to the node through the chain \
              port (X-9, X-22)",
        check: Check::Tool(chain_types::check),
    },
    Rule {
        number: 19,
        sentence: "Terminal ma tylko polecenia z kontraktów i polecenia programu `version`, \
                   `completion` i `network list`.",
        decisions: &["X-17"],
        fix: "build the command from the contracts; a new program command needs a decision \
              (X-17)",
        check: Check::Tool(terminal_commands::check),
    },
    Rule {
        number: 20,
        sentence: "`clippy.toml` frameworka i routerów zawiera pełne listy zakazanych wywołań, \
                   typów i makr X-8, a ich kod ich nie wyłącza.",
        decisions: &["X-8"],
        fix: "keep the lists of CLIPPY_LISTS in check/src/lists.rs in the layer's clippy.toml, \
              and reach the surroundings through a port instead of allowing the lint (X-8)",
        check: Check::ElsewhereAndTool(Mechanism::Clippy, clippy_lists::check),
    },
    Rule {
        number: 21,
        sentence: "Framework i routery nie zależą od kratek losowości systemu (`rand`, \
                   `getrandom`, `fastrand`, `rand_os`) ani od `rand_core` z cechą `getrandom` albo \
                   `os_rng`, ani od `rand_core` 0.6 z cechą `std`: ani wprost (zwykłą i \
                   deweloperską zależnością), ani w zwykłej budowie ze wszystkimi cechami, także \
                   przez kratki spoza `x`. Kratki proc-macro i skrypty budowania, także własne, \
                   są poza X-8, bo X-8 dotyczy losowości w czasie działania.",
        decisions: &["X-8"],
        fix: "remove the dependency: the framework and the routers take no randomness of the \
              system; one needs a decision of x-spec and an exception in check/src/rules.rs (X-8)",
        check: Check::Tool(system_randomness::check),
    },
    Rule {
        number: 22,
        sentence: "Wydanie buduje się z przypiętych źródeł: każde repozytorium lustra, które \
                   czyta budowa `x` (zależność ścieżkowa spoza `x`, zależności ścieżkowe tej \
                   zależności i workspace, po którym dziedziczy), ma w `release/mirror.toml` \
                   wpis z pełnym commitem (`rev`), plik nie przypina `x` ani repozytorium, \
                   którego `x` nie bierze, a `release.yml` układa lustro z tego pliku.",
        decisions: &["X-25"],
        fix: "pin every repository of x's closure but x itself in release/mirror.toml: a new one \
              with `mctl add --config release/mirror.toml --rev <commit>`, then all with \
              bin/pin-release.sh (X-25)",
        check: Check::Tool(release_pins::check),
    },
    Rule {
        number: 23,
        sentence: "Plik strumienia routera (`_stream`) ma `Request`, `Item`, `Response` \
                   i `Error`, a jego handler bierze porty poleceń routera, gdy strumień ma plan, \
                   czyli zapytanie o tych samych grupach i tej samej nazwie, a porty do odczytu, \
                   gdy planu nie ma.",
        decisions: &["X-33", "X-7"],
        fix: "give the stream's file its four types and take the router's command ports for a \
              stream with a plan, its reading ports for one without (X-33, X-7)",
        check: Check::Tool(stream_files::check),
    },
    Rule {
        number: 24,
        sentence: "`x-host-flutter` nie zależy od kratek skarbca poza klientem protokołu \
                   `xvault-client`, także przez kratki `x`, które bierze w zwykłej budowie ze \
                   wszystkimi cechami, a klient nie ma cechy `socket`; kratka skarbca testowego \
                   `xvault-host-test` jest tylko zależnością rozwojową.",
        decisions: &["X-63", "X-26"],
        fix: "take the vault's protocol client alone, without its `socket` feature, and the test \
              vault as a dev-dependency only: the Flutter host talks to the vault over the memory \
              link of the app's process, and the app's one native library takes the vault's \
              host (X-63)",
        check: Check::Tool(flutter_vault::check),
    },
];

/// An exception: one finding the specification allows.
pub struct Exception {
    pub rule: u16,
    /// The finding's path, e.g. `framework/x-ports/src/signer/no_signer.rs`.
    pub path: &'static str,
    /// A text the finding's problem contains.
    pub about: &'static str,
    /// The decision that allows it, e.g. `X-18`.
    pub decision: &'static str,
    /// Why, in English.
    pub reason: &'static str,
}

pub const EXCEPTIONS: &[Exception] = &[
    Exception {
        rule: 13,
        path: "framework/x-ports/src/signer/no_signer.rs",
        about: "`NoSigner`",
        decision: "X-18",
        reason: "NoSigner is the framework's signer of a host that holds no key (the terminal's \
                 command line, built before any key is asked for; the browser until the vault \
                 reaches it): it holds no key and reaches no surroundings, so the \
                 signer's suite, whose promises are about a key the signer holds, has nothing to \
                 run on",
    },
    Exception {
        rule: 13,
        path: "framework/x-ports/src/files/unavailable_files.rs",
        about: "`UnavailableFiles`",
        decision: "X-18",
        reason: "UnavailableFiles is the framework's refusal in the place of the files port of a \
                 host that has none (the browser until a page gives it file handles): every call \
                 of it ends with port_unavailable and it stores nothing, so the files suite, \
                 whose promises are about files that are written and read, has nothing to run \
                 on; x-ports' own tests check the refusal",
    },
    Exception {
        rule: 13,
        path: "framework/x-ports/src/connection/unavailable_connection.rs",
        about: "`UnavailableConnection`",
        decision: "X-18",
        reason: "UnavailableConnection is the framework's refusal in the place of the connection \
                 port of a host that has none (the browser until XS3 1b gives it the WebSocket \
                 entry): every call of it ends with port_unavailable and it opens nothing, so \
                 the connection suite, whose promises are about bytes that go both ways, has \
                 nothing to run on; x-ports' own tests check the refusal",
    },
    Exception {
        rule: 19,
        path: "hosts/x-host-terminal/src/command_line.rs",
        about: "`node.word.clone()`",
        decision: "X-17",
        reason: "the commands of the contracts: the terminal builds one command for each node of \
                 the tree of words it reads from the routers' contracts (X-17)",
    },
    Exception {
        rule: 20,
        path: "framework/x-ports-conformance/src/test_server.rs",
        about: "`clippy::disallowed_methods` on the module `test_server`",
        decision: "X-18",
        reason: "the network's suite talks to a local test server of x-ports-conformance \
                 (X-18), which listens on a socket, spawns its threads and runs natively only",
    },
    Exception {
        rule: 20,
        path: "framework/x-ports-conformance/src/test_server.rs",
        about: "`clippy::disallowed_types` on the module `test_server`",
        decision: "X-18",
        reason: "the same test server's socket and stream types (X-18)",
    },
    Exception {
        rule: 20,
        path: "framework/x-ports-conformance/src/connection_server.rs",
        about: "`clippy::disallowed_methods` on the module `connection_server`",
        decision: "X-18",
        reason: "the connection's suite talks to a local test server of x-ports-conformance \
                 (X-18), which listens on sockets, spawns a thread with a runtime of its own and \
                 runs natively only",
    },
    Exception {
        rule: 20,
        path: "framework/x-ports-conformance/src/connection_server.rs",
        about: "`clippy::disallowed_types` on the module `connection_server`",
        decision: "X-18",
        reason: "the same test server's socket, lock and stream types (X-18)",
    },
    Exception {
        rule: 20,
        path: "framework/x-ports-conformance/src/bin/x-ports-test-server.rs",
        about: "`clippy::disallowed_macros` on the program `x-ports-test-server`",
        decision: "X-18",
        reason: "the same test server as a program of its own for the browser's suite (X-18), \
                 which writes its address on standard output",
    },
    Exception {
        rule: 20,
        path: "framework/x-ports-conformance/src/bin/x-ports-test-server.rs",
        about: "`clippy::disallowed_methods` on the program `x-ports-test-server`",
        decision: "X-18",
        reason: "the same program, which waits on its thread while the server serves (X-18)",
    },
    Exception {
        rule: 21,
        path: "framework/x-ports-conformance/Cargo.toml",
        about: "→ ring → getrandom v0.2.",
        decision: "X-18",
        reason: "the test server and the conformance suites (X-18) need TLS, and the TLS stack's \
                 ring needs getrandom 0.2, whichever crate of the stack (rcgen, rustls, \
                 rustls-webpki) takes ring; x-ports-conformance is a test crate that R-14 keeps \
                 out of every release, so no release reads the system's randomness through it. \
                 Only getrandom 0.2 directly behind ring: a path to a getrandom through another \
                 crate, a getrandom 0.3, a rand or a getrandom the crate takes itself, and a \
                 rand_core with the system's features stay findings",
    },
];

/// The exception that allows a finding, if one does.
pub fn exception_for(finding: &Finding) -> Option<usize> {
    EXCEPTIONS.iter().position(|exception| {
        exception.rule == finding.rule
            && exception.path == finding.path
            && finding.problem.contains(exception.about)
    })
}

pub fn rule(number: u16) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.number == number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lists::TEST_CRATES;

    /// The crate an exception of R-21 allows: its path is that crate's manifest,
    /// `<layer>/<crate>/Cargo.toml`.
    fn crate_of_r21_exception(exception: &Exception) -> &'static str {
        let parts: Vec<&str> = exception.path.split('/').collect();
        assert!(
            parts.len() == 3 && parts[2] == "Cargo.toml",
            "an exception of R-21 is for a crate's manifest, not `{}`",
            exception.path
        );

        parts[1]
    }

    /// An exception of R-21 allows a crate that R-14 keeps out of every release: no crate a
    /// release contains reaches the system's randomness (X-8).
    #[test]
    fn r21_exceptions_name_only_test_crates() {
        for exception in EXCEPTIONS.iter().filter(|exception| exception.rule == 21) {
            let name = crate_of_r21_exception(exception);

            assert!(
                TEST_CRATES.contains(&name),
                "the exception of R-21 for `{name}`, which is not in TEST_CRATES: a release may \
                 contain it"
            );
        }
    }

    /// The one exception of R-21 is the test server and the conformance suites (X-18): they
    /// need TLS, whose certificate maker `rcgen` reaches `getrandom` 0.2 through `ring`.
    #[test]
    fn r21_has_one_exception_the_conformance_test_server() {
        let named: Vec<&str> = EXCEPTIONS
            .iter()
            .filter(|exception| exception.rule == 21)
            .map(crate_of_r21_exception)
            .collect();

        assert_eq!(named, ["x-ports-conformance"]);
    }
}
