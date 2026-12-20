# voip-engine

Safe Rust boundary and C ABI shim for Telegram's official `tgcalls` one-to-one
engine. The Rust API does not implement Telegram's RPC or DH exchange: the
caller must supply the already-negotiated 256-byte key, endpoints, RTC servers,
call direction, and opaque signaling frames.

## API

`VoiceEngine::new()` returns `EngineError::Unavailable` unless this Linux crate
was built with `--features native-tgcalls`. The real backend emits callbacks
through `take_events()` and supports `start`, opaque `send_signaling`, `set_muted`,
and synchronous `shutdown` (also called by `Drop`). `backend_status()` is the
availability source for UI/core; it never reports a mock backend as available.

## Native build inputs

The tgcalls source revision is pinned in `native/dependencies.lock` to
`eee7f4cc783e13937f0bda8f9a8229027ce79898`. Official tgcalls does not have a
standalone Linux build or published Linux binary: it needs the WebRTC and
external libraries from a compatible Telegram Desktop build. No global install
or vendored 29 GB dependency tree is used by this crate. Build artifacts are
provided through explicit local paths:

```sh
TGCALLS_ROOT=/path/to/tgcalls \
WEBRTC_ROOT=/path/to/tdesktop/Telegram/SourceFiles/third-party/webrtc \
TGCALLS_LIB_DIR=/path/to/tdesktop-build/lib \
TGCALLS_LIB=lib_tgcalls \
cargo test -p voip-engine --features native-tgcalls
```

`TGCALLS_ROOT` must be checked out at the locked commit. `TGCALLS_LIB_DIR` and
`TGCALLS_LIB` must identify the tdesktop-built tgcalls archive and its
transitive libraries must also be linked through `TGCALLS_EXTRA_LIBS`. If they are not
provided, the normal crate remains buildable and explicitly unavailable. The
C++ bridge requests WebRTC's Linux ALSA ADM; it never falls back to fake audio.

This workspace run did not have a matching WebRTC/tdesktop build tree, so the
real native link and live audio path could not be exercised. Rust API behavior
and unavailable-backend reporting are tested without a microphone, account, or
network call.
