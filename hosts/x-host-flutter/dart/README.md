# x_host_flutter

The Dart package of x's Flutter host (x-spec, decisions X-23 and X-63): the engine's client over
an abstract binding to the host. It is a pure Dart package: no `android/`, no `ios/`, no platform
channel.

The app generates the `flutter_rust_bridge` bridge once, in its one Rust library (x forbids
`unsafe_code`, and two bridges in one library would duplicate symbols), and gives the package its
implementation of `XHostBinding` from the generated bindings. The vault's connector stays on the
Rust side: the app wires it in Rust when it starts the engine, and nothing of it comes through
Dart.

## The binding

`XHostBinding` has the four operations of the safe Rust API of `x-host-flutter`:

- `start(networksJson)` starts the engine with the network descriptions the app gives;
- `call(message)` sends a `call` message and gives the lines the engine answers: the `item`
  messages of a stream in order, then the one `result` or `error`; the stream ends right after
  that line, because the client gives the reply only when it ended (a stream left open leaves the
  call waiting, and a line after the reply fails it);
- `cancel(message)` sends a `cancel` message; it gives text only for a message the engine cannot
  read;
- `stop()` stops the engine.

The messages are the engine's JSON protocol of X-23, one line each.

## The client

```dart
final engine = await XEngine.start(binding, networksJson: networks);

final call = engine.call(
  'identity.query.show',
  network: 'localnet',
  consent: XConsent.given,
  input: {'name': 'acme'},
);
await for (final item in call.items) { /* a stream's items, in order */ }
switch (await call) {
  case XResult(:final value): /* the operation's response */
  case XFailure(:final code, :final kind, :final message, :final effects): /* its failure */
}

await call.cancel();
await engine.stop();
```

`call.items` is a single-subscription stream: the first listener gets every item, in order, also
the ones that came before it listened, and a second listener gets a `StateError`. A caller that
needs the items twice keeps the list (`await call.items.toList()`).

A call is a `Future<XReply>` that fails only when the host breaks the protocol
(`XProtocolException`, among it any line after the reply) or the binding throws; `call` itself
never throws. The reply is given when the host ended the call's lines; a failure of the operation
is an `XFailure`. The client holds no logic of the routers: it writes the messages, reads the lines
(strictly, as the engine does) and numbers the calls.

## Tests

`package:x_host_flutter/testing.dart` has `FakeXHostBinding`, a binding that answers from given
replies. The package's tests replay the contract examples of x (`routers/*/examples`,
`framework/*/examples`) through it, so the Dart shapes are the protocol's; `dart test` runs them in
this directory, with x's tree three levels above it.
