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

## Telegram's official tgcalls engine

The official [`TelegramMessenger/tgcalls`](https://github.com/TelegramMessenger/tgcalls)
API is a C++ media engine, not a Telegram client or a C ABI. Its `Instance`
descriptor takes an already negotiated encryption key, RTC servers and
endpoints, and exposes callbacks for signaling bytes, connection state, and
audio levels. The host must implement the Telegram RPC and key exchange around
it. Its public C++ surface also includes WebRTC types, such as
`AudioDeviceModule` and `TaskQueueFactory`, so a Rust integration needs a C++
shim.

The only C ABI found in the official source checkout is
`tgcalls/v2wasm/CallCoreABI.h`. That header describes a pump boundary for the
WASM/test harness; it explicitly leaves signaling framing and transport
security to its host and does not carry key material. It is not a desktop
VoIP C ABI suitable for calling from this app.

The current `InstanceV2ReferenceImpl` also expects the host to supply an audio
device module outside iOS; without `createAudioDeviceModule`, its platform
fallback returns null. `addExternalAudioSamples` can feed outgoing audio, but
it does not provide a remote audio playback callback. The egui client has no
WebRTC audio device module or playback bridge today.

The tdesktop build includes a large set of tgcalls sources and links its
`external_webrtc`, FFmpeg, OpenSSL, Opus, rnnoise and zlib targets. This
workspace does not include those WebRTC headers/libraries or a C++ host audio
module. Its AppImage script would also need to package the new runtime
dependencies and provide the LGPLv3 notices/source/relink path.

## Rust TgCalls and NTgCalls

The Rust TgCalls project provides a higher-level P2P flow over NTgCalls, but
its public integration takes a Ferogram client. This app uses grammers 0.12 and
a local sender fork. The NTgCalls Rust binding is a separate native media
engine and its `ntgcalls-sys` build script downloads platform static libraries;
the upstream also publishes C headers and shared/static archives. That route
could reduce the amount of DH/WebRTC plumbing to port, but it is not the
requested official Telegram engine and its LGPLv3 distribution/relink terms
still apply.

NTgCalls is not substituted for official tgcalls here.

## Work needed before enabling the UI

1. Pin the tdesktop-compatible tgcalls and WebRTC revisions and add a
   reproducible native build target for Linux.
2. Add a C++ shim with an explicitly supported ABI plus a real WebRTC audio
   device module for capture and playout.
3. Implement Telegram's P2P RPC/DH lifecycle on grammers and connect its
   update stream to tgcalls' signaling callbacks.
4. Integrate ringing, connecting, active, ending and failed states; route
   accept, reject, mute and hang-up through the engine and handle remote
   termination/errors.
5. Add loopback/backend fixture tests and package the native dependencies,
   LGPL notices, source and relink instructions for AppImage.

These prerequisites are absent from this workspace, so a functional
implementation cannot be built or verified here without adding the full
native dependency stack and host audio module. `phoneCallRequested` remains a
notification only. The UI does not start, accept, or claim to mute a call.

## Source references

- [Official Telegram tgcalls `Instance` API](https://github.com/TelegramMessenger/tgcalls/blob/development/tgcalls/Instance.h)
- [Official Telegram tgcalls call-core ABI](https://github.com/TelegramMessenger/tgcalls/blob/development/tgcalls/v2wasm/CallCoreABI.h)
- [tdesktop tgcalls build target](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/cmake/lib_tgcalls.cmake)
- [NTgCalls build and native library distribution](https://github.com/pytgcalls/ntgcalls/blob/master/README.md)
- [NTgCalls LGPLv3 license](https://github.com/pytgcalls/ntgcalls/blob/master/LICENSE)
- [Telegram 1:1 call API flow](https://core.telegram.org/api/calls)
