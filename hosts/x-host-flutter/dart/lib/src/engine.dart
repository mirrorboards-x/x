/// The engine's client over the binding (x-spec, decisions X-23, X-63): a thin, exact client of
/// the protocol. It holds no logic of the routers: it writes the messages, reads the lines and
/// numbers the calls.
library;

import 'dart:async';

import 'binding.dart';
import 'protocol.dart';

/// The engine of the host, started over `binding`.
final class XEngine {
  XEngine._(this._binding);

  /// Starts the engine of `binding` with the networks JSON `networksJson`; throws what the
  /// binding throws when the host refuses it.
  static Future<XEngine> start(XHostBinding binding, {required String networksJson}) async {
    await binding.start(networksJson);

    return XEngine._(binding);
  }

  final XHostBinding _binding;
  int _lastId = 0;

  /// Sends a call of `operation` (its id in the contract, `identity.query.show`) now. `network`
  /// and `key` are `null` for an operation that reaches no network and acts with no key;
  /// `input` is the operation's request. The call is a [Future] of its reply, which never fails
  /// for a failure of the operation: that is an [XFailure]. It fails with [XProtocolException]
  /// when the host breaks the protocol, and with what the binding throws or its stream throws.
  /// The method itself never throws: a call that cannot be written or sent is a failed future,
  /// and its id is used up.
  XCall call(
    String operation, {
    String? network,
    String? key,
    XConsent consent = XConsent.none,
    Map<String, Object?> input = const {},
  }) {
    _lastId += 1;
    final id = _lastId;
    // The binding is the app's code, and an input is the caller's: whatever they throw reaches
    // the caller as the failure of the call.
    try {
      final message = callMessage(
        id,
        operation: operation,
        network: network,
        key: key,
        consent: consent,
        input: input,
      );

      return XCall._(id, _binding.call(message), this);
    } on Object catch (error, stackTrace) {
      return XCall._failed(id, error, stackTrace, this);
    }
  }

  /// Cancels the running call `id`; the call ends with the failure the engine gives it. Cancelling
  /// a call that does not run does nothing. Throws [XProtocolException] when the engine cannot
  /// read the cancel.
  Future<void> cancel(int id) async {
    final reply = await _binding.cancel(cancelMessage(id));
    if (reply != null) {
      throw XProtocolException('the engine could not read the cancel of call $id: $reply');
    }
  }

  /// Stops the engine; completes once it ended. A call sent after this ends with
  /// `engine_stopped`.
  Future<void> stop() => _binding.stop();
}

/// A call that runs: a [Future] of its reply, with the items its stream gives before it.
///
/// The reply is given when the host ended the call's lines, so a line after the reply (an item, a
/// second reply, anything) fails the call with [XProtocolException]: X-23 allows one reply, last.
final class XCall implements Future<XReply> {
  XCall._(this.id, Stream<String> lines, this._engine) {
    _subscription = lines.listen(_read, onError: _fail, onDone: _ended);
  }

  XCall._failed(this.id, Object error, StackTrace stackTrace, this._engine) {
    unawaited(_items.close());
    _reply.completeError(error, stackTrace);
  }

  /// The call's number, the one its `cancel` carries.
  final int id;

  final XEngine _engine;
  StreamSubscription<String>? _subscription;

  // Synchronous, so that an item reaches its listener before the reply completes.
  final StreamController<Object?> _items = StreamController(sync: true);
  final Completer<XReply> _reply = Completer();
  XReply? _replied;

  /// The items of the call's stream, in order; the stream ends before the reply is given, and a
  /// listener that comes later still gets them all. A call that is no stream gives none.
  ///
  /// The stream has a single listener: a second `listen` (or a second `await for`) throws a
  /// [StateError]. A caller that wants its items twice keeps the list, `await call.items.toList()`.
  Stream<Object?> get items => _items.stream;

  /// Cancels this call.
  Future<void> cancel() => _engine.cancel(id);

  void _read(String line) {
    if (_replied != null) {
      _fail(XProtocolException('the host sent a line after the reply of call $id: $line'));

      return;
    }
    try {
      switch (readLine(id, line)) {
        case XItemLine(:final item):
          _items.add(item);
        case XReplyLine(:final reply):
          _replied = reply;
      }
    } on XProtocolException catch (error) {
      _fail(error);
    }
  }

  void _ended() {
    final reply = _replied;
    if (reply == null) {
      _fail(const XProtocolException('the host ended the call without a reply'));

      return;
    }
    if (_reply.isCompleted) {
      return;
    }
    unawaited(_items.close());
    _reply.complete(reply);
  }

  void _fail(Object error) {
    if (_reply.isCompleted) {
      return;
    }
    unawaited(_subscription?.cancel());
    unawaited(_items.close());
    _reply.completeError(error);
  }

  @override
  Stream<XReply> asStream() => _reply.future.asStream();

  @override
  Future<XReply> catchError(Function onError, {bool Function(Object error)? test}) =>
      _reply.future.catchError(onError, test: test);

  @override
  Future<R> then<R>(FutureOr<R> Function(XReply value) onValue, {Function? onError}) =>
      _reply.future.then(onValue, onError: onError);

  @override
  Future<XReply> timeout(Duration timeLimit, {FutureOr<XReply> Function()? onTimeout}) =>
      _reply.future.timeout(timeLimit, onTimeout: onTimeout);

  @override
  Future<XReply> whenComplete(FutureOr<void> Function() action) =>
      _reply.future.whenComplete(action);
}
