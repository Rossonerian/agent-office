# office_mode

A pixel-art **native desktop app** (`office-desktop`) and **terminal office** (`office` / `office_mode`) for your AI coding agents ([**Claude Code**](https://docs.anthropic.com/en/docs/claude-code), **Antigravity**, and **OpenCode**).

[![Latest Release](https://img.shields.io/github/v/release/Rossonerian/agent-office?label=release&style=flat-square)](https://github.com/Rossonerian/agent-office/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/Rossonerian/agent-office/ci.yml?branch=main&label=CI&style=flat-square)](https://github.com/Rossonerian/agent-office/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](LICENSE)
[![Platforms: macOS | Linux | Windows](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey?style=flat-square)](#install)

[Features](#features) · [How It Works](#how-it-works) · [Install](#install) · [Quickstart](#quickstart) · [Terminal Support](#terminal-support) · [Controls](#controls) · [Configuration](#configuration) · [Uninstall](#uninstall) · [Documentation](#documentation--development)

Every Claude Code or OpenCode session gets a color-coded desk pod; child agents and `agy` / `agy-route` calls sit at intern desks. Watch agent state, inspect available token and cost metadata, monitor router RAM, dispatch supported tasks or read reports from the Boss Inbox, approve/deny supported permissions live, track progress on the office whiteboard, customize themes and your CEO outfit, reap idle/orphan processes, and wander with the office cat.

![office_mode running the modern theme](docs/screenshots/modern.png)

| Cyberpunk Theme | Idle Office (Ambient View) |
|---|---|
| ![Cyberpunk theme](docs/screenshots/cyberpunk.png) | ![Idle office with CEO looking out the window](docs/screenshots/ambient-back.png) |

---

## Features

- **Live Agent Floorplan & Desk Hiding** — Each Claude Code session gets its own floor zone and desk pod, while subagents, `agy` / `agy-route` calls, and Antigravity native team/swarm members (`~/.gemini/antigravity/brain/*/.system_generated/swarm/`) appear at intern desks. Poses and status icons show typing, reading, running, thinking, done, and waiting-on-you states in real time, complete with postmen delivering hand-offs, boss visits, a glass council cabin, and the wandering office cat. Hide noisy or finished desks (`H`) and unhide them anytime (`U`).
- **Native Desktop App & Terminal TUI** — Launch the standalone native GUI window (`office desktop` / `office-desktop`, built with `eframe`/`egui`, `egui_dock`, `egui_extras`, `egui_plot`, `egui_commonmark`, `egui-phosphor`, `catppuccin-egui`, and `egui-notify`) featuring **Linear Obsidian** and dynamic Catppuccin dark/light themes (`Mocha`, `Macchiato`, `Frappe`, `Latte`), a **`⌘K` Command Palette**, **Action-Required Triage Bar**, **Floorplan Zoom/Pan/Hover HUD**, **Live Activity Timeline**, and 3 workspace presets (**Command Center**, **Focus Mode**, **Ops Dashboard**) on macOS, Linux, and Windows—or run directly inside your terminal (`office` / `office_mode`) with Kitty Graphics, Sixel/iTerm2, or 24-bit half-blocks.
- **Interactive Control & In-Office Replies** — Approve or deny live `PermissionRequest` prompts (`a` / `d` / `A`), answer `AskUserQuestion` prompts directly from the office, dispatch new tasks or follow-up replies (`p` / `f` to `agy`, `claude`, or `rosso-auto`), and resume sessions in a terminal (`o`).
- **Upgraded Structured Report System** — Inspect hand-off reports and Boss Inbox messages (`r` / `i`) across four reader views (`Summary`, `Full`, `Brief`, `Raw`) with structured sections, search/filter, command-free summaries, clipboard copy (`y`), Markdown export (`w`), and jump-to-sender (`g`).
- **ROSSO `auto` Pipeline, Security Desk & Credits Vault** — Monitor `rosso-auto` jobs and waves in the `Jobs` tab (`2`, with `R` resume / `X` abort), inspect `agy-guard` allow/deny totals and blocked commands in the **Security Desk** (`Space` → `S` or `S`), and track local spend vs. budget in the **Credits & Quota** meter (`Space` → `$` or `$`).
- **Whiteboard Progress & Checklist** — Press `b` or click the wall whiteboard directly to manage manual checklist items alongside automatic ROSSO wave sync (`w`). Progress renders live on the pixel-art whiteboard and persists to `~/.config/agent-office/whiteboard.json`.
- **Cross-Platform Sound Feedback** — Toggle rate-limited chimes (`m`) across macOS (`afplay` with system `.aiff` or synth mode), Linux (`paplay`, `pw-play`, `aplay`, `canberra-gtk-play`), and Windows (Win32 `PlaySoundW`), backed by built-in pure-Rust WAV synthesis and optional custom WAV slots.
- **Custom Asset & CEO Outfit Import** — Import custom theme packs, individual sprite overrides, CEO outfits (`torso` or `full` mode), and WAV sound slots via `office import` or by dragging and dropping files onto the native desktop window; switch CEO outfits live from `Space` → `O` or the desktop `CEO Outfit` tab.
- **Observability & Resource Hygiene** — Four sidebar tabs (`1` Agents, `2` Jobs, `3` Activity, `4` Stats) track per-session cost, token usage, context, router slots/RAM pressure, and 30-minute cost/activity sparklines. Reclaim memory with the **Free RAM** idle-agent killer (`K` / `D`), orphan `agy` reaper (`Space` → `R`), and brain directory pruner (`Space` → `B`).
- **OpenCode Session Visibility** — An optional global OpenCode plugin sends allowlisted session, lifecycle, tool-name, model, token, and cost metadata to the local office socket. It reconciles recent sessions every 10 seconds so Office can discover sessions that were already running when it opened. It never forwards prompts, titles, tool inputs/results, workspace paths, error bodies, or controls OpenCode sessions. Install or remove it with `office install-hooks --opencode` and `office install-hooks --opencode --uninstall`; restart OpenCode after installing or updating the plugin.
- **Cross-Platform Packaging & Strictly Local** — Packaged with a native macOS `Agent Office.app` bundle, Linux `office-desktop.desktop` XDG entry, and Windows `office-desktop.exe` (+ `Launch Agent Office.cmd` & Start Menu shortcut). Zero telemetry, no accounts, and no network calls—events stay local via `$TMPDIR/agent-office-<uid>/office.sock` with atomic config writes and symlink-safe asset validation.

---

## How It Works

`office_mode` installs three small Rust binaries plus bundled sprite themes:

| Binary | Role |
|---|---|
| `office-hook` | Lightweight hook handler wired into Claude Code (`~/.claude/settings.json`), Antigravity (`~/.gemini/config/plugins/agent-office/`), and the OpenCode plugin. Streams session/tool events over the local IPC socket and optionally mediates supported Claude `PermissionRequest` decisions. |
| `office` *(alias `office_mode`)* | Terminal TUI and CLI (`install-hooks`, `doctor`, `config`, `demo`, `import`, `desktop`). |
| `office-desktop` | Native desktop GUI application launched directly or via `office desktop [--demo]`. Shares the same live hook socket, config, themes, CEO outfits, and whiteboard state as the TUI. |

Run `office doctor` at any time to verify your config, IPC socket, bundled/custom themes, `office-hook`, `office-desktop`, audio backend & custom WAVs, CEO outfits, whiteboard file, Claude/Antigravity hooks, OpenCode plugin, `agy-route` router capacity, and transcripts.

---

## Install

### Homebrew (macOS & Linux)

```sh
brew install Rossonerian/tap/office_mode
```

*(On Homebrew 5+, run `brew trust rossonerian/tap` first if prompted. You can also run `brew tap Rossonerian/tap && brew install office_mode`.)*

### Scoop (Windows)

```powershell
scoop install https://raw.githubusercontent.com/Rossonerian/agent-office/main/packaging/scoop/office_mode.json
```

### Install Script (macOS & Linux)

User-local install (`~/.local/bin` and `~/.local/share/office_mode/assets`):

```sh
curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh | sh
```

System-wide install (`/usr/local/bin` and `/usr/local/share/office_mode/assets`):

```sh
curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh | sudo sh
```

Both verify SHA-256 against `SHA256SUMS.txt` and install `office`, `office_mode`, `office-hook`, and `office-desktop`, along with `Agent Office.app` (`~/Applications` or `/Applications` on macOS) or `office-desktop.desktop` (`~/.local/share/applications` or `/usr/local/share/applications` on Linux).

### Install Script (Windows PowerShell)

```powershell
irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1 | iex
```

Installs `office.exe`, `office_mode.cmd`, `office-hook.exe`, `office-desktop.exe`, `Launch Agent Office.cmd`, and bundled `assets\` into `%LOCALAPPDATA%\office_mode`, verifies SHA-256, adds the directory to your User `PATH`, and creates an **Agent Office** Start Menu shortcut when run interactively.

### Build from Source (Cargo)

```sh
cargo install --path crates/office-hook
cargo install --path crates/office
cargo install --path crates/office-desktop
```

---

## Quickstart

Wire hooks and verify your environment:

```sh
office install-hooks                # wire Claude Code + Antigravity hooks
office install-hooks --opencode    # add metadata-only OpenCode session visibility
office install-hooks --permission   # also approve/deny from the office (requires permission_timeout_s > 0)
office doctor                       # verify hooks, OpenCode plugin, socket, themes, desktop, audio, outfits, whiteboard & router
```

Launch the native desktop app or terminal TUI (try `--demo` / `demo` first with synthetic agents):

```sh
office desktop --demo               # preview native desktop app with synthetic agents
office desktop                      # launch live native desktop app (or run `office-desktop` directly)
office demo                         # preview terminal TUI with synthetic agents
office                              # launch live terminal TUI (or `office_mode`)
```

Import custom themes, sprites, CEO outfits, or WAV chimes from the CLI:

```sh
office import theme ./my-theme neon-lab
office import sprite modern desk ./custom-desk.png
office import ceo-outfit ./tuxedo.png tuxedo --mode torso
office import sound inbox ./chime.wav
```

`office install-hooks` is idempotent and leaves all other hooks in `~/.claude/settings.json` untouched. The OpenCode installer manages only `agent-office.ts` and `agent-office-protocol.mjs` under `~/.config/opencode/plugins`; it refuses symlinks and files without its ownership marker. OpenCode visibility is one-way telemetry; it does not dispatch or reply to sessions.

---

## Terminal Support

- **Native Desktop App (`office-desktop`)** — Built with `eframe`/`egui` for macOS, Linux, and Windows. Runs in its own window with crisp pixel-art scaling, mouse interaction, and drag-and-drop asset import without needing a graphics-capable terminal.

For the terminal TUI (`office` / `office_mode`), rendering adapts automatically to your terminal:

| Protocol | Supported Terminals | Notes |
|---|---|---|
| **Kitty Graphics** | Ghostty, kitty, WezTerm | Pixel-exact inline graphics (sharpest, recommended) |
| **Sixel / iTerm2** | iTerm2, foot, mlterm, Sixel terminals | Inline image protocol fallback where supported |
| **24-bit Half-Blocks** | Terminal.app, Windows Terminal, tmux, SSH | Universal `▀` true-color fallback everywhere else |

**Mouse interaction:** Click agents, sidebar rows/tabs, or alerts to select them; double-click an agent for details; click the wall whiteboard to open the checklist; click the Free RAM button in the sidebar to reclaim idle memory; hover over the office cat to reveal its name.

---

## Controls

### Navigation & Inspection

| Key | Action |
|---|---|
| `↑` `↓` / `j` `k` | Select previous / next agent (or click directly) |
| `g` / `G` (`Home` / `End`) | Jump to first / last agent (or row in Jobs / Activity) |
| `Tab` | Jump to the next agent that needs attention |
| `Enter` | Open selected agent details (`PgUp` / `PgDn` scrolls), or read highlighted inbox card / report |
| `1` `2` `3` `4` | Switch sidebar tabs (`Agents`, `Jobs`, `Activity`, `Stats`) and reveal sidebar |
| `r` / `i` | Open Reports (hand-offs) / Boss Inbox (`Tab` or `←` `→` switches Summary / Full / Brief / Raw; `y` copies; `w` saves Markdown; `g` jumps to sender) |
| `b` | Open the Whiteboard checklist (`a` add, `Space`/`Enter` toggle, `d` delete, `C` clear done, `w` toggle wave sync; or click the wall whiteboard) |

### Agent Control & Dispatch

| Key | Action |
|---|---|
| `Space` | Open the Command Center quick-actions palette (`p`, `f`, `K`, `R`, `A`, `i`, `o`, `B`, `b`, `S`, `$`, `O`) |
| `p` | Dispatch a new task (`agy` roles, `agy-cli`, `claude`, `claude-win`, `rosso-auto:council`, `rosso-auto:simple`) |
| `f` | Send a follow-up / reply to the selected agent (also works inside a report view and on waiting questions) |
| `a` / `d` | Approve / deny pending `PermissionRequest` for the selected agent |
| `A` | Approve all pending permissions (asks `y`/`n`) |
| `H` / `U` | Hide selected agent desk / unhide all hidden desks |
| `S` / `$` | Open Security Desk (`agy-guard` allows/denials) / Credits & Quota meter |
| `o` | Resume selected session (copies command to clipboard; opens terminal on macOS) |
| `R` / `X` *(Jobs tab)* | Resume / abort the selected `rosso-auto` job (`X` asks `y`/`n`) |

### Process Management

| Key | Action |
|---|---|
| `x` | Stop / cancel the selected agent or router call (asks `y`/`n`) |
| `K` | Free RAM dialog: multi-select idle/done agents and orphan `agy` processes to terminate |
| `Space` → `R` | Reap orphan `agy` processes |
| `Space` → `B` | Prune old `agy` brain directories |

### Appearance, Audio & UI

| Key | Action |
|---|---|
| `t` | Open Theme Picker with swatches and live preview (`procedural`, `modern`, `cozy`, `midnight`, `tokyo-night`, `nord`, `retro`, `retro-1bit`, `retro-amber`, `retro-gameboy`, `cyberpunk`, plus custom themes & presets) |
| `[` / `]` | Cycle previous / next theme preset |
| `T` | Theme Mixer: mix any theme per layer (`floor`, `walls`, `furniture`, `decor`, `characters`) |
| `Space` → `O` | CEO Outfit picker (`(procedural)` or imported packs; `Tab`/`t` toggles `torso`/`full`, `r` reloads) |
| `v` | View menu (toggle overlays, lighting, scanlines, fill viewport, theme chrome; `c` clean, `a` all, `h` hide) |
| `z` | Toggle fill-viewport vs pixel-exact scaling |
| `L` | Toggle name tags & speech bubbles |
| `s` | Toggle sidebar visibility (persisted) |
| `n` | Toggle desktop notifications |
| `m` | Toggle cross-platform sound chimes (plays a test chime when turned on) |
| `c` / `C` | Clear alerts / restore all alerts |
| `?` | Scrollable in-app help |
| `q` / `Ctrl-C` | Quit (running agents keep working) |

---

## Configuration

`~/.config/agent-office/config.toml` (every key is optional; inspect the effective config with `office config`):

```toml
fps = 12
notifications = true
sound = false
sidebar = true
cost_alert_usd = 50.0
stuck_after_s = 120
permission_timeout_s = 0
agy_route = "~/.claude/bin/agy-route"

theme = { floor = "cozy", walls = "modern", furniture = "modern", decor = "cozy", characters = "procedural" }

[sounds]
mode = "system"               # "system" (macOS .aiff + synth fallback) | "synth" (pure-Rust WAV everywhere)
# Custom WAV filenames inside ~/.config/agent-office/sounds/ (imported via `office import sound`):
# test = "test.wav"
# needs_you = "needs-you.wav"
# inbox = "inbox.wav"
# error = "error.wav"

[presets.night]
floor = "tokyo-night"
walls = "tokyo-night"
furniture = "tokyo-night"
decor = "tokyo-night"
characters = "tokyo-night"

[cat]
enabled = true
name = "Pixel"
color = "grey"                # grey | orange | black | white | calico

[ceo]
enabled = true
name = "CEO"
number = 9
skin = "#c68642"
hair = "black"                # black | brown | blonde | red | grey | white | "#rrggbb"
hair_style = "short"          # short | curly | long | bald
# outfit = "tuxedo"           # installed pack name under ~/.config/agent-office/outfits/
outfit_mode = "torso"         # torso | full
# primary_color = "#1f4e79"   # optional "#rrggbb" jersey/suit override
# secondary_color = "#f2c14e" # optional "#rrggbb" accent/collar override

[prices]
opus = [15.0, 75.0]
sonnet = [3.0, 15.0]
haiku = [0.8, 4.0]

[agy_models]
architect = "gemini-4-neon-high"
worker = "gemini-4-hydrogen-low"
supervisor = "gemini-4-neon-medium"
tester = "gemini-4-hydrogen-high"
```

---

## Uninstall

Remove agent hooks first, then uninstall the binaries via the method you used to install:

### Homebrew

```sh
office install-hooks --uninstall
brew uninstall office_mode
```

### Scoop (Windows)

```powershell
office install-hooks --uninstall
scoop uninstall office_mode
```

### Install Script (macOS & Linux)

```sh
office install-hooks --uninstall
curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh | sh -s -- --uninstall
```

*(Add `sudo` before `sh` if installed system-wide.)*

### Install Script (Windows PowerShell)

```powershell
office install-hooks --uninstall
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1))) -Uninstall
```

### Cargo

```sh
office install-hooks --uninstall
cargo uninstall office office-hook office-desktop
```

---

## Documentation & Development

- **User Guide:** [docs/GUIDE.md](docs/GUIDE.md) — walkthrough of ROSSO titles, report reader, sidebar tabs, native desktop app, whiteboard checklist, custom assets/outfits, sound chimes, and troubleshooting.
- **Architecture & Design:** [docs/DESIGN.md](docs/DESIGN.md) — crate boundaries, scene model, IPC protocol, rendering pipeline, and security invariants.
- **Theme Previews:** Run `cargo run -p office --example preview` to render every theme to `target/preview/` (used to generate the screenshots above).
- **Test Suite:** Run `cargo test --workspace` to execute the full test suite.

---

## Credits & License

- **Bundled Sprite Sheets:** **Kenney** ([kenney.nl](https://kenney.nl)), CC0 1.0 — *Roguelike Indoors*, *Roguelike Modern City*, *1-Bit Pack*, and *Tiny Town*. See [assets/CREDITS.md](assets/CREDITS.md).
- **Procedural Assets:** The `procedural` theme, characters, CEO, office cat, 3×5 bitmap font, and synthesized chime waveforms are original and generated in code.
- **License:** [MIT](LICENSE).
