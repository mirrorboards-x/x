// The mock binding answers as the engine does (decisions X-23, X-63), so a test of an app that
// runs on it sees what a real engine would show.

import 'package:test/test.dart';
import 'package:x_host_flutter/testing.dart';
import 'package:x_host_flutter/x_host_flutter.dart';

void main() {
  test('x63_a_cancelled_call_ends_with_the_kind_cancelled_of_korea', () async {
    final binding = FakeXHostBinding()..answerNext(const FakeAnswer.open());
    final engine = await XEngine.start(binding, networksJson: '[]');

    final call = engine.call('fixture.stream.tail');
    await call.cancel();
    final failure = (await call) as XFailure;

    expect((failure.code, failure.kind), ('cancelled', 'cancelled'));
  });

  test('x63_a_stop_ends_every_open_call_with_cancelled', () async {
    final binding = FakeXHostBinding()
      ..answerNext(const FakeAnswer.open())
      ..answerNext(const FakeAnswer.open());
    final engine = await XEngine.start(binding, networksJson: '[]');
    final first = engine.call('fixture.stream.tail');
    final second = engine.call('fixture.stream.tail');

    await engine.stop();

    expect(((await first) as XFailure).code, 'cancelled');
    expect(((await second) as XFailure).code, 'cancelled');
  });

  test('x63_a_stop_while_a_call_waits_for_its_answer_ends_it_with_cancelled', () async {
    final binding = FakeXHostBinding();
    final engine = await XEngine.start(binding, networksJson: '[]');
    final waiting = engine.call('identity.query.show', network: 'localnet');

    await engine.stop();

    expect(((await waiting) as XFailure).kind, 'cancelled');
  });

  test('x63_a_cancel_of_a_call_that_waits_for_its_answer_ends_it_with_cancelled', () async {
    final binding = FakeXHostBinding();
    final engine = await XEngine.start(binding, networksJson: '[]');
    final waiting = engine.call('identity.query.show', network: 'localnet');

    await waiting.cancel();

    final failure = (await waiting.timeout(const Duration(seconds: 5))) as XFailure;
    expect((failure.code, failure.kind), ('cancelled', 'cancelled'));
  });

  test('x63_an_answer_given_after_the_cancel_of_a_waiting_call_is_not_taken_by_it', () async {
    final binding = FakeXHostBinding();
    final engine = await XEngine.start(binding, networksJson: '[]');
    final waiting = engine.call('identity.query.show', network: 'localnet');
    await waiting.cancel();

    binding.answerNext(const FakeAnswer.result({'a': 1}));

    expect(((await waiting) as XFailure).kind, 'cancelled');
    expect(binding.unanswered, hasLength(1));
  });
}
