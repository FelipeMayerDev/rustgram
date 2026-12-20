# voip-engine

Safe Rust boundary and C ABI shim for Telegram's official `tgcalls` one-to-one
engine. The Rust API does not implement Telegram's RPC or DH exchange: the
caller must supply the already-negotiated 256-byte key, endpoints, RTC servers,
call direction, and opaque signaling frames.

## API

`VoiceEngine::new()` returns `EngineError::Unavailable` unless this crate
was built with `--features native-tgcalls`. The real backend emits callbacks
through `take_events()` and supports `start`, opaque `send_signaling`, `set_muted`,
and synchronous `shutdown` (also called by `Drop`). `backend_status()` is the
availability source for UI/core; it never reports a mock backend as available.

## Native build inputs

The native pair is pinned in `native/dependencies.lock`: Telegram Desktop
7.4.7, official tgcalls submodule `f0bffbb7ba91a4b95136f9bd9354d3eae9226b7a`,
and tg_owt source commit `a9d098a8f126dff818889d56f4241d7d2aaac9c1`. The Arch
`libtg_owt` package (`1:r513.a9d098a-1`, SHA-256 checked against the repository
database) supplies matching headers, but its archive enables dummy audio. The
native build rejects that archive and requires TG OWT built with
`TG_OWT_BUILD_AUDIO_BACKENDS=ON`. The C++ bridge uses ALSA on Linux and WebRTC
Core Audio/WASAPI on Windows. Windows ADM creation keeps COM initialized as MTA
on its worker thread.

The package remained extracted under `/tmp/oxi-r16-native`; nothing was
installed globally. Build the pinned TG OWT source on the target platform with
real audio backends enabled (Linux example):

```sh
cmake -S /path/to/tg_owt-at-a9d098a -B /tmp/tg-owt-build \
  -DCMAKE_BUILD_TYPE=Release -DTG_OWT_BUILD_AUDIO_BACKENDS=ON \
  -DTG_OWT_USE_PIPEWIRE=OFF -DTG_OWT_USE_X11=OFF -DBUILD_SHARED_LIBS=OFF
cmake --build /tmp/tg-owt-build --parallel 4
```

The tgcalls source and WebRTC build are separate inputs because Telegram does
not publish a standalone Linux `tgcalls` binary. Windows requires the same
pinned tdesktop/tgcalls/WebRTC build from an MSVC x64 host. Build artifacts are
passed through explicit local paths:

```sh
cmake -S experimental/voip-engine/native/tgcalls -B /tmp/voip-tgcalls-build \
  -DTGCALLS_ROOT=/path/to/tgcalls-at-f0bffbb \
  -DCMAKE_PREFIX_PATH=/path/to/extracted-tg_owt/usr \
  -DVOIP_BUILD_LOOPBACK_TESTS=ON
cmake --build /tmp/voip-tgcalls-build --parallel 4
ctest --test-dir /tmp/voip-tgcalls-build --output-on-failure

TGCALLS_ROOT=/path/to/tgcalls-at-f0bffbb \
WEBRTC_ROOT=/path/to/tg_owt/include-root \
TGCALLS_LIB_DIR=/tmp/voip-tgcalls-build \
TG_OWT_LIB_DIR=/tmp/tg-owt-build \
TGCALLS_LIB=voip_tgcalls TG_OWT_LIB=tg_owt \
TGCALLS_EXTRA_LIBS_FILE=experimental/voip-engine/native/linux-extra-libs.txt \
cargo test -p voip-engine --features native-tgcalls

TGCALLS_ROOT=/path/to/tgcalls-at-f0bffbb \
WEBRTC_ROOT=/path/to/tg_owt/include-root \
TGCALLS_LIB_DIR=/tmp/voip-tgcalls-build \
TG_OWT_LIB_DIR=/tmp/tg-owt-build \
TGCALLS_LIB=voip_tgcalls TG_OWT_LIB=tg_owt \
TGCALLS_EXTRA_LIBS_FILE=experimental/voip-engine/native/linux-extra-libs.txt \
cargo test -p voip-engine --features test-audio
```

`TGCALLS_ROOT` must be checked out at the locked commit. `WEBRTC_ROOT` is the
tg_owt source include root containing `api/` and `modules/`. `TG_OWT_LIB_DIR`
must point to the TG OWT CMake build tree; its cache is checked for audio
backends enabled. The two library names must identify compatible archives, and transitive libraries are passed through
`TGCALLS_EXTRA_LIBS` or `TGCALLS_EXTRA_LIBS_FILE`. On Windows, provide MSVC `.lib` artifacts from the same
toolchain and the matching WebRTC link set. If inputs are missing, the normal
crate remains buildable and explicitly unavailable; there is no fake audio
fallback.

The supported `phoneCallProtocol.library_versions` are exported as
`SUPPORTED_PROTOCOL_VERSIONS` in source order: `10.0.0`, then `11.0.0`. The
core should use only this engine list for the call negotiation; `2.4.4` is not
returned by the pinned `InstanceV2ReferenceImpl`.

The default native bridge smoke test creates and drops a handle without
initializing the operating-system ADM. The `test-audio` feature injects the
pinned test ADM and synthetic tone source instead of ALSA. The Windows source
path is present but still needs a Windows x64/MSVC build. No microphone,
Telegram account, or external call is used by tests.

`VOIP_BUILD_LOOPBACK_TESTS=ON` adds an offline C++ two-instance P2P test.
`cargo test --features test-audio` exercises the Rust/C++ bridge with the same
synthetic tone ADM. Both tests cross-deliver opaque signaling frames in-process,
count captured and non-silent rendered frames at each peer, and wait for both
stop callbacks. The bridge then drains tgcalls' asynchronous media, network,
and worker cleanup tasks before freeing the callback context. Three complete
call cycles through the Rust bridge pass and the test process exits normally;
no `_exit` workaround is used.
