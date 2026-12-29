#!/usr/bin/env bash
# Cross-builds the standalone Windows x64 package from Linux, from the
# repository root: static libvpx, FFmpeg (demux/decode/scale only) and rlottie,
# then the client with animated stickers, GIF previews and colour emoji.
# Needs cargo-zigbuild, Zig 0.14.1, nasm, cmake, clang, git and Noto Color
# Emoji. The libraries are built once, in target/windows-media.
set -euo pipefail
zig version >/dev/null; nasm --version >/dev/null
root=$PWD
out=$root/target/windows-media
tools=$out/bin src=$out/src prefix=$out/prefix
font=${RUSTGRAM_EMOJI_FONT:-/usr/share/fonts/noto/NotoColorEmoji.ttf}
[[ -f $font ]] || { echo "Missing $font" >&2; exit 1; }
mkdir -p "$tools" "$src" "$prefix/lib/pkgconfig"

# longjmp only restores the registers: unwinding with SEH ends the process
# (0xc00000ff) in rlottie's rasterizer and in libvpx's error handling.
cat > "$tools/wcc" <<'SH'
#!/bin/bash
# zig's linker does not know these two; its PE output needs neither.
args=(); for a in "$@"; do case $a in -Wl,--pic-executable*|-Wl,--image-base*) ;; *) args+=("$a");; esac; done
exec zig cc -target x86_64-windows-gnu -D__USE_MINGW_SETJMP_NON_SEH "${args[@]}"
SH
printf '#!/bin/sh\nexec zig c++ -target x86_64-windows-gnu -D__USE_MINGW_SETJMP_NON_SEH "$@"\n' > "$tools/wcxx"
printf '#!/bin/sh\nexec zig ar "$@"\n' > "$tools/war"
printf '#!/bin/sh\nexec zig ranlib "$@"\n' > "$tools/wranlib"
chmod +x "$tools"/*
export PATH=$tools:$PATH
jobs=$(nproc)

if [[ ! -f $prefix/lib/libvpx.a ]]; then
  [[ -d $src/libvpx ]] || git clone -q --depth 1 -b v1.15.2 https://github.com/webmproject/libvpx.git "$src/libvpx"
  mkdir -p "$out/vpx" && cd "$out/vpx"
  CC=wcc CXX=wcxx LD=wcc AR=war AS=nasm STRIP=true "$src/libvpx/configure" --target=x86_64-win64-gcc --prefix="$prefix" \
    --disable-examples --disable-tools --disable-docs --disable-unit-tests --disable-vp8-encoder \
    --disable-vp9-encoder --enable-static --disable-shared --disable-multithread --disable-webm-io --disable-libyuv
  make -j"$jobs" && make install
fi

if [[ ! -f $prefix/lib/libavformat.a ]]; then
  if [[ ! -d $src/ffmpeg-9.1 ]]; then
    curl -fL -o "$src/ffmpeg.tar.xz" https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz
    echo "1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433  $src/ffmpeg.tar.xz" | sha256sum -c
    tar -C "$src" -xf "$src/ffmpeg.tar.xz"
  fi
  mkdir -p "$out/ffmpeg" && cd "$out/ffmpeg"
  # libvpx, because FFmpeg's own VP9 decoder drops the stickers' alpha.
  "$src/ffmpeg-9.1/configure" --prefix="$prefix" --enable-cross-compile --target-os=mingw32 --arch=x86_64 \
    --cc=wcc --cxx=wcxx --ld=wcc --ar=war --ranlib=wranlib --nm=llvm-nm --strip=true --windres=true --pkg-config=false \
    --extra-cflags="-I$prefix/include" --extra-ldflags="-L$prefix/lib" \
    --disable-everything --disable-autodetect --disable-programs --disable-doc --disable-network \
    --disable-avdevice --disable-avfilter --disable-swresample --disable-debug --enable-static --disable-shared \
    --enable-w32threads --enable-libvpx --enable-demuxer=matroska,mov,gif \
    --enable-decoder=libvpx_vp8,libvpx_vp9,vp8,vp9,h264,mpeg4,gif --enable-parser=vp8,vp9,h264,mpeg4video,gif
  make -j"$jobs" && make install
fi

if [[ ! -f $prefix/lib/librlottie.a ]]; then
  if [[ ! -d $src/rlottie ]]; then
    # The revision and patch of the rlottie-sys crate.
    git clone -q -b v0.2 https://github.com/Samsung/rlottie.git "$src/rlottie"
    git -C "$src/rlottie" -c user.name=nobody -c user.email=nobody cherry-pick 2d7b1fa2b005bba3d4b45e8ebfa632060e8a157a
  fi
  mkdir -p "$out/rlottie" && cd "$out/rlottie"
  cmake -Wno-dev -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_SYSTEM_NAME=Windows -DCMAKE_SYSTEM_PROCESSOR=x86_64 \
    -DCMAKE_C_COMPILER=wcc -DCMAKE_CXX_COMPILER=wcxx -DCMAKE_AR="$tools/war" -DCMAKE_RANLIB="$tools/wranlib" \
    -DBUILD_SHARED_LIBS=OFF -DLOTTIE_MODULE=OFF -DCMAKE_BUILD_TYPE=Release "$src/rlottie"
  make -j"$jobs" rlottie
  cp "$src"/rlottie/inc/*.h "$prefix/include/"
  cp librlottie.a "$prefix/lib/"
fi
cat > "$prefix/lib/pkgconfig/rlottie.pc" <<PC
Name: rlottie
Description: Lottie renderer
Version: 0.2
Libs: -L$prefix/lib -lrlottie -lc++
Cflags: -I$prefix/include
PC

cd "$root"
export RC_x86_64_pc_windows_gnu=llvm-windres
export RUSTGRAM_PACKAGE=1 RUSTGRAM_EMOJI_FONT=$font FFMPEG_DIR=$prefix
export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_LIBDIR=$prefix/lib/pkgconfig
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-L native=$prefix/lib -l static=vpx -l dylib=bcrypt"
# cargo-zigbuild adds zig's headers to bindgen, whose compiler intrinsics the
# system's clang cannot parse: its own go first, then the Windows ones.
# The defines leave out the AVX/AMX types, which bindgen cannot translate.
zig_lib=$(zig env | sed -n 's/.*"\?lib_dir"\?[:=] *"\([^"]*\)".*/\1/p')
env "BINDGEN_EXTRA_CLANG_ARGS_x86_64-pc-windows-gnu=-D__IMMINTRIN_H -D__X86INTRIN_H -isystem $(clang -print-resource-dir)/include -isystem $zig_lib/libc/include/any-windows-any" \
  cargo zigbuild --release --locked --no-default-features --features lottie,webm-stickers,bundled-emoji \
  --target x86_64-pc-windows-gnu --manifest-path experimental/egui-chat/Cargo.toml "$@"

# Goes next to the executable in the release.
{
  echo "Rustgram for Windows contains the software below. FFmpeg 9.1 is under the LGPL 2.1 or later; its"
  echo "source is at https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz, its build in packaging/egui-windows.sh."
  for file in "$src/ffmpeg-9.1/COPYING.LGPLv2.1" "$src/libvpx/LICENSE" "$src"/rlottie/licenses/COPYING.* \
    "${RUSTGRAM_EMOJI_LICENSE:-/usr/share/licenses/noto-fonts-emoji/LICENSE}"; do
    printf '\n==== %s ====\n\n' "${file#"$src/"}"
    cat "$file"
  done
} > "$out/THIRD-PARTY-LICENSES.txt"
