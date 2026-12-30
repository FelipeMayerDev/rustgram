# Spike: decoding webm/VP9 in Rustgram (video stickers & video)

**Status**: evidence for the follow-up declared by PR #143. Nothing here is
wired into the app; the spike lived in `spike/webm-decode` (own Cargo
workspace, gitignored media, throwaway by design). Refs #7 (media 1:1).

**Machine**: Arch Linux (omarchy), Wayland, ffmpeg 9.1 / GStreamer 1.28.9
system packages, rustc 1.100, 14 cores. All numbers from this box;
`spike/measure.sh` and `spike/measure_builds.sh` reproduce them.

## The problem shape

Two distinct decode workloads, one decision:

| Workload | Content | Rate | Notes |
|---|---|---|---|
| Video stickers | webm, **VP9 + alpha** (Telegram encodes alpha as BlockAdditional), some VP8, ~240p | ≤ 2 concurrent (app's `ACTIVE_LIMIT`), 30 fps, tiny files | frames → `ColorImage` → `ctx.load_texture`, exactly the `sticker_anim.rs` off-thread pattern |
| Real video playback | webm/mp4, up to 720p+ | 1 at a time, seek/volume/speed | **already solved**: `video::Player` with GStreamer `playbin` on Linux (`native/src/video/linux.rs`, used by `chat_playback.rs`) |

So the spike is really about the sticker loop; playback stays on the
existing backend. Any sticker decoder must produce **premultiplied-able
RGBA with alpha** — Telegram webm stickers are transparent, and the alpha
plane is carried in Matroska `BlockAdditional` (`alpha_mode=1`), not in the
main VP9 frame. This single fact eliminates one option outright (below).

## Options evaluated

All were prototyped as working decoders in `spike/webm-decode/src/`
(`pipe.rs`, `sidecar.rs`, `gst.rs`, `libav.rs`, `pure.rs`), each behind a
cargo feature so per-option cost is isolated. Metrics: steady ms/frame
(demux+decode+convert, per-core, 3 passes × 180 frames after warmup),
end-to-end pass wall, cold first-frame latency, peak RSS, dependency tree,
clean build time.

### (a-variant) Hand-rolled ffmpeg pipe — `pipe.rs`, **zero new crates**

Spawn `ffmpeg -i x.webm -map 0:v:0 -f rawvideo -pix_fmt rgba pipe:1`,
`read_exact` frames off stdout. ~90 lines total, std-only.

- Steady ms/frame: pipe transfer only (see table) — the decode CPU lives in
  the child.
- **Memory**: the app side is tiny (~3–10 MB), but **each playing sticker
  carries a full ffmpeg child at ~75 MB (240p) / ~190 MB (720p) RSS**.
- Cold start per file: ~40–170 ms (spawn + probe + first frame).
- Alpha: ffmpeg decodes VP9+alpha (`alpha_mode=1`) — with `-pix_fmt rgba`
  the pipe emits transparent RGBA. (ffmpeg cannot *encode* alpha stickers,
  so the spike verified the tag handling, not a round-trip.)
- License: none (spawns system binary). App stays clean.
- Integration: per-sticker worker thread owns a `Child`; kill on stop —
  drops into the existing `Worker { stop, frames }` shape unchanged.
- Gotchas: needs ffmpeg present (fine on Arch; on Windows/macOS the binary
  must be bundled — tdesktop ships its own ffmpeg for exactly this reason).

### (a) `ffmpeg-sidecar` crate 2.7.1 — `sidecar.rs`

Same architecture as `pipe`, plus a builder, an event-parsing iterator and
ffmpeg auto-download (Windows-oriented).

- **Default features pull a TLS stack** (`ureq`+`rustls`+`aws-lc-rs`, 49
  crates) for the auto-download we don't need on Arch. With
  `default-features = false` it is just `anyhow` + the crate (2 crates).
- Measured slower startup than the hand-rolled pipe (its iterator spawns a
  thread and parses ffmpeg's stderr line protocol); per-frame cost matches.
- Adds nothing over `pipe.rs` on Linux, and the child-process memory story
  is identical. License MIT.

### (b) Pure-Rust stack: `symphonia-format-mkv` 0.6.1 + `rusty_vp9` 0.3.0 — `pure.rs`

No C at runtime, no child process: demux with symphonia, decode with
rusty_vp9, YUV→RGBA by hand (limited-range BT.601, ~30 lines).

- **Memory: the winner** — 6 MB (240p) / 26 MB (720p) peak RSS, no child.
- 240p speed is fine for stickers; 720p single-thread is marginal under
  load (see table).
- **Correctness: not there yet.** rusty_vp9 claims bit-exactness on the
  315 libvpx conformance vectors, but against *real libvpx-encoded* clips
  the decoded planes diverge from libvpx (ffmpeg): chroma often exact,
  Y-plane errors concentrated at block/frame edges (a loop-filter edge
  handling difference), giving 12 dB PSNR on frame 0 of the 240p clip and
  ~54 dB by frame 100 — bit-exact on a solid-color clip. Risk: visible
  artifacts on some real stickers, silently.
- **Alpha: hard blocker.** `symphonia-format-mkv` parses `BlockAdditional`
  in its EBML schema but never exposes it through any API, and rusty_vp9
  has no alpha path. Real Telegram stickers would render with black boxes.
  (Pure VP8 exists separately — `vp8-decoder` 0.1.3, 133k downloads,
  RFC 6386 conformance-tested — but inherits the same alpha gap.)
- Licenses: rusty_vp9 Apache-2.0; symphonia-format-mkv **MPL-2.0**
  (file-level copyleft — fine for the app, worth noting for the policy).

### (c) libav bindings: `ffmpeg-sys-next` 9.1.1 — `libav.rs`

Raw FFI over the system `libavformat/libavcodec/libswscale` (dynamic link,
so the LGPL libav libs stay external — the app's license posture is
unchanged). ~190 lines of unsafe in one file; in the app this hides behind
a small safe `StickerDecoder` wrapper.

- **Fastest decoder in the spike**: 0.02 ms/frame (240p VP9), ~1.2 ms/frame
  (720p), in-process, no pipes.
- **Dependency tree: 2 crates** (`ffmpeg-sys-next` + `libc`) plus bindgen at
  build time (needs `libclang` — present on Arch; ffmpeg 9.1 headers ship
  with the normal `ffmpeg` package, no extra `-dev` install).
- Alpha: the matroska demuxer exposes `alpha_mode`; the VP9 decoder emits
  `yuva420p`; `sws_scale` → RGBA carries transparency. Same engine tdesktop
  itself uses for webm stickers.
- **Byte-exact parity**: all 540 decoded frames (240p, 3 passes) match the
  ffmpeg CLI's output checksum-for-checksum; dumped frames are identical
  bytes. Whatever the app would see, tdesktop sees too.
- Gotchas: unsafe FFI (isolated); libav ABI moves with ffmpeg major
  versions, so `ffmpeg-sys-next` must track the version Arch ships (9.1 now
  — matching crate exists today); cross-platform needs libav present or
  bundled on Windows/macOS (same story tdesktop already solved).

### (d) GStreamer (already in the tree) — `gst.rs`

`filesrc ! decodebin ! videoconvert ! video/x-raw,format=RGBA ! appsink`,
free-running (`sync=false`), pull per frame. **Not a new dependency** —
egui-chat already links `gstreamer` 0.25 crates on Linux (feature
`gstreamer`, used by chat playback), and the system runs GStreamer 1.28.

- 0.2–2 ms/frame steady; **`decodebin` autoplugs `vavp9dec` (VA-API) on
  this machine, i.e. hardware decode by default** — the per-frame CPU cost
  measured is mostly scheduling/waiting on the Intel iGPU, which explains
  why it stays flat from 240p to 720p.
- Memory: **36 MB (240p) / 60 MB (720p)** per pipeline — the plugin/glib
  runtime is the price; ×2 concurrent stickers ≈ up to ~120 MB.
- Cold start after preroll ~5 ms; plugin load once per process.
- Output is the hardware decoder's rounding, not libvpx's — raw planes
  differ from ffmpeg/libvpx (Y ~20 dB) and RGBA ~27 dB. Visually fine for
  playback (every video player hw-decodes), but pin `vp9dec` instead of
  `decodebin` if software parity with tdesktop ever matters.
- Alpha: plain `vp9dec`/`decodebin` drops alpha; GStreamer ships
  `vp9alphadecodebin` (software) and `vavp9alphadecodebin` (VA-API) for
  exactly this. Integration must pick that element for sticker sources.
- License: MIT/Apache bindings over LGPL gst — same posture as today.

## Numbers

Reproduce with `spike/measure.sh` (decode) and `spike/measure_builds.sh`
(compile). Hardware: 14-core x86_64, single decode thread per run.


### Decode: 240p VP9 sticker clip (426×240, 6 s, 180 frames × 3 measured passes)

| backend | steady ms/frame | end-to-end | cold first frame | peak RSS |
|---|---|---|---|---|
| pipe (ffmpeg child) | 0.11–0.13 | 1478–1717 fps | 44–53 ms | app 2.8 MB + **child 76 MB** |
| sidecar crate | 0.13–0.14 | 1356–1605 fps | 41–56 ms | app 4.2 MB (+ same child profile) |
| gst (VA-API hw) | 0.37–0.39 | 858–892 fps | 0.2–0.4 ms | app 35 MB |
| libav in-process | **0.21** | **1614–1617 fps** | 0.7–0.9 ms | app 38 MB |
| pure Rust | 0.71–0.73 | 459–474 fps | 1.3–1.7 ms | app **6 MB** |

"Steady ms/frame" for pipe/sidecar is the app-side pipe cost — the decode CPU
runs in the child; the end-to-end column is the honest throughput. Every
option clears the 30 fps sticker bar by an order of magnitude; the decision
is about memory, startup, fidelity and dependencies, not speed.

### Decode: 720p VP9 clip (1280×720, real-video shape)

| backend | steady ms/frame | end-to-end | cold first frame | peak RSS |
|---|---|---|---|---|
| pipe (ffmpeg child) | 1.28 | 239–242 fps | 59–64 ms | app 6 MB + **child 191 MB** |
| sidecar crate | 1.74–1.89 | 166–180 fps | 64–67 ms | app 17 MB |
| gst (VA-API hw) | 2.86–2.90 | 115–117 fps | 1.5–7.8 ms | app 49–65 MB |
| libav in-process | **1.38–1.42** | 235–241 fps | 3.8–4.5 ms | app 46–48 MB |
| pure Rust | 5.08–5.30 | 63–66 fps | 11–12 ms | app 27 MB |

### Decode: 240p VP8 variant

pipe 0.12 · sidecar 0.13 · gst 0.56 · libav 0.16 ms/frame · **pure N/A**
(rusty_vp9 is VP9-only; a separate `vp8-decoder` crate exists but shares the
alpha gap).

### Output fidelity

- pipe == sidecar == libav: **byte-identical** across all 540 frames of every
  clip (checksums equal, dumped frames identical bytes) — all three are
  libvpx + swscale.
- gst: hardware-decoder rounding; raw planes differ from libvpx (Y ≈ 20 dB)
  and RGBA ≈ 27 dB. Expected for hw decode; pin `vp9dec` for software parity.
- pure: decoder divergence (see its section above).

### Build cost (clean target dir, warm cargo cache, quiet machine)

| feature | clean build | added crates |
|---|---|---|
| baseline (std only) | 0.3 s | 0 |
| sidecar (defaults off) | 1.2 s | 2 (anyhow + crate; **defaults on = 49 crates incl. a rustls/aws-lc-rs TLS stack** for the Windows auto-download) |
| gst | 16.8 s | 45 (glib/gio stack — **already in egui-chat's tree on Linux**) |
| libav | 7.5 s | 2 (+ bindgen at build time; `libclang` present on Arch, headers ship with `ffmpeg`) |
| pure | 5.6 s | 13 |

### Dependency trees (normal deps)

- libav: `ffmpeg-sys-next`, `libc` — the whole decoder is the system libav
  the user already has.
- pure: 13 crates, zero `*-sys`, zero C.
- gst: 45 crates — but egui-chat already links all of them on Linux.
- sidecar defaults: 49 crates (ureq/rustls/aws-lc-sys/tar/xz2/zip); sane
  config (`default-features = false`) is 2.

## Ranking

1. **libav via `ffmpeg-sys-next`** — fastest in-process decode (0.21 ms
   240p / 1.4 ms 720p, single core), byte-exact with the ffmpeg CLI,
   alpha-capable (`yuva420p` → RGBA), seekable, the same engine tdesktop
   uses for stickers. Cost: 2 new crates + bindgen (7.5 s build, works on
   Arch today), ~190 lines of isolated unsafe, libav ABI tracked to the
   ffmpeg version (9.1 now).
2. **GStreamer (already in the tree)** — zero new dependencies on Linux,
   hardware decode by default (CPU stays flat with resolution), ~0.4 ms
   frame at 240p. Costs: 35–65 MB per pipeline (×2 concurrent stickers ≈
   up to ~120 MB), alpha needs `vp9alphadecodebin`, output is hw-rounding
   rather than libvpx parity. This is the **strict no-new-deps answer**.
3. **Hand-rolled ffmpeg pipe (zero deps)** — simplest code (~90 lines,
   std-only), decode off-process, alpha via the CLI. Deal-breaker-ish:
   76–191 MB child RSS *per playing sticker* and 40–60 ms cold start;
   needs an ffmpeg binary on every target OS (bundling question off-Arch).
4. **ffmpeg-sidecar** — same architecture as (3) with no Linux advantage;
   defaults drag a TLS stack. Nothing it does is worth a dependency here.
5. **Pure Rust (rusty_vp9 + symphonia-format-mkv)** — lowest memory
   (6–27 MB), adequate 240p speed, but not bit-exact against libvpx on
   real encodes (edge artifacts) and **no alpha** — a hard blocker for
   Telegram stickers. One to re-evaluate in a year; `vp8-decoder` exists
   if VP8-only needs ever go pure.

## Recommendation

**For video stickers: decode in-process with libav (`ffmpeg-sys-next`),
behind a small safe wrapper module** — this is the recommendation, and it is
a *new dependency*, so it needs explicit sign-off; the evidence above is the
case for it: fastest decode, lowest-plus-flat memory beyond one libav
mapping, byte-exact parity with tdesktop's engine, real alpha support, and
a trivial dependency tree. Integration is the `sticker_anim.rs` worker
shape: worker thread owns the decoder, pushes premultiplied-able RGBA
frames into the existing ring, UI thread uploads via `ctx.load_texture`
(alpha → `TextureOptions::LINEAR` premultiplied conversion in
`to_color_image`'s BGRA→RGBA spot).

**If the no-new-deps rule wins: GStreamer appsink loop** (`gst.rs` in the
spike is ~100 lines) with `vp9alphadecodebin` for sticker sources — zero
new crates on Linux, hardware decode for free, at the cost of ~40 MB per
pipeline and hw-decoder pixel rounding.

**Full video playback stays on the existing GStreamer `playbin` backend**
(`native/src/video/linux.rs`) — out of this spike's scope, already works.

**Do not build stickers on the pure-Rust stack today** (alpha blocker,
decoder divergence). Revisit when rusty_vp9 ships alpha + conformance
fixes; the spike crate makes re-running this evaluation a one-command job.

## Ranking

## Recommendation

## What this spike did not test

- Hardware decode (VA-API) — gst's `vavp9dec` exists and could serve 720p+
  playback later; irrelevant for 240p stickers.
- Real Telegram sticker files (network fetch + alpha verification against
  production encodes) — next step when wiring the winner in.
- Windows/macOS — all evidence is Arch/Linux; the packing/bundling story
  for ffmpeg or libav on other OSes is tdesktop-shaped but unproven here.
- 10/12-bit VP9 profiles 2–3 — not used by Telegram stickers.

## Wiring update: what the integration changed (webm stickers PR)

The spike's generated clips had no alpha, so the alpha claims rested on the
ffmpeg CLI. Wiring the real thing surfaced two corrections, both verified
against production-shaped files (VP9 + `alpha_mode=1`, alpha in
`BlockAdditional`, ffmpeg 9.1 on the same machine):

1. **The native VP9 decoder ignores WebM alpha.** `avcodec_find_decoder`
   picks the native decoder, which prints *"Ignoring unsupported WebM alpha
   channel side data; use the libvpx-vp9 decoder to decode it"* and outputs
   `yuv420p` — stickers would render with black boxes. The libvpx decoder
   (`avcodec_find_decoder_by_name("libvpx-vp9")`) decodes the
   `BlockAdditional` alpha and outputs `yuva420p`. The app therefore
   prefers the libvpx decoders for sticker codecs and falls back to the
   native ones when libvpx is not in the build. The spike's "the VP9
   decoder emits yuva420p" holds only for the libvpx decoder.
2. **ffmpeg 9.1 still cannot encode alpha stickers.** `-c:v libvpx-vp9
   -pix_fmt yuva420p` muxes `ALPHA_MODE=1` and empty `BlockAdditional`s
   while dropping the alpha plane (libvpx's VP9 encode API has no alpha).
   Test artifacts were built by muxing a separate alpha VP9 stream into
   `BlockGroup`/`BlockAdditions` (`BlockMore` `0xA6`, `BlockAdditional`
   `0xA5`, `BlockAddID` 1) — the structure ffmpeg's own muxer and Telegram
   produce.

Per-frame cost shifts accordingly: decode now runs on libvpx software (the
native decoder is faster but alpha-less). Measured in-process with the
shipped fixtures (`cargo test --release bench_decode -- --ignored
--nocapture` in `experimental/egui-chat`): a 512×512 VP9+alpha sticker
decodes at ~1.4 ms/frame at native size and ~1.1 ms/frame end-to-end scaled
into a 220 px bubble; a 240p clip decodes at ~0.8 ms/frame. Still an order
of magnitude inside the 30 fps sticker bar; the video playback
recommendation (GStreamer `playbin`) is unchanged.
