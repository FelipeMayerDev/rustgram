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

The native pair is pinned in `native/dependencies.lock`: Telegram Desktop
7.4.7, official tgcalls submodule `f0bffbb7ba91a4b95136f9bd9354d3eae9226b7a`,
and Arch `libtg_owt` `1:r513.a9d098a-1` (SHA-256 checked against the repository
database). The newer development tgcalls pin was not ABI-compatible with that
WebRTC archive. The C++ bridge uses ALSA on Linux and WebRTC Core Audio/WASAPI
on Windows. Windows ADM creation keeps COM initialized as MTA on its worker
thread.

The Linux archive is available as a package but remains extracted under
`/tmp/oxi-r16-native`; nothing was installed globally. The tgcalls source and
WebRTC archive are separate build inputs because Telegram does not publish a
standalone Linux `tgcalls` binary. The package also does not provide a Windows
archive, so Windows requires the same pinned tdesktop/tgcalls/WebRTC build from
an MSVC x64 host. Build artifacts are passed through explicit local paths:

```sh
TGCALLS_ROOT=/path/to/tgcalls-at-f0bffbb \
WEBRTC_ROOT=/path/to/tg_owt/include-root \
TGCALLS_LIB_DIR=/path/to/tdesktop-build/lib \
TGCALLS_LIB=lib_tgcalls TG_OWT_LIB=tg_owt \
cargo test -p voip-engine --features native-tgcalls
```

`TGCALLS_ROOT` must be checked out at the locked commit. `WEBRTC_ROOT` is the
tg_owt include root containing `api/` and `modules/`. The two library names must
identify tdesktop-built archives, and transitive libraries are passed through
`TGCALLS_EXTRA_LIBS` (for example `-lssl -lcrypto -lavcodec -lopus -lrnnoise
-lz -lpipewire-0.3`). On Windows, provide MSVC `.lib` artifacts from the same
toolchain and the matching WebRTC link set. If inputs are missing, the normal
crate remains buildable and explicitly unavailable; there is no fake audio
fallback.

Native C++ syntax and the tgcalls source library were built locally against the
extracted Linux package. This does not start ADM capture/playout; live audio
requires a real device. The Windows source path is present but still needs a
Windows x64/MSVC build. No microphone, Telegram account, or external call is
used by tests.
