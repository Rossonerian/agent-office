# Agent Office (`office_mode`)

A pixel-art **native desktop studio** (`office-desktop`) and **terminal office** (`office` / `office_mode`) for your AI coding agents ([**Claude Code**](https://docs.anthropic.com/en/docs/claude-code), **Antigravity**, and **OpenCode**).

[![Latest Release](https://img.shields.io/github/v/release/Rossonerian/agent-office?label=release&style=flat-square)](https://github.com/Rossonerian/agent-office/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/Rossonerian/agent-office/ci.yml?branch=main&label=CI&style=flat-square)](https://github.com/Rossonerian/agent-office/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](LICENSE)
[![Platforms: macOS | Linux | Windows](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey?style=flat-square)](#install)

[Why Agent Office](#why-agent-office) · [Binaries](#binaries) · [Install](#install) · [Quickstart](#quickstart) · [Controls](#controls) · [Configuration](#configuration) · [Uninstall](#uninstall) · [Development](#documentation--development)

Every Claude Code or OpenCode session gets a color-coded desk pod; subagents, `agy` / `agy-route` calls, and Antigravity native Swarm Teams sit at intern desks. Watch agent state, inspect token and cost telemetry, monitor router RAM, dispatch tasks or read structured reports from the Boss Inbox, approve/deny permissions live, track progress on the office whiteboard, customize themes and your CEO outfit, reap idle/orphan processes, and wander with the office cat.

![office_mode running the modern theme](docs/screenshots/modern.png)

| Cyberpunk Theme | Idle Office (Ambient View) |
|---|---|
| ![Cyberpunk theme](docs/screenshots/cyberpunk.png) | ![Idle office with CEO looking out the window](docs/screenshots/ambient-back.png) |

---

## Why Agent Office

| Surface | Highlights |
|---|---|
| **Desktop Studio (`office-desktop`)** | Native `eframe`/`egui` app (`egui_dock`, `egui_plot`, `egui_commonmark`, `egui-phosphor`, `catppuccin-egui`, `egui-notify`). Features **Linear Obsidian** and dynamic **Catppuccin** (`Mocha`, `Macchiato`, `Frappe`, `Latte`) themes (`ThemePalette`), **`⌘K` / `Ctrl+K` Command Palette**, **Pinned Action-Required Triage Bar**, **Interactive Floorplan Zoom/Pan/Hover HUD**, **3 Workspace Presets** (`Command Center`, `Focus Mode`, `Ops Dashboard`), **Live Activity Timeline**, **Telemetry Plots**, **Cards/Table Agents view**, and `--demo` stress fixtures (`Demo` / `Worst Case` / `Empty` / `Single`). |
| **Terminal TUI (`office` / `office_mode`)** | Adaptive inline rendering via **Kitty Graphics** (Ghostty, kitty, WezTerm), **Sixel / iTerm2** (iTerm2, foot, mlterm), and cached **24-bit half-blocks** (`▀` everywhere else). Includes `D` / `Space` → `D` **Clear Stale**, `K` **Kill Switch** (`/ find`, `x kill`), and `H` / `U` desk hiding/unhiding. |
| **Multi-Agent & Team Support** | Live visibility for **Claude Code** sessions & subagents, **Antigravity** `agy` / `agy-route` + native **Swarm Teams** (`~/.gemini/antigravity/brain/*/.system_generated/swarm/`), and **OpenCode** via an optional allowlisted global plugin (`--opencode`). |
| **Structured Reports, Security & Hygiene** | Inspect hand-offs and Boss Inbox messages across `Structured` / `Summary` / `Brief` / `Full` / `Raw` views. Includes **Security Desk** (`Space` → `S`), **Credits Vault** (`Space` → `$`), **Whiteboard** (`b`), custom theme/outfit/WAV imports (`office import` or drag-and-drop), and cross-platform packaging (macOS `Agent Office.app`, Linux `.desktop`, Windows `.exe` + Start Menu). |

**Strictly Local:** Zero telemetry, no accounts, and no network calls—events stay local via `$TMPDIR/agent-office-<uid>/office.sock` with atomic config writes and symlink-safe asset validation.

---

## Binaries

`office_mode` installs three Rust binaries plus bundled sprite themes:

| Binary | Role |
|---|---|
| `office-hook` | Lightweight hook handler wired into Claude Code (`~/.claude/settings.json`), Antigravity (`~/.gemini/config/plugins/agent-office/`), and the OpenCode plugin. Streams session/tool events over the local IPC socket and optionally mediates supported Claude `PermissionRequest` decisions. |
| `office` *(alias `office_mode`)* | Terminal TUI and CLI (`install-hooks`, `doctor`, `config`, `demo`, `import`, `desktop`). |
| `office-desktop` | Native desktop GUI application launched directly or via `office desktop [--demo]`. Shares the same live hook socket, config, themes, CEO outfits, and whiteboard state as the TUI. |

Run `office doctor` at any time to verify your config, IPC socket, bundled/custom themes, `office-hook`, `office-desktop`, audio backend & custom WAVs, CEO outfits, whiteboard file, Claude/Antigravity hooks, OpenCode plugin, `agy-route` router capacity, and transcripts.

---

## Install

| Method | Platform | Command |
|---|---|---|
| **Homebrew** | macOS & Linux | `brew install Rossonerian/tap/office_mode` |
| **Scoop** | Windows | `scoop install https://raw.githubusercontent.com/Rossonerian/agent-office/main/packaging/scoop/office_mode.json` |
| **Shell (User)** | macOS & Linux | `curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh \| sh` |
| **Shell (System)** | macOS & Linux | `curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh \| sudo sh` |
| **PowerShell** | Windows | `irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1 \| iex` |
| **Cargo** | All | `cargo install --path crates/office-hook && cargo install --path crates/office && cargo install --path crates/office-desktop` |

<details>
<summary>Install notes (Homebrew 5+, SHA-256 verification, desktop shortcuts)</summary>

- **Homebrew 5+:** Run `brew trust rossonerian/tap` first if prompted (or `brew tap Rossonerian/tap && brew install office_mode`).
- **Shell Script:** Verifies SHA-256 against `SHA256SUMS.txt` and installs `office`, `office_mode`, `office-hook`, and `office-desktop`, plus `Agent Office.app` (`~/Applications` or `/Applications` on macOS) or `office-desktop.desktop` (`~/.local/share/applications` or `/usr/local/share/applications` on Linux).
- **PowerShell Script:** Installs `office.exe`, `office_mode.cmd`, `office-hook.exe`, `office-desktop.exe`, `Launch Agent Office.cmd`, and `assets\` into `%LOCALAPPDATA%\office_mode`, verifies SHA-256, updates User `PATH`, and creates an **Agent Office** Start Menu shortcut when run interactively.

</details>

---

## Quickstart

| Step | Command | Purpose |
|---|---|---|
| 1. Wire hooks | `office install-hooks` | Wire Claude Code + Antigravity hooks (idempotent) |
| 2. OpenCode *(optional)* | `office install-hooks --opencode` | Add metadata-only OpenCode session visibility |
| 3. Permissions *(optional)* | `office install-hooks --permission` | Enable live approve/deny from the office (`permission_timeout_s > 0`) |
| 4. Verify | `office doctor` | Check hooks, OpenCode plugin, socket, themes, desktop, audio & router |
| 5. Launch Desktop | `office desktop --demo` *(or `office desktop`)* | Open native Desktop Studio (`--demo` uses synthetic agents) |
| 6. Launch TUI | `office demo` *(or `office`)* | Open Terminal TUI (`demo` uses synthetic agents) |

Import custom themes, sprites, CEO outfits, or WAV chimes from the CLI (or drag-and-drop onto `office-desktop`):

```sh
office import theme ./my-theme neon-lab
office import sprite modern desk ./custom-desk.png
office import ceo-outfit ./tuxedo.png tuxedo --mode torso
office import sound inbox ./chime.wav
```

---

## Controls

### Desktop Studio (`office-desktop`)

| Input | Action |
|---|---|
| `⌘K` / `Ctrl+K` | Open Command Palette (search actions, live agents, Swarm teams, recent reports) |
| `Tab` | Jump to next waiting or active agent |
| `1` – `7` | Focus dock panes |
| `K` / `D` | Open Kill Switch (`/ find`, `x kill`) / Clear Stale desks |
| `H` / `U` | Hide selected desk / Unhide all hidden desks |
| `Esc` | Close active modal or palette |
| Mouse Wheel / Drag | Zoom floorplan (`0.75×–3.0×`) / Pan floorplan (`Fit`, `−`, `+`, `Labels`, `Zones` HUD) |

### Terminal TUI (`office` / `office_mode`)

| Category | Key | Action |
|---|---|---|
| **Navigation** | `↑` `↓` / `j` `k` | Select previous / next agent (or click directly) |
| | `g` / `G` (`Home` / `End`) | Jump to first / last agent or row |
| | `Tab` | Jump to next agent that needs attention |
| | `Enter` | Open selected agent details or highlighted inbox/report card |
| | `1` `2` `3` `4` | Switch sidebar tabs (`Agents`, `Jobs`, `Activity`, `Stats`) |
| | `r` / `i` | Open Reports / Boss Inbox (`Tab` or `←` `→` switches `Structured`/`Summary`/`Full`/`Brief`/`Raw`; `y` copy; `w` save `.md`; `g` jump to sender) |
| | `b` | Open Whiteboard checklist (`a` add, `Space`/`Enter` toggle, `d` delete, `C` clear done, `w` wave sync) |
| **Control & Dispatch** | `Space` | Command Center palette (`p`, `f`, `K`, `R`, `A`, `i`, `o`, `B`, `b`, `S`, `$`, `O`, `D`) |
| | `p` / `f` | Dispatch new task / send follow-up reply |
| | `a` / `d` / `A` | Approve / deny pending `PermissionRequest` / approve all (`y`/`n`) |
| | `H` / `U` | Hide selected desk / unhide all hidden desks |
| | `S` / `$` | Open Security Desk (`agy-guard`) / Credits & Quota meter |
| | `o` | Resume selected session in terminal |
| | `R` / `X` *(Jobs tab)* | Resume / abort selected `rosso-auto` job |
| **Process Hygiene** | `x` | Stop / cancel selected agent or router call (`y`/`n`) |
| | `K` / `D` | Open Kill Switch (`Free RAM`) / Clear Stale desks |
| | `Space` → `R` / `B` | Reap orphan `agy` processes / prune old `agy` brain directories |
| **Appearance & Audio** | `t` / `[` `]` / `T` | Theme Picker / cycle presets / Theme Mixer |
| | `Space` → `O` | CEO Outfit picker (`Tab`/`t` toggles `torso`/`full`, `r` reloads) |
| | `v` / `z` / `L` / `s` | View menu / fill-viewport toggle / labels & bubbles / sidebar toggle |
| | `n` / `m` | Toggle desktop notifications / sound chimes |
| | `c` / `C` / `?` / `q` | Clear alerts / restore alerts / Help / Quit (agents keep running) |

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

[desktop]
ui_theme = "linear"           # linear | mocha | macchiato | frappe | latte
agents_view = "cards"         # cards | table
layout_preset = "command"     # command | focus | ops

[credits]
daily_budget_usd = 20.0
monthly_budget_usd = 200.0
# provider_cmd = "..."

[show]
names = true
bubbles = true
icons = true
nameplates = true
zones = true
couriers = true
boss_visits = true
cat = true
ceo = true
council_cabin = true
ambient = true
selected_only_labels = false
lighting = true
fill_viewport = false
scanlines = false
theme_chrome = true

[sounds]
mode = "system"               # system (macOS .aiff + synth fallback) | synth (pure-Rust WAV)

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
outfit_mode = "torso"         # torso | full

[prices]
opus = [15.0, 75.0]
sonnet = [3.0, 15.0]
haiku = [0.8, 4.0]
```

---

## Uninstall

Remove agent hooks first, then uninstall via the method you used to install:

| Method | Command |
|---|---|
| **Hooks (Run First)** | `office install-hooks --uninstall` *(add `--opencode` if installed)* |
| **Homebrew** | `brew uninstall office_mode` |
| **Scoop** | `scoop uninstall office_mode` |
| **Shell (macOS/Linux)** | `curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh \| sh -s -- --uninstall` *(add `sudo` if system-wide)* |
| **PowerShell (Windows)** | `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1))) -Uninstall` |
| **Cargo** | `cargo uninstall office office-hook office-desktop` |

---

## Documentation & Development

- **User Guide:** [docs/GUIDE.md](docs/GUIDE.md) — walkthrough of ROSSO titles, report reader, sidebar tabs, native desktop app, whiteboard checklist, custom assets/outfits, sound chimes, and troubleshooting.
- **Architecture & Design:** [docs/DESIGN.md](docs/DESIGN.md) — crate boundaries, scene model, IPC protocol, rendering pipeline, and security invariants.
- **Theme Previews:** Run `cargo run -p office --example preview` to render every theme to `target/preview/`.
- **Test Suite:** Run `cargo test --workspace` to execute the full test suite.

---

## Credits & License

- **Bundled Sprite Sheets:** **Kenney** ([kenney.nl](https://kenney.nl)), CC0 1.0 — *Roguelike Indoors*, *Roguelike Modern City*, *1-Bit Pack*, and *Tiny Town*. See [assets/CREDITS.md](assets/CREDITS.md).
- **Procedural Assets:** The `procedural` theme, characters, CEO, office cat, 3×5 bitmap font, and synthesized chime waveforms are original and generated in code.
- **License:** [MIT](LICENSE).
