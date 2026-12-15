// How the client reads what the host answers (decision X-23): one reply, after the items, and
// nothing after it; the shapes as strict as the engine writes them.

import 'dart:async';

import 'package:test/test.dart';
import 'package:x_host_flutter/testing.dart';
import 'package:x_host_flutter/x_host_flutter.dart';

/// A binding that gives the lines it was given in one burst: a synchronous stream that adds every
/// line and closes inside one task, as a bridge that has them all ready does. (`Stream.fromIterable`
/// gives one line per microtask, which is no burst.)
final class _Burst implements XHostBinding {
  _Burst(this.lines);

  final List<String> lines;

  @override
  Future<void> start(String networksJson) async {}

  @override
  Stream<String> call(String message) {
    final burst = StreamController<String>(sync: true);
    Timer.run(() {
      lines.forEach(burst.add);
      unawaited(burst.close());
    });

    return burst.stream;
  }

  @override
  Future<String?> cancel(String message) async => null;

  @override
  Future<void> stop() async {}
}

/// A binding whose first call throws, and whose next ones answer with a result.
final class _ThrowsOnce implements XHostBinding {
  bool thrown = false;
  final List<String> sent = [];

  @override
  Future<void> start(String networksJson) async {}

  @override
  Stream<String> call(String message) {
    sent.add(message);
    if (!thrown) {
      thrown = true;
      throw StateError('the bridge is gone');
    }

    return Stream.value('{"id": 2, "result": {}}');
  }

  @override
  Future<String?> cancel(String message) async => null;

  @override
  Future<void> stop() async {}
}

Future<XCall> callOn(XHostBinding binding) async {
  final engine = await XEngine.start(binding, networksJson: '[]');

  return engine.call('identity.query.show', network: 'localnet');
}

const korea = [
  'bad_request',
  'unauthorized',
  'forbidden',
  'not_found',
  'conflict',
  'gone',
  'payload_too_large',
  'internal',
  'bad_gateway',
  'unavailable',
  'cancelled',
];

String errorLine(String kind) =>
    '{"id": 1, "error": {"error_type": "$kind", "code": "x", "message": "x", "effects": []}}';

void main() {
  group('x63_a_line_after_the_reply_fails_the_call_with_a_protocol_error', () {
    final lines = <String, List<String>>{
      'an_item': ['{"id": 1, "result": {}}', '{"id": 1, "item": {}}'],
      'a_second_reply': ['{"id": 1, "result": {}}', '{"id": 1, "result": {}}'],
      'a_second_error': ['{"id": 1, "result": {}}', errorLine('conflict')],
      'a_line_that_is_no_message': ['{"id": 1, "result": {}}', 'nonsense'],
    };

    for (final MapEntry(key: name, value: script) in lines.entries) {
      test(name, () async {
        final binding = FakeXHostBinding()..answerNext(FakeAnswer.lines(script));
        final call = await callOn(binding);

        await expectLater(call, throwsA(isA<XProtocolException>()));
      });
    }
  });

  test('x63_the_reply_comes_when_the_host_ended_the_call_after_it', () async {
    final call = await callOn(_Burst(['{"id": 1, "result": {"a": 1}}']));

    expect(((await call) as XResult).value, {'a': 1});
  });

  test('x63_a_burst_of_lines_gives_every_item_before_the_reply_to_a_caller_of_both', () async {
    final call = await callOn(
      _Burst([
        '{"id": 1, "item": 1}',
        '{"id": 1, "item": 2}',
        '{"id": 1, "item": 3}',
        '{"id": 1, "result": {}}',
      ]),
    );
    final seen = <String>[];

    await Future.wait([
      call.items.forEach((item) => seen.add('item $item')),
      call.then((_) => seen.add('reply')),
    ]);

    expect(seen, ['item 1', 'item 2', 'item 3', 'reply']);
  });

  test('x63_a_call_awaited_first_still_leaves_its_items_for_a_late_listener', () async {
    final call = await callOn(_Burst(['{"id": 1, "item": 1}', '{"id": 1, "result": {}}']));

    await call;

    expect(await call.items.toList(), [1]);
  });

  test('x63_an_error_with_a_fifth_field_is_no_error_of_the_protocol', () async {
    final binding = FakeXHostBinding()
      ..answerNext(
        const FakeAnswer.lines([
          '{"id": 1, "error": {"error_type": "conflict", "code": "x", "message": "x", '
              '"effects": [], "more": 1}}',
        ]),
      );
    final call = await callOn(binding);

    await expectLater(call, throwsA(isA<XProtocolException>()));
  });

  test('x63_an_id_is_an_integer_in_the_json_and_1_0_is_not', () async {
    final call = await callOn(_Burst(['{"id": 1.0, "result": {}}']));

    await expectLater(call, throwsA(isA<XProtocolException>()));
  });

  test('x63_every_kind_of_korea_is_an_error_type_the_reader_takes', () async {
    for (final kind in korea) {
      final call = await callOn(_Burst([errorLine(kind)]));

      expect(((await call) as XFailure).kind, kind);
    }
  });

  test('x63_an_error_type_outside_the_kinds_of_korea_is_refused', () async {
    final call = await callOn(_Burst([errorLine('not_a_kind')]));

    await expectLater(call, throwsA(isA<XProtocolException>()));
  });

  test('x63_a_binding_that_throws_fails_the_returned_future_and_uses_up_the_id', () async {
    final binding = _ThrowsOnce();
    final engine = await XEngine.start(binding, networksJson: '[]');

    late final XCall first;
    expect(() => first = engine.call('identity.query.show', network: 'localnet'), returnsNormally);
    await expectLater(first, throwsA(isA<StateError>()));
    final second = engine.call('identity.query.show', network: 'localnet');

    expect(second.id, 2);
    expect(await second, isA<XResult>());
  });

  test(
    'x63_an_input_that_cannot_be_encoded_fails_the_returned_future_and_uses_up_the_id',
    () async {
      final binding = FakeXHostBinding();
      final engine = await XEngine.start(binding, networksJson: '[]');

      late final XCall first;
      expect(
        () => first = engine.call('identity.query.show', input: {'name': Object()}),
        returnsNormally,
      );
      await expectLater(first, throwsA(isA<Object>()));
      unawaited(engine.call('identity.query.show'));

      expect(first.id, 1);
      expect(binding.sent.single, contains('"id":2'));
    },
  );
}
