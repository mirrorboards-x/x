/// A binding for tests of the package and of the app: it records every message and answers by a
/// script, from given replies (decision X-63: the package is tested on a mock of its binding).
library;

import 'dart:async';
import 'dart:collection';
import 'dart:convert';

import '../binding.dart';

/// How the mock answers one call: items, then a result or an error, or a stream left open until
/// its cancel, or lines as they are.
final class FakeAnswer {
  /// Items, then the result `result`.
  const FakeAnswer.result(Object? this.result, {this.items = const []})
    : error = null,
      lines = null,
      open = false;

  /// Items, then the error `error` (`error_type`, `code`, `message`, `effects`).
  const FakeAnswer.error(Map<String, Object?> this.error, {this.items = const []})
    : result = null,
      lines = null,
      open = false;

  /// Items, then nothing until the call's cancel, which ends it with `cancelled`.
  const FakeAnswer.open({this.items = const []})
    : result = null,
      error = null,
      lines = null,
      open = true;

  /// Exactly these lines, with the call's id as they have it, and no more.
  const FakeAnswer.lines(List<String> this.lines)
    : items = const [],
      result = null,
      error = null,
      open = false;

  /// What a contract example holds (`routers/*/examples`): its `items`, then its `response` as
  /// the result or its `error`.
  factory FakeAnswer.example(Map<String, Object?> example) {
    final items = (example['items'] as List<Object?>?) ?? const <Object?>[];
    if (example.containsKey('error')) {
      return FakeAnswer.error(example['error']! as Map<String, Object?>, items: items);
    }

    return FakeAnswer.result(example['response'], items: items);
  }

  final List<Object?> items;
  final Object? result;
  final Map<String, Object?>? error;
  final List<String>? lines;
  final bool open;
}

/// A scriptable [XHostBinding]. Calls take the answers given to [answerNext] in order; a call
/// without one waits for the next, and a cancel or a stop ends it with `cancelled`.
final class FakeXHostBinding implements XHostBinding {
  /// Every networks JSON the engine was started with.
  final List<String> started = [];

  /// Every message `call` and `cancel` got, in order.
  final List<String> sent = [];

  /// How many times the engine was stopped.
  int stops = 0;

  /// What `start` throws, when a test lets the host refuse the networks.
  Object? startError;

  /// What `cancel` gives: `null`, as for a message the engine reads, unless a test says otherwise.
  String? cancelReply;

  final Queue<FakeAnswer> _answers = Queue();
  final Queue<(int, StreamController<String>)> _waiting = Queue();
  final Map<int, StreamController<String>> _open = {};

  /// The answers no call took yet.
  List<FakeAnswer> get unanswered => List.unmodifiable(_answers);

  /// Answers the oldest call that waits with `answer`, or the next call.
  void answerNext(FakeAnswer answer) {
    if (_waiting.isEmpty) {
      _answers.add(answer);
    } else {
      final (id, lines) = _waiting.removeFirst();
      _answer(id, lines, answer);
    }
  }

  @override
  Future<void> start(String networksJson) async {
    final error = startError;
    if (error != null) {
      throw error;
    }
    started.add(networksJson);
  }

  @override
  Stream<String> call(String message) {
    sent.add(message);
    final lines = StreamController<String>();
    final id = switch (jsonDecode(message)) {
      {'call': {'id': final int id}} => id,
      _ => throw ArgumentError.value(message, 'message', 'no call'),
    };
    if (_answers.isEmpty) {
      _waiting.add((id, lines));
    } else {
      _answer(id, lines, _answers.removeFirst());
    }

    return lines.stream;
  }

  void _answer(int id, StreamController<String> lines, FakeAnswer answer) {
    final given = answer.lines;
    if (given != null) {
      given.forEach(lines.add);
      unawaited(lines.close());

      return;
    }
    for (final item in answer.items) {
      lines.add(jsonEncode({'id': id, 'item': item}));
    }
    if (answer.open) {
      _open[id] = lines;

      return;
    }
    lines.add(
      jsonEncode({
        'id': id,
        if (answer.error == null) 'result': answer.result else 'error': answer.error,
      }),
    );
    unawaited(lines.close());
  }

  @override
  Future<String?> cancel(String message) async {
    sent.add(message);
    final id = switch (jsonDecode(message)) {
      {'cancel': {'id': final int id}} => id,
      _ => throw ArgumentError.value(message, 'message', 'no cancel'),
    };
    final lines = _open.remove(id) ?? _takeWaiting(id);
    if (lines != null) {
      _cancelled(id, lines);
    }

    return cancelReply;
  }

  /// The lines of the call `id` that waits for its answer, which no longer waits.
  StreamController<String>? _takeWaiting(int id) {
    final waiting = _waiting.toList();
    final index = waiting.indexWhere((entry) => entry.$1 == id);
    if (index < 0) {
      return null;
    }
    final (_, lines) = waiting.removeAt(index);
    _waiting
      ..clear()
      ..addAll(waiting);

    return lines;
  }

  /// Ends a call as the engine ends one that was cancelled: with `cancelled`, of the kind
  /// `cancelled`.
  void _cancelled(int id, StreamController<String> lines) {
    lines.add(
      jsonEncode({
        'id': id,
        'error': {
          'error_type': 'cancelled',
          'code': 'cancelled',
          'message': 'the caller cancelled the operation',
          'effects': <Object?>[],
        },
      }),
    );
    unawaited(lines.close());
  }

  /// Stops the engine as the real one does: every call that runs, open or still waiting for an
  /// answer, ends `cancelled`.
  @override
  Future<void> stop() async {
    stops += 1;
    for (final MapEntry(key: id, value: lines) in _open.entries.toList()) {
      _cancelled(id, lines);
    }
    _open.clear();
    while (_waiting.isNotEmpty) {
      final (id, lines) = _waiting.removeFirst();
      _cancelled(id, lines);
    }
  }
}
