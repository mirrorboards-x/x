//! The one list of tests of x (x-spec, decision X-20): every test that enforces a decision, with
//! its number, the specification's Polish sentence, its level, its decisions and its places.
//! The table `x-spec/generated/tests-table.typ` is written from this list
//! (`cargo run -p x-check -- tables`). R-16 finds every place without running anything.

/// Where a test is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A test function, `#[test]`, `#[tokio::test]` or `#[wasm_bindgen_test]`, by its name.
    Test {
        file: &'static str,
        name: &'static str,
    },
    /// A function marked `#[scenario]`: one test natively and one as WASM (decision X-19).
    Scenario {
        file: &'static str,
        name: &'static str,
    },
    /// A script that runs tests, by a text it holds, e.g. the line that compares two runs.
    Script {
        file: &'static str,
        text: &'static str,
    },
}

impl Place {
    pub fn file(&self) -> &'static str {
        match self {
            Place::Test { file, .. }
            | Place::Scenario { file, .. }
            | Place::Script { file, .. } => file,
        }
    }
}

pub struct ListedTest {
    /// `4` for T-4.
    pub number: u16,
    /// The specification's sentence, in Polish, as its table shows it.
    pub sentence: &'static str,
    /// The level of the chapter "Testy, CI i wydania", 0 to 5.
    pub level: u8,
    pub decisions: &'static [&'static str],
    pub places: &'static [Place],
}

/// The scenario of each router that runs every example of its contract (decision X-19).
const EVERY_EXAMPLE_OF_EVERY_ROUTER: &[Place] = &[
    Place::Scenario {
        file: "routers/x-router-chain/tests/scenarios.rs",
        name: "every_example_gives_its_response",
    },
    Place::Scenario {
        file: "routers/x-router-key/tests/scenarios.rs",
        name: "every_example_gives_its_response",
    },
    Place::Scenario {
        file: "routers/x-router-account/tests/scenarios.rs",
        name: "every_example_gives_its_response",
    },
    Place::Scenario {
        file: "routers/x-router-identity/tests/scenarios.rs",
        name: "every_example_gives_its_response",
    },
    Place::Scenario {
        file: "routers/x-router-service/tests/scenarios.rs",
        name: "every_example_gives_its_response",
    },
];

