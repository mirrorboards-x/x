/// The binding of x's package to its host (x-spec, decision X-63): what the Rust crate
/// `x-host-flutter` exposes, as an abstract interface the app injects.
///
/// The app generates the bridge (flutter_rust_bridge) once, in its one library, and maps it to
/// these four operations; the package opens no bridge of its own. The messages are the engine's
/// JSON protocol (decision X-23), one line of text each. The vault's connector stays on the Rust
/// side: the app wires it in Rust, and nothing of it comes through here.
library;

/// The binding to the engine of the host.
abstract interface class XHostBinding {
  /// Starts the engine with the networks JSON `networksJson`, the network descriptions the app
  /// gives (the engine has none of its own). Completes when the engine is ready; throws, with
  /// the host's text, when it cannot start (`networks_invalid`, for one).
  Future<void> start(String networksJson);

  /// Sends the `call` message `message` to the engine now and gives the lines the engine
  /// answers it with: the `item` messages of a stream in order, then exactly one `result` or
  /// `error` message, the last line. The stream ends right after the reply line: the client gives
  /// the reply only when the stream ended, so a stream left open leaves the call waiting, and a
  /// line after the reply fails the call.
  Stream<String> call(String message);

  /// Sends the `cancel` message `message` to the engine now, behind every call sent before it.
  /// Gives a reply, text, only for a message the engine cannot read; otherwise `null`.
  Future<String?> cancel(String message);

  /// Stops the engine and completes once it ended: every running call is cancelled, and a call
  /// sent after this ends with `engine_stopped`.
  Future<void> stop();
}
