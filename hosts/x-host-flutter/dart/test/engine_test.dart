// The engine's client over the binding (decisions X-23, X-63): the examples of the contracts
// replayed through the mock binding, so the Dart shapes are the protocol's.

import 'dart:async';
import 'dart:convert';

import 'package:test/test.dart';
import 'package:x_host_flutter/testing.dart';
import 'package:x_host_flutter/x_host_flutter.dart';

import 'support.dart';

Future<(FakeXHostBinding, XEngine)> started() async {
  final binding = FakeXHostBinding();
  final engine = await XEngine.start(binding, networksJson: '[]');

  return (binding, engine);
}

void main() {
  test('x63_the_engine_starts_with_the_networks_json_the_app_gives', () async {
    final binding = FakeXHostBinding();

    await XEngine.start(binding, networksJson: '{"networks": []}');

    expect(binding.started, ['{"networks": []}']);
  });

  test('x63_a_start_the_host_refuses_throws_what_the_binding_throws', () async {
    final binding = FakeXHostBinding()..startError = StateError('networks_invalid');

    await expectLater(XEngine.start(binding, networksJson: 'nonsense'), throwsA(isA<StateError>()));
  });

  test('x63_the_reply_of_identity_query_show_is_the_example_s_response', () async {
    final (binding, engine) = await started();
    final shown = example(identityShow);
    final written = wire('the_identity_acme');
    binding.answerNext(FakeAnswer.lines(written.lines));

    final reply = await engine.call(
      'identity.query.show',
      network: 'localnet',
      consent: XConsent.given,
      input: shown['request']! as Map<String, Object?>,
    );

    expect(reply, isA<XResult>());
    expect((reply as XResult).value, shown['response']);
    expect(jsonDecode(binding.sent.single), {
      'call': {
        'id': 1,
        'operation': 'identity.query.show',
        'network': 'localnet',
        'key': null,
        'consent': 'given',
        'request': shown['request'],
      },
    });
    expect(jsonDecode(binding.sent.single), jsonDecode(written.call));
  });

  test('x63_a_stream_gives_its_items_in_order_before_the_reply', () async {
    final (binding, engine) = await started();
    final counted = example(countToThree);
    binding.answerNext(FakeAnswer.lines(wire('to_three').lines));
    final seen = <String>[];

    final call = engine.call(
      'fixture.stream.count',
      consent: XConsent.given,
      input: counted['request']! as Map<String, Object?>,
    );
    final delivered = call.items.forEach((item) => seen.add('item ${jsonEncode(item)}'));
    final replied = call.then((_) => seen.add('reply'));
    await Future.wait([delivered, replied]);

    expect(seen, [
      for (final item in counted['items']! as List<Object?>) 'item ${jsonEncode(item)}',
      'reply',
    ]);
  });

  test('x63_the_items_a_stream_gave_stay_for_a_caller_that_listens_after_the_reply', () async {
    final (binding, engine) = await started();
    final listed = example(labelsToTwo);
    binding.answerNext(FakeAnswer.lines(wire('to_two').lines));

    final call = engine.call(
      'fixture.stream.labels',
      consent: XConsent.given,
      input: listed['request']! as Map<String, Object?>,
    );
    final reply = await call;

    expect((reply as XResult).value, listed['response']);
    expect(await call.items.toList(), listed['items']);
  });

  test(
    'x63_a_stream_that_fails_gives_its_items_and_then_the_failure_with_code_kind_message',
    () async {
      final (binding, engine) = await started();
      final stopped = example(countStopsAtThree);
      binding.answerNext(FakeAnswer.lines(wire('stops_at_three').lines));

      final call = engine.call(
        'fixture.stream.count',
        consent: XConsent.given,
        input: stopped['request']! as Map<String, Object?>,
      );
      final items = await call.items.toList();
      final reply = await call;

      expect(items, stopped['items']);
      expect(reply, isA<XFailure>());
      final failure = reply as XFailure;
      expect(failure.code, 'count_stopped');
      expect(failure.kind, 'conflict');
      expect(failure.message, 'the count stopped at 3');
      expect(failure.effects, <Object?>[]);
    },
  );

  test('x63_a_second_listener_of_the_items_gets_a_state_error', () async {
    final (binding, engine) = await started();
    binding.answerNext(FakeAnswer.lines(wire('to_two').lines));

    final call = engine.call('fixture.stream.labels', consent: XConsent.given);
    final first = call.items.toList();

    expect(() => call.items.listen((_) {}), throwsStateError);
    expect(await first, example(labelsToTwo)['items']);
  });

  test('x63_a_failure_keeps_the_effects_that_happened', () async {
    final (binding, engine) = await started();
    final effects = [
      {'kind': 'file_written', 'path': 'a', 'bytes': 1},
    ];
    binding.answerNext(
      FakeAnswer.error({
        'error_type': 'conflict',
        'code': 'stopped',
        'message': 'stopped after one write',
        'effects': effects,
      }),
    );

    final reply = await engine.call('fixture.command.stamp', consent: XConsent.given);

    expect((reply as XFailure).effects, effects);
  });

  test('x63_every_call_has_an_id_of_its_own_and_gets_its_own_reply', () async {
    final (binding, engine) = await started();
    final shown = example(identityShow);

    final first = engine.call('identity.query.show', network: 'localnet', input: {'name': 'acme'});
    final second = engine.call('identity.query.show', network: 'localnet', input: {'name': 'beta'});
    binding.answerNext(FakeAnswer.example(shown));
    binding.answerNext(
      const FakeAnswer.error({
        'error_type': 'not_found',
        'code': 'identity_not_found',
        'message': 'no identity beta',
        'effects': <Object?>[],
      }),
    );

    expect(first.id, isNot(second.id));
    expect(await first, isA<XResult>());
    expect((await second as XFailure).code, 'identity_not_found');
    expect(
      binding.sent
          .map(
            (message) =>
                ((jsonDecode(message) as Map<String, Object?>)['call']!
                    as Map<String, Object?>)['id'],
          )
          .toList(),
      [first.id, second.id],
    );
  });

  test('x63_a_cancel_names_the_call_and_the_call_ends_with_the_failure_the_engine_gives', () async {
    final (binding, engine) = await started();
    binding.answerNext(
      const FakeAnswer.open(
        items: [
          {'number': 1},
        ],
      ),
    );

    final call = engine.call('fixture.stream.tail', consent: XConsent.given, input: {'from': 5});
    await call.items.first;
    await call.cancel();
    final reply = await call;

    expect(jsonDecode(binding.sent.last), {
      'cancel': {'id': call.id},
    });
    expect((reply as XFailure).code, 'cancelled');
  });

  test('x63_a_cancel_the_engine_cannot_read_is_a_protocol_error', () async {
    final (binding, engine) = await started();
    binding.cancelReply = '{"id": null, "error": {}}';

    await expectLater(engine.cancel(1), throwsA(isA<XProtocolException>()));
  });

  test('x63_stop_stops_the_host_and_gives_back_when_it_did', () async {
    final (binding, engine) = await started();

    await engine.stop();

    expect(binding.stops, 1);
  });

  test('x63_a_call_after_the_stop_gets_the_reply_the_host_gives_it', () async {
    final (binding, engine) = await started();
    await engine.stop();
    binding.answerNext(
      const FakeAnswer.error({
        'error_type': 'unavailable',
        'code': 'engine_stopped',
        'message': 'the engine stopped before the call ended',
        'effects': <Object?>[],
      }),
    );

    final reply = await engine.call('identity.query.show', network: 'localnet');

    expect((reply as XFailure).code, 'engine_stopped');
  });

  group('x63_a_line_that_is_no_message_of_the_protocol_ends_the_call_with_a_protocol_error', () {
    final lines = <String, List<String>>{
      'not_json': ['nonsense'],
      'a_reply_with_a_field_the_protocol_has_not': ['{"id": 1, "result": {}, "extra": 1}'],
      'a_reply_with_both_result_and_error': [
        '{"id": 1, "result": {}, "error": {"error_type": "x", "code": "x", "message": "x", "effects": []}}',
      ],
      'an_error_without_its_effects': [
        '{"id": 1, "error": {"error_type": "conflict", "code": "x", "message": "x"}}',
      ],
      'a_reply_of_another_call': ['{"id": 2, "result": {}}'],
      'an_item_of_another_call': ['{"id": 2, "item": {}}', '{"id": 1, "result": {}}'],
      'a_stream_that_ends_without_a_reply': ['{"id": 1, "item": {}}'],
    };

    for (final MapEntry(key: name, value: script) in lines.entries) {
      test(name, () async {
        final (binding, engine) = await started();
        binding.answerNext(FakeAnswer.lines(script));

        await expectLater(
          engine.call('identity.query.show', network: 'localnet'),
          throwsA(isA<XProtocolException>()),
        );
      });
    }
  });

  test('x63_the_reply_with_a_null_id_is_a_protocol_error_of_the_call_it_answers', () async {
    final (binding, engine) = await started();
    binding.answerNext(
      const FakeAnswer.lines([
        '{"id": null, "error": {"error_type": "bad_request", "code": "message_invalid", "message": "x", "effects": []}}',
      ]),
    );

    await expectLater(
      engine.call('identity.query.show', network: 'localnet'),
      throwsA(isA<XProtocolException>()),
    );
  });
}
