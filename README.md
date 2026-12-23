# `office_mode` (Agent Office)

A pixel-art **native desktop studio** (`office-desktop`) and **terminal office** (`office` / `office_mode`) for your AI coding agents ([**Claude Code**](https://docs.anthropic.com/en/docs/claude-code), **Antigravity**, **OpenCode**, **Codex**, and **Ollama**).

[![Latest Release](https://img.shields.io/github/v/release/Rossonerian/agent-office?label=release&style=flat-square)](https://github.com/Rossonerian/agent-office/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/Rossonerian/agent-office/ci.yml?branch=main&label=CI&style=flat-square)](https://github.com/Rossonerian/agent-office/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](LICENSE)
[![Platforms: macOS | Linux | Windows](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey?style=flat-square)](#install)

[Why `office_mode`](#why-office_mode) · [Install](#install) · [Quickstart](#quickstart) · [Any-Terminal Flags](#any-terminal-flags) · [Controls](#controls) · [Configuration](#configuration) · [Uninstall](#uninstall) · [Documentation](#documentation--development)

Every Claude Code or OpenCode session gets a color-coded desk pod; subagents, `agy` / `agy-route` calls, and Antigravity native Swarm Teams sit at intern desks. Watch live agent state, queue lines, cat and peer interactions, token and cost telemetry, router RAM, and Boss Inbox reports—or approve/deny permissions and manage your office whiteboard right from the terminal or desktop window.

![office_mode running the modern theme](docs/screenshots/modern.png)

| Cyberpunk Theme | Idle Office (Ambient View) |
|---|---|
| ![Cyberpunk theme](docs/screenshots/cyberpunk.png) | ![Idle office with CEO looking out the window](docs/screenshots/ambient-back.png) |

---

## Why `office_mode`

| Surface | Highlights |
|---|---|
| **Desktop Studio (`office-desktop`)** | Minimal, TUI-aligned **Office** default theme (`Office`, `Linear Obsidian`, and Catppuccin `Mocha` / `Macchiato` / `Frappe` / `Latte`). Features a single full-bleed interactive **Office** canvas, a collapsible persisted right sidebar with 5 sections (**Agents & Queue**, **Activity & Logs**, **Usage & Budget**, **Board & Teams**, **Settings & Customize**), a collapsible bottom status strip, **`⌘K` / `Ctrl+K` Command Palette**, **Action Required** triage bar, and an in-app **Start Demo** onboarding overlay. |
| **Any-Terminal TUI (`office` / `office_mode`)** | Adapts automatically to **Kitty Graphics** (Ghostty, kitty, WezTerm), **Sixel / iTerm2**, **24-bit / 256 / 16 / mono half-blocks**, GNU `screen`, `tmux`, and **`--text`** / `TERM=dumb` dashboards—with safe teardown and `--ascii` / `--reduced-motion` support. |
| **A1 Liveliness & Queue Visuals** | Queued agents line up from the door to the lobby bench and water cooler (`#pos` queue badge) checking watches, reading docs, sipping coffee, or fidgeting. The office cat roams, naps on keyboards, chases, and gets petted; peers chat and high-five; desks show tool-specific animations, error smoke puffs, stale cobwebs (`>420s`), and day/dusk/night lighting. |
| **Multi-Agent & Team Support** | Live visibility for **Claude Code** sessions & subagents, **Antigravity** `agy` / `agy-route` + native **Swarm Teams**, **OpenCode** (`--opencode` metadata plugin), **Codex**, and **Ollama**. |
| **Safe Onboarding & Hygiene** | Guided `office setup`, comprehensive `office doctor`, and dry-run-first `office cleanup-legacy` to audit old user-dir installs without touching active binaries or Homebrew Cellar installs. |

**Strictly Local:** Zero telemetry, no accounts, and no network calls—events stay local via `$TMPDIR/agent-office-<uid>/office.sock` with atomic config writes and symlink-safe asset validation.

---

## Install

### Homebrew (Recommended for macOS & Linux)

```sh
brew install Rossonerian/tap/office_mode
```

*(Homebrew 5+: run `brew trust rossonerian/tap` if prompted, or `brew tap Rossonerian/tap && brew install office_mode`.)*

### Other Platforms & Methods

| Method | Platform | Command |
|---|---|---|
| **Scoop** | Windows | `scoop install https://github.com/Rossonerian/agent-office/releases/latest/download/office_mode.json` |
| **Shell (User)** | macOS & Linux | `curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh \| sh` |
| **Shell (System)** | macOS & Linux | `curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh \| sudo sh` |
| **PowerShell** | Windows | `irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1 \| iex` |
| **Cargo (Source)** | All | `cargo install --path crates/office-hook && cargo install --path crates/office && cargo install --path crates/office-desktop` |

> **Note:** Existing Scoop installs from the old raw-`main` URL do not auto-migrate (standalone URL installs re-fetch their original URL); migrate with `scoop uninstall office_mode && scoop install https://github.com/Rossonerian/agent-office/releases/latest/download/office_mode.json`.

<details>
<summary>What gets installed (binaries & desktop bundles)</summary>

`office_mode` installs three Rust binaries plus bundled sprite themes:

- **`office`** *(symlinked as `office_mode`)* — Terminal TUI and CLI (`setup`, `doctor`, `cleanup-legacy`, `config`, `demo`, `import`, `desktop`, `install-hooks`).
- **`office-hook`** — Lightweight hook handler wired into Claude Code (`~/.claude/settings.json`), Antigravity (`~/.gemini/config/plugins/agent-office/`), and OpenCode.
- **`office-desktop`** — Native desktop GUI application launched directly or via `office desktop [--demo]` (plus `Agent Office.app` on macOS, `office-desktop.desktop` on Linux, or `Launch Agent Office.cmd` on Windows when installed via script).

</details>

---

## Quickstart

1. **Wire hooks & check integrations:**

   ```sh
   office setup
   ```

   `office setup` interactively configures Claude Code, Antigravity, and optional OpenCode hooks (in non-TTY environments it prints a dry-run summary unless `--yes` is passed; pass `--permission` to enable remote approve/deny with `permission_timeout_s = 60`).

2. **Verify your environment:**

   ```sh
   office doctor
   ```

   Inspects `TermCaps`, `OFFICE_CONFIG_DIR`, config, IPC socket, bundled/custom themes, `office-hook`, `office-desktop`, audio backend & custom WAVs, CEO outfits, whiteboard JSON, Claude/Antigravity/OpenCode/Codex/Ollama/ROSSO readiness, and `agy-route` capacity.

3. **Audit legacy user-dir binaries (dry-run by default):**

   ```sh
   office cleanup-legacy
   ```

   Lists any stale `office` / `office-hook` / `office-desktop` binaries in user directories (`~/.cargo/bin`, `~/.local/bin`, etc.) without deleting anything. Active sibling binaries, Homebrew Cellar installs, referenced hooks, and `pixtuoid*` binaries are always protected. Pass `--apply` only after reviewing the dry-run report.

4. **Launch `office_mode`:**

   ```sh
   office desktop --demo   # Native desktop studio with synthetic agents
   office demo             # Terminal TUI with synthetic agents
   office                  # Live terminal TUI
   office desktop          # Live native desktop studio
   ```

Import custom themes, sprites, CEO outfits, or WAV chimes from the CLI (or drag-and-drop onto `office-desktop`):

```sh
office import theme ./my-theme neon-lab
office import sprite modern desk ./custom-desk.png
office import ceo-outfit ./tuxedo.png tuxedo --mode torso
office import sound inbox ./chime.wav
```

---

## Any-Terminal Flags

Pass global terminal flags before or after any subcommand:

| Flag | Effect |
|---|---|
| `--text` | Force the full-parity text-mode dashboard (agent states, `#pos` queue line, cat/peer interactions, alerts/approvals, cost/router summary) with no pixel graphics. |
| `--ascii` | Use ASCII box borders and icon glyphs instead of Unicode (works over SSH, `TERM=dumb`, or minimal fonts). |
| `--color=<auto\|truecolor\|256\|16\|mono>` | Override detected terminal color depth (respects `NO_COLOR` in `auto` mode). |
| `--reduced-motion` | Freeze scene animation phases and slow UI repaint cadence. |

Examples:

```sh
office --text demo
office --ascii --color=16
office --reduced-motion desktop
```

---

## Controls

### Desktop Studio (`office-desktop`)

| Input | Action |
|---|---|
| `⌘K` / `Ctrl+K` | Open Command Palette (actions, sidebar sections, live agents, Swarm teams, recent reports, Start Demo, Reduced Motion) |
| `Tab` | Jump to next waiting or active agent |
| `K` / `D` | Open Kill Switch (`/ find`, `x kill`) / Clear Stale desks |
| `H` / `U` | Hide selected desk / Unhide all hidden desks |
| `Esc` | Close active modal or palette |
| Mouse Wheel / Drag | Zoom floorplan (`0.75×–3.0×`) / Pan floorplan (`Fit`, `−`, `+`, `Labels`, `Zones` HUD) |
| Click Canvas Props | Click an agent desk, Whiteboard, Security Desk, Credits Vault, or CEO Desk to open & expand the matching sidebar section |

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

Config lives at `~/.config/agent-office/config.toml` by default. Set `OFFICE_CONFIG_DIR` to an absolute, non-symlink, user-owned directory (mode `0700`-safe, no group/world write bits) to override the config location—`office doctor` reports whether `OFFICE_CONFIG_DIR` is active or fell back to default. Inspect the effective config with `office config`.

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

[terminal]
# protocol = "auto"           # auto | halfblocks | text
# color = "auto"              # auto | truecolor | 256 | 16 | mono
# glyphs = "unicode"          # unicode | ascii
reduced_motion = false

[desktop]
ui_theme = "office"           # office | linear | mocha | macchiato | frappe | latte
agents_view = "cards"         # cards | table

[desktop_layout]
sidebar_open = true
# collapsed = { agents_queue = false, activity_logs = true, usage_budget = true, board_teams = true, settings_customize = true }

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
| **Hooks (Run First)** | `office install-hooks --uninstall`, then `office install-hooks --uninstall --opencode` if you installed the OpenCode plugin |
| **Homebrew** | `brew uninstall office_mode` |
| **Scoop** | `scoop uninstall office_mode` |
| **Shell (macOS/Linux)** | `curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh \| sh -s -- --uninstall` *(add `sudo` if system-wide)* |
| **PowerShell (Windows)** | `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1))) -Uninstall` |
| **Cargo** | `cargo uninstall office office-hook office-desktop` |

---

## Documentation & Development

- **User Guide:** [docs/GUIDE.md](docs/GUIDE.md) — walkthrough of ROSSO titles, any-terminal flags, report reader, A1 liveliness, redesigned desktop studio, whiteboard checklist, custom assets/outfits, sound chimes, and troubleshooting.
- **Architecture & Design:** [docs/DESIGN.md](docs/DESIGN.md) — crate boundaries, scene model, IPC protocol, rendering pipeline, and security invariants.
- **Theme Previews:** Run `cargo run -p office --example preview` to render every theme to `target/preview/`.
- **Test Suite:** Run `cargo test --workspace` and `node --test crates/office/tests/opencode-protocol.test.mjs` to execute the full test suite.

---

## Credits & License

- **Bundled Sprite Sheets:** **Kenney** ([kenney.nl](https://kenney.nl)), CC0 1.0 — *Roguelike Indoors*, *Roguelike Modern City*, *1-Bit Pack*, and *Tiny Town*. See [assets/CREDITS.md](assets/CREDITS.md).
- **Procedural Assets:** The `procedural` theme, characters, CEO, office cat, 3×5 bitmap font, and synthesized chime waveforms are original and generated in code.
- **License:** [MIT](LICENSE).
