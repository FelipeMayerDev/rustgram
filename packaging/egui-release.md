# Rustgram Visual V2

The *Egui release* workflow builds both packages. Pushing a tag that matches the version in `experimental/egui-chat/Cargo.toml`, such as `v0.9.9`, also attaches them to a draft release; write its notes and publish it by hand. The *Release* workflow targets the separate Slint client.

The commands below do the same locally, from the repository root.

## Linux x64

Build on Arch Linux with the project's media development dependencies, GTK 3, Ayatana AppIndicator, GStreamer base, good and bad plugins (including the `soundtouch` plugin for pitch preserving voice speed), and appimagetool. The packaging script copies the runtime libraries, media plugins and license notices into a new directory under `target/v<version>`. It verifies the AppImage runtime against a pinned SHA-256 digest.

```sh
RUSTGRAM_PACKAGE=1 cargo build --release --locked --manifest-path experimental/egui-chat/Cargo.toml
APPIMAGETOOL="$HOME/.local/bin/appimagetool-x86_64.AppImage" packaging/egui-appimage.sh
```

For the Linux voice build, follow the [native engine instructions](../experimental/voip-engine/README.md)
and export the native build variables for both Cargo and the packaging script.
Use `WEBRTC_ROOT` pointing at the pinned tg_owt checkout's `src` directory.
Add `--features native-tgcalls` to the Linux Cargo command. The AppImage
includes both upstream license notices and the source revisions. To relink with
a modified tgcalls library, rebuild its archive, set `TGCALLS_LIB_DIR` to the
new build directory, then repeat the Cargo and AppImage commands.

## Windows x64

The standalone executable is cross-built on Linux with cargo-zigbuild, Zig 0.14.1, nasm, cmake, clang and Noto Color Emoji:

```sh
packaging/egui-windows.sh
```

The script builds static libvpx, FFmpeg (LGPL, demuxing, decoding and scaling only) and rlottie once, in `target/windows-media`, and enables `lottie` (animated stickers and emoji), `webm-stickers` (video stickers and moving GIF previews) and `bundled-emoji` (the same colour emoji as on Linux). Publish `target/windows-media/THIRD-PARTY-LICENSES.txt` with the executable. Extra arguments go to cargo, for example `--tests`. To relink with a modified FFmpeg, replace its archives in `target/windows-media/prefix/lib` and run the script again.

Without those features the client still builds, with still previews and the system's emoji:

```sh
RUSTGRAM_PACKAGE=1 cargo zigbuild --release --locked --no-default-features --target x86_64-pc-windows-gnu --manifest-path experimental/egui-chat/Cargo.toml
```

To build natively on Windows x64, use the MSVC Rust target:

```powershell
$env:RUSTGRAM_PACKAGE = "1"
cargo build --release --locked --no-default-features --target x86_64-pc-windows-msvc --manifest-path experimental/egui-chat/Cargo.toml
```

The egui Windows CI job checks this no-backend build and runs call UI fixtures. Enabling `native-tgcalls` additionally requires tgcalls at the revision pinned by `experimental/voip-engine`, plus matching tdesktop WebRTC headers and built archives for the same x64 toolchain. Build TG OWT from the pinned source with `TG_OWT_BUILD_AUDIO_BACKENDS=ON`; dummy audio archives are rejected. Set `TGCALLS_ROOT`, `WEBRTC_ROOT`, `TGCALLS_LIB_DIR`, `TG_OWT_LIB_DIR`, `TGCALLS_LIB`, `TG_OWT_LIB`, and `TGCALLS_EXTRA_LIBS_FILE` to those artifacts before enabling the feature. `TG_OWT_LIB_DIR` must point at its CMake build tree and can match `TGCALLS_LIB_DIR` when both archives share a build directory. Do not reuse Linux archives for the Windows build.

Distribute the standalone executable built for the selected ABI: `experimental/egui-chat/target/x86_64-pc-windows-gnu/release/rustgram-egui-chat.exe` for cargo-zigbuild, or `experimental/egui-chat/target/x86_64-pc-windows-msvc/release/rustgram-egui-chat.exe` for the native MSVC build. Package builds start the live Visual V2 client when launched without arguments or with a single `tg://` or `t.me` link. Explicit arguments still select the development modes.

## Telegram links

Package builds use one live window per profile. A later launch forwards a `tg://` or `t.me` link to the running client and exits; a launch without a link brings the existing window forward.

On Linux, after installing the AppImage desktop entry, register it as the `tg` handler:

```sh
xdg-mime default rustgram.desktop x-scheme-handler/tg
```

On Windows, import a registry file after replacing the executable path with its actual location:

```reg
Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\Classes\tg]
@="URL:Telegram Link"
"URL Protocol"=""

[HKEY_CURRENT_USER\Software\Classes\tg\shell\open\command]
@="\"C:\\path\\to\\rustgram-egui-chat.exe\" \"%1\""
```

This replaces Telegram Desktop as the `tg` handler for the current Windows user.

## Verification

Run `cargo test --locked --manifest-path experimental/egui-chat/Cargo.toml`. Test first launch with an empty profile. Never include account files or API keys. Compute SHA-256 checksums from the final uploads and verify the release points at the same commit as the build.
