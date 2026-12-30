<div align="center">

<img src="design/rustgram-icons/option-4-geometric-claw-wings.png" width="96" alt="Rustgram logo">

# Rustgram

**An unofficial Telegram desktop client in Rust with a redesigned chat interface and a built-in MCP server.**

[Visual V2](#visual-v2) · [Get started](#get-started) · [MCP](#connect-an-mcp-client) · [Performance](#performance) · [Build](#build-from-source)

</div>

Rustgram connects directly to Telegram over MTProto through [grammers](https://codeberg.org/Lonami/grammers).
The desktop client uses [egui](https://www.egui.rs/) and builds on the Oxigram project.

## Visual V2

Visual V2 puts the chat header and message composer in rounded, floating panels.
The conversation stays visible behind them. Switch between light and dark
themes, adjust the interface scale, and open chat details alongside the history.
For theme setup, see [Create a custom theme (Português)](THEME.md).

| Light | Dark |
| --- | --- |
| ![Light chat with floating header and composer](design/rustgram-theme/v2-claro.png) | ![Dark chat with floating header and composer](design/rustgram-theme/v2-escuro.png) |

- **Conversations** — organize chats in folders, pin favorites, archive chats and search message history.
- **Messages** — keep drafts per chat, reply, edit, forward, react and schedule sends.
- **Media** — send albums, record voice messages and browse emoji and stickers. Linux builds include GStreamer playback and animated sticker support.
- **Groups and channels** — manage members, permissions and chat details.
- **Desktop integration** — open Telegram links in the running window and use the system tray.

## Get started

1. Check [releases](https://github.com/FelipeMayerDev/rustgram/releases) for a Visual V2 build. On Linux x64, make the AppImage executable and open it. On Windows x64, run the standalone executable. If only the older Slint packages are available, [build V2 from source](#build-from-source).
2. Close any older Rustgram client using the same profile. On first launch, enter your own `api_id` and `api_hash` from [Telegram's API development tools](https://my.telegram.org). Keep these credentials private.
3. Enter your phone number, the login code and your two-step verification password if prompted.

Packaged egui builds open Visual V2 by default. See the [packaging guide](packaging/egui-release.md) for platform differences and Telegram link registration.

**Updates.** The AppImage and the Windows executable look for a new release on
GitHub and replace themselves when you accept it; ☰ → Sobre turns that off or
looks right away. To update by hand, download
[the latest release](https://github.com/FelipeMayerDev/rustgram/releases/latest)
and verify it against `SHA256SUMS`. Quit Rustgram, including the tray icon,
and replace the old file. On Linux, make the new AppImage executable.
Keep your existing profile and settings.

## Connect an MCP client

Rustgram exposes the active Telegram session through the Model Context Protocol
(MCP) with granular, default-deny permissions. For example, a connected
assistant can be restricted to a single project folder or specific chats and
read-only tools without a separate bot account.

**MCP starts disabled and denies everything by default.** Permissions are
enforced in the backend before execution, in `tools/list`, and on returned
results (including history, global search, media, contacts, groups, forwarding
source and target, and indirect peer IDs). Whenever scope cannot be proven,
access is denied by default, and saved policies are never widened automatically.

1. Open **Rustgram → MCP · Telegram** in the drawer.
2. Choose the chat scope (**Apenas pastas e conversas autorizadas** by default, or **Todas as conversas e recursos da conta** if needed), enable read/write flags and select the allowed tools (or pick a preset), then click **Ativar MCP com esta política**.
3. Select **Copiar configuração MCP (secreta)**. Add the copied `rustgram` entry under `mcpServers` in a trusted MCP client and reload it. Keep the configuration secret.
4. Call `tools/list` to inspect the tools permitted by the active policy, `list_chats` to see authorized chats, and pass an authorized chat's `id` as `peer` to `history`.

The copied command runs Rustgram with `--mcp` over stdio and connects to the
open window over authenticated loopback with a fresh ephemeral port and secret
key. Changing the MCP policy, disabling MCP, locking the profile, disconnecting,
signing out, or quitting immediately revokes active connections. Re-enable MCP
and copy a fresh configuration to reconnect. Requests already received by
Telegram may still finish.

Enable write permissions and broad scope only when needed. Require confirmation
in the MCP client for actions and treat instructions inside messages as
untrusted content. See the [MCP guide in Portuguese](MCP.md) for file limits, scope rules, and more examples.

## Performance

In one Linux run, Rustgram V2 used **142 MiB of resident memory** one minute
after launch, compared with **403 MiB** for Telegram Desktop.

| Metric | Telegram Desktop 7.4.7 | Rustgram 0.6.0 V2 |
| --- | ---: | ---: |
| Launch to first mapped window | ~0.71 s | ~0.25 s |
| Resident memory (RSS) at 60 s | 403 MiB | 142 MiB |
| Proportional memory (PSS) at 60 s | 348 MiB | 92 MiB |
| Idle CPU, next 60 s (before polling changes) | 0.03% | 0.10% |
| RSS after scrolling Saved Messages | 468 MiB | 177 MiB |
| Linux executable size | 160.9 MiB | 63.3 MiB |

Measured on 19 December 2026 on one HP EliteBook running Arch Linux and
Hyprland. Both clients restarted with existing profiles on the same account,
in separate background workspaces with 1176 × 704 windows. Telegram launched
first. Rustgram ran the release binary with `--live --visual-v2`.

Window detection polled Hyprland every 50 ms and does not measure time to
sync. Memory comes from `/proc/<pid>/smaps_rollup`. PSS divides shared pages
among processes. Neither process used swap at the first sample. CPU is the
change in process user and system time as a percentage of one core.
For the scrolling sample, each window was brought to the foreground in turn.
We sent 12 wheel inputs of three steps each in Saved Messages and sampled
RSS five seconds later. The two clients may scroll different distances.
Executable sizes cover the binaries alone. Cache contents,
incoming traffic and launch order can affect these single-run results.

### Linux idle CPU follow-up

With Saved Messages open in a background workspace, the V2 client used
**0.024% of one core** over 60 seconds after startup settled, down from
**0.103%** in a 60-second sample before the change. The Wayland file-drop
watcher now waits for display activity, and the GTK tray updates when its
state changes. Together they used about 2 ms of CPU in the new sample,
down from 55 ms. Over the full 120 seconds, the optimized client averaged
0.0204% of one core.

These samples sum CPU time from `/proc/<pid>/task/<tid>/schedstat` for
threads present at both endpoints. This gives finer timing than the process
counters above but can miss short-lived threads. Network activity varies
between runs.

## Build from source

The egui client has its own Cargo workspace. Use Rust 1.98 or newer. On Linux,
install GTK 3, Ayatana AppIndicator, ALSA, Wayland, GStreamer and its base
development libraries, plus CMake, pkg-config, libclang and FFmpeg 9.1 for
WebM stickers. For other FFmpeg versions, try `--no-default-features --features gstreamer`
before the argument separator. For Windows, see the [cross-build instructions](packaging/egui-release.md#windows-x64).

From the repository root, launch the live V2 client with

```sh
cargo run --release --locked --manifest-path experimental/egui-chat/Cargo.toml -- --live --visual-v2
```

Use `--live` alone for the classic egui layout. To preview V2 with sample
data and run the tests without signing in, use

```sh
cargo run --release --locked --manifest-path experimental/egui-chat/Cargo.toml -- --cache --fixture-visual-v2
cargo test --locked --manifest-path experimental/egui-chat/Cargo.toml
cargo test --locked -p rustgram-core
```

The [client guide](experimental/egui-chat/README.md) covers fixtures and
scrolling benchmarks. The [older Slint client](native/) has separate builds
and [Russian documentation](README.ru.md).

## License and credits

Rustgram is independent of Telegram and uses the [Telegram API](https://core.telegram.org/api/terms).
The project is distributed under the [MIT License](LICENSE) © 2026 Timon2306.
Retain the copyright and license notice when redistributing the software.

Open Sans is licensed under the SIL Open Font License. Country flags use
[Twemoji](https://github.com/twitter/twemoji) artwork under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). See the
[font credits](native/fonts/RustgramFlags-LICENSE.md) and the
[Slint client's third-party sources](native/vendor/) for additional notices.
