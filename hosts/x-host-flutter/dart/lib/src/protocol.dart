/// The messages of the engine's protocol (x-spec, decision X-23): a `call` and a `cancel` in,
/// `item`, `result` and `error` out. Every field of a message is required, `null` included, and
/// no other is taken, so the page's and the app's engines speak one shape.
library;

import 'dart:convert';

/// The consent a call brings: the engine never asks a person.
enum XConsent {
  /// Consent given in advance: a command runs without asking.
  given,

  /// Nobody to ask: a command whose plan needs consent ends with `consent_required`.
  none,
}

/// The reply that ends a call: its result or its failure.
sealed class XReply {
  const XReply();
}

/// The operation's response, as JSON decoded.
final class XResult extends XReply {
  const XResult(this.value);

  final Object? value;
}

/// The operation's failure: Korea's error with the effects that happened (decision X-16).
final class XFailure extends XReply {
  const XFailure({
    required this.code,
    required this.kind,
    required this.message,
    required this.effects,
  });

  /// The error's code, `identity_not_found` or `engine_stopped`, for example.
  final String code;

  /// The error's kind from Korea's list (`error_type` in the message): `not_found`, `conflict`, ...
  final String kind;

  final String message;

  /// What happened before the failure, as JSON decoded.
  final List<Object?> effects;
}

/// A message of the host that is no message of the protocol, or a stream that broke it.
final class XProtocolException implements Exception {
  const XProtocolException(this.message);

  final String message;

  @override
  String toString() => 'XProtocolException: $message';
}

/// The kinds of error of Korea (`ErrorKind` of korea-core, as `as_str` writes them): the values
/// of `error_type`.
const errorKinds = {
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
};

/// The `call` message of the call `id`, one line.
String callMessage(
  int id, {
  required String operation,
  required String? network,
  required String? key,
  required XConsent consent,
  required Map<String, Object?> input,
}) => jsonEncode({
  'call': {
    'id': id,
    'operation': operation,
    'network': network,
    'key': key,
    'consent': consent.name,
    'request': input,
  },
});

/// The `cancel` message of the call `id`, one line.
String cancelMessage(int id) => jsonEncode({
  'cancel': {'id': id},
});

/// One line the engine answers a call `id` with.
sealed class XLine {
  const XLine();
}

/// An `item` of the call's stream.
final class XItemLine extends XLine {
  const XItemLine(this.item);

  final Object? item;
}

/// The `result` or the `error` that ends the call.
final class XReplyLine extends XLine {
  const XReplyLine(this.reply);

  final XReply reply;
}

/// Reads `line` as a message of the call `id`; throws [XProtocolException] for anything else.
XLine readLine(int id, String line) {
  final Object? decoded;
  try {
    decoded = jsonDecode(line);
  } on FormatException {
    throw XProtocolException('the host sent a line that is no JSON: $line');
  }
  if (decoded is! Map<String, Object?>) {
    throw XProtocolException('the host sent a message that is no object: $line');
  }
  // An id is an integer in the JSON: `1.0` is the same number to Dart and no id to the engine.
  if (decoded['id'] is! int || decoded['id'] != id) {
    throw XProtocolException(
      'the host answered call $id with a message of ${decoded['id']}: $line',
    );
  }

  final keys = decoded.keys.toSet();
  if (keys.length == 2 && keys.contains('item')) {
    return XItemLine(decoded['item']);
  }
  if (keys.length == 2 && keys.contains('result')) {
    return XReplyLine(XResult(decoded['result']));
  }
  if (keys.length == 2 && keys.contains('error')) {
    return XReplyLine(_failure(decoded['error'], line));
  }
  throw XProtocolException('the host sent a message that is no item, result or error: $line');
}

XFailure _failure(Object? error, String line) {
  if (error is Map<String, Object?> &&
      error.length == 4 &&
      error['error_type'] is String &&
      errorKinds.contains(error['error_type']) &&
      error['code'] is String &&
      error['message'] is String &&
      error['effects'] is List<Object?>) {
    return XFailure(
      code: error['code']! as String,
      kind: error['error_type']! as String,
      message: error['message']! as String,
      effects: error['effects']! as List<Object?>,
    );
  }
  throw XProtocolException('the host sent an error without the shape of Korea\'s: $line');
}
