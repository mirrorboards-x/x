import 'dart:convert';
import 'dart:io';

/// A contract example of x as the file holds it (`routers/*/examples`, `framework/*/examples`):
/// its `request`, then `response`, or the `items` of a stream and its `response` or `error`.
///
/// `flutter test` and `dart test` run in the package's directory, which lies three levels under
/// x's root.
Map<String, Object?> example(String path) {
  final text = File('../../../$path').readAsStringSync();

  return jsonDecode(text) as Map<String, Object?>;
}

/// The example of the identity router the tests replay: `identity.query.show`.
const identityShow = 'routers/x-router-identity/examples/_query/show/the_identity_acme.json';

/// The streams of the test router, in the framework: `fixture.stream.count` and
/// `fixture.stream.labels`.
const countToThree = 'framework/x-fixture-router/examples/_stream/count/to_three.json';
const countStopsAtThree = 'framework/x-fixture-router/examples/_stream/count/stops_at_three.json';
const labelsToTwo = 'framework/x-fixture-router/examples/_stream/labels/to_two.json';

/// What the engine wrote for a contract example, as `test/fixtures/engine_lines.json` holds it:
/// the `call` line it was sent and the lines it answered with, the `item` lines and then the one
/// `result` or `error` line. The file is written by `tests/wire_lines.rs` of the Rust crate from
/// the engine's own output, which fails when the file differs.
final class Wire {
  const Wire(this.call, this.lines);

  final String call;
  final List<String> lines;
}

/// The lines of the example `name` (its file name without `.json`).
Wire wire(String name) {
  final all = jsonDecode(File('test/fixtures/engine_lines.json').readAsStringSync());
  final entry = (all as Map<String, Object?>)[name]! as Map<String, Object?>;

  return Wire(entry['call']! as String, (entry['lines']! as List<Object?>).cast<String>());
}
