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
