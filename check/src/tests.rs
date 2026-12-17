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
    Place::Scenario {
        file: "routers/x-router-grant/tests/scenarios.rs",
        name: "every_example_gives_its_response",
    },
    Place::Scenario {
        file: "routers/x-router-s3/tests/scenarios.rs",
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
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "every_example_gives_its_response",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "every_example_gives_its_response",
            },
        ],
    },
    ListedTest {
        number: 3,
        sentence: "Zestaw zgodności portu biegnie natywnie na każdej implementacji portu \
                   prostego: systemowej, zastępczej, kluczach localnetu i kluczu delegowanym \
                   z pliku.",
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
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_files_conform",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_connection_conforms",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_randomness_conforms",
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
                name: "the_substitute_files_conform",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_substitute_connection_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_seeded_randomness_conforms",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/conformance.rs",
                name: "the_delegated_key_s_file_conforms",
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
                file: "ports/x-ports-browser/tests/conformance_in_window.rs",
                name: "the_browser_randomness_conforms_in_a_window",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_worker.rs",
                name: "the_browser_clock_conforms_in_a_worker",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_worker.rs",
                name: "the_browser_network_conforms_in_a_worker",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_worker.rs",
                name: "the_browser_randomness_conforms_in_a_worker",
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
                   i swój tekst w `text`, a przykład strumienia swoje elementy, po jednym w \
                   wierszu, i swój koniec, a błąd w `-o json` jest jednym obiektem.",
        level: 5,
        decisions: &["X-15", "X-16"],
        places: &[
            Place::Test {
                file: "hosts/x-host-terminal/tests/examples.rs",
                name: "every_example_prints_its_response_or_its_items_and_end_in_json",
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
                   wpisanym poleceniu, 3 przy odpowiedzi ze stanem czekania albo niedokończenia, \
                   które kończy powtórzenie polecenia, i 1 po wypisaniu odpowiedzi z \
                   niedokończeniem, którego nic nie kończy (`x s3 mb`).",
        level: 1,
        decisions: &["X-16"],
        places: &[
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "the_program_commands_answer_without_a_network",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "a_response_that_says_the_command_is_unfinished_ends_with_3_or_1_by_what_completes_it",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "mb_ends_with_0_when_the_bucket_its_replicas_and_its_primary_are_made",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "mb_ends_with_3_after_it_made_the_bucket_when_a_replica_does_not_vote",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/command_line.rs",
                name: "mb_of_an_owner_bucket_ends_with_1_while_its_first_epoch_key_is_missing",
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
                name: "a_look_answered_with_neither_a_result_nor_an_error_is_waited_out",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "a_json_rpc_error_other_than_not_found_ends_the_wait_at_once",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "a_failure_that_is_not_transient_ends_the_wait_at_once",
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
                   `daemon_not_running`, a kod spoza listy portu podpisu `answer_unreadable`; \
                   porzucone zatwierdzenie anuluje wywołanie skarbca i zamyka jego okno.",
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
                name: "a_code_keys_and_approve_never_end_with_is_answer_unreadable",
            },
        ],
    },
    ListedTest {
        number: 13,
        sentence: "Odpowiedź skarbca bez podpisu każdego klucza listy w jej kolejności, z innym \
                   kluczem niż żądany albo z podpisem innym niż 64 bajty to `answer_unreadable` \
                   klienta skarbca, a podpis z wysokim `s`, z `r` albo `s` poza zakresem albo \
                   taki, który nie weryfikuje się nad SHA-256 `SignDoc` swojego klucza, kończy \
                   się kodem `vault_signature_invalid`; żadna z nich nie daje podpisu, \
                   a odpowiedź, która się sprawdza, daje podpisy w kolejności listy. Port \
                   sprawdza to na odpowiedziach demona na gnieździe klienta.",
        level: 2,
        decisions: &["X-26"],
        places: &[
            Place::Test {
                file: "ports/x-ports-xvault/tests/answer.rs",
                name: "an_answer_that_checks_gives_the_signatures_in_the_list_s_order",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/answer.rs",
                name: "an_answer_not_of_each_key_in_the_list_s_order_is_the_client_s_answer_unreadable",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/answer.rs",
                name: "a_signature_that_does_not_check_is_vault_signature_invalid",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/answer.rs",
                name: "a_signature_with_a_high_s_is_vault_signature_invalid",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/answer.rs",
                name: "a_signature_that_does_not_verify_or_is_out_of_range_is_vault_signature_invalid",
            },
        ],
    },
    ListedTest {
        number: 14,
        sentence: "Dwa źródła kluczy terminala: etykieta obu to `key_label_ambiguous`, skarbiec \
                   nieobecny albo bez demona nie daje kluczy, zamknięty kończy wywołanie, \
                   zatwierdzenie idzie do źródła, które ma jego klucze, a listę z kluczami obu \
                   źródeł podpisuje najpierw skarbiec, który pokazuje klucz drugiego źródła jako \
                   innego podpisującego, potem drugie źródło; podpisy wracają w kolejności \
                   listy, a odmowa skarbca albo klucz, którego nie ma żadne źródło, nie daje \
                   żadnego podpisu.",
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
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "a_list_with_keys_of_both_sources_is_signed_by_the_vault_then_the_other_in_its_order",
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
    ListedTest {
        number: 16,
        sentence: "Transakcja kilku stron: port łańcucha nazywa w `AuthInfo` podpisujących \
                   w kolejności listy, każdy podpisuje własny `SignDoc`, a opłatę płaci \
                   pierwszy; lista pusta albo z jednym kluczem dwa razy, także pod dwiema \
                   etykietami, to `signers_invalid`, etykieta, której wywołanie nie wskazało, \
                   `key_not_named`, podpisujący bez konta `account_not_found`, a odpowiedź \
                   podpisu bez podpisu każdego klucza w kolejności listy \
                   `signatures_mismatched`, zanim cokolwiek wyjdzie. Lista w innej kolejności \
                   niż podpisujący wiadomości przechodzi symulację, a odrzuca ją `check_tx` \
                   (`invalid pubkey`). Zestaw zgodności podpisu obiecuje podpis każdego klucza \
                   listy albo żaden i przechodzi go każdy podpis z dwoma kluczami, także \
                   skarbiec, który podpisuje listę swoich kluczy w jednym zatwierdzeniu: jednym \
                   wywołaniem, z transakcją pokazaną raz i jednym pytaniem najsilniejszym \
                   kluczem, świeżym dowodem klucza kontrolnego, bez osobnej zgody klucza \
                   aktywnego, i dwa źródła z kluczem każdego źródła na liście.",
        level: 1,
        decisions: &["X-28", "X-12", "X-26", "X-27"],
        places: &[
            Place::Scenario {
                file: "framework/x-ports/tests/signers.rs",
                name: "a_transaction_of_three_signers_is_signed_by_each_in_their_order",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/signers.rs",
                name: "a_list_of_signers_names_each_key_the_call_names_once",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/signers.rs",
                name: "signatures_out_of_the_list_s_order_are_signatures_mismatched",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/signers.rs",
                name: "signers_out_of_the_messages_order_pass_the_simulation_and_check_tx_refuses_them",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_substitute_signer_conforms",
            },
            Place::Test {
                file: "ports/x-ports-localnet-keys/tests/conformance.rs",
                name: "the_localnet_keys_conform",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/conformance.rs",
                name: "the_vault_s_signer_conforms",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/conformance.rs",
                name: "a_list_of_two_vault_keys_is_one_approval_shown_once_and_asked_once_by_the_stronger_key",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "the_two_sources_conform_with_a_key_of_the_vault",
            },
        ],
    },
    ListedTest {
        number: 17,
        sentence: "Klucz delegowany działa za bieżący klucz aktywny swojej tożsamości, który \
                   przebieg czyta z łańcucha: port łańcucha zawija wiadomości w jeden `MsgExec` \
                   z kluczem delegowanym jako `grantee` i z `fee.granter`, a opłatę płaci \
                   feegrant. Przed symulacją odmawia kodem `approval_out_of_scope` klucza wśród \
                   kilku podpisujących, wiadomości z listy ID-67 na dowolnej głębokości, \
                   wiadomości, która niesie inne wiadomości, typu spoza zakresu, typu bez \
                   grantu na łańcuchu i grantu, którego termin minął według zegara hosta; \
                   tożsamość, której łańcuch nie ma, to ten sam kod przed operacją, a klucz \
                   delegowany jako klucz aktywny `identity create` to `active_key_delegated`. \
                   Zastępczy węzeł wykonuje `authz` i `feegrant` jak SDK: symuluje w czasie \
                   ostatniego bloku, po którym nie ma wygasłych grantów, odwołanie allowance \
                   zostawia jego wpis w kolejce wygaśnięć, a ante handler odrzuca wiadomość \
                   z listy ID-67 wewnątrz `MsgExec`.",
        level: 1,
        decisions: &["X-29"],
        places: &[
            Place::Scenario {
                file: "framework/x-ports/tests/signers.rs",
                name: "a_delegated_key_wraps_its_messages_in_msg_exec_and_the_allowance_pays_its_fee",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/signers.rs",
                name: "a_delegated_key_s_transaction_outside_its_scope_or_grants_is_refused_before_simulation",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/signers.rs",
                name: "a_delegated_key_s_message_that_carries_messages_is_refused_and_id_67_at_any_depth",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/signers.rs",
                name: "a_delegated_key_acts_for_the_active_key_of_its_identity_on_the_chain",
            },
            Place::Scenario {
                file: "routers/x-router-service/tests/scenarios.rs",
                name: "a_delegated_key_creates_a_service_as_the_identity_s_active_key",
            },
            Place::Scenario {
                file: "routers/x-router-service/tests/scenarios.rs",
                name: "a_delegated_key_of_an_identity_the_chain_has_not_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "a_delegated_key_as_the_active_key_is_active_key_delegated",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "authz_runs_a_granter_s_message_under_a_grant_until_it_expires_or_is_revoked",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "feegrant_pays_through_an_allowance_until_it_is_used_up_or_expires",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "a_revoked_allowance_s_expiration_removes_the_allowance_granted_after_it",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "a_message_of_id_67_inside_msg_exec_is_refused_by_the_ante_handler",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "an_unreadable_answer_to_a_broadcast_leaves_the_transaction_in_its_block",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "a_cut_after_a_broadcast_leaves_the_transaction_in_its_block",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "an_unreadable_answer_to_one_look_at_a_landed_transaction_is_waited_out",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "a_fault_at_the_look_counts_only_the_looks_that_find_the_transaction",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "a_height_past_the_safe_integers_is_read_by_the_port_and_cannot_be_shown",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "a_fault_hits_the_call_it_is_armed_for_once_and_then_it_is_gone",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "no_fault_fires_unless_a_test_armed_it",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/node.rs",
                name: "a_cut_at_a_look_for_a_transaction_is_tried_again_by_the_port",
            },
        ],
    },
    ListedTest {
        number: 18,
        sentence: "Klucz delegowany skarbca testowego: lista kluczy portu skarbca niesie jego \
                   zakres, tożsamość i typy, a innym kluczom żadnego; transakcję, którą buduje \
                   port łańcucha na zastępczym węźle (jeden `MsgExec` z nim jako `grantee`, \
                   wiadomości typu z zakresu od adresu klucza aktywnego jego tożsamości, ten klucz \
                   jako `fee.granter`), skarbiec podpisuje bez okna, a węzeł ją wykonuje; typ \
                   spoza zakresu, wiadomość bez `MsgExec`, opłatę bez grantera i klucz obok \
                   innego podpisującego skarbiec odrzuca kodem `approval_out_of_scope`, też bez \
                   okna.",
        level: 2,
        decisions: &["X-29", "X-26"],
        places: &[
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated.rs",
                name: "the_vault_lists_a_delegated_key_with_its_scope",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated.rs",
                name: "a_delegated_key_signs_its_msg_exec_without_a_window",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated.rs",
                name: "a_delegated_key_s_transaction_outside_its_scope_is_approval_out_of_scope",
            },
        ],
    },
    ListedTest {
        number: 19,
        sentence: "Granty kluczy delegowanych: `grant create` nadaje jedną transakcją klucza \
                   aktywnego tożsamości każdy typ z zakresu klucza delegowanego o adresie \
                   `--grantee` do terminu albo do odwołania i allowance dla jego `MsgExec` bez \
                   terminu, a klucz delegowany działa przez nie, dopóki zegar hosta nie minie \
                   terminu; zły adres, adres bez klucza delegowanego tej tożsamości, klucz \
                   delegowany innej tożsamości albo z pustym zakresem, klucz aktywny żadnej \
                   tożsamości, działający klucz delegowany, limit spoza denominacji opłat i zły \
                   albo miniony termin to odmowa przed podpisem, także w `grant renew` \
                   i `grant revoke`. Allowance pary, które łańcuch pokazuje z jakimkolwiek \
                   terminem, także minionym, to `allowance_expiry_pending` dla `grant create` \
                   i `grant renew`, a nadane od nowa, gdy łańcuch już go nie pokazuje, przeżywa \
                   stary termin. Allowance obcego kształtu od innego grantera nie przeszkadza \
                   `grant create`, a `grant list` pokazuje je z terminem `unknown`; takie \
                   allowance tej pary to `allowance_unreadable`. `grant renew` nadaje od nowa \
                   tylko delegacje kluczy delegowanych tożsamości z listy kluczy podpisu, granty \
                   typów z ich zakresu, i wymienia resztę, także grant klucza spoza listy i typu \
                   spoza zakresu, jako nietkniętą; `grant revoke` odwołuje grant typem jego \
                   wiadomości, także `DepositAuthorization` typem `MsgAccountDeposit`, nigdy \
                   typem autoryzacji, zostawia ten, którego typu `x` nie wyprowadzi, a jego plan \
                   ostrzega przed terminem allowance w kolejce; bez niczego do odwołania oba to \
                   `grant_not_found`; `grant list` wypisuje jedną stronę.",
        level: 1,
        decisions: &["X-30"],
        places: &[
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "a_grant_lets_the_delegated_key_act_until_its_term_by_the_host_s_clock",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "a_grant_that_does_not_check_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "an_allowance_whose_expiration_the_chain_still_queues_is_not_granted_again",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "a_renewal_grants_every_grant_again_with_the_new_term_and_limit",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "a_revocation_ends_every_grant_of_the_pair_and_its_allowance",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "a_list_is_of_one_side",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "renew_and_revoke_touch_only_what_they_can_name",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "renew_and_revoke_refuse_what_does_not_check",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "an_allowance_of_a_shape_x_does_not_read_breaks_neither_create_nor_list",
            },
            Place::Scenario {
                file: "routers/x-router-grant/tests/scenarios.rs",
                name: "a_revocation_of_an_allowance_with_an_expiration_warns_of_the_queue",
            },
        ],
    },
    ListedTest {
        number: 20,
        sentence: "Wymiana klucza tożsamości: pierwsza transakcja zasila nowy klucz, a druga, \
                   kilku stron z kontrolerem na początku, oferuje i przyjmuje rolę; w roli \
                   aktywnej z `--replaced-key` nowy klucz nadaje od nowa delegacje kluczy \
                   delegowanych tożsamości z listy kluczy podpisu, granty typów z ich zakresu \
                   i allowance z limitem, który zostaje, i bez terminu, a bieżący klucz, który \
                   podpisuje jako trzeci, gdy nie jest kontrolerem, je odwołuje, zostawiając \
                   resztę, także grant klucza spoza listy i typu spoza zakresu, którą plan \
                   wymienia, i granty kończące się w ciągu marginesu; klucz delegowany działa \
                   potem za nowy klucz. Bez `--replaced-key` nic się nie przenosi, a plan mówi, jak \
                   nadać granty od nowa. Wymiana klucza kontrolnego nie przenosi grantów. \
                   `--replaced-key` innego klucza albo w roli kontrolnej to \
                   `replaced_key_invalid`; nowy klucz, który daje allowance przenoszonej \
                   delegacji, \
                   środki kontrolera poniżej środków i obu opłat i każda inna odmowa planu \
                   przychodzą przed podpisem; po pierwszej transakcji symulacja ponad założenie \
                   planu i odmowa drugiej mówią, że nowy klucz ma już środki.",
        level: 1,
        decisions: &["X-31"],
        places: &[
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "an_active_key_s_replacement_moves_its_grants_and_the_delegated_key_acts_for_the_new_key",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "without_the_replaced_key_nothing_moves_and_the_plan_says_how_to_grant_again",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "the_current_active_key_signs_third_and_revokes_its_grants",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "a_new_key_that_gives_a_moved_delegation_an_allowance_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "a_control_key_s_replacement_is_signed_by_the_old_and_the_new_control_key",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "a_replacement_that_does_not_check_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "an_owned_identity_s_active_key_is_replaced_by_its_owner_s_active_key",
            },
            Place::Scenario {
                file: "routers/x-router-identity/tests/scenarios.rs",
                name: "after_the_funding_a_replacement_that_cannot_go_says_the_new_key_holds_its_funds",
            },
        ],
    },
    ListedTest {
        number: 21,
        sentence: "Klucz delegowany z pliku: zły plik (brak, pusta nazwa, dowiązanie \
                   symboliczne, FIFO, prawa inne niż dokładnie `0600`, inny format, brak klucza \
                   `mesh` albo `delegation`, pole spoza formatu, zła etykieta, pusta tożsamość, \
                   zakres, z którego skarbiec nie zrobi klucza delegowanego, zły klucz prywatny, adres innego klucza) to \
                   `delegated_key_file_invalid` przy każdym wywołaniu portu, także przy \
                   zatwierdzeniu, a dowiązanie w katalogu nad plikiem nie; lista kluczy to klucz \
                   pliku z jego łańcuchem i zakresem; podpisana jest tylko transakcja w kształcie \
                   XV-61, także z memo i `timeout_height`, a każde odstępstwo, także wiadomość \
                   z ID-67, `MsgExec` w `MsgExec`, niekanoniczne bajty i adresy i granter opłaty \
                   wielkimi literami, odrzuca sprawdzenie samego skarbca z jego kodem \
                   i komunikatem, inny łańcuch to `key_for_another_chain`; port przechodzi \
                   zestaw zgodności podpisu jako podpis jednego klucza, a terminal \
                   z `X_DELEGATED_KEY_FILE` podpisuje tylko nim i wysyła nim transakcję.",
        level: 2,
        decisions: &["X-32", "X-18"],
        places: &[
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "a_file_x_cannot_take_is_delegated_key_file_invalid_on_every_call",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "the_listing_is_the_file_s_key_its_chain_and_its_scope",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "a_file_with_a_mesh_scope_and_a_delegation_is_taken_and_signs_as_without",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "the_one_shape_of_a_delegated_key_s_transaction_is_signed_with_a_memo_and_a_timeout_height",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "every_other_transaction_is_refused_with_the_vault_s_code",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "a_tip_or_another_signer_in_the_auth_info_is_refused_with_the_vault_s_code",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "another_chain_is_key_for_another_chain_and_another_key_key_not_found",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "an_address_inside_a_message_of_the_scope_is_canonical",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/conformance.rs",
                name: "the_delegated_key_s_file_conforms",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "non_canonical_bytes_and_an_upper_case_fee_granter_are_refused_with_the_vault_s_code",
            },
            Place::Test {
                file: "ports/x-ports-delegated-key/tests/delegated.rs",
                name: "a_symbolic_link_a_fifo_or_an_empty_name_is_delegated_key_file_invalid",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "a_delegated_key_s_file_is_the_terminal_s_one_key",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "the_terminal_signs_with_the_delegated_key_s_file_alone",
            },
        ],
    },
    ListedTest {
        number: 22,
        sentence: "Zestaw zgodności losowości przechodzi każda implementacja portu, także \
                   przeglądarkowa w oknie i w workerze, a odrzuca generator, który zawodzi, \
                   oddaje złą liczbę bajtów, te same bajty dwa razy, zera w ogonie dużego \
                   losowania albo stałe ziarno udające prawdziwy generator; zastępcza z ziarna \
                   daje te same bajty dla tego samego ziarna, inne dla innego i ten sam strumień \
                   niezależnie od cięcia na losowania.",
        level: 2,
        decisions: &["X-35", "X-18"],
        places: &[
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_randomness_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_seeded_randomness_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_seeded_stream_is_the_same_however_it_is_drawn",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "a_generator_that_breaks_a_promise_fails_the_suite",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_window.rs",
                name: "the_browser_randomness_conforms_in_a_window",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/conformance_in_worker.rs",
                name: "the_browser_randomness_conforms_in_a_worker",
            },
        ],
    },
    ListedTest {
        number: 23,
        sentence: "Klucze danych XS3 leżą tylko w pamięci zbioru portów hosta, osobno od portu \
                   podpisu: klucz epoki bucketu łańcucha sieci wywołania żyje najwyżej 24 godziny \
                   według czasu ściennego i według monotonicznego, co pierwsze, więc cofnięcie \
                   zegara ściennego go nie przedłuża, a każdy dostęp, każde wywołanie i zamiatanie \
                   usuwa i zeruje wygasłe; klucze dwóch łańcuchów, bucketów albo epok się nie \
                   mieszają, epoka 0 nie ma klucza, a bez sieci wywołania nie ma klucza \
                   (`network_required`); router tylko czyta, wstawia wyłącznie framework, a klucz \
                   nie ma `Clone`, serde ani bajtów w `Debug`, a pożyczka bajtów nie wychodzi z domknięcia, \
                   bo wiąże ją jego czas życia; \
                   framework wstawia klucze bucketu `custody: owner` jedną drogą, otwarciem \
                   `CallDataKeys::open_bucket_keys`, które bierze tylko bucket: rekordy i klucze \
                   zawinięte czyta z łańcucha sieci wywołania, pyta podpis zbioru portów i \
                   sprawdza `key_check` każdego klucza sprawdzeniem zainstalowanym przez hosta, a \
                   wstawia dopiero po sprawdzeniu całej odpowiedzi, więc klucz bez zgodnego \
                   `key_check` (`answer_unreadable`, a bieżącej epoki `approval_invalid`) nie \
                   zostawia nic w pamięci; router nie poda własnego podpisu ani sprawdzenia, \
                   host bez sprawdzenia daje `port_unavailable`, a bucket bez klucza, nie \
                   `owner` albo nieznany `bucket_has_no_key`, `bucket_custody_not_owner` i \
                   `bucket_not_found` przed pytaniem podpisu; obrót między dwoma odczytami \
                   łańcucha to ponowny odczyt pary, a para, która nadal się różni, albo rekord \
                   poza kształtem to `node_answer_unreadable`; wywołanie sieci innego łańcucha \
                   niż węzeł nie czyta i nie wstawia nic (`chain_id_mismatch`), a klucz z innej \
                   sieci nigdy nie jest czytelny; \
                   po końcu wywołania i po porzuceniu zbioru portów każdy odczyt to `call_ended`, \
                   a porzucenie zbioru zeruje klucze, także gdy port wywołania żyje; sieć o innej \
                   nazwie i tym samym `chain_id` dzieli klucz. `CallFlow::sweep_data_keys` \
                   przekazuje zamiatanie zbiorowi portów; zegary silników i hosta S3 to \
                   przyszła praca (X-23, X-39, X-42).",
        level: 1,
        decisions: &["X-6"],
        places: &[
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "the_lifetime_is_24_hours",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_key_put_is_returned_within_24_hours_and_not_after",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_key_expires_when_the_wall_time_moves_24_hours_and_the_monotonic_time_stands_still",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_key_expires_when_the_monotonic_time_moves_24_hours_and_the_wall_time_stands_still",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "setting_the_wall_time_back_does_not_lengthen_a_key_s_life",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "an_expired_key_is_removed_and_wiped_on_access",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_put_removes_the_keys_that_expired",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_sweep_wipes_the_keys_that_expired_without_any_access",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_new_call_sweeps_the_keys_that_expired",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "keys_of_two_buckets_or_epochs_do_not_mix",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_key_put_on_one_network_is_not_read_on_another",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_call_without_a_network_puts_and_reads_no_key",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_key_put_again_wipes_the_old_one_and_starts_its_time_anew",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "the_keys_outlive_the_calls_of_one_port_set",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "another_port_set_does_not_see_the_keys",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_query_reads_the_keys_a_command_put",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "the_ports_of_an_ended_call_refuse_the_keys_and_the_set_keeps_them",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "dropping_the_port_set_wipes_the_keys_even_while_a_call_port_survives",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "dropping_the_store_wipes_every_key",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "the_closure_of_a_key_that_expires_meanwhile_still_holds_it_and_the_wipe_follows",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_key_shows_no_bytes_in_debug",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_key_is_a_box_so_a_move_copies_a_pointer_and_not_the_bytes",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "epoch_0_has_no_key",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/data_keys.rs",
                name: "a_router_finds_no_key_nobody_put",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/data_keys.rs",
                name: "epoch_0_has_no_key",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/data_keys.rs",
                name: "a_call_that_reaches_no_network_reads_no_key",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/data_keys.rs",
                name: "the_ports_of_an_ended_call_refuse_to_read_a_key",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/data_keys.rs",
                name: "the_ports_of_a_dropped_port_set_refuse_to_read_a_key",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys.rs",
                name: "a_network_of_another_name_on_the_same_chain_shares_the_key",
            },
            Place::Test {
                file: "framework/x-flow/tests/data_keys.rs",
                name: "the_flow_sweeps_the_data_keys_of_its_port_set",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/data_keys_open.rs",
                name: "a_call_opens_a_bucket_and_the_keys_are_held_for_queries_too",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/data_keys_open.rs",
                name: "a_key_without_a_matching_key_check_stores_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/data_keys_open.rs",
                name: "a_host_that_installed_no_key_check_opens_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/data_keys_open.rs",
                name: "a_call_without_a_network_or_after_its_end_opens_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/data_keys_open.rs",
                name: "a_bucket_that_cannot_be_opened_is_refused_with_the_code_that_says_why",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/data_keys_open.rs",
                name: "a_rotation_between_the_two_reads_is_read_again",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/data_keys_open.rs",
                name: "a_pair_that_still_disagrees_puts_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/data_keys_open.rs",
                name: "an_opening_on_a_call_of_another_chain_reads_nothing_and_puts_nothing",
            },
            Place::Test {
                file: "framework/x-ports/src/data_keys/opening.rs",
                name: "records_off_their_shape_are_a_node_answer_unreadable",
            },
            Place::Script {
                file: "framework/x-ports/src/data_keys.rs",
                text: "compile_fail,E0616",
            },
            Place::Script {
                file: "framework/x-ports/src/data_keys.rs",
                text: "compile_fail,E0061",
            },
            Place::Script {
                file: "framework/x-ports/src/data_keys.rs",
                text: "compile_fail,E0624",
            },
            Place::Script {
                file: "framework/x-ports/src/data_keys.rs",
                text: "compile_fail,E0599",
            },
            Place::Script {
                file: "framework/x-ports/src/data_keys.rs",
                text: "compile_fail,E0277",
            },
            Place::Script {
                file: "bin/check-all.sh",
                text: "framework/x-ports chain data_keys signers",
            },
        ],
    },
    ListedTest {
        number: 24,
        sentence: "Port plików (X-34): zestaw zgodności plików przechodzi każda implementacja, \
                   systemowa na prawdziwym katalogu i zastępcza w pamięci, a odrzuca port, który \
                   ucina ostatni kawałek odczytu, daje kawałki krótsze niż pełne albo większe od \
                   granicy, czyta brakujący plik jako pusty, trzyma cały zapis w pamięci, pisze \
                   w miejscu celu albo odsuwa stary cel, zostawia plik tymczasowy, ignoruje \
                   przerwanie wywołania także w czekaniu na kawałek albo nie zgłasza skutku \
                   `file_written`; plik pusty i duży (8 MiB) wracają co do bajtu w kawałkach po \
                   64 KiB (ostatni może być krótszy), a zapis dociera do magazynu w miarę \
                   pobierania kawałków; \
                   zapis jest wszystko albo nic: do końca cel jest taki, jaki był (stary z \
                   dawnym rozmiarem, nowy nieobecny), a nieudany, przerwany albo porzucony \
                   zostawia go takim i bez pliku tymczasowego; plik niepełny (tymczasowy zapisu \
                   i część tworzona przez `write_from` od dowolnego przesunięcia) ma od chwili \
                   powstania prawa 0600, niezależnie od celu i od umask; część istniejąca z \
                   innymi prawami dostaje 0600, gdy `write_from` otwiera ją do cięcia albo \
                   dopisania, przed pierwszym bajtem; plik pełny ma prawa zwykłego pliku, który \
                   zastępuje (ustawione przed zmianą nazwy), albo 0600, gdy niczego nie \
                   zastępuje (także dowiązania); ścieżka jest taka, jak podana (`..`, ścieżka \
                   względna, `*` i `~` jako część nazwy, nazwa 255 bajtów), \
                   dowiązanie przy odczycie jest śledzone, a przy zapisie zastępowane, FIFO nie \
                   blokuje odczytu, a cel inny niż zwykły plik albo tylko do odczytu jest \
                   odmową; odczyt od przesunięcia jest końcem pełnego odczytu w pełnych \
                   kawałkach od przesunięcia, przesunięcie za końcem to odmowa \
                   `file_offset_invalid`, a dowiązanie odczyt śledzi; `stat` nie rozwiązuje \
                   dowiązań (rodzaj „inne”, także dla dowiązania do niczego), podaje rodzaj, \
                   rozmiar pliku i czas zmiany, który przy ponownym zapisie rośnie; lista jest \
                   posortowana bajtowo po nazwie, nie schodzi w głąb i daje dla każdego wpisu \
                   to, co `stat`; FIFO jest odmową także w odczycie od przesunięcia i jako plik \
                   częściowy, a dowiązanie jako plik częściowy nie jest przepisywane; \
                   `write_from` ucina plik częściowy do przesunięcia i dopisuje kawałki, każdy \
                   zapisany przed prośbą o następny, a przesunięcie za końcem to odmowa przed \
                   pierwszym kawałkiem; port utrwala zapis (`fsync`) co najwyżej co 8 MiB, po \
                   cięciu i na końcu wywołania, także nieudanego, a nie po każdym kawałku (kawałek \
                   przekraczający granicę jest dzielony na niej), co system liczy przez \
                   magazyn zapisów (`PartStore`, `SYNC_EVERY_BYTES`); cel tylko do odczytu jest \
                   odmową `file_access_denied` przed pierwszym bajtem; nieudane utrwalenie \
                   cięcia nadal zgłasza zmieniony plik; część prywatnego celu nie \
                   jest czytelna dla innych od chwili powstania, a cel po `promote` ma prawa \
                   starego celu albo 0600; plik z drugim twardym dowiązaniem albo dowiązanie \
                   symboliczne jako plik częściowy to `file_not_regular`; zapis porzucony w \
                   trakcie \
                   otwarcia albo zapisu kawałka zgłasza największy rozmiar, jaki plik może mieć, \
                   a następny `write_from` i `promote` na tym pliku, jakkolwiek zapisaną jego \
                   ścieżką, czekają na zapis w toku (blokada po urządzeniu i i-węźle); \
                   `promote` otwiera plik częściowy bez śledzenia dowiązań, sprawdza jego \
                   rodzaj na uchwycie, utrwala go i dopiero zmienia nazwę, więc cel jest tym \
                   samym plikiem (i-węzłem) co część; cel o nazwie jak część, w dowolnej \
                   wielkości liter, jest odmową; `write_from` i `promote` przyjmują tylko `<cel>.x-part` w katalogu \
                   celu, nigdy sam cel ani plik innego celu, innego katalogu czy z inną \
                   końcówką (`file_path_invalid`, bez prośby o kawałek); `promote` zmienia nazwę \
                   pliku częściowego na cel atomowo: cel jest stary albo nowy w całości w \
                   każdej chwili, której przygląda się obserwator, a plik częściowy znika; oba \
                   zgłaszają `file_written` (`write_from` ze ścieżką pliku częściowego i jego \
                   rozmiarem także po przerwanym zapisie, `promote` ze ścieżką celu), a zestaw \
                   odrzuca port, który przesuwa odczyt o pełne kawałki pliku zamiast od \
                   przesunięcia, przyjmuje przesunięcie za końcem, sortuje bez względu na wielkość \
                   liter, schodzi w głąb, nie podaje rozmiaru ani czasu, rozwiązuje dowiązania, \
                   nie ucina, trzyma kawałki w pamięci, dopełnia lukę zerami, przyjmuje każdą \
                   ścieżkę, kopiuje cel w miejscu, zostawia plik częściowy albo nie zgłasza \
                   skutku; port wywołania kończy się z wywołaniem (`call_ended`, `cancelled`) \
                   i zgłasza skutek do wywołania; host bez portu (przeglądarka do XS3 1b, O-9) \
                   daje w jego miejscu odmowę `port_unavailable` z nazwą portu i hosta, zanim \
                   cokolwiek zostanie pobrane lub zapisane (ta odmowa nie przechodzi zestawu: \
                   nic nie przechowuje, więc ma wyjątek od R-13 i własny test). \
                   Usunięcie (`remove`) zabiera zwykły plik albo samo dowiązanie, bez tego, na \
                   co wskazuje, zgłasza `file_removed` (a nie zapis pliku bez bajtów), odmawia \
                   katalogu `file_not_regular`, brakującej ścieżki `file_not_found`, a ścieżki \
                   pustej albo z NUL `file_path_invalid`, nic przy tym nie zmieniając ani nie \
                   zgłaszając, a wywołanie przerwane przed nim nie usuwa niczego; zestaw \
                   odrzuca port, który zostawia pusty plik, nie zgłasza skutku, przyjmuje \
                   brakującą ścieżkę albo katalog, albo nie patrzy na przerwanie. \
                   Zapis i `promote` na dowiązanie zastępują samo dowiązanie plikiem zwykłym z \
                   nowymi bajtami, a plik, na który wskazywało, zachowuje swoje bajty (nigdy \
                   zapis przez dowiązanie); dowiązanie w miejscu pliku częściowego to \
                   `file_not_regular` dla `write_from` i `promote`, bez kawałka i bez skutku.",
        level: 2,
        decisions: &["X-34", "X-18"],
        places: &[
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_files_conform",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_files_conform_under_an_open_umask",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_substitute_files_conform",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "a_files_port_that_breaks_a_promise_fails_the_suite",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/files.rs",
                name: "the_refusal_refuses_every_call_before_asking_for_anything",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/files.rs",
                name: "a_call_writes_and_reads_a_file_and_reports_its_effect_to_the_call",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/files.rs",
                name: "a_stream_and_a_port_of_an_ended_call_are_call_ended",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/files.rs",
                name: "a_read_of_a_cancelled_call_ends_with_cancelled",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/files.rs",
                name: "a_call_removes_a_file_and_reports_its_effect_and_a_cancelled_or_ended_call_does_not",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/files.rs",
                name: "a_write_of_a_cancelled_call_changes_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/files.rs",
                name: "a_call_reads_from_an_offset_stats_lists_and_resumes_a_part_file",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/files.rs",
                name: "the_ranges_and_the_part_calls_of_an_ended_or_cancelled_call_change_nothing",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_relative_path_with_dot_dot_is_taken_as_given",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_star_and_a_tilde_are_part_of_the_name",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_directory_is_no_file_to_read_or_to_replace",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_into_a_missing_directory_is_file_not_found_and_creates_nothing",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_read_follows_a_link",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_replaces_a_link_and_never_writes_through_it",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_replaced_file_keeps_its_permissions",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_file_the_system_refuses_is_file_access_denied",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_into_a_directory_the_system_refuses_is_file_access_denied",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_that_is_dropped_leaves_no_temporary",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "the_temporary_of_a_private_target_is_never_readable_by_others",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_promotion_gives_the_part_its_final_mode_before_the_rename",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "the_temporary_of_a_write_is_made_owner_only",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_fifo_is_no_file_to_read_and_the_read_does_not_wait_for_a_writer",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_target_that_is_a_fifo_is_not_replaced",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_read_only_target_is_file_access_denied_and_stays",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_path_the_file_system_cannot_take_is_file_path_invalid",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_name_of_255_bytes_is_written",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_socket_is_no_file_to_read_or_to_replace",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_dropped_after_any_poll_is_the_old_target_or_the_whole_new_one",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_fifo_is_refused_by_a_read_from_an_offset_and_as_a_part_file",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_link_as_the_part_file_is_refused_and_not_written_through",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_read_from_an_offset_follows_a_link",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_list_gives_a_link_as_other_and_refuses_a_name_that_is_no_utf8",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_promotion_over_a_read_only_target_is_file_access_denied_and_both_stay",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_from_syncs_every_8_mib_and_at_the_end_not_every_chunk",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_promote_syncs_the_part_and_only_then_renames_it",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_promotion_gives_the_target_the_very_file_of_the_part",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "the_part_of_a_private_target_is_never_readable_by_others",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_hard_link_as_the_part_file_is_refused_and_the_other_file_is_not_written",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_link_that_appears_before_the_open_is_file_not_regular",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_from_dropped_while_it_opens_reports_a_part_it_may_have_made",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_from_dropped_with_a_store_in_flight_reports_the_most_the_part_may_hold",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_new_write_from_or_a_promote_waits_for_a_store_in_flight",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_cut_whose_sync_fails_still_reports_the_part_it_changed",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_write_from_for_a_read_only_target_is_file_access_denied_before_a_byte",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_chunk_that_crosses_the_bound_is_split_so_a_sync_comes_at_exactly_8_mib",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "two_spellings_of_one_part_share_the_lock_of_a_store_in_flight",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/files.rs",
                name: "a_directory_or_a_fifo_as_the_part_is_not_promoted",
            },
        ],
    },
    ListedTest {
        number: 25,
        sentence: "Port połączenia dwukierunkowego (X-36): zestaw zgodności połączenia przechodzi \
                   implementacja systemowa, na prawdziwym serwerze HTTP/2 przez TLS 1.3 \
                   z przypiętym certyfikatem (MS-44, XS-43), i zastępcza w pamięci, oba pod \
                   jedną osłoną portu wywołania (port hosta oddaje surowe połówki, a osłonę \
                   daje tylko `bind_answer`), a odrzuca port, który kończy czytelnika, gdy skończyło \
                   się wysyłanie, zamienia kolejność kawałków, gubi ostatni kawałek odczytu albo \
                   zapisu przed zamknięciem, skleja kawałki ponad granicę 64 KiB, czyta \
                   z wyprzedzeniem bez granicy, zamienia odmowę serwera na błąd albo gubi jej \
                   nagłówki, ignoruje przerwanie wywołania, bezczynność albo \
                   przypięcie, przyjmuje bajty bez granicy, nie zamyka porzuconego połączenia, \
                   myli brak połączenia z przekroczeniem czasu, gubi nagłówki otwarcia, nie \
                   zgłasza skutku `connection_opened`, zgłasza go dwa razy albo zgłasza go \
                   przy odmowie serwera; bajty idą w obie strony po kolei, także 8 MiB naraz, \
                   w kawałkach od 1 do 64 KiB (kawałek pusty i ponad granicę to odmowa, nic nie \
                   wychodzi); zamknięcie nadawcy, porzucenie połączenia, zamknięcie przez serwer \
                   i jego zerwanie kończą oba kierunki (`None` po zamknięciu, `connection_broken` \
                   po zerwaniu), a serwer widzi zamknięcie; wszystko, co serwer wysłał przed \
                   zamknięciem (koniec strumienia i reset bez błędu jak w bramie), dochodzi do \
                   czytelnika, także gdy wysłanie po zamknięciu kończy się `connection_closed` \
                   i nadawca jest porzucony, a `close` po zamknięciu przez serwer kończy całe \
                   połączenie i się udaje; odpowiedź ucięta resetem bez błędu przed końcem \
                   strumienia to `connection_broken`, tak samo reset z błędem po obu stronach; \
                   bajty wysłane tuż przed zamknięciem dochodzą do serwera; przerwanie wywołania \
                   zamyka połączenie po obu stronach także w czekaniu na bajty, na miejsce \
                   w nadawcy i na otwarcie, a serwer widzi reset ciała żądania, nie jego czysty \
                   koniec; nadawca czeka na serwer, który nie czyta, i kończy się \
                   `connection_idle` w czasie do około dwóch limitów, a serwer czeka na \
                   czytelnika, który nie czyta, więc żadna strona nie trzyma bez granicy (nadawca \
                   do 512 KiB, serwer do 1 MiB); połączenie bez bajtu w żadną stronę kończy się \
                   `connection_idle` w czasie do około dwóch limitów, a bajt przedłuża je; brak \
                   połączenia, przekroczony czas łączenia i czas odpowiedzi (liczony od końca \
                   uzgadniania, 35 s, ponad 30 s z MS-21) i inny certyfikat niż przypięty mają \
                   każdy swój kod, a odpowiedź inna niż 200 to dane (status, nagłówki \
                   z `retry-after` i najwyżej 1 KiB treści) bez skutku; serwer z przypiętym \
                   certyfikatem i innym kluczem, tylko z TLS 1.2 albo bez `h2` jest odrzucany \
                   przed wysłaniem czegokolwiek, a port negocjuje TLS 1.3 i `h2` i otwiera \
                   metodą POST; zły adres (nie `https://`, host, także liczba udająca host, port, \
                   użytkownik, zapytanie), zły nagłówek (wartość do 21 848 znaków) albo pusty \
                   certyfikat to `connection_request_invalid` przed wysłaniem; połączenie \
                   zmieniające zgłasza `connection_opened` dokładnie raz, gdy kanał jest \
                   zestawiony i żądanie mogło dojść do serwera (także gdy odpowiedź nie przyszła \
                   albo wywołanie przerwano), a czytające, odmówione i nieudane przed kanałem nie \
                   zgłaszają nic, bo port czytający nie ma kontekstu wywołania; port wywołania \
                   kończy się z wywołaniem (`call_ended`, `cancelled`) i zgłasza skutek do \
                   wywołania; host bez portu (przeglądarka do XS3 1b) daje w jego miejscu odmowę \
                   `port_unavailable` z nazwą portu i hosta, zanim cokolwiek zostanie wysłane \
                   (ta odmowa nie przechodzi zestawu: nic nie przechowuje, więc ma wyjątek od \
                   R-13 i własny test); limity połączenia ustawia host w jednym miejscu obok \
                   limitów sieci (łączenie, odpowiedź, bezczynność 300 s, keepalive HTTP/2 co \
                   30 s z limitem 15 s, który zrywa połączenie z martwą ścieżką), a zastępca jest drugą stroną, którą prowadzi test, \
                   i nie rośnie bez granicy.",
        level: 2,
        decisions: &["X-36", "X-18"],
        places: &[
            Place::Test {
                file: "ports/x-ports-system/tests/conformance.rs",
                name: "the_system_connection_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_substitute_connection_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "a_connection_port_that_breaks_a_promise_fails_the_suite",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/connection.rs",
                name: "the_refusal_refuses_every_call_before_anything_is_sent",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/connection.rs",
                name: "a_call_opens_connections_and_the_changing_one_reports_its_effect_to_the_call",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/connection.rs",
                name: "a_connection_and_a_port_of_an_ended_call_are_call_ended",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/connection.rs",
                name: "a_connection_of_a_cancelled_call_ends_with_cancelled",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/connection.rs",
                name: "a_request_is_checked_before_it_goes_anywhere",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/connection.rs",
                name: "a_test_plays_the_server_through_its_peer",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/connection.rs",
                name: "the_servers_last_bytes_reach_a_client_that_sent_after_the_close_and_dropped_its_sender",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/connection.rs",
                name: "a_close_after_the_server_ended_its_side_ends_the_connection_and_succeeds",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "the_limits_of_the_connection_follow_those_of_the_network",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "a_request_that_is_no_https_address_never_reaches_the_network",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "the_pinned_certificate_is_the_whole_check_of_the_server",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "the_pinned_certificate_presented_with_another_key_is_refused",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "a_server_that_speaks_tls_1_2_only_is_refused",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "a_server_that_offers_no_h2_is_refused",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "the_port_negotiates_tls_1_3_and_h2",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "keepalive_breaks_a_connection_whose_path_stopped_answering",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/connection.rs",
                name: "a_close_waits_three_seconds_in_all_even_for_a_window_that_stays_shut",
            },
        ],
    },
    ListedTest {
        number: 26,
        sentence: "Strumienie (X-33), na routerze testowym frameworka: strumień daje elementy po \
                   kolei, a potem jedną odpowiedź albo jeden błąd, który po elementach zostawia \
                   je i niesie skutki portów do tej chwili; przerwanie w środku nie porzuca \
                   producenta w czekaniu, więc port kończy go kodem `cancelled`, skutki \
                   zostają, a przepływ od przerwania nie oddaje hostowi elementów; strumień bez \
                   końca kończy się tylko przerwaniem albo błędem; strumień ze zmianą ma plan, \
                   zgodę i skrót planu, a bez zgody nic nie zapisuje, strumień do odczytu nikogo \
                   nie pyta; `call` na strumieniu i `call_stream` na zapytaniu to `wrong_kind`; \
                   przykład strumienia daje swoje elementy i swój koniec (odpowiedź, błąd bez \
                   skutków albo brak końca: wtedy przerwanie po ostatnim elemencie), w każdym \
                   z sześciu routerów, w silniku przeglądarki i Fluttera (wiadomości `item` przed \
                   `result` albo `error`, w obu hostach te same, natywnie i jako WASM), \
                   w terminalu (element w wierszu na standardowym wyjściu, `-o json` jeden obiekt \
                   w wierszu, odpowiedź albo błąd jako ostatni wiersz, `-o name` i `-o csv` tylko \
                   dla odpowiedzi) i w sprawdzarce, która odrzuca plik strumienia bez `Request`, \
                   `Item`, `Response` albo `Error` i strumień z planem na portach do odczytu, \
                   a bez planu na portach poleceń.",
        level: 1,
        decisions: &["X-33", "X-7", "X-14", "X-23", "X-5"],
        places: &[
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_stream_gives_its_items_in_order_and_then_its_answer",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "an_error_after_items_keeps_the_items",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "the_error_that_ends_a_stream_carries_the_effects_so_far",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_cancel_in_the_middle_ends_with_cancelled_and_keeps_the_items_and_the_effects",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "after_a_cancel_the_flow_hands_over_no_more_items",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_stream_without_an_end_ends_by_cancellation",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_stream_that_changes_shows_its_plan_and_runs_once_the_person_consents",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_stream_that_changes_writes_nothing_without_consent",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_stream_that_reads_asks_nobody",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_stream_is_not_a_query_or_a_command_and_the_reverse",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "every_example_of_the_test_router_gives_its_items_and_its_end",
            },
            Place::Scenario {
                file: "framework/x-engine/tests/protocol.rs",
                name: "the_items_of_a_stream_come_as_item_replies_before_its_result",
            },
            Place::Scenario {
                file: "framework/x-engine/tests/protocol.rs",
                name: "an_item_reply_is_strict_and_its_id_is_a_safe_integer",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/engine.rs",
                name: "every_example_gives_its_items_and_its_end_through_the_engine",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/engine.rs",
                name: "every_example_gives_its_items_and_its_end_through_the_engine",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/shapes.rs",
                name: "both_hosts_give_the_same_item_messages_of_a_stream_before_its_reply",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/streams.rs",
                name: "each_item_is_a_line_and_the_answer_is_the_last_one",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/streams.rs",
                name: "in_json_each_line_is_one_compact_object",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/streams.rs",
                name: "an_error_after_items_is_the_last_line_and_the_items_stay",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/streams.rs",
                name: "ctrl_c_in_the_middle_of_a_stream_ends_it_with_cancelled_and_keeps_the_lines",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_cancel_while_the_producer_waits_in_a_port_does_not_drop_it",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_plan_that_changed_after_the_person_saw_it_opens_no_stream_and_writes_nothing",
            },
            Place::Scenario {
                file: "framework/x-flow/tests/streams.rs",
                name: "a_command_is_no_stream",
            },
            Place::Test {
                file: "framework/x-flow/src/flow.rs",
                name: "a_followed_stream_that_is_not_mounted_is_reported_with_its_code",
            },
            Place::Test {
                file: "framework/x-flow/src/flow.rs",
                name: "a_followed_stream_that_changes_is_reported_with_its_code",
            },
            Place::Test {
                file: "framework/x-flow/src/flow.rs",
                name: "a_host_that_checks_its_mounts_stops_at_the_start",
            },
            Place::Test {
                file: "framework/x-flow/src/examples.rs",
                name: "missing_extra_and_reordered_items_differ",
            },
            Place::Test {
                file: "framework/x-flow/src/examples.rs",
                name: "an_error_that_differs_only_in_its_effects_passes_and_in_anything_else_differs",
            },
            Place::Test {
                file: "framework/x-flow/src/examples.rs",
                name: "a_stream_without_an_end_must_give_its_items_and_end_cancelled",
            },
            Place::Scenario {
                file: "framework/x-engine/tests/protocol.rs",
                name: "a_cancel_inside_the_first_item_of_a_stream_that_waits_at_no_port_stops_the_items",
            },
            Place::Test {
                file: "hosts/x-host-browser/tests/js_callback.rs",
                name: "the_function_gets_the_items_in_order_before_the_promise_resolves",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/streams.rs",
                name: "name_and_csv_apply_to_the_answer_only_and_no_item_is_printed",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/show.rs",
                name: "a_line_break_inside_a_text_field_stays_on_the_items_line",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r14_refuses_a_release_with_test_crates_and_the_localnet_keys",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r23_refuses_a_stream_file_without_its_types_and_with_the_wrong_ports",
            },
        ],
    },
    ListedTest {
        number: 27,
        sentence: "Tabela `keys` sieci (X-10): opis sieci ze `sealing_key` innym niż 32 bajty \
                   szesnastkowo, z `public_key` innym niż skompresowany klucz secp256k1 \
                   (33 bajty, 02 albo 03, x poniżej p i punkt krzywej według CR-4; każde \
                   wejście klucza sprawdza to samo według wektorów SDK), z adresem `url`, \
                   który nie jest adresem http, z tabelą bez \
                   jednego pola i z adresem poza tym komputerem w sieci rodzaju `local` jest \
                   odrzucany w całości, w sieci każdego rodzaju; klucze pisane wielkimi \
                   literami są zapisywane małymi. Terminal czyta tablicę `[[key_service]]` \
                   i daje jej tabelę `keys` sieci, którą nazywa, także wbudowanej `localnet`, \
                   a odmawia pliku z siecią nieznaną, z drugą tablicą dla jednej sieci, \
                   z siecią, która ma już `keys`, i z tablicą bez pola; `x network list` \
                   pokazuje adres usługi kluczy każdej sieci, nigdy klucz, a silnik \
                   przeglądarki i Fluttera niesie `keys` opisu sieci, sprawdza go w całości \
                   i odrzuca `null` zamiast pominięcia pola. Pole `tls_roots` (dodatkowe \
                   korzenie TLS): `Network::check` odrzuca pusty tekst, tekst spoza PEM \
                   i blok, który nie jest certyfikatem przyjmowanym przez webpki jako kotwica \
                   zaufania, także blok innego rodzaju (klucz prywatny, CRL), tekst poza \
                   blokami i blok uszkodzony w dowolnym miejscu; odciski SHA-256 wszystkich \
                   korzeni i ich ograniczenia nazw liczy ta sama funkcja, którą pokazuje \
                   `x network list` (nigdy certyfikatów), a jedno czytanie tekstu PEM (linie \
                   bez spacji i tabulatorów na brzegach, LF albo CR LF, samotny CR odrzucony, \
                   w bloku tylko base64, koniec dokładnie `-----END CERTIFICATE-----`) decyduje \
                   o tym, co sprawdza `check`, co pokazuje lista i czemu ufa port; `check` \
                   czyta też ograniczenia nazw w gramatyce webpki, więc lista nigdy nie zawodzi \
                   na sprawdzonej sieci; domyślny tekst `x network list` ma wiersz na korzeń; \
                   terminal czyta pole z `networks.toml`; \
                   port sieci ufa korzeniom sieci wywołania obok wszystkich korzeni webpki \
                   (nie korzeniom innej sieci, także gdy paczki zaczynają się tym samym \
                   certyfikatem, ani wywołaniu bez pola), w odczycie i w poleceniu, sprawdza \
                   nazwę hosta, egzekwuje ograniczenia nazw CA osobno dla każdego typu nazwy, \
                   nazywa odrzucony certyfikat i nie ponawia go (inny błąd połączenia ponawia), \
                   oferuje ALPN `h2` i `http/1.1` jak klient bez korzeni, a polecenie, którego \
                   klienta nie zbudowano, nie zgłasza `command_sent`; wywołania portu łańcucha \
                   i usługi kluczy niosą korzenie swojej sieci; silnik przeglądarki odrzuca \
                   opis sieci z `tls_roots` kodem `tls_roots_unsupported`, każdą sieć tablicy, a port sieci \
                   przeglądarki odrzuca tym kodem wywołanie, które niesie `tls_roots`.",
        level: 1,
        decisions: &["X-10"],
        places: &[
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "a_half_table_of_keys_is_refused",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "a_sealing_key_that_is_not_32_bytes_of_hex_is_refused",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "a_public_key_that_is_not_a_compressed_secp256k1_key_is_refused",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "a_local_network_has_a_key_service_on_this_computer_only",
            },
            Place::Test {
                file: "framework/x-core/src/key.rs",
                name: "a_public_key_is_a_point_of_the_curve_as_the_vectors_of_the_sdk_say",
            },
            Place::Test {
                file: "framework/x-core/src/key.rs",
                name: "a_key_of_the_right_form_is_refused_when_x_gives_no_point",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "the_terminal_refuses_a_key_service_key_that_is_no_point_of_the_curve",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "the_url_of_the_key_service_is_an_http_address",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "hex_is_taken_in_either_case_and_kept_in_lower_case",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "keys_are_left_out_never_null",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/networks.rs",
                name: "a_key_service_gives_a_network_of_the_file_its_keys",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/networks.rs",
                name: "keys_in_the_network_table_itself_are_read_and_checked",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/networks.rs",
                name: "the_hex_of_a_key_service_is_kept_in_lower_case",
            },
            Place::Test {
                file: "framework/x-engine/src/networks.rs",
                name: "keys_are_left_out_and_never_null",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/networks.rs",
                name: "a_key_service_gives_the_built_in_localnet_its_keys",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/networks.rs",
                name: "a_key_service_that_breaks_a_rule_refuses_the_file",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/program_commands.rs",
                name: "the_list_of_networks_names_the_key_service_of_each",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "the_terminal_reads_a_key_service_for_the_localnet",
            },
            Place::Test {
                file: "framework/x-engine/src/networks.rs",
                name: "the_keys_of_a_network_are_carried_and_checked_whole",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "tls_roots_of_certificates_are_accepted_in_a_network_of_any_kind",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "tls_roots_that_are_no_certificates_are_refused",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "the_fingerprints_of_tls_roots_are_sha256_of_the_der_in_lower_case_hex",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "tls_roots_are_left_out_never_null",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/networks.rs",
                name: "tls_roots_of_the_network_table_are_read_as_a_multi_line_string_and_checked",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/program_commands.rs",
                name: "the_list_of_networks_shows_tls_roots_with_their_name_constraints_never_the_certificates",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "the_terminal_lists_the_fingerprints_of_the_tls_roots_of_a_network",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_call_with_the_roots_of_its_network_trusts_a_server_of_that_ca",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_server_of_a_ca_is_trusted_by_the_calls_with_its_roots_and_by_no_other_call",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_server_outside_the_name_constraints_of_the_ca_is_not_trusted",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_server_inside_the_name_constraints_of_the_ca_is_trusted",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "the_tls_roots_of_the_network_go_with_every_call_to_its_node",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "the_tls_roots_of_the_network_go_with_every_call_to_its_key_service",
            },
            Place::Test {
                file: "framework/x-engine/src/networks.rs",
                name: "the_tls_roots_of_a_network_are_carried_and_checked_whole",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/engine.rs",
                name: "a_network_with_tls_roots_is_refused_at_the_start",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "tls_roots_are_certificates_only_and_nothing_is_dropped_in_silence",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "every_root_of_a_bundle_has_its_fingerprint_in_the_order_of_the_text",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_root_without_name_constraints_has_none",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "the_name_constraints_of_a_root_are_listed_by_type_and_value",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_root_with_only_excluded_subtrees_has_no_permitted_ones",
            },
            Place::Test {
                file: "ports/x-ports-system/src/network.rs",
                name: "the_store_holds_every_webpki_root_and_each_extra_root",
            },
            Place::Test {
                file: "ports/x-ports-system/src/network.rs",
                name: "roots_that_are_no_certificate_make_no_store",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "the_host_name_of_the_certificate_is_still_checked",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_root_that_excludes_all_dns_names_refuses_a_dns_server_although_it_permits_only_an_address",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "rfc_5280_a_root_that_permits_only_an_address_does_not_restrict_dns_names",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_bundle_of_two_cas_trusts_the_servers_of_both_by_a_read_and_by_a_command",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_network_whose_bundle_shares_the_first_certificate_does_not_trust_the_second_ca_of_another",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_certificate_the_client_does_not_trust_is_named_as_such_and_not_tried_again",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_command_whose_client_cannot_be_built_reports_no_command_sent",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/tls_roots.rs",
                name: "a_read_that_carries_tls_roots_is_refused_and_not_sent",
            },
            Place::Test {
                file: "ports/x-ports-browser/tests/tls_roots.rs",
                name: "a_command_that_carries_tls_roots_is_refused_and_reports_no_command_sent",
            },
            Place::Test {
                file: "hosts/x-host-browser/tests/constructor.rs",
                name: "the_constructor_refuses_a_network_with_tls_roots_wherever_it_is",
            },
            Place::Test {
                file: "hosts/x-host-browser/tests/constructor.rs",
                name: "the_constructor_takes_the_same_networks_without_tls_roots",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "the_fingerprint_is_the_sha256_in_lower_case_hex",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "an_end_line_with_trailing_text_does_not_close_a_block",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_lone_carriage_return_is_refused_wherever_it_is",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_begin_line_with_trailing_text_does_not_open_a_block",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "base64_is_canonical_in_padding_and_in_the_bits_after_the_data",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_bad_base64_block_is_named_by_its_line_and_never_by_an_offset_into_the_body",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "two_files_glued_without_a_final_newline_are_refused",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "indented_pem_is_read_as_it_is_checked_listed_and_trusted",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_line_that_starts_a_marker_inside_a_block_is_refused",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_line_of_a_block_holds_only_base64_characters_and_padding",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "outside_the_blocks_only_blank_lines_are_allowed_and_a_vertical_tab_is_no_blank",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "one_block_is_one_certificate_never_two_in_one_body",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_name_is_read_by_the_exact_tag_of_its_type_as_webpki_reads_it",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "permitted_then_excluded_each_at_most_once_and_nothing_after_them",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_subtree_is_one_sequence_of_one_name_without_minimum_or_maximum",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "lengths_are_minimal_definite_and_below_the_limit_of_webpki",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_length_of_webpkis_limit_or_more_is_refused",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "an_element_longer_than_its_input_is_refused_never_a_panic",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "an_address_is_exactly_eight_or_thirty_two_bytes",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "a_mask_that_is_no_prefix_is_refused_and_a_prefix_is_shown_as_one",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "text_of_a_name_is_printable_ascii_and_nothing_else",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "the_extension_as_webpki_hands_it_over_is_the_contents_without_a_header",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "the_reader_agrees_with_the_header_parser_of_asn1_rs",
            },
            Place::Test {
                file: "framework/x-core/src/tls_roots.rs",
                name: "an_indefinite_length_is_refused_in_a_list_and_in_a_subtree",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "a_root_whose_name_constraints_cannot_be_read_is_refused_by_check",
            },
            Place::Test {
                file: "framework/x-core/src/network.rs",
                name: "a_checked_network_always_lists_its_roots",
            },
            Place::Test {
                file: "ports/x-ports-system/src/network.rs",
                name: "the_port_trusts_exactly_the_roots_the_network_lists",
            },
            Place::Test {
                file: "ports/x-ports-system/src/network.rs",
                name: "the_port_refuses_the_texts_that_check_refuses",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_connection_that_is_closed_is_tried_again",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_body_that_broke_off_after_the_status_is_tried_again",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_refused_connection_is_tried_again",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "a_rustls_error_that_is_no_certificate_error_is_tried_again",
            },
            Place::Test {
                file: "ports/x-ports-system/tests/tls_roots.rs",
                name: "the_client_with_roots_offers_the_same_alpn_as_the_client_without",
            },
            Place::Test {
                file: "hosts/x-host-terminal/src/program_commands.rs",
                name: "the_text_of_the_list_shows_each_root_on_a_line_with_its_constraints",
            },
            Place::Test {
                file: "framework/x-engine/src/networks.rs",
                name: "a_network_with_a_wrong_field_is_refused_in_any_position",
            },
            Place::Test {
                file: "framework/x-ports/src/network/failures.rs",
                name: "all_follows_the_order_in_which_the_codes_are_defined",
            },
        ],
    },
    ListedTest {
        number: 28,
        sentence: "Otwarcie kluczy bucketu `custody: owner` (X-12, XV-54) to osobne wywołanie \
                   portu podpisu z własną zamkniętą listą kodów, a podpis odpowiada surowo i nie \
                   widzi `key_check`: jedna funkcja frameworku sprawdza otwarcie, pyta podpis \
                   i sprawdza odpowiedź. Otwarcie, które się nie sprawdza (bez łańcucha, \
                   rekordu albo zawiniętego klucza, z więcej niż 1024 zawiniętymi kluczami, \
                   epoką 0, dwoma rekordami jednej epoki, łączem w epoce 1 (także samą epoką łącza \
                   albo samym łączem) albo w innej epoce \
                   za krótkim, za długim, brakującym, do epoki nie niższej albo bez rekordu), to \
                   `approval_invalid`, zanim ktokolwiek zostanie zapytany, także u podpisu, \
                   który nic nie otwiera. Odpowiedź ma dokładnie te epoki, do których prowadzą \
                   łącza od bieżącej, ani więcej, ani mniej, z tego bucketu, a bucket i łańcuch \
                   kluczy są z otwarcia; inaczej to `answer_unreadable`, także gdy klucza nie \
                   potwierdza `key_check` podany przez wywołującego. Klucz bieżącej epoki, \
                   którego nie potwierdza jego rekord, odrzuca podpis kodem `approval_invalid` \
                   jak skarbiec; klucz innego łańcucha niż bucketu to `key_for_another_chain`; \
                   podpis, który nic nie otwiera (klucze localnetu, plik klucza delegowanego, \
                   host bez klucza), odmawia `key_not_found`. Skarbiec oddaje po zgodzie w \
                   oknie klucz każdej epoki, do której prowadzą łącza, zachowuje swoje kody z \
                   listy otwarcia, a reszta, także kod ze sprawdzenia, które otwarcia nie \
                   dotyczy, to `answer_unreadable`; dwa źródła kluczy terminala (X-27) \
                   przekazują otwarcie skarbcowi samemu. Otwarte klucze wstawia do pamięci \
                   kluczy danych tylko to otwarcie, po `key_check` z `xs3-format`, który hosty \
                   instalują typem routera `s3` (`S3KeyCheck`, `PortSet::with_key_check`): \
                   otwarcie na hoście, który montuje `s3`, nie kończy się `port_unavailable`, \
                   a na przepływie bez niego kończy się; typ potwierdza wektory \
                   `owner-keys-v1` i zgadza się z zastępnikiem zastępczego węzła, a otwarcia \
                   z `opening_negative` (rekordy z łączem do epoki bez rekordu albo z dwoma \
                   rekordami jednej epoki, klucz żadnej epoki) odrzuca `BucketOpening::check` \
                   przed zapytaniem podpisu, który by je otworzył, tak że nic się nie zapisuje; \
                   klucz, którego rekord powstał dla innego łańcucha, nie jest potwierdzony.",
        level: 2,
        decisions: &["X-5", "X-6", "X-12", "X-26", "X-27", "X-48"],
        places: &[
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "the_keys_of_every_epoch_the_links_reach_come_back_from_the_current_down",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "the_answer_holds_exactly_the_epochs_the_links_reach",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "a_key_its_key_check_does_not_confirm_is_refused_with_the_code_of_who_found_it",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "keys_the_caller_s_key_check_does_not_confirm_after_an_answer_are_answer_unreadable",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "a_key_is_confirmed_for_its_own_chain_bucket_and_epoch_only",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "the_chain_of_the_opening_key_must_be_the_chain_of_the_bucket",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "an_answer_that_is_no_opening_of_the_bucket_is_answer_unreadable",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "checked_refuses_an_answer_of_another_chain",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "checked_refuses_an_opening_with_a_self_linked_record",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "an_unscripted_bucket_has_no_key_that_opens",
            },
            Place::Test {
                file: "framework/x-ports/src/signer/bucket_keys.rs",
                name: "the_walk_of_the_links_ends_on_a_record_that_links_to_itself_or_up",
            },
            Place::Test {
                file: "framework/x-ports/src/signer/bucket_keys.rs",
                name: "a_self_linked_record_does_not_check",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "an_opening_that_does_not_check_is_refused_before_any_signer_is_asked",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "a_signer_that_holds_no_key_opens_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/bucket_keys.rs",
                name: "the_codes_of_an_opening_are_a_list_of_the_signer_s_codes_without_repeats",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_substitute_signer_conforms",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/conformance.rs",
                name: "the_vault_s_signer_conforms",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/bucket_keys.rs",
                name: "the_vault_opens_every_epoch_its_links_reach_after_the_person_consents",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/bucket_keys.rs",
                name: "a_refusal_in_the_window_gives_no_key_and_is_window_refused",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/bucket_keys.rs",
                name: "a_wrapped_key_no_vault_key_opens_is_key_not_found",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/bucket_keys.rs",
                name: "a_locked_vault_is_vault_locked",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/bucket_keys.rs",
                name: "no_daemon_on_the_socket_is_daemon_not_running",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/answer.rs",
                name: "an_opening_the_daemon_refuses_with_a_code_off_its_list_is_answer_unreadable",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "the_two_sources_conform_with_a_key_of_the_vault",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "the_two_sources_conform_with_a_key_of_the_other_source",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/two_sources.rs",
                name: "an_opening_of_a_bucket_s_keys_goes_to_the_vault_alone",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/codes.rs",
                name: "every_code_of_an_opening_is_on_the_clients_list",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/codes.rs",
                name: "a_code_of_an_opening_passes_through_one_to_one",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/codes.rs",
                name: "a_code_an_opening_never_ends_with_is_answer_unreadable",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/codes.rs",
                name: "korea_s_cancelled_and_internal_stay_korea_s",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/bucket_keys.rs",
                name: "the_records_and_wrapped_keys_pass_to_the_client_field_for_field",
            },
            Place::Test {
                file: "ports/x-ports-xvault/src/bucket_keys.rs",
                name: "the_client_s_keys_come_as_data_keys_in_their_order",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/format_vectors.rs",
                name: "the_key_of_every_epoch_of_the_vectors_confirms_against_its_check",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/format_vectors.rs",
                name: "the_check_of_an_epoch_confirms_no_other_key_chain_bucket_or_epoch",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/format_vectors.rs",
                name: "a_chain_id_the_format_forbids_confirms_nothing",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/format_vectors.rs",
                name: "the_stand_in_of_the_substitute_computes_the_check_of_the_vectors",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/key_check.rs",
                name: "the_terminals_routers_install_the_key_check_and_the_opening_works",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/key_check.rs",
                name: "a_host_without_the_terminals_routers_has_no_key_check_and_the_opening_is_port_unavailable",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/engine.rs",
                name: "the_browsers_routers_install_the_key_check_and_the_opening_works",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/engine.rs",
                name: "a_flow_without_the_browsers_routers_has_no_key_check_and_the_opening_is_port_unavailable",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/engine.rs",
                name: "the_apps_routers_install_the_key_check_and_the_opening_works",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/format_vectors.rs",
                name: "an_opening_the_vectors_refuse_is_refused_before_the_signer_is_asked",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/format_vectors.rs",
                name: "a_chain_with_the_records_of_a_refused_opening_stores_no_key",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/format_vectors.rs",
                name: "a_key_whose_record_was_made_for_another_chain_is_not_confirmed_by_the_router_s_check",
            },
        ],
    },
    ListedTest {
        number: 29,
        sentence: "Port usługi kluczy (X-39) to port złożony frameworka, zbudowany z portu sieci \
                   wywołania i związany z tablicą `keys` jego sieci (X-10): sieć bez niej kończy \
                   każde z trzech wywołań (wgranie kluczy usługi, wgranie sekretu i prośba o klucz \
                   epoki) kodem `key_service_unknown`, zanim cokolwiek zostanie wysłane. Każda \
                   podpisana odpowiedź jest sprawdzana kluczem `keys.public_key` w domenie swojego \
                   wywołania, zanim cokolwiek z niej zostanie odczytane: zła domena, zły klucz, \
                   zmieniony bit, wysoki `s`, podpis pusty i odpowiedź, która się nie czyta, to \
                   `key_service_signature_invalid`. Odpowiedź o statusie innym niż 200 nie ma \
                   podpisu, więc niczego nie odmawia: to `key_service_unavailable`, także z kodem \
                   usługi w ciele, który trafia tylko do komunikatu. Odmowa usługi, także z \
                   pustymi polami albo z pustym wynikiem, to `key_service_refused` z jej kodem, \
                   ale tylko z pokwitowania o sprawdzonym podpisie. Każde pokwitowanie, także \
                   odmowa, musi nazywać `chain_id` sieci; odmowa kluczy usługi także `service` \
                   wgrania, a pokwitowanie sekretu, odmowa także, wszystkie sześć pól wgrania \
                   (`chain_id`, `service_id`, `name`, `incarnation`, `version`, `content_hash`), \
                   inaczej to `key_service_receipt_mismatch`, jak podpisana odmowa innej sieci, \
                   usługi, sekretu albo wcześniejszego wgrania tego samego sekretu wysłana \
                   ponownie, albo pokwitowanie usługi, która nie znalazła `MsgSetSecret` i \
                   zostawiła pola puste. Pokwitowanie `accepted` kluczy usługi musi mieć też \
                   skrót klucza z delegacji i, gdy wołający zna je, `service_id`. Wgrania są wywołaniami zmieniającymi portu sieci \
                   (`command_sent`), a prośba o klucz epoki czyta; wgranie przerwane przed \
                   wyjściem nic nie wysyła ani nie zgłasza. Fałszywa usługa kluczy zastępczej \
                   sieci odpowiada bajt w bajt jak wektory VK-8 i SDK, czyta `MsgSetSecret` także \
                   w `MsgExec` (SE-14) i przechodzi swój zestaw zgodności.",
        level: 2,
        decisions: &["X-39", "X-10", "X-16"],
        places: &[
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_vk8_vector_replay_gives_the_vector_s_bytes",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "an_epoch_response_of_the_sdk_vector_is_taken_with_its_signature_checked",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_response_with_a_wrong_domain_or_signature_is_key_service_signature_invalid",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_refusal_with_empty_fields_is_accepted_only_after_the_signature_check",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_refusal_with_the_fields_of_the_upload_names_the_service_s_code",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_receipt_with_another_content_hash_is_key_service_receipt_mismatch",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_service_keys_receipt_that_names_another_upload_is_key_service_receipt_mismatch",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_network_without_keys_is_key_service_unknown_and_nothing_is_sent",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_call_without_a_network_and_an_ended_call_are_refused_before_anything_is_sent",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "an_upload_is_a_changing_call_that_reports_its_effect_and_the_epoch_request_reads",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "an_answer_that_is_not_200_is_key_service_unavailable_and_never_a_refusal",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_replayed_signed_refusal_of_another_chain_or_service_is_a_mismatch",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "an_accepted_receipt_names_the_service_id_the_caller_expects",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_signed_receipt_with_an_empty_result_is_a_refusal_and_never_an_acceptance",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/key_service.rs",
                name: "a_cancelled_upload_sends_nothing_and_reports_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_fake_key_service_conforms",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/conformance.rs",
                name: "the_key_service_suite_names_a_service_that_changes_the_vectors_bytes",
            },
        ],
    },
    ListedTest {
        number: 30,
        sentence: "Router `s3` czyta łańcuch, a podpisują `mb`, `rb` i `bucket update`: `ls` daje \
                   buckety organizacji \
                   tożsamości klucza działającego, także tożsamości w jej przestrzeni, z ich \
                   stanami i bez nagrobków, bez flagi tożsamości, \
                   a z URI `xs3://<bucket>[/<prefix>]` obiekty bucketu `owner` ze wszystkich \
                   stron listy serwera, z rozpoznaną ścieżką obiektów odzyskanych (token, który \
                   serwer już dał, to `xs3_answer_invalid`, lista dłuższa niż 1000 stron to \
                   `listing_too_long` z podpowiedzią o prefiksie, bucket `platform` to \
                   `bucket_custody_platform`, a kanał wydania `tunnel_not_available`; \
                   organizacją odpowiedzi jest organizacja tożsamości bucketu, także gdy klucz \
                   jest innej organizacji, a tożsamość czyta się przed listą, więc błąd łańcucha \
                   nie odrzuca gotowej listy), \
                   `bucket show` stan (`new`, `active`, `read_only`, `deleted`, `destroyed`), \
                   lidera, repliki i początek stanu tylko do odczytu, a koniec karencji, czyli \
                   najpóźniejsze `retained_until`, tylko gdy żadna replika nie uczy się ani nie \
                   głosuje (XS-10); `bucket replicas` repliki, a `bucket keys` rekordy epok, \
                   znaczniki zawiniętych kluczy i rozjazd epok bucketu `owner` po ponownym \
                   odczycie, inaczej `bucket_custody_not_owner`. Bucket to `xs3://<bucket>` i tylko ta \
                   postać: goły adres albo ref to `bucket_uri_invalid` z podpowiedzią (lead, \
                   C40); zły albo nieznany adres, ref albo URI z kluczem to \
                   `bucket_address_invalid` (`empty-target`, `bad-name`, `bad-organization`), \
                   `bucket_address_too_long`, `bucket_ref_invalid` (`bad-ref`), \
                   `bucket_uri_invalid` (`bad-scheme`, `bucket-uri-has-key`) albo \
                   `bucket_not_found`, zanim cokolwiek zostanie podpisane. URI obiektu, od kroku \
                   22, odrzuca `object_uri_invalid` (`no-key`, `bad-key`, `bad-query`, \
                   `bad-version`). Powody zgadzają się z wektorami `references-v1` `xs3-format`, \
                   także `repairs`, natywnie i jako WASM. Co żaden łańcuch nie \
                   daje (nazwa bucketu, która nie jest etykietą, ujemny czas albo wysokość, \
                   znacznik inny niż 16 bajtów, `key_check` inny niż 32) to \
                   `node_answer_unreadable`. Każdy przykład daje swoją odpowiedź. \
                   `cp xs3://<bucket>/<key>[?v=<n>] <ścieżka>` pobiera obiekt albo wersję \
                   bucketu `owner` do pliku jako strumień z elementami postępu (bajty zrobione \
                   i razem, co najwyżej jeden na MiB i jeden na końcu); odczyty idą po kolei: \
                   tożsamość, bucket, opieka `owner`, tożsamość bucketu, klucze i sesja, a \
                   kanał dopiero potem, więc wydanie daje `tunnel_not_available` i nic nie \
                   zapisuje. Dokładnie jedna strona jest URI `xs3://` (`cp_sides_invalid`), `-` \
                   to `cp_stdio_not_available`, wysłanie `cp_upload_not_available`, wpis \
                   strumienia odzyskanego `recovered_stream_entry`, a kopia odzyskanego obiektu \
                   pobiera się jak obiekt; `--no-overwrite` i istniejący cel to \
                   `target_exists`, katalog to `file_not_regular`, a host bez plików \
                   `port_unavailable`, wszystko przed łańcuchem i kanałem. Ciało idzie do \
                   `<cel>.x-part` przez `write_from`, a stan (wersja i odcisk, \
                   `x/s3-download/v1`) do `<cel>.x-part.json` przez `write`; stan, który się \
                   nie czyta albo wskazuje inny bucket, klucz lub `?v=`, nie jest zaufany, \
                   część bez stanu jest ucinana, a `VersionChanged` ucina część i zaczyna od \
                   zera; plik wznowiony czyta się całościowo (`Client::verify`) przed \
                   `promote`, inaczej `xs3_download_mismatch` i cięcie do zera; po `promote` \
                   stan jest usuwany (`remove`), a przerwane wywołanie zostawia część i stan. \
                   Brak klucza epoki otwiera klucze jeszcze raz, potem `xs3_key_missing`; \
                   `NotLeader`, `ChainStale` i `ReplicaNotServing` nie są ponawiane. Plan `cp` \
                   (bez zgody, XS-39) nie pyta łańcucha ani kanału. \
                   Cel `cp`, który jest dowiązaniem, zastępuje plik zwykły i nie zmienia pliku, \
                   na który wskazywał (`--no-overwrite` widzi w nim cel istniejący, \
                   `target_exists`); dowiązanie jako `<cel>.x-part` to `file_not_regular` przed \
                   łańcuchem, a jako `<cel>.x-part.json` zastępuje je stan, a plik, na który \
                   wskazywało, zostaje bez zmian. \
                   `mb` ma plan \
                   z rozwiązanymi flagami (`--custody` `platform` i `--require-tee` `true` bez \
                   flag, wysyłane łańcuchowi jawnie), granicą adresu, uwagą XS-29, ostrzeżeniami \
                   XS-30 i XS-75, głównym z lease'u jedynej usługi albo `near_unknown`, \
                   depozytem i grantem `MsgHostingExec` pokazanym, gdy go brak; \
                   `min_copies_without_backup` i inne odmowy żądania przychodzą przed pierwszym \
                   zapytaniem do łańcucha. Plan `mb` pokazuje gaz i opłatę każdej transakcji (gaz \
                   `create` po zamianie to założenie planu), wiąże niedobór ACT i pułap spalenia po \
                   cenie co najwyżej 1% niższej od ceny wyroczni (decyzja H1 właściciela), więc \
                   cena w tej samej komórce siatki nie zmienia skrótu planu. Polecenie odmawia \
                   zmienionego planu (`plan_changed`), braku grantu (`hosting_grant_missing`, \
                   także grantu `HostingExecAuthorization` bez typu `MsgCreateBucket` i \
                   wygasłego), wyłączonej tożsamości (`identity_disabled`) i klucza bez środków \
                   na opłaty (`signer_funds_insufficient`) bez podpisu, zakłada bucket z \
                   `min_copies`, `custody` i `require_tee` jawnie i zamienia dokładnie niedobór ACT \
                   konta hostingowego z AKT (cena wyroczni, spread i `min_mint` modułu `bme`, bez \
                   flagi; poniżej `min_mint` zamienia `min_mint`; gdy ACT wystarcza, zamiany nie \
                   ma; za mało AKT na depozyt i pułap to `hosting_account_funds_insufficient`). \
                   Zamianę wysyła tylko aktywny klucz organizacji i bezpośrednio, inny klucz to \
                   `swap_needs_active_key` z podpowiedzią `x account swap` (BU-30). Cena niższa \
                   od pułapu to `swap_price_moved` przed podpisem; po rozliczeniu (`swap_cancelled`, \
                   `swap_not_settled`, `swap_price_unavailable`) `x` sprawdza ACT \
                   (`swap_fell_short`), tworzenie ponad założony gaz to `create_gas_over_expected`, \
                   a odmowa łańcucha po zamianie to `create_refused_after_swap`. Nie zostawia \
                   zamiany po odmowie sprawdzenia planu. Deklaruje repliki (`MsgDeclareReplica` \
                   przez `MsgHostingExec`, gaz z pomiaru łańcucha), zaraz potem ustawia głównego \
                   zwykłą transakcją (`MsgUpdateBucket`, nie przez `MsgHostingExec`), którą \
                   podpisuje aktywny klucz tożsamości bucketu wprost albo klucz z jej grantem \
                   `authz` przez `MsgExec` (XS-41); inny klucz plan odmawia przed pierwszą \
                   transakcją (`bucket_update_not_allowed`), a plan pokazuje, którędy podpis idzie. \
                   Dopiero po głównym czeka na głosy replik tyle, ile ustawił host (`vote_wait`, \
                   120 s), więc pierwszym liderem jest główny. Grupa deploymentu nosi nazwę miejsca \
                   repliki (`primary`, `backup-1`, …), a replika, której deklaracja albo \
                   aktualizacja ma nieznany wynik, ma stan `unknown`. Replika, która nie \
                   zagłosowała w czasie, to niedokończenie `replicas_not_voting`; pełne `mb` \
                   z `custody: platform` nie ma niedokończenia, a z `owner` kończy się \
                   niedokończeniem `bucket_key_missing`, dopóki krok pierwszej rotacji nie \
                   powstanie. Niedokończenie `replica_bid_missing`, `replica_steps_interrupted` \
                   i `replicas_not_voting` kończy powtórzenie polecenia z tym samym żądaniem \
                   (`repeating_the_command`): plan czyta z łańcucha bucket organizacji, \
                   deploymenty konta hostingowego z hashem XS-8, ich lease'y i repliki, dopasowuje \
                   deployment do miejsca po nazwie grupy i planuje tylko brakujące kroki, \
                   a zamiana pokrywa tylko to, co jeszcze do zapłaty; powtórzenie zakończonego \
                   `mb` nie wysyła nic. Własny bucket o innych ustawieniach to \
                   `bucket_settings_differ`, bucket innej organizacji albo usunięty \
                   `bucket_name_taken`, replika `RETAINED` albo lease u providera, którego żądanie \
                   nie wskazuje, `bucket_placement_differs`. Grant, który wygasa przed najdłuższym \
                   biegiem polecenia (suma limitów hosta dla kroków, które zostały), to \
                   `grant_expires_too_soon` przed podpisem; dotyczy grantu `MsgHostingExec` i \
                   `MsgUpdateBucket`, gdy ich krok został, i tylko wtedy: powtórzenie, któremu zostało tylko \
                   czekanie na głosy, nie potrzebuje żadnego grantu ani providera XS3, a najdłuższy \
                   bieg liczy też czekanie na blok po kolizji `dseq` i zamianę. Lease miejsca \
                   w stanie `reclaiming` albo `insufficient_funds` to `replica_lease_unusable`, \
                   drugi deployment w miejscu, replika spoza żądania albo inna kolejność `--backup` \
                   to `bucket_placement_differs`, inna kwota albo cena niż w grupach deploymentów \
                   to `bucket_settings_differ`, rezerwę istniejącego lease'u liczy jego cena, \
                   ustawiony już główny jest krokiem zrobionym, a błąd zamiany po wysłaniu przy \
                   powtórzeniu to niedokończenie `replica_steps_interrupted`. Lease zamknięty \
                   przez providera zamyka zlecenie i pauzuje grupę deploymentu, więc powtórzenie \
                   zamyka taki deployment i robi miejsce od nowa, a gdy na tym lease'ie siedziała \
                   replika (RETAINED), to `replica_lease_unusable`; zamiana wysłana wcześniej i \
                   jeszcze nie rozliczona jest czekana, jej ACT liczy się jako posiadane, więc \
                   powtórzenie nie spala AKT drugi raz. `rb` usuwa bucket i zamyka deploymenty \
                   replik paczkami najwyżej 16 `MsgCloseDeployment` przez `MsgHostingExec`, \
                   a nieznany wynik usunięcia odczytuje albo odpowiada `deployments_still_open`; \
                   `bucket update` wysyła pełny zestaw ustawień, także z czyszczeniem list, \
                   i odmawia `nothing_to_update`, `list_given_and_cleared`, `expiry_too_short` \
                   i `primary_unusable`, zanim cokolwiek zostanie podpisane. \
                   `bucket primary <URI> --provider <adres>` ustawia głównego jedną transakcją \
                   `MsgUpdateBucket`, którą podpisuje zarządca jak `bucket update`, z ustawieniami \
                   łańcucha bez zmian i tylko z nowym głównym; celem jest replika tego providera w trybie `sync` w stanie \
                   `learning` albo `voting`, inaczej `primary_unusable` z providerem, stanem \
                   i trybem repliki, stan starego głównego nie przeszkadza, a replika, która \
                   jest głównym, to `already_primary`, wszystko zanim cokolwiek zostanie \
                   podpisane; plan pokazuje starego i nowego głównego, a pułap gazu i opłaty \
                   to pułap `bucket update`. \
                   `bucket suspend <URI> --provider <adres>` wstrzymuje replikę tego providera \
                   jedną transakcją `MsgSuspendReplica`, którą podpisuje zarządca (sam albo \
                   przez grant, także klucz delegowany) i którą ogranicza własny pułap gazu: \
                   replika w stanie `voting` wraca do `learning`, inna to `replica_not_voting`, \
                   brak repliki providera to `replica_not_found`, a ostatnia replika prowadząca \
                   (term powyżej 0 i brak innej prowadzącej: `voting` w trybie `sync`, a przy \
                   `min_copies` 1 w obu trybach) to `last_leading_replica`, chyba że podano \
                   `--read-only`; plan mówi, że bucket stanie się tylko do odczytu, i że replika \
                   wróci do `voting`, gdy jej serwer potwierdzi ją znowu; w buckecie tylko do \
                   odczytu łańcuch nie przyjmuje świadectwa serwera, więc kończy go tylko zarządca \
                   przez `bucket recover` po oknie świeżości 30 s; plan niesie ostrzeżenie \
                   `bucket_becomes_read_only` w tym przypadku, a `writes_wait_for_a_second_copy` \
                   tylko wtedy, gdy przy `min_copies` 2 zostaje jedna kopia i bucket nie jest \
                   tylko do odczytu; odpowiedź podaje nowy stan repliki i bucketu i nie czeka. \
                   Zastępczy węzeł wykonuje `MsgSuspendReplica` jak keeper, w jego kolejności: \
                   bucket, replika, jej stan i zarządca; replika wraca do `learning` z \
                   `voting_since`, wstrzymanie nie rusza lidera, a bucket z terminem, który traci \
                   ostatnią prowadzącą replikę, jest tylko do odczytu. Krok z pułapem gazu \
                   podpisuje symulację razy mnożnik sieci, najwyżej pułap, a plan pokazuje \
                   pułap jako górną granicę opłaty. Pułap zamknięcia w `rb` rośnie z wpisami \
                   escrow czytanymi z łańcucha, paczki mieszczą się w limicie gazu bloku, \
                   każdą paczkę `rb` symuluje przed usunięciem bucketu, a za pieniądze konta \
                   hostingowego liczy tylko jego własne wpisy w uact i uakt. Depozyt bucketu \
                   jest zawsze w uakt, więc do niedoboru ACT nie wchodzi, a escrow zastępczego \
                   węzła przyjmuje wpłaty według cięcia escrow łańcucha. `mb --prepay` zasila \
                   escrow replik z góry, co najmniej minimum łańcucha, a powtórzenie dopłaca \
                   cel minus środki zapisane w escrow albo nie wysyła nic. `bucket fund --for` \
                   dopłaca escrow replik paczkami, odmawia `replica_escrow_unusable` escrow \
                   zapisanego jako przekroczone albo zamknięte i podaje paczkę o nieznanym \
                   wyniku osobno, a `bucket show` pokazuje zapas escrow każdej repliki. \
                   Oczekującą zamianę plan liczy po cenie wyroczni, a po czekaniu polecenie \
                   zamienia tylko to, czego wciąż brakuje, najwyżej pułap. Po wylądowanej \
                   transakcji odpowiedź nazywa to, co wylądowało, nieznany stan bucketu to \
                   `null`, a `bucket fund` usuniętego bucketu odmawia `bucket_deleted`.",
        level: 1,
        decisions: &["X-19", "X-48"],
        places: &[
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "ls_gives_the_buckets_of_the_organization_with_their_states",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "ls_lists_the_buckets_of_an_identity_in_the_space_of_the_organization_too",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "ls_refuses_a_key_of_no_identity_and_none_and_is_empty_without_buckets",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "ls_leaves_out_a_tombstone",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "bucket_show_of_a_read_only_bucket_shows_when_it_became_so_and_the_end_of_its_grace",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_end_of_the_grace_is_the_latest_of_the_retained_replicas",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "bucket_show_of_an_active_bucket_has_a_leader_and_no_end_of_grace",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bucket_is_shown_by_its_ref_as_by_its_address",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_unknown_or_malformed_bucket_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_plans_a_bucket_with_every_default_resolved_and_where_it_came_from",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_takes_the_flags_as_given_and_says_they_were",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_near_a_service_takes_the_provider_that_runs_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_without_a_service_to_be_near_is_near_unknown",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_with_two_copies_and_no_backups_is_refused_before_any_query",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_what_the_request_says_wrong_before_the_chain_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_needs_a_quota_and_takes_platform_and_true_for_the_two_it_defaults",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_with_require_tee_false_and_without_backups_warns",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_of_an_owner_bucket_warns_when_the_identity_is_at_the_level_assisted",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_shows_the_grant_of_the_hosting_account_when_it_is_missing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_a_name_that_is_taken_an_identity_that_is_not_there_and_another_organization",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_a_provider_that_would_hold_two_replicas",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_makes_the_bucket_with_min_copies_custody_and_require_tee_as_sent",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_sends_platform_and_true_when_the_flags_are_absent",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_swaps_nothing_when_the_hosting_account_holds_the_act_it_needs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_swaps_exactly_the_shortfall_and_the_account_then_covers_the_deposit",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_sizes_the_swap_by_the_oracles_price_and_leaves_what_the_truncations_leave",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_swaps_the_minimum_mint_when_the_shortfall_is_below_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_with_too_little_akt_is_funds_insufficient_before_anything_is_sent",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_cannot_size_a_swap_at_a_price_the_oracle_does_not_stand_behind",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_reports_a_swap_the_module_cancels_and_leaves_no_bucket",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_gives_up_on_a_swap_that_never_settles",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_refusal_before_the_swap_leaves_no_swap_behind",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_with_two_copies_and_no_backups_signs_nothing_either",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_without_the_hosting_grant_signs_nothing_and_with_it_makes_the_bucket",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_with_a_plan_that_changed_since_the_person_saw_it_is_plan_changed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_sizes_the_swap_at_a_price_that_is_no_whole_number_of_dollars",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_swaps_the_least_at_a_price_of_ten_to_fifty_cents_and_under_a_tenth_of_a_cent",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_says_the_amount_is_for_the_deposit_when_no_swap_is_needed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_shows_the_most_each_transaction_costs_and_the_key_pays_the_fee_of_the_gas_it_signs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_a_key_that_cannot_pay_the_fees_before_it_signs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_by_a_grantee_or_a_delegated_key_is_refused_with_the_hint_before_anything_is_sent",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_a_disabled_identity_and_a_tombstone_of_the_bucket_and_of_the_acting_key",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_chain_refusing_the_create_after_the_swap_is_said_with_the_swap_that_stays",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_price_that_moves_within_the_threshold_is_no_plan_changed_and_the_swap_goes_ahead",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_price_that_moves_within_the_threshold_while_the_command_works_still_swaps",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_price_that_falls_past_the_ceiling_is_swap_price_moved_with_nothing_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_price_that_falls_past_a_cell_between_the_plan_and_the_command_is_plan_changed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_that_settles_with_less_than_the_steps_take_is_swap_fell_short",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_create_that_would_use_more_gas_than_the_plan_assumed_is_refused_after_the_swap",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_reads_the_grant_as_it_is_narrow_expired_or_unreadable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_takes_a_deposit_the_chain_does_not_name_as_node_answer_unreadable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_warns_of_an_assisted_identity_by_the_identity_of_the_bucket_or_the_organization",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_ignores_a_binding_that_is_not_live",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_asks_the_person_the_plan_with_its_swap_and_makes_the_bucket_after_a_yes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_with_a_no_or_with_nobody_to_ask_changes_nothing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_makes_each_replica_a_deployment_of_the_fixed_group_with_the_hash_of_xs_8",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_default_backup_takes_the_cheapest_bid_of_another_provider_never_the_primarys",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_named_provider_that_never_bids_has_its_deployment_closed_and_its_deposit_back",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_default_backup_that_finds_no_bid_is_a_missing_bid_too",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_shows_each_deployment_and_binds_the_deposit_and_the_reserve_ceiling_to_the_act",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_swap_covers_each_deposit_and_each_reserve_ceiling_and_the_surplus_stays",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_shows_the_gas_and_fee_of_the_replica_transactions_and_the_close_as_conditional",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_replica_transaction_over_the_gas_the_plan_assumed_is_replicas_gas_over_expected",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_two_replicas_at_one_provider_before_any_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_gas_of_a_lease_follows_the_order_max_bids_of_the_markets_params",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_plan_over_the_blocks_gas_limit_is_refused_and_no_limit_passes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_takes_a_quota_from_5_mib_the_least_the_chain_takes_for_a_volume",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_takes_at_most_eight_replicas_and_refuses_more_before_the_chain_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_an_async_backup_in_stage_1a_before_the_chain_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_a_max_price_of_zero_since_the_chain_takes_no_bid_of_zero",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_a_provider_that_can_never_bid_before_any_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_a_reclamation_window_the_market_does_not_allow_before_any_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_default_backup_waits_the_full_60_seconds_and_takes_the_cheapest_bid_of_them_all",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_wait_ends_as_soon_as_every_named_provider_has_a_bid",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_lease_the_chain_refuses_ends_in_an_answer_with_what_is_on_chain",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_deployments_batch_the_chain_refuses_is_an_answer_with_the_bucket_and_no_deployments",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_read_that_fails_while_the_bids_are_waited_for_is_an_answer_with_the_open_deployments",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cancel_while_the_bids_are_waited_for_is_an_answer_too",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_close_that_returns_deposits_is_sent_before_the_leases",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_blocks_gas_limit_takes_gas_wanted_equal_to_it_and_the_conditional_close_counts",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_simulation_at_the_plans_bound_passes_and_the_bound_counts_every_replica",
            },
            Place::Test {
                file: "routers/x-router-s3/src/gas.rs",
                name: "every_bound_is_at_least_one_and_a_half_times_every_measured_row",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_the_active_key_shows_the_direct_bound_of_every_step",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_a_grantee_shows_the_exec_bound_of_the_hosted_steps_and_the_direct_one_of_its_own_update",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_the_active_key_with_the_update_grant_shows_the_direct_hosted_and_the_exec_update",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_create_the_plan_assumes_follows_its_path_the_grantees_exec_and_the_swap_keys_direct",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_simulation_above_the_bound_of_its_path_is_refused_and_one_below_it_passes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_full_mb_declares_the_replicas_waits_for_their_votes_and_sets_the_primary",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_provider_that_never_confirms_leaves_replicas_not_voting_after_the_vote_wait",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_declarations_and_the_update_are_checked_against_the_measured_gas",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_update_is_a_plain_transaction_of_the_acting_key_and_the_declarations_go_through_the_hosting_account",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_primary_is_set_right_after_the_declarations_before_any_replica_votes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_group_is_named_after_the_place_of_its_replica_in_the_order_of_the_request",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_active_key_of_the_buckets_identity_sends_the_update_itself",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_key_with_the_grant_of_the_buckets_identity_sends_the_update_in_its_msg_exec",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_key_that_may_not_send_the_update_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delegated_key_with_the_hosting_and_the_update_grants_makes_the_bucket_and_sets_the_primary",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delegated_key_that_may_not_send_the_update_is_refused_with_the_hint_of_its_cause",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_owner_bucket_whose_replicas_are_made_waits_for_its_first_epoch_key",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_platform_bucket_whose_replicas_are_made_is_whole",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "what_is_unfinished_before_the_key_comes_before_the_missing_key_of_an_owner_bucket",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "declarations_with_an_unknown_outcome_leave_the_replicas_unknown_not_undeclared",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_with_an_unknown_outcome_leaves_the_replicas_unknown_too",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_update_keeps_every_setting_the_chain_holds_when_it_is_sent",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bare_address_or_ref_is_refused_with_the_hint_that_names_the_form",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bucket_uri_with_a_key_or_no_target_is_refused_before_the_chain_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_xs3_uri_names_a_bucket_by_address_or_by_ref",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_refusal_of_a_long_address_says_what_the_spec_shows",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/reference_vectors.rs",
                name: "a_bucket_uri_of_the_vectors_is_read_and_the_bare_target_is_refused",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/reference_vectors.rs",
                name: "the_addresses_and_refs_of_the_vectors_are_read_and_refused_by_reason",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/reference_vectors.rs",
                name: "the_uri_of_a_version_is_written_from_the_typed_key_and_read_back",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/reference_vectors.rs",
                name: "a_key_typed_with_a_space_or_a_non_ascii_letter_is_written_in_the_one_form",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/reference_vectors.rs",
                name: "a_uri_the_vectors_refuse_is_refused_for_its_first_failing_step",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/reference_vectors.rs",
                name: "the_repairs_of_a_uri_with_several_faults_show_each_fault_in_its_order",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "bucket_replicas_gives_the_replicas_in_the_order_of_the_chain",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "bucket_keys_refuses_a_bucket_that_is_not_of_custody_owner",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "bucket_keys_shows_the_records_and_the_tags_of_an_owner_bucket",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "bucket_keys_names_the_tags_that_repeat_and_wrapped_keys_of_another_epoch",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_owner_bucket_before_its_first_key_has_no_records_and_no_keys",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "no_read_of_the_router_changes_anything",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_active_bucket_with_a_retained_replica_shows_no_end_of_grace",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_read_only_bucket_with_a_voting_async_replica_and_a_retained_one_shows_no_end_of_grace",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_deleted_bucket_is_deleted_and_its_grace_ends_with_its_last_replica",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_tombstone_is_destroyed_and_is_shown_by_its_ref",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_chain_bucket_name_that_is_no_label_is_node_answer_unreadable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_negative_time_or_height_from_the_chain_is_node_answer_unreadable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_negative_time_of_a_bucket_is_node_answer_unreadable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_tag_that_is_not_16_bytes_or_a_check_that_is_not_32_is_node_answer_unreadable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_name_that_is_no_address_and_no_ref_says_both_forms",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_name_over_32_characters_is_refused_before_the_chain_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "wrapped_keys_of_a_rotation_between_the_reads_are_read_again_and_agree",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "wrapped_keys_that_still_disagree_after_a_second_read_are_reported",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_read_only_bucket_with_a_learning_replica_and_a_retained_one_shows_no_end_of_grace",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_time_of_a_second_or_more_of_nanoseconds_is_node_answer_unreadable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_rotation_between_the_reads_changes_the_bucket_the_records_and_the_keys_read_again",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "repeating_after_a_missing_bid_makes_that_deployment_again_and_what_follows",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "repeating_after_an_interrupted_step_does_only_the_steps_that_are_left",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "repeating_after_a_bucket_whose_deployments_were_never_made_makes_them_all",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "repeating_after_replicas_that_did_not_vote_sends_nothing_and_waits_for_the_votes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_swap_of_a_repeat_covers_only_what_is_still_to_pay",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "repeating_a_finished_mb_sends_nothing_and_answers_that_it_is_finished",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_finished_repeat_of_an_owner_bucket_is_still_waiting_for_its_first_key",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bucket_of_the_organization_with_other_settings_is_bucket_settings_differ",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bucket_that_is_another_organizations_or_deleted_stays_bucket_name_taken",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_lease_at_a_provider_the_request_does_not_name_is_bucket_placement_differs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_default_backup_of_a_repeat_may_be_at_any_provider_but_the_primarys",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_retained_replica_is_bucket_placement_differs_naming_its_place",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "two_open_deployments_without_a_lease_are_matched_to_their_places_by_group_name",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_grant_that_expires_inside_the_longest_run_is_refused_and_one_that_outlasts_it_is_not",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_grant_the_steps_left_do_not_need_may_expire_inside_the_run",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_deployments_of_the_hosting_account_are_read_page_by_page",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_finished_repeat_answers_finished_though_the_grants_of_its_keys_have_lapsed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_with_only_the_vote_wait_left_needs_no_grant_and_one_that_needs_it_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_checks_the_providers_and_the_reclamation_window_only_for_deployments_it_makes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_place_whose_lease_is_reclaiming_or_out_of_funds_is_replica_lease_unusable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_longest_run_counts_the_wait_for_a_block_above_a_collision_of_the_deployments",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_adds_its_wait_and_its_block_to_the_longest_run",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_the_chain_cancels_or_that_falls_short_on_a_repeat_is_an_answer_not_an_error",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_of_a_repeat_that_never_settles_or_that_is_not_answered_is_an_answer",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_with_another_quota_or_price_is_bucket_settings_differ",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_reserve_of_a_repeat_is_counted_from_the_price_of_the_lease_it_holds",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_primary_a_manager_moved_is_a_step_done_and_a_repeat_leaves_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_order_of_the_backups_names_the_places_and_another_order_is_bucket_placement_differs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_second_deployment_at_a_place_is_bucket_placement_differs_and_another_buckets_is_not_matched",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_default_backup_at_the_primarys_provider_is_bucket_placement_differs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_replica_outside_the_request_is_bucket_placement_differs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bucket_of_another_organization_that_is_not_stale_is_bucket_name_taken",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "several_leases_that_last_at_one_deployment_are_bucket_placement_differs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_pays_the_fees_of_its_transactions_and_not_the_create_it_does_not_send",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_batch_of_deployments_of_a_repeat_has_the_gas_of_the_places_left",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_deployments_query_gives_an_owners_deployments_by_state_with_their_groups_in_pages",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_leases_query_gives_the_lease_of_a_deployment_until_its_close_in_the_state_it_is_in",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_provider_closes_the_lease_of_its_bid_only_after_starting_the_reclamation_and_its_window",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_escrow_that_runs_out_closes_the_lease_and_then_the_deployment_as_insufficient_funds",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_of_a_repeat_that_stops_after_its_broadcast_is_an_answer_whatever_stopped_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_funds_refusal_of_a_repeat_names_what_the_repeat_pays",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_asks_the_hosting_grant_only_for_the_types_of_the_steps_it_has_left",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_out_of_funds_lease_that_the_reads_of_a_repeat_straddle_is_replica_lease_unusable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_lease_the_chain_answers_without_its_identifier_is_node_answer_unreadable",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_deployments_of_the_leases_out_of_funds_are_looked_up_once_each",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_longest_run_of_a_repeat_counts_the_bids_it_waits_for_and_the_collision_of_its_batch",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_of_an_unfinished_bucket_whose_place_is_another_quota_is_refused_at_a_backup_too",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_request_without_backups_over_a_bucket_with_one_is_bucket_placement_differs",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_group_the_provider_paused_is_a_deployment_to_close_and_make_again_in_the_plan",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_closes_the_deployment_the_provider_paused_and_makes_the_place_again",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_lease_the_provider_closed_under_a_retained_replica_is_replica_lease_unusable_naming_its_place",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_right_after_an_unsettled_swap_sends_no_second_swap_and_finishes_after_it_settles",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_whose_pending_swap_was_cancelled_swaps_exactly_what_is_missing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_pending_swap_that_the_chain_cancels_or_cuts_short_while_the_repeat_waits_ends_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_out_of_funds_lease_of_another_bucket_is_not_looked_up_among_the_closed_deployments_of_this_one",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_ledger_is_read_only_when_the_hosting_account_lacks_what_the_steps_take",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_provider_closes_at_the_deadline_itself_and_the_order_is_closed_after_it",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "a_lease_closed_by_its_provider_or_its_escrow_takes_its_replica_out_as_the_keeper_does",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "a_declaration_at_a_lease_in_its_reclamation_is_refused",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/bme.rs",
                name: "a_swap_whose_coins_another_transaction_took_first_is_refused_in_its_block_with_the_fee_paid",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_expiry_rule_of_runs_under_8_days_is_expiry_too_short_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_keeps_every_setting_it_is_not_given_and_the_primary",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_that_gives_nothing_or_what_the_chain_refuses_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "raising_min_copies_from_1_to_2_says_the_guarantee_covers_the_writes_after_30_seconds",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "lowering_min_copies_from_2_to_1_warns_of_recovered_writes_and_nothing_else_does",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "min_copies_that_would_leave_a_bucket_with_a_leader_without_a_leading_replica_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_update_signer_is_the_active_key_of_the_buckets_identity_itself_or_by_its_grant",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_of_a_bucket_of_another_organization_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_over_the_gas_the_plan_assumed_is_refused_and_signs_nothing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_deletes_the_bucket_and_closes_every_replicas_deployment_in_one_hosting_exec",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_rb_tells_where_the_reserves_and_the_deposits_go_by_the_chains_rules",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_of_a_bucket_of_another_organization_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_by_a_key_that_may_not_sign_the_delete_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_without_the_hosting_grant_for_the_closes_signs_nothing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_interrupted_rb_answers_that_the_bucket_is_deleted_and_names_the_deployments_still_open",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_unfinished_answer_of_an_interrupted_rb_is_completed_by_repeating_the_command",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_repeated_on_a_destroyed_bucket_closes_the_deployments_left_open",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_closes_more_than_sixteen_deployments_in_hosting_execs_of_at_most_sixteen",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_failed_second_batch_of_closes_leaves_its_deployments_open_and_repeating_closes_them",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "clear_flags_empty_a_list_and_a_list_given_and_cleared_is_refused_before_any_query",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_primary_that_is_no_active_sync_replica_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_expiry_prefix_that_overlaps_an_append_only_prefix_in_either_direction_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "min_copies_of_a_bucket_that_is_read_only_is_refused_though_a_replica_leads",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_primary_in_the_mode_async_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bucket_that_had_a_leader_and_has_no_replica_is_destroyed_by_the_delete_itself",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_closes_only_the_deployments_that_carry_the_hash_of_its_bucket",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_rb_refuses_a_missing_hosting_grant_and_a_grant_that_ends_inside_the_run",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_failed_first_batch_of_closes_sends_no_second_batch",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_refuses_a_plan_that_changed_since_the_person_saw_it_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_stale_bucket_is_refused_by_rb_and_by_update_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_of_a_destroyed_bucket_is_refused_by_its_ref",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_rb_and_of_update_does_not_change_while_blocks_go_by",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_rb_shows_the_grace_as_a_duration_from_the_delete_and_keeps_a_retained_end",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_gas_of_the_delete_counts_the_replicas_that_leave_and_the_closes_count_the_batch",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_gas_of_rb_follows_the_path_of_each_transaction_and_a_delete_grant_must_outlast_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_deposits_of_every_depositor_of_an_escrow_come_back",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_repeat_of_rb_on_a_destroyed_bucket_shows_no_deposit_and_no_name_coming_back_again",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_repeat_of_rb_on_a_deleted_bucket_still_shows_its_deposit_and_name_after_the_grace",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_update_tells_the_xs_9_window_as_the_first_30_seconds_after_the_change",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_that_changes_nothing_is_nothing_to_update_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_update_signs_the_gas_of_its_simulation_and_the_plan_and_its_digest_do_not_depend_on_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_update_signs_at_most_the_plans_gas_and_fee_and_a_simulation_above_the_bound_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_step_signs_the_gas_of_its_simulation_times_the_adjustment_and_never_more_than_its_bound",
            },
            Place::Scenario {
                file: "framework/x-ports/tests/chain.rs",
                name: "an_estimate_of_a_gas_wanted_and_a_cut_estimate_take_no_adjustment",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_blocks_gas_limit_is_checked_against_the_bound_of_update_and_rb_and_not_above_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_shows_each_fee_as_the_most_it_takes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_signs_the_gas_of_each_simulation_and_the_fee_of_that_gas_never_above_the_plan",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_simulates_its_first_close_before_the_delete_and_signs_the_gas_of_each_simulation",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_refuses_before_the_delete_what_its_first_close_would_be_refused_for",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delegated_key_whose_scope_lacks_the_hosting_exec_is_refused_before_the_delete",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delete_whose_answer_is_lost_but_which_landed_goes_on_with_the_closes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delete_that_did_not_land_and_has_no_answer_is_an_error_and_the_deployments_stay_whole",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delete_whose_answer_is_lost_and_whose_read_fails_leaves_the_closes_to_the_repeat",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_close_whose_answer_is_lost_is_listed_as_maybe_still_open_and_not_as_open",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_close_a_block_took_whose_answer_cannot_be_read_is_closed_and_the_failure_says_so",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_close_that_the_chain_refuses_is_not_counted_as_closed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delete_a_block_took_whose_answer_cannot_be_read_is_answered_and_closes_go_on",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_a_block_took_whose_answer_cannot_be_read_is_answered_with_the_chains_settings",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_goes_through_while_the_person_reads_its_plan_and_refuses_a_plan_that_changed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_update_checks_each_limit_of_the_keepers_settings_at_its_edge",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_prefix_the_format_refuses_or_a_prefix_twice_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/bucket_prefixes.rs",
                name: "the_vectors_are_the_ones_this_check_was_written_against",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/bucket_prefixes.rs",
                name: "every_case_of_the_vectors_is_accepted_or_refused_as_the_file_says",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/bucket_prefixes.rs",
                name: "a_repeated_prefix_is_refused_in_every_field_and_an_overlap_is_not",
            },
            Place::Scenario {
                file: "hosts/x-host-browser/tests/bucket_prefixes.rs",
                name: "the_reason_of_a_refusal_names_the_field_the_rule_and_its_bound",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/xs3.rs",
                name: "the_prefixes_of_a_bucket_are_accepted_or_refused_as_the_vectors_say",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/xs3.rs",
                name: "a_vector_case_with_both_prefixes_and_prefixes_hex_is_refused",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/xs3.rs",
                name: "a_vector_case_reads_prefixes_from_hex_and_finds_bytes_that_are_no_utf_8",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/xs3.rs",
                name: "the_log_of_a_refused_prefix_names_the_field_the_rule_and_its_bound",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_too_short_runs_rule_the_chain_holds_is_refused_again_when_another_setting_changes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_update_sends_every_field_it_is_not_given_exactly_as_the_chain_holds_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_list_given_replaces_the_chains_list_and_does_not_extend_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_leading_replica_after_a_change_of_min_copies_is_a_voting_replica_in_the_mode_sync",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_retained_primary_is_refused_as_no_replica_the_chain_takes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_disabled_identity_of_the_bucket_or_of_the_acting_key_is_refused_by_rb_and_update",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "deleting_a_bucket_with_a_leader_whose_last_leading_replica_leaves_makes_it_read_only",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "deleting_a_bucket_that_had_a_leader_and_has_no_replica_left_destroys_it_at_once",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "the_close_of_a_lease_by_its_provider_retains_the_replica_of_a_bucket_with_a_leader",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "the_escrow_that_runs_out_retains_the_replica_of_a_bucket_with_a_leader",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "a_suspension_sets_a_voting_replica_back_to_learning_and_keeps_when_it_began_to_vote",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "a_suspension_is_refused_for_a_replica_that_is_none_of_the_bucket_or_not_voting_or_a_signer_that_is_no_manager",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/replicas.rs",
                name: "a_suspension_keeps_the_leader_and_makes_the_bucket_read_only_when_no_leading_replica_stays",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "rb_declares_no_refusal_it_can_never_return",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_gas_the_plan_of_rb_assumes_for_a_close_follows_the_entries_of_each_escrow",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_close_of_an_escrow_a_stranger_dusted_is_signed_within_the_bound_of_its_entries",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_close_that_asks_for_more_than_the_bound_of_the_entries_is_refused_before_the_delete",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_lease_draws_its_price_every_block_and_the_close_pays_the_provider_and_refunds_the_rest",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "an_escrow_a_lease_has_drained_pays_the_provider_all_and_returns_nothing",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_owners_deposits_merge_into_the_entry_of_its_creation_and_the_close_pays_it_back_whole",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_deposit_into_an_escrow_that_is_closed_or_is_not_there_is_refused_by_the_escrow",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_deposit_into_an_account_stored_as_open_adds_an_entry_and_settles_nothing_even_when_its_funds_ran_dry",
            },
            Place::Test {
                file: "routers/x-router-s3/src/gas.rs",
                name: "every_bound_over_escrows_is_at_least_the_chains_limit_of_every_row_with_its_entries",
            },
            Place::Test {
                file: "routers/x-router-s3/src/gas.rs",
                name: "an_escrow_with_the_entries_the_chain_measured_or_fewer_has_the_measured_bound",
            },
            Place::Test {
                file: "routers/x-router-s3/src/gas.rs",
                name: "each_entry_beyond_the_measured_ones_adds_its_slope_to_its_own_escrow",
            },
            Place::Test {
                file: "routers/x-router-s3/src/gas.rs",
                name: "a_close_of_an_escrow_with_two_entries_costs_one_slope_more_than_with_one",
            },
            Place::Test {
                file: "routers/x-router-s3/src/gas.rs",
                name: "the_bounds_of_the_grant_rows_and_the_worst_rows_are_exact",
            },
            Place::Test {
                file: "routers/x-router-s3/src/gas.rs",
                name: "the_two_rows_of_sixteen_closes_with_full_escrows_are_not_covered_by_the_bound",
            },
            Place::Test {
                file: "routers/x-router-s3/src/gas.rs",
                name: "the_swap_of_the_funding_is_bounded_by_the_chains_limit_of_its_row",
            },
            Place::Test {
                file: "routers/x-router-s3/src/escrow.rs",
                name: "an_entry_in_uact_or_in_another_denomination_is_of_the_kind_its_denomination_makes_it",
            },
            Place::Test {
                file: "routers/x-router-s3/src/escrow.rs",
                name: "a_lease_at_the_price_zero_has_no_runway_and_is_no_panic",
            },
            Place::Test {
                file: "routers/x-router-s3/src/escrow.rs",
                name: "the_deposit_that_reaches_a_target_is_the_whole_units_the_stored_funds_lack",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_owners_own_grant_entries_are_counted_and_a_close_over_their_bound_is_refused_before_anything_is_signed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "closes_that_do_not_fit_one_block_are_batched_to_fit_and_every_batch_is_simulated_before_the_delete",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_batch_whose_bound_is_the_blocks_gas_exactly_stays_together_and_one_gas_less_splits",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bucket_deposit_in_uakt_adds_to_the_burn_ceiling_in_the_akt_check_and_stays_out_of_the_act_shortfall",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_takes_a_bucket_deposit_in_another_denomination_than_uakt_as_node_answer_unreadable",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/xs3.rs",
                name: "params_with_a_bucket_deposit_in_uact_are_refused_as_the_chain_refuses_them",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/xs3.rs",
                name: "params_with_a_bucket_deposit_of_nothing_in_uakt_are_taken",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_owners_uact_and_uakt_deposits_are_one_entry_each_and_no_other_denomination_is_taken",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_least_deposit_of_a_deployment_is_500000_in_uact_and_in_uakt_as_the_genesis_gives_it",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_third_party_deposits_from_its_balance_in_a_held_denomination_at_least_the_minimum_merged_per_depositor",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_third_party_deposit_follows_the_minimum_of_its_own_denomination",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "an_escrow_takes_sixteen_entries_beside_the_owners_balance_entries_and_the_owner_can_still_top_up",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_grant_entry_of_a_granter_merges_per_granter_and_comes_back_to_that_granter",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_rb_counts_only_the_hosting_accounts_own_entries_as_coming_back_to_it_in_their_denomination",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_block_too_small_for_the_close_of_a_dusted_escrow_refuses_rb_naming_the_delete_first",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_lone_escrow_over_the_gas_of_a_block_refuses_the_repeat_of_rb_naming_its_close",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "closes_are_batched_by_the_bound_of_the_entries_of_their_escrows",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_balance_entry_in_uakt_is_bounded_by_the_slope_of_another_denomination",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_lease_its_provider_closed_draws_nothing_after_its_close",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_payment_of_a_lease_truncates_what_it_draws_to_whole_uact",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "an_escrow_draws_its_oldest_entry_first_and_pays_each_depositor_back_its_own_remainder",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "only_uact_is_drawn_and_an_entry_in_another_denomination_comes_back_whole",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "an_owners_close_closes_the_lease_unspecified_or_as_insufficient_funds_when_it_overdraws",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_withdraw_pays_the_provider_what_the_lease_has_drawn_and_settles_the_account",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_withdraw_of_an_escrow_the_lease_drained_overdraws_it_and_closes_the_deployment",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_deposit_before_the_withdraw_saves_an_escrow_stored_as_open_that_ran_dry",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_withdraw_of_a_lease_that_is_not_there_or_is_closed_is_refused",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_withdraw_of_a_lease_the_chain_closed_for_funds_is_a_payment_closed_not_a_missing_deployment",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_withdraw_that_overdraws_gives_back_every_entry_to_its_depositor",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_deposit_after_the_providers_close_of_an_escrow_its_settlement_overdrew_pays_the_provider_the_debt",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_deployments_query_shows_the_escrow_of_a_closed_deployment_with_every_denomination_and_the_negative_funds_of_an_overdraft",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_escrow_that_runs_out_pays_the_provider_all_it_held_and_refunds_the_other_denominations",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_deposit_into_an_account_stored_as_overdrawn_pays_its_debt_refunds_the_rest_and_closes_it",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "an_account_deposit_checks_its_account_then_its_sources_and_balance_and_names_the_chains_code",
            },
            Place::Test {
                file: "framework/x-ports-substitute/src/xs3.rs",
                name: "a_scripted_bucket_with_a_ref_that_is_none_panics",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_prepay_is_the_ceiling_price_times_the_blocks_of_the_period_in_each_deployment",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_prepay_below_the_chains_minimum_is_raised_to_it_and_the_plan_says_so",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_says_the_prepay_is_a_ceiling_and_the_unspent_rest_comes_back_at_the_close",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_prepay_has_no_longest_period_and_only_one_that_overflows_is_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_prepays_each_deployment_and_the_swap_covers_the_deposits_and_the_reserves",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "bucket_show_gives_each_escrow_as_the_chain_would_settle_it_and_its_runway_at_the_leases_price",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "bucket_show_says_zero_days_for_an_escrow_that_ran_dry_with_its_stored_state_beside",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "fund_deposits_the_price_times_the_blocks_into_each_escrow_in_one_hosting_exec",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "fund_refuses_a_period_that_is_none_before_the_chain_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "fund_skips_a_replica_with_no_lease_and_says_so",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "fund_tops_up_an_escrow_stored_as_open_that_ran_dry_and_warns_that_a_withdraw_comes_first",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "fund_swaps_the_act_the_hosting_account_lacks_by_the_active_key_only",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_swap_plans_its_bound_and_signs_the_gas_of_its_simulation_up_to_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_create_plans_its_bound_signs_the_gas_of_its_simulation_up_to_it_and_the_digest_ignores_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "fund_refuses_a_replica_whose_escrow_the_providers_withdraw_overdrew_and_the_chain_closed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_failed_batch_of_fund_sends_no_later_one_and_lists_what_it_did_not_send",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_batch_of_fund_whose_outcome_is_unknown_is_listed_apart_with_its_hash_and_not_as_not_funded",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_lease_the_chain_answers_at_the_price_zero_is_node_answer_unreadable_not_a_panic",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "fund_refuses_a_deposit_the_chain_cannot_take_in_an_int64",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "mb_refuses_a_prepay_the_chain_cannot_take_in_an_int64",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_mb_says_the_swap_covers_the_deposit_only_when_it_plans_one",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_right_after_a_finished_mb_tops_up_nothing_and_sends_nothing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_with_a_longer_prepay_tops_up_the_difference_against_the_stored_funds_exactly",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_tops_up_an_escrow_stored_as_open_that_ran_dry_and_warns",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_refuses_an_escrow_the_chain_stored_as_overdrawn_or_closed_and_points_to_replace",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delegated_key_tops_up_through_the_hosting_grant_that_lists_the_deposit",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_refund_of_a_paused_deployments_close_counts_against_what_the_hosting_account_lacks",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_reads_the_ledger_before_the_balance_it_counts",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_waits_for_the_swap_that_waits_and_swaps_exactly_what_the_account_then_lacks",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_pending_swap_whose_mint_is_under_the_modules_minimum_counts_for_no_act",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_the_block_refused_before_its_fee_was_taken_is_an_error_of_a_repeat",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_key_that_may_not_swap_is_refused_before_the_oracle_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_place_of_a_paused_deployment_stays_in_the_answer_when_the_deployments_after_its_close_are_refused",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_blocks_gas_limit_is_checked_against_the_create_the_plan_assumes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_create_after_a_swap_signs_its_bound_when_its_simulation_times_the_adjustment_is_over_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_top_up_of_a_repeat_signs_the_gas_of_its_simulation_up_to_its_bound_and_never_above",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_whose_top_ups_take_more_act_than_the_account_holds_swaps_for_them",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_bound_of_a_top_up_counts_every_entry_of_the_escrow_it_goes_to",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_top_up_over_an_int64_is_refused_and_a_target_over_it_that_needs_none_is_not",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_swap_after_the_waits_is_what_the_account_then_lacks_at_the_price_of_the_moment",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_after_an_unsettled_swap_with_only_the_akt_the_first_plan_asked_finishes_with_no_swap",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_key_that_may_not_swap_plans_a_new_bucket_whose_swap_that_waits_covers_what_it_pays",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_that_waits_raised_to_the_modules_minimum_counts_all_its_act_and_no_second_swap_follows",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_paused_deployments_close_gives_back_only_the_hosting_accounts_own_entries",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_key_that_may_not_swap_meets_the_oracle_first_when_a_swap_waits",
            },
            Place::Test {
                file: "routers/x-router-s3/src/routes/_query/mb.rs",
                name: "the_longest_run_holds_a_swap_wait_for_each_swap_that_waits",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_close_that_fails_after_a_delete_whose_answer_was_lost_still_names_the_delete",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "fund_of_a_deleted_bucket_is_bucket_deleted_before_any_escrow_is_read",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_delegated_key_whose_scope_lacks_the_deposit_is_refused_by_fund_and_the_top_up_as_by_rb",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_second_batch_of_fund_the_chain_refuses_is_an_answer_with_the_first_funded",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_close_bound_of_an_escrow_with_the_owners_entry_and_one_stranger_has_one_slope",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_akt_check_of_a_repeat_leaves_out_the_deposit_of_a_bucket_that_exists",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "the_escrow_that_runs_out_owes_the_draw_of_the_first_block_it_could_not_pay_for",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/market.rs",
                name: "a_lease_on_an_account_stored_as_closed_or_overdrawn_is_refused_and_makes_no_lease",
            },
            Place::Scenario {
                file: "framework/x-ports-substitute/tests/xs3.rs",
                name: "params_with_a_bucket_deposit_of_nothing_in_uact_are_refused_as_the_chain_refuses_them",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_close_of_a_paused_deployment_is_bound_by_the_entries_of_its_escrow",
            },
            Place::Test {
                file: "routers/x-router-s3/src/routes/bucket/_query/fund.rs",
                name: "the_longest_run_holds_a_swap_wait_for_each_swap_it_waits_for",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_delete_of_rb_whose_answer_cannot_be_shown_names_its_transaction_and_the_closes_go_on",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_close_batch_of_rb_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_update_of_a_bucket_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_create_of_mb_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_create_and_the_deployments_of_mb_both_unshowable_are_both_named",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_unshowable_create_and_a_cut_after_the_deployments_of_mb_name_both",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_close_without_a_bid_of_mb_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_close_of_a_paused_deployment_of_mb_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_top_up_of_mb_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_swap_of_mb_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_swap_of_a_repeat_that_falls_short_and_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_swap_before_the_top_ups_of_a_repeat_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_swap_the_module_cancels_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_deployments_of_mb_whose_answer_cannot_be_shown_name_their_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_lease_of_mb_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_declarations_and_the_primary_of_mb_whose_answer_cannot_be_shown_are_named",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_deposits_of_fund_whose_answer_cannot_be_shown_name_their_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cut_after_the_create_of_mb_is_an_error_that_names_the_transaction_that_landed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cut_after_the_deployments_of_mb_is_unknown_and_names_the_transaction_that_landed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cut_after_the_delete_of_rb_that_landed_goes_on_with_the_closes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cut_after_the_closes_of_rb_lists_them_as_maybe_still_open",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cut_after_the_update_of_a_bucket_is_an_error_that_names_the_transaction_that_landed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_and_the_answer_of_primary_for_a_voting_sync_replica",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "primary_makes_a_learning_sync_replica_the_primary",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "primary_refuses_a_target_that_is_no_sync_replica_learning_or_voting",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "primary_takes_a_provider_that_is_no_address_as_provider_invalid",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_state_of_the_old_primary_does_not_block_primary",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "making_the_primary_the_primary_already_is_refused_as_already_primary_and_signs_nothing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "primary_is_bound_by_the_gas_and_the_fee_of_the_update_of_settings",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "primary_is_signed_by_the_active_key_of_the_buckets_identity_itself_or_by_its_grant",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "primary_is_signed_by_a_delegated_key_through_its_grant_and_refused_without_the_scope",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_primary_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cut_after_the_change_of_the_primary_is_an_error_that_names_the_transaction_that_landed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_and_the_answer_of_suspend_for_a_voting_replica",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "suspend_refuses_a_replica_that_is_not_voting",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "suspend_refuses_a_provider_with_no_replica_and_one_that_is_no_address",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "suspending_the_last_leading_replica_is_refused_without_read_only_and_makes_the_bucket_read_only_with_it",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_last_leading_replica_follows_the_mode_and_min_copies_of_the_bucket",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "suspend_is_bound_by_the_gas_and_the_fee_of_its_step",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "suspend_is_signed_by_the_active_key_of_the_buckets_identity_itself_or_by_its_grant",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "suspend_is_signed_by_a_delegated_key_through_its_grant_and_refused_without_the_scope",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_suspension_whose_answer_cannot_be_shown_names_its_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cut_after_the_suspension_is_an_error_that_names_the_transaction_that_landed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_suspend_states_the_one_case_that_holds",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_suspend_warns_of_a_write_stall_at_min_copies_2",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_async_replica_that_leads_alone_at_min_copies_1_is_the_last_leading_replica",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_grant_of_suspend_that_ends_inside_the_run_is_refused_naming_the_message_it_is_of",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_read_that_fails_after_the_suspension_is_an_answer_that_names_the_transaction",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_read_that_fails_after_a_suspension_whose_answer_cannot_be_shown_keeps_the_first_failure",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "primary_sends_every_other_setting_unchanged_and_targets_the_active_replica_of_a_provider_that_also_has_a_retained_one",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cut_after_a_batch_of_fund_lists_its_deposits_apart_with_the_hash_that_landed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_dusted_deployment_with_no_bid_is_closed_at_a_bound_that_follows_its_entries",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_paused_close_gives_the_hosting_account_its_entries_and_each_stranger_his_own",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_shipped_binary_answers_tunnel_not_available_and_sends_nothing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_shipped_channel_answers_every_request_with_tunnel_not_available_and_never_falls_back",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_uri_that_is_wrong_is_refused_before_the_chain_and_the_channel_are_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_unknown_bucket_and_a_bucket_of_custody_platform_are_refused_before_the_channel",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "ls_of_a_bucket_lists_its_objects_with_their_names_sizes_and_versions",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "ls_of_an_empty_bucket_gives_no_objects",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "ls_with_a_prefix_lists_the_keys_under_it_and_a_slash_alone_lists_all",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_listing_follows_every_page_of_the_server_in_its_order",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_continuation_token_the_server_gave_before_ends_the_listing_with_xs3_answer_invalid",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_shipped_channel_gets_one_request_which_it_refuses_and_nothing_falls_back",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r14_refuses_the_in_process_server_of_xs3_as_a_normal_dependency_of_the_router_s3",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r3_lets_the_router_s3_take_the_in_process_server_of_xs3_only_as_a_development_dependency",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r14_refuses_the_in_process_server_of_xs3_behind_a_feature_another_host_turns_on",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r14_refuses_the_in_process_server_of_xs3_behind_a_feature_the_browser_host_turns_on",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r14_finds_a_host_that_ships_in_an_app_missing",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r14_goes_on_after_a_missing_host_and_finds_the_next_one_wrong",
            },
            Place::Test {
                file: "routers/x-router-s3/tests/contract.rs",
                name: "the_objects_of_ls_have_their_schemas_in_the_contract",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_listing_that_never_ends_stops_at_the_page_ceiling_with_listing_too_long",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_token_given_before_on_the_ceilings_last_page_is_xs3_answer_invalid",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_listing_whose_last_page_is_the_ceilings_is_whole",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_organization_of_a_listing_is_that_of_the_buckets_identity_not_of_the_key",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_identity_of_the_bucket_is_read_before_the_listing_so_its_failure_costs_no_page",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_status_of_the_leader_gives_the_limits_before_anything_is_listed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_download_writes_the_object_to_the_target_and_answers_with_what_it_wrote",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_empty_object_is_downloaded_as_an_empty_file_with_one_item",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_part_and_the_state_are_written_only_through_write_from_and_write",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_version_is_downloaded_with_its_number_and_without_it_the_current_one_is",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_items_carry_the_bytes_done_and_the_total_one_for_each_mib_and_one_at_the_end",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_whole_number_of_mib_gives_no_item_twice",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_cancelled_download_leaves_the_part_and_the_state_behind",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_next_call_resumes_from_the_part_and_the_whole_file_is_verified",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_resumed_download_whose_part_is_damaged_fails_its_verification_and_cuts_the_part",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_new_version_of_the_object_cuts_the_part_and_the_download_starts_over",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_state_that_does_not_parse_or_names_another_bucket_key_or_version_is_not_trusted",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_part_without_a_state_is_cut_and_the_download_starts_over",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_state_is_removed_after_the_part_is_promoted",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "no_overwrite_refuses_a_target_that_exists_before_anything_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_target_that_is_a_directory_is_file_not_regular_before_anything_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "exactly_one_side_is_xs3_and_a_dash_and_an_upload_are_named_refusals",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_uri_that_is_no_object_is_refused_before_anything_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_recovered_stream_entry_is_refused_before_anything_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_recovered_copy_of_an_object_is_downloaded_as_any_object_is",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_bucket_of_custody_platform_and_an_unknown_one_are_refused_before_the_channel",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_host_without_files_refuses_with_port_unavailable_before_anything_is_asked",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_shipped_channel_gives_tunnel_not_available_and_nothing_is_written",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_key_the_call_does_not_hold_reopens_the_keys_once_and_then_is_xs3_key_missing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "not_leader_chain_stale_and_replica_not_serving_are_named_and_not_tried_again",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_key_or_a_version_that_is_not_there_is_xs3_not_found",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_target_that_is_a_link_is_replaced_by_a_file_and_its_goal_keeps_its_bytes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_part_that_is_a_link_is_file_not_regular_and_its_goal_is_not_written",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_state_that_is_a_link_is_replaced_by_the_state_and_its_goal_is_not_written",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "no_overwrite_refuses_a_target_that_is_a_link_and_writes_nothing",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_says_what_the_download_will_do_and_asks_neither_the_chain_nor_the_channel",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_plan_of_a_download_with_a_part_and_its_state_says_where_it_resumes",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_recovered_path_is_classified_by_the_format_and_shown_as_recovered",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_recovered_path_is_shown_up_to_1089_bytes_and_no_further",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_listing_that_breaks_the_form_of_a_kind_is_the_server_breaking_the_contract",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "each_kind_of_transport_failure_has_its_code",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_failure_of_the_channel_ends_a_listing_with_its_code_and_a_read_is_tried_again_only_when_closed",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_body_that_is_cut_is_tunnel_cut",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_refusal_of_the_server_ends_a_listing_with_its_code_and_what_it_said",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_refusals_that_carry_a_header_say_it_and_a_code_outside_the_table_is_invalid",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "an_error_of_the_client_that_is_no_answer_of_the_server_has_a_code_of_its_own",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "the_transport_of_a_query_sends_get_and_head_only_and_a_change_is_sent_once",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_repeat_sends_the_top_ups_before_the_close_of_a_paused_deployment_and_counts_its_refund_after_them",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_top_up_over_its_bound_stops_the_repeat_before_the_close_of_the_paused_deployment",
            },
            Place::Scenario {
                file: "routers/x-router-s3/tests/scenarios.rs",
                name: "a_close_over_its_bound_stops_the_repeat_after_the_top_ups_and_before_the_new_deployment",
            },
        ],
    },
    ListedTest {
        number: 31,
        sentence: "Host Fluttera (X-63) podpisuje przez skarbiec w procesie aplikacji, łączem \
                   w pamięci: port podpisu przechodzi zestaw zgodności podpisu na skarbcu \
                   testowym, transakcja podpisana przez skarbiec ląduje, odmowa skarbca wraca \
                   jako odmowa wywołania, a zatrzymanie skarbca kończy czekające wywołanie bez \
                   zawieszenia (`answer_unreadable`), a późniejsze `daemon_not_running`. \
                   Sprawdzarka (R-24) odrzuca zależność hosta od kratek skarbca poza klientem \
                   protokołu bez cechy `socket`, także przez kratki `x`, które host bierze.",
        level: 2,
        decisions: &["X-63"],
        places: &[
            Place::Test {
                file: "hosts/x-host-flutter/tests/conformance.rs",
                name: "the_flutter_host_s_signing_port_conforms_over_the_memory_link",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/conformance.rs",
                name: "the_flutter_host_s_port_is_the_vault_s_signer",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/vault.rs",
                name: "the_engine_the_app_starts_lists_the_vault_s_keys_over_the_memory_link",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/vault.rs",
                name: "a_command_is_signed_by_the_vault_over_the_memory_link",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/vault.rs",
                name: "a_refusal_in_the_vault_s_window_ends_the_call_with_the_vault_s_code",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/vault.rs",
                name: "a_vault_that_stopped_is_daemon_not_running_in_the_reply",
            },
            Place::Test {
                file: "hosts/x-host-flutter/tests/vault.rs",
                name: "a_call_waiting_for_the_vault_when_it_stops_ends_with_answer_unreadable",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r24_refuses_the_flutter_host_taking_the_vault_beyond_its_client",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r24_refuses_the_socket_a_feature_of_the_flutter_host_turns_on",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r24_refuses_the_vault_the_flutter_host_reaches_through_a_member_of_x",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r24_finds_the_flutter_host_missing",
            },
        ],
    },
    ListedTest {
        number: 32,
        sentence: "Pakiet Dart hosta Fluttera (X-63) jest cienkim, ścisłym klientem protokołu \
                   silnika (X-23) nad abstrakcyjnym wiązaniem `XHostBinding`, które wstrzykuje \
                   aplikacja, i przechodzi na atrapie wiązania przykłady kontraktów \
                   (`identity.query.show` i strumienie `fixture.stream.*`): wiadomość `call` ma \
                   każde pole protokołu, także `null`, każde wywołanie ma własny numer i własną \
                   odpowiedź, elementy strumienia przychodzą po kolei przed odpowiedzią, \
                   a porażka niesie `code`, `kind`, `message` i `effects`; przerwanie nazywa \
                   wywołanie, zatrzymanie zatrzymuje host, a wiersz, który nie jest wiadomością \
                   protokołu (nie JSON, nadmiarowe pole, także piąte pole błędu, `result` \
                   razem z `error`, błąd bez `effects`, `error_type` spoza rodzajów Korei, \
                   numer, który nie jest liczbą całkowitą w JSON (`1.0`), inny numer, strumień \
                   bez odpowiedzi), a każda linia po odpowiedzi (element, druga odpowiedź, \
                   cokolwiek) kończy wywołanie błędem protokołu; odpowiedź przychodzi, gdy \
                   host skończył linie wywołania, a elementy serii zsynchronizowanej \
                   przychodzą wszystkie przed nią do wołającego, który czeka na oba; `call` \
                   nigdy nie rzuca, a wiązanie, które rzuca, i wejście, którego nie da się \
                   zapisać, są nieudaną przyszłością i zużywają numer; atrapa kończy \
                   przerwane wywołanie rodzajem `cancelled`, a `stop` kończy każde wywołanie, \
                   także to, które czeka na odpowiedź. Sprawdzarka (R-4) dopuszcza w hoście Fluttera katalog `dart/` \
                   z czystym pakietem Dart (z `pubspec.lock`, artefaktami budowy i testami \
                   w podkatalogach), odrzuca go w innym hoście, jako zwykły plik i bez pliku \
                   testowego, katalog kodu platformy na dowolnej głębokości, a także host \
                   Fluttera bez niego.",
        level: 2,
        decisions: &["X-63"],
        places: &[
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/protocol_test.dart",
                text: "x63_a_call_is_one_line_with_every_field_of_the_protocol",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/protocol_test.dart",
                text: "x63_a_call_of_an_operation_without_a_network_or_a_key_sends_null_for_both",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/protocol_test.dart",
                text: "x63_a_cancel_is_one_line_with_the_id_of_its_call",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_the_engine_starts_with_the_networks_json_the_app_gives",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_a_start_the_host_refuses_throws_what_the_binding_throws",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_the_reply_of_identity_query_show_is_the_example_s_response",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_a_stream_gives_its_items_in_order_before_the_reply",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_the_items_a_stream_gave_stay_for_a_caller_that_listens_after_the_reply",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_a_stream_that_fails_gives_its_items_and_then_the_failure_with_code_kind_message",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_a_failure_keeps_the_effects_that_happened",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_every_call_has_an_id_of_its_own_and_gets_its_own_reply",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_a_cancel_names_the_call_and_the_call_ends_with_the_failure_the_engine_gives",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_a_cancel_the_engine_cannot_read_is_a_protocol_error",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_stop_stops_the_host_and_gives_back_when_it_did",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_a_call_after_the_stop_gets_the_reply_the_host_gives_it",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_a_line_that_is_no_message_of_the_protocol_ends_the_call_with_a_protocol_error",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/engine_test.dart",
                text: "x63_the_reply_with_a_null_id_is_a_protocol_error_of_the_call_it_answers",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r4_refuses_routers_and_hosts_out_of_their_layout",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r4_refuses_the_flutter_host_without_its_dart_package",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_a_line_after_the_reply_fails_the_call_with_a_protocol_error",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_the_reply_comes_when_the_host_ended_the_call_after_it",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_a_burst_of_lines_gives_every_item_before_the_reply_to_a_caller_of_both",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_a_call_awaited_first_still_leaves_its_items_for_a_late_listener",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_an_error_with_a_fifth_field_is_no_error_of_the_protocol",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_an_id_is_an_integer_in_the_json_and_1_0_is_not",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_every_kind_of_korea_is_an_error_type_the_reader_takes",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_an_error_type_outside_the_kinds_of_korea_is_refused",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_a_binding_that_throws_fails_the_returned_future_and_uses_up_the_id",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/replies_test.dart",
                text: "x63_an_input_that_cannot_be_encoded_fails_the_returned_future_and_uses_up_the_id",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/mock_test.dart",
                text: "x63_a_cancelled_call_ends_with_the_kind_cancelled_of_korea",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/mock_test.dart",
                text: "x63_a_stop_ends_every_open_call_with_cancelled",
            },
            Place::Script {
                file: "hosts/x-host-flutter/dart/test/mock_test.dart",
                text: "x63_a_stop_while_a_call_waits_for_its_answer_ends_it_with_cancelled",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r4_refuses_a_dart_package_that_is_a_plain_file",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r4_refuses_a_dart_package_whose_test_directory_has_no_test_file",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r4_lets_a_dart_package_keep_its_lock_its_build_artifacts_and_nested_tests",
            },
            Place::Test {
                file: "check/tests/rules.rs",
                name: "r4_refuses_platform_directories_anywhere_in_a_dart_package",
            },
        ],
    },
    ListedTest {
        number: 33,
        sentence: "Klucz delegowany ze skarbca po etykiecie (X-41): terminal z \
                   `X_DELEGATED_KEY_LABEL` podpisuje tylko tym kluczem skarbca, bez okna, \
                   a lista kluczy to ten jeden klucz z łańcuchem i zakresem bez kluczy \
                   aktywnego i kontrolnego; etykieta, która nie wskazuje klucza delegowanego \
                   skarbca (żadna, klucza aktywnego albo kontrolnego, w złym kształcie, pusta), \
                   kończy każde wywołanie portu kodem `key_not_found`; pod właściwą \
                   etykietą `key_not_found` to też drugi klucz delegowany skarbca i \
                   zatwierdzenie klucza skarbca spoza listy, zanim skarbiec dostanie \
                   zatwierdzenie, oraz otwarcie kluczy bucketu; transakcja poza \
                   kształtem XV-61 to `approval_out_of_scope` skarbca; port przechodzi zestaw \
                   zgodności podpisu jako podpis jednego klucza; `X_DELEGATED_KEY_FILE` \
                   i `X_DELEGATED_KEY_LABEL` naraz kończą każde wywołanie kodem \
                   `delegated_key_source_ambiguous`, także wywołanie bez klucza i \
                   `network list`, przed odczytem `networks.toml` i zanim cokolwiek zostanie \
                   wysłane, do skarbca i do sieci; odmowa ma format wybrany przez `-o` (wiersze \
                   w `text`, `name` i `csv`), a w strumieniu to jeden zwarty wiersz w `-o json`; \
                   z samym plikiem terminal działa jak przed X-41 (T-21), \
                   a bez obu zmiennych podpisuje skarbcem.",
        level: 2,
        decisions: &["X-41", "X-32", "X-18"],
        places: &[
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated_label.rs",
                name: "a_label_lists_its_delegated_key_alone_with_its_scope",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated_label.rs",
                name: "a_label_signs_its_delegated_key_s_msg_exec_without_a_window",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated_label.rs",
                name: "a_label_that_is_no_delegated_key_is_key_not_found_on_every_call",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated_label.rs",
                name: "with_a_label_no_other_key_of_the_vault_signs",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated_label.rs",
                name: "a_second_delegated_key_of_the_vault_is_no_key_of_the_label_s_signer",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated_label.rs",
                name: "under_its_own_label_the_signer_opens_no_key_of_a_bucket",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated_label.rs",
                name: "a_transaction_off_the_one_shape_is_the_vault_s_approval_out_of_scope",
            },
            Place::Test {
                file: "ports/x-ports-xvault/tests/delegated_label.rs",
                name: "the_signer_of_a_label_conforms",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "with_neither_variable_the_terminal_lists_every_key_of_the_vault",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "with_a_label_the_terminal_lists_the_vault_s_delegated_key_alone",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "a_label_that_is_no_delegated_key_of_the_vault_is_key_not_found",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "with_both_variables_every_call_is_delegated_key_source_ambiguous_and_nothing_is_sent",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "with_both_variables_the_refusal_is_in_the_format_asked_for",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "with_both_variables_a_call_is_refused_in_the_format_asked_for",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "with_both_variables_and_no_home_the_refusal_comes_first",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "with_both_variables_and_a_broken_networks_file_the_refusal_comes_first",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/streams.rs",
                name: "a_refusal_of_the_configuration_ends_a_stream_in_one_compact_line_in_json",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "with_a_label_the_vault_s_active_key_cannot_be_asked_to_sign",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "the_terminal_signs_with_the_vault_s_delegated_key_by_its_label_without_a_window",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "a_delegated_key_s_file_is_the_terminal_s_one_key",
            },
            Place::Test {
                file: "hosts/x-host-terminal/tests/process.rs",
                name: "the_terminal_signs_with_the_delegated_key_s_file_alone",
            },
        ],
    },
];

pub fn listed_test(number: u16) -> Option<&'static ListedTest> {
    TESTS.iter().find(|test| test.number == number)
}