pub const TESTS: &[ListedTest] = &[
    ListedTest {
        number: 1,
        sentence: "Scenariusze routerów biegną natywnie pod `cargo test`, a każdy przykład \
                   kontraktu daje w nich odpowiedź z przykładu.",
        level: 1,
        decisions: &["X-19"],
        places: EVERY_EXAMPLE_OF_EVERY_ROUTER,
    },
    ListedTest {
        number: 2,
        sentence: "Te same scenariusze biegną jako WASM pod Node i przechodzi ich tyle samo co \
                   natywnie.",
        level: 1,
        decisions: &["X-19"],
        places: &[
            Place::Script {
                file: "bin/test-scenarios.sh",
                text: "differs between the targets",
            },
            Place::Scenario {
                file: "routers/x-router-chain/tests/scenarios.rs",
                name: "every_example_gives_its_response",
            },
            Place::Scenario {
                file: "routers/x-router-key/tests/scenarios.rs",
                name: "every_example_gives_its_response",
            },
            Place::Scenario {
                file: "routers/x-router-account/tests/scenarios.rs",
                name: "every_example_gives_its_response",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "every_example_gives_its_response",
            },
            Place::Scenario {
                file: "routers/x-router-service/tests/scenarios.rs",
                name: "every_example_gives_its_response",
            },
        ],
    },
    ListedTest {
        number: 3,
        sentence: "Zestaw zgodności portu biegnie natywnie na każdej implementacji portu \
                   prostego: systemowej, zastępczej i kluczach localnetu.",
        level: 2,
        decisions: &["X-18"],
        places: &[
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_clock_conforms",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_network_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_steered_clock_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_substitute_network_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_substitute_signer_conforms",
            },
            Place::Test {
                file: "ports/x-ports-localnet-keys/tests/conformance.rs",
                name: "the_localnet_keys_conform",
            },
        ],
    },
    ListedTest {
        number: 4,
        sentence: "Zestawy zgodności portów przeglądarki biegną w headless Chrome, w oknie \
                   i w workerze.",
        level: 2,
        decisions: &["X-18"],
        places: &[
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_window.rs",
                name: "the_browser_clock_conforms_in_a_window",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_window.rs",
                name: "the_browser_network_conforms_in_a_window",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_worker.rs",
                name: "the_browser_clock_conforms_in_a_worker",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_worker.rs",
                name: "the_browser_network_conforms_in_a_worker",
            },
            Place::Script {
                file: "bin/test-browser-conformance.sh",
                text: "wasm-pack test --headless --chrome",
            },
        ],
    },
    ListedTest {
        number: 5,
        sentence: "Każdy przykład kontraktu wypisuje przez terminal swoją odpowiedź w `json` \
                   i swój tekst w `text`, a błąd w `-o json` jest jednym obiektem.",
        level: 5,
        decisions: &["X-15", "X-16"],
        places: &[
            Place::Test {
                file: "hosts/x-host-terminal/tests/examples.rs",
                name: "every_example_prints_its_response_in_json",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/examples.rs",
                name: "every_example_prints_its_text",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "an_error_is_one_object_on_standard_output_and_ends_with_1",
            },
        ],
    },
    ListedTest {
        number: 6,
        sentence: "Terminal kończy się kodem 0 przy odpowiedzi, 1 przy błędzie i 2 przy źle \
                   wpisanym poleceniu.",
        level: 1,
        decisions: &["X-16"],
        places: &[
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "the_program_commands_answer_without_a_network",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "an_error_is_one_object_on_standard_output_and_ends_with_1",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "a_command_written_wrongly_ends_with_2",
            },
        ],
    },
    ListedTest {
        number: 7,
        sentence: "Operacja, która wymaga klucza, bez klucza kończy się kodem `key_required`.",
        level: 1,
        decisions: &["X-11"],
        places: &[
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "a_creation_without_a_key_or_with_a_key_nobody_holds_is_refused",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "a_command_without_a_key_is_key_required",
            },
        ],
    },
    ListedTest {
        number: 8,
        sentence: "Klucze localnetu odmawiają transakcji sieci innej niż lokalna kodem \
                   `key_for_another_chain`.",
        level: 2,
        decisions: &["X-13"],
        places: &[Place::Test {
            file: "ports/x-ports-localnet-keys/tests/conformance.rs",
            name: "a_chain_of_a_network_that_is_not_local_is_refused",
        }],
    },
    ListedTest {
        number: 9,
        sentence: "Operacja, która sięga do sieci, bez sieci kończy się kodem `network_required`.",
        level: 1,
        decisions: &["X-10"],
        places: &[
            Place::Scenario {
                file: "routers/x-router-chain/tests/scenarios.rs",
                name: "the_status_needs_a_network_the_host_knows",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "an_operation_that_reaches_a_network_without_one_is_network_required",
            },
        ],
    },
    ListedTest {
        number: 10,
        sentence: "Silnik przeglądarki i silnik Fluttera odpowiadają na te same wiadomości \
                   tymi samymi polami.",
        level: 1,
        decisions: &["X-23"],
        places: &[
            Place::Test {
                file: "hosts/x-host-flutter/tests/shapes.rs",
                name: "both_hosts_reply_to_the_same_calls_field_by_field",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/shapes.rs",
                name: "both_hosts_reply_to_a_cancel_they_cannot_read_alike",
            },
        ],
    },
    ListedTest {
        number: 11,
        sentence: "Port łańcucha wywołania podpisuje tylko kluczem, który wskazało wywołanie, \
                   i tylko dla łańcucha sieci wiązania, przez jej węzeł. Po końcu wywołania \
                   każde wywołanie jego portów, także odczyt, kończy się kodem `call_ended`, \
                   zanim cokolwiek dotrze do węzła, więc port zachowany przez operację nic nie \
                   podpisuje w późniejszym wywołaniu.",
        level: 1,
        decisions: &["X-11"],
        places: &[
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "a_transaction_is_signed_by_the_named_key_the_operation_passes",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "a_key_the_call_does_not_name_signs_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "the_bound_network_decides_the_node_and_the_chain",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "every_operation_of_an_ended_call_is_call_ended",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "a_chain_port_kept_from_an_earlier_call_signs_nothing_in_a_later_one",
            },
        ],
    },
    ListedTest {
        number: 12,
        sentence: "Port skarbca przekazuje odmowy skarbca jego kodami: odmowa w oknie to \
                   `window_refused`, zamknięty skarbiec `vault_locked`, brak demona \
                   `daemon_not_running`, skarbiec obrócony na innym urządzeniu \
                   `rejoin_required` z poleceniami `xvault recover`, a kod spoza listy portu \
                   podpisu `answer_unreadable`; porzucone zatwierdzenie anuluje wywołanie \
                   skarbca i zamyka jego okno.",
        level: 2,
        decisions: &["X-26"],
        places: &[
            Place::Test {
                file: "ports/x-ports-xvault/tests/conformance.rs",
                name: "a_refusal_in_the_window_is_window_refused",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/conformance.rs",
                name: "a_dropped_approval_cancels_the_vault_s_call_and_closes_its_window",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/conformance.rs",
                name: "a_locked_vault_is_vault_locked",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/conformance.rs",
                name: "no_daemon_on_the_socket_is_daemon_not_running",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/codes.rs",
                name: "rejoin_required_names_the_commands_that_rejoin",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/codes.rs",
                name: "a_code_keys_and_approve_never_end_with_is_answer_unreadable",
            },
        ],
    },
    ListedTest {
        number: 13,
        sentence: "Odpowiedź skarbca z innym kluczem niż żądany albo z podpisem, który nie ma \
                   niskiego `s` lub nie weryfikuje się nad SHA-256 `SignDoc`, kończy się kodem \
                   `vault_signature_invalid`.",
        level: 2,
        decisions: &["X-26"],
        places: &[
            Place::Test {
                file: "ports/x-ports-xvault/src/answer.rs",
                name: "an_answer_with_another_key_is_vault_signature_invalid",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/answer.rs",
                name: "a_signature_with_a_high_s_is_vault_signature_invalid",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/answer.rs",
                name: "a_signature_over_other_bytes_or_no_signature_is_vault_signature_invalid",
            },
        ],
    },
    ListedTest {
        number: 14,
        sentence: "Dwa źródła kluczy terminala: etykieta obu to `key_label_ambiguous`, skarbiec \
                   nieobecny albo bez demona nie daje kluczy, zamknięty kończy wywołanie, \
                   a zatwierdzenie idzie do źródła, które ma jego klucz.",
        level: 2,
        decisions: &["X-27"],
        places: &[
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "a_label_both_sources_hold_is_key_label_ambiguous",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "an_absent_vault_or_no_daemon_gives_no_keys",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "a_locked_vault_ends_the_call",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "an_approval_goes_to_the_source_that_holds_its_key",
            },
        ],
    },
    ListedTest {
        number: 15,
        sentence: "Przerwanie przed wyjściem żądania nic nie wysyła: port sieci (systemowy, \
                   przeglądarki i zastępczy) odmawia polecenia przerwanego wywołania kodem \
                   `cancelled` bez `command_sent`, port łańcucha przerwany po podpisie nie \
                   wysyła transakcji, a przerwany w trakcie zatwierdzania kończy się od razu \
                   i porzuca pytanie podpisu.",
        level: 2,
        decisions: &["X-16", "X-18"],
        places: &[
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_network_conforms",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_window.rs",
                name: "the_browser_network_conforms_in_a_window",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_substitute_network_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "a_call_cancelled_before_the_transaction_leaves_broadcasts_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "a_call_cancelled_while_the_signer_is_asked_ends_at_once_and_broadcasts_nothing",
            },
        ],
    },
];

pub fn listed_test(number: u16) -> Option<&'static ListedTest> {
    TESTS.iter().find(|test| test.number == number)
}
