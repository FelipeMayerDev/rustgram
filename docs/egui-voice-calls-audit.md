# Egui 1:1 voice calls audit

The egui client does not currently have a Telegram VoIP backend. The call
buttons stay disabled until the app can complete the documented Telegram P2P
call flow and provide live capture, playback, and mute controls.

## Existing support

- `core/src/updates.rs` recognizes `phoneCallRequested` only to show an
  incoming-call notification. It does not retain a pending call or expose
  accept/reject controls.
- `native/src/voice_recording.rs` captures and encodes voice notes. It does not
  establish or feed a live VoIP connection.
- `experimental/egui-chat/src/audio_output.rs` and the GStreamer player handle
  local media playback, not bidirectional call audio.
- `grammers-tl-types` exposes Telegram's raw `phone.requestCall`,
  `phone.acceptCall`, `phone.confirmCall`, `phone.discardCall`, and signaling
  RPC types. Those definitions are transport objects; they do not implement
  the P2P key exchange, WebRTC connection, media path, or call lifecycle.

## Integration constraint

The Rust TgCalls project provides a P2P call flow over NTgCalls, but its public
integration takes a Ferogram client. This app uses grammers 0.12 and a local
sender fork. The call library is therefore not a drop-in dependency. NTgCalls
provides the native media engine, but wiring it directly would still require a
supported signaling adapter for this app's Telegram client and the library's
documented call lifecycle.

## Work needed before enabling the UI

1. Select or build a maintained call backend that supports this app's
   grammers-based client, current Telegram P2P protocol, and supported desktop
   platforms.
2. Integrate its call update stream with the app's runtime and UI, with
   explicit ringing, connecting, active, ending, and failed states.
3. Route accept, reject, mute, and hang-up through that backend, including
   Telegram RPC errors and remote call termination.
4. Add loopback or backend fixture tests for each lifecycle transition and
   package the native media dependencies for release builds.

Until those pieces are in place, `phoneCallRequested` remains a notification
only. The UI does not start, accept, or claim to mute a call.
