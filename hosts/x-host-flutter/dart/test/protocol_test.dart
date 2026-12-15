// The engine's protocol as the package writes it (decision X-23): one line of JSON per message,
// every field of a call present, `null` included, and a cancel by the call's id.

import 'dart:convert';

import 'package:test/test.dart';
import 'package:x_host_flutter/x_host_flutter.dart';

void main() {
  test('x63_a_call_is_one_line_with_every_field_of_the_protocol', () {
    final message = callMessage(
      7,
      operation: 'identity.query.show',
      network: 'localnet',
      key: null,
      consent: XConsent.given,
      input: {'name': 'acme'},
    );

    expect(message, isNot(contains('\n')));
    expect(jsonDecode(message), {
      'call': {
        'id': 7,
        'operation': 'identity.query.show',
        'network': 'localnet',
        'key': null,
        'consent': 'given',
        'request': {'name': 'acme'},
      },
    });
  });

  test('x63_a_call_of_an_operation_without_a_network_or_a_key_sends_null_for_both', () {
    final message = callMessage(
      1,
      operation: 'network.query.list',
      network: null,
      key: 'alice',
      consent: XConsent.none,
      input: <String, Object?>{},
    );

    expect(jsonDecode(message), {
      'call': {
        'id': 1,
        'operation': 'network.query.list',
        'network': null,
        'key': 'alice',
        'consent': 'none',
        'request': <String, Object?>{},
      },
    });
  });

  test('x63_a_cancel_is_one_line_with_the_id_of_its_call', () {
    final message = cancelMessage(7);

    expect(message, isNot(contains('\n')));
    expect(jsonDecode(message), {
      'cancel': {'id': 7},
    });
  });
}
