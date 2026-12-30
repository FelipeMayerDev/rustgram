#!/usr/bin/env bash
# Run from the repository root after RUSTGRAM_PACKAGE=1 cargo build --release
# --locked --manifest-path experimental/egui-chat/Cargo.toml on Arch x86_64.
set -euo pipefail
version=$(sed -n '/^\[package\]$/,/^\[/s/^version = "\(.*\)"/\1/p' experimental/egui-chat/Cargo.toml)
[[ -n "$version" && "$version" != *$'\n'* ]] || { echo "Invalid package version" >&2; exit 1; }
out="$PWD/target/v$version"
mkdir -p "$out"
app=$(mktemp -d "$out/Rustgram.XXXXXXXX.AppDir")
lib="$app/usr/lib"
licenses="$app/usr/share/licenses"
mkdir -p "$app/usr/bin" "$lib/gstreamer-1.0" "$licenses"
install -m755 experimental/egui-chat/target/release/rustgram-egui-chat "$app/usr/bin/rustgram"
strip --strip-unneeded "$app/usr/bin/rustgram"
cp LICENSE "$licenses/Rustgram.txt"
if [[ -n "${TGCALLS_ROOT:-}" ]]; then
  cp "$TGCALLS_ROOT/LICENSE" "$licenses/tgcalls-LGPL-3.0.txt"
  cp "${WEBRTC_ROOT:?}/../LICENSE" "$licenses/tg_owt.txt"
  cp experimental/voip-engine/native/dependencies.lock "$licenses/voip-sources.txt"
  cp experimental/voip-engine/README.md "$licenses/voip-build.md"
fi
cp native/icons/icon.png "$app/rustgram.png"
ln -s rustgram.png "$app/.DirIcon"
cat > "$app/rustgram.desktop" <<'DESKTOP'
[Desktop Entry]
Name=Rustgram
Type=Application
Exec=rustgram %u
Icon=rustgram
Terminal=false
Categories=Network;InstantMessaging;
MimeType=x-scheme-handler/tg;
DESKTOP
cat > "$app/AppRun" <<'RUN'
#!/bin/sh
set -eu
root=$(dirname "$(readlink -f "$0")")
lib="$root/usr/lib"
export GST_PLUGIN_SYSTEM_PATH_1_0="$lib/gstreamer-1.0"
export GST_PLUGIN_PATH_1_0=""
export GST_REGISTRY_FORK=no
export GST_REGISTRY_1_0="${XDG_CACHE_HOME:-$HOME/.cache}/rustgram-gst-x86_64.bin"
exec "$lib/ld-linux-x86-64.so.2" --library-path "$lib" "$root/usr/bin/rustgram" "$@"
RUN
chmod +x "$app/AppRun"
plugins=(app coreelements playback typefindfunctions autodetect alsa pulseaudio
  audioconvert audioparsers audioresample volume opus ogg isomp4 matroska
  videoconvertscale videoparsersbad soundtouch vpx aom openh264 faad wavparse mpg123 gio)
for name in "${plugins[@]}"; do
  cp -L "/usr/lib/gstreamer-1.0/libgst$name.so" "$lib/gstreamer-1.0/"
done
# Use a matched loader and libc without exporting LD_LIBRARY_PATH to other apps.
cp -L /usr/lib/{ld-linux-x86-64.so.2,libayatana-appindicator3.so.1} "$lib/"
ldd "$app/usr/bin/rustgram" "$lib"/gstreamer-1.0/*.so "$lib/libayatana-appindicator3.so.1" > "$app/deps"
if grep 'not found' "$app/deps"; then exit 1; fi
awk '$2=="=>" && $3 ~ /^\// {print $3}' "$app/deps" | sort -u > "$app/libs"
while read -r file; do cp -L "$file" "$lib/"; done < "$app/libs"
pacman -Qqo $(cat "$app/libs") /usr/lib/gstreamer-1.0/libgstplayback.so \
  /usr/lib/gstreamer-1.0/libgstsoundtouch.so /usr/lib/libayatana-appindicator3.so.1 \
  | sort -u > "$app/packages"
pacman -Q $(cat "$app/packages") > "$licenses/packages.txt"
while read -r package; do
  if [[ -d /usr/share/licenses/$package ]]; then cp -rL "/usr/share/licenses/$package" "$licenses/"; fi
done < "$app/packages"
cp -r /usr/share/licenses/spdx "$licenses/"
unlink "$app/deps"
unlink "$app/libs"
unlink "$app/packages"
if [[ ! -f "$out/runtime" ]]; then
  curl -fLsS https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64 -o "$out/runtime"
fi
echo "617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46  $out/runtime" | sha256sum -c -
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "${APPIMAGETOOL:-appimagetool}" --runtime-file "$out/runtime" "$app" "$out/Rustgram-$version-x86_64.AppImage"
