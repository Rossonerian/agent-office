# office_mode Release Notes

Pixel-art native desktop studio (`office-desktop`) and terminal office (`office` / `office_mode`) for your AI coding agents (**Claude Code**, **Antigravity**, and **OpenCode**).

## v2.1.3

- **Scoop:** The install command now uses the manifest attached to each release, so it always installs the latest version. The old command, which used `packaging/scoop/office_mode.json` from the repository, installed 2.0.0. If you installed with it, reinstall: `scoop uninstall office_mode`, then `scoop install https://github.com/Rossonerian/agent-office/releases/latest/download/office_mode.json`. Scoop now also adds an Agent Office Start Menu shortcut.
- **Windows PowerShell installer:** Uninstalling no longer closes the PowerShell window it runs in. The installer works in Windows PowerShell 5.1 and PowerShell 7, checks the download against `SHA256SUMS.txt` more strictly, and replaces bundled assets safely.
- **Linux and macOS installer:** The Linux launcher now starts Agent Office even when the install folder is not on `PATH`. `--prefix` installs no longer touch `~/Applications`, and the new `--apps-dir` option sets where the macOS app goes.
- **Release checks:** Every pull request and every release now builds all five targets and runs them on matching hardware: Linux x86_64 and ARM, macOS Apple silicon and Intel, and Windows. Each build is installed with the real installers (and Scoop on Windows) and must report the right version before anything is published.
- **Windows hooks:** `office setup` and `office install-hooks` saved Windows hook paths with a `\\?\` prefix that breaks when Claude Code runs hooks through Git Bash, so hooks could silently never fire. Paths are now saved in plain form. If you set up office on Windows before 2.1.3, run `office install-hooks` again (and `office install-hooks --opencode` for OpenCode). Hook paths on network shares (`\\server\share`) are refused; install office on a local drive.
- **Windows reliability:** Windows tools (`tasklist`, `taskkill`, `powershell`, `clip`) run from System32 with time limits and no flashing console windows; notification text is no longer inserted into the PowerShell script; the hook connection handles slow or closed listeners. The Windows runtime folder moved to `%LOCALAPPDATA%\agent-office\run`: restart any running `office` or `office-desktop` after upgrading.
- **Security:** `serde_json` is updated to 1.0.157 to fix RustSec advisories RUSTSEC-2026-0649, -0650 and -0659, including a stack overflow on deeply nested JSON that could crash `office-hook`. Every pull request now runs `cargo audit` and fails on any known vulnerability.
- **Desktop accessibility:** The desktop app now supports screen readers (VoiceOver, Narrator/NVDA, Orca) through AccessKit.
- **Rollback guide:** `docs/GUIDE.md` now explains how to pin each install method to an earlier version.
- **Stability and size:** Memory used by long sessions is now capped (transcript, router and alert caches), large or growing log files are read in bounded chunks, a pipe deadlock and a zombie-process leak in background commands are fixed, and the desktop app no longer redraws the office when only side panels change. Release binaries are about 16-18% smaller.

## v2.1.2

- **OpenCode live events work again:** The plugin wrapped each event twice, so the office ignored live OpenCode activity. Events now arrive correctly, including from plugins installed by 2.1.0 and 2.1.1. After upgrading, `office doctor` reports the installed plugin as outdated; run `office install-hooks --opencode` and restart OpenCode to update it.
- **Themes:** Custom themes in `$OFFICE_CONFIG_DIR/themes` now load, and the macOS app finds its bundled themes.
- **`office doctor`:** It now explains why an `OFFICE_CONFIG_DIR` was rejected, uses the Codex and Ollama settings from `config.toml`, and reports Antigravity hooks that are empty, missing their binary or pointing to another install.
- **`office cleanup-legacy`:** It no longer advises uninstalling the Homebrew copy you are running.
- **Desktop:** `office --reduced-motion desktop` and `office-desktop --reduced-motion` now work.
- **Uninstall help:** The README and installers now say to run `office install-hooks --uninstall` and, for OpenCode, `office install-hooks --uninstall --opencode`. These are separate commands.
- **Checksums:** `SHA256SUMS.txt` no longer contains a Windows line ending.

## v2.1.1

- **Homebrew hook paths survive upgrades:** In 2.1.0, `office setup` and `office install-hooks` saved a versioned Homebrew path (`Cellar/office_mode/2.1.0/bin/office-hook`). Homebrew removes that folder on the next upgrade, which stops agent hooks from working. They now save the permanent `bin/office-hook` link.
- **OpenCode check in `office doctor`:** It no longer reports the OpenCode metadata plugin as outdated when the plugin uses the permanent Homebrew path.

**If you installed 2.1.0 with Homebrew and ran `office setup` or `office install-hooks`:** upgrade to 2.1.1, then run `office install-hooks` again. If you use OpenCode, also run `office install-hooks --opencode`.

## v2.1.0

### Highlights in v2.1.0

- **Any-Terminal Engine & Global Flags:**
  - Automatic capability detection (`TermCaps`) across truecolor, 256-color, 16-color, monochrome, Unicode/ASCII, `tmux`, GNU `screen`, and `TERM=dumb`, with `AtomicBool`-gated teardown so inactive Kitty/sync/tmux sequences are never emitted.
  - Global flags accepted before or after subcommands: `--text` (full text-mode dashboard parity with agent states, `#pos` queue line, cat/peer interactions, alerts/approvals, and cost/router summary), `--ascii`, `--color=<auto|truecolor|256|16|mono>`, and `--reduced-motion` (also configurable via `[terminal]` in `config.toml`).
  - Safe `40×12` small-pane layout without panics.
- **Onboarding, Diagnostics & Safe Legacy Cleanup (`office setup`, `doctor`, `cleanup-legacy`):**
  - `office setup [--yes] [--permission]`: interactive onboarding (or dry-run summary in non-TTY without `--yes`) that wires Claude Code, Antigravity, and optional OpenCode hooks with per-tool error isolation and checks Codex/Ollama/ROSSO readiness.
  - `office doctor`: reports `TermCaps`, `OFFICE_CONFIG_DIR` validation status, hooks, socket, themes, desktop, audio, outfits, whiteboard, router, and ROSSO/source health.
  - `office cleanup-legacy [--apply]`: dry-run by default; audits legacy `office` binaries in user directories while exempting the active executable's canonical directory, Homebrew Cellar (`*/Cellar/office_mode/*`), referenced hook binaries, symlinks to active installs, and `pixtuoid*` binaries.
  - Hardened `OFFICE_CONFIG_DIR` (validated absolute, non-symlink, euid-owned, non-group/world-writable with warning fallback), ROSSO doc canonical containment, and fail-closed `hook_socket` binding.
- **A1 Liveliness, Queue Visuals, Cat Interactions & State Animations:**
  - Queued agents line up from the door to the lobby bench and water cooler (`#pos` queue badge) with varied queue activities (`LineWait`, `CheckWatch`, `ReadDoc`, `SipCoffee`, `Fidget`).
  - Expanded office cat behaviors (`SleepKeyboard`, `PlayChase`, `Petted`) and peer interactions (`Chat`, `HighFive` with spark).
  - Tool-specific work animations (`TypeCode`, `Edit`, `Read`, `Search`, `RunTests`), error smoke puffs, stale cobweb/dust desk overlays with dimmed poses (`>420s`), day/dusk/night lighting with extra plants and standing lamps, and deterministic phase freezing under `--reduced-motion`.
- **Desktop Redesign (`office-desktop`):**
  - Minimal TUI-aligned **Office** default UI theme (`UiTheme::Office`) alongside **Linear Obsidian** and **Catppuccin** (`Mocha`, `Macchiato`, `Frappe`, `Latte`).
  - Single full-bleed primary `Office` canvas with a collapsible, resizable right sidebar containing 5 persisted `CollapsingHeader` sections (`Agents & Queue`, `Activity & Logs`, `Usage & Budget`, `Board & Teams`, `Settings & Customize`) and a collapsible bottom status strip (`[desktop_layout]`).
  - Empty-office onboarding overlay with in-app **Start Demo** toggle (render-only synthetic overlay that never respawns live sources), throttled repaint cadence (`<=150ms`), and fixed `rosso-auto:` report source filtering.
- **Installer & Packaging Hardening:**
  - `scripts/install.sh` and `scripts/install.ps1` validate `PREFIX`/`HOME`/`$InstallDir` against drive roots, relative paths, `..`, and symlinks before any filesystem mutation, enforce strict semver regex on `--version`/`$Version`, use exact `SHA256SUMS.txt` matching, and perform atomic backup-and-swap for `assets` and `Agent Office.app`.
  - Updated `packaging/macos/Info.plist` to `2.1.0` and `packaging/homebrew/office_mode.rb` caveats to `office setup` / `office doctor`.

## What's New in v2.0.0

- **Source Archive Fix:** Bundled the OpenCode integration assets (`crates/office/src/integrations/`) that were missing from the `v2.0.0` source archive.

## Highlights from v2.0.0

- **Linear Obsidian Aesthetic & Dynamic Themes:**
  - New **Linear Obsidian** default desktop theme (`#010102` / `#0f1011` surfaces, `1px` hairlines, `#5e6ad2` primary accent) plus Catppuccin **Mocha**, **Macchiato**, **Frappe**, and fixed light-mode **Latte** (`ThemePalette` persisted in `[desktop]` config).
- **Command Palette (`⌘K` / `Ctrl+K`) & Keyboard-First Desktop:**
  - Instant zero-animation `⌘K` Command Palette searching actions, live agents, Swarm teams, and recent reports, plus `Tab` (next waiting/active agent), `1–7` (focus dock panes), `K` (Kill Switch), `D` (Clear Stale), `H`/`U` (Hide/Unhide), and `Esc`.
- **3-Zone Command Bar, Pinned Triage Bar & Bottom Status Bar:**
  - Slim 42px top bar (`AGENT OFFICE` + health pill, `⌘K` search trigger, `+ Dispatch` primary CTA, Security/Credits pills, and consolidated `⚙ Settings` popover).
  - Pinned **Action Required** triage bar appears when agents wait on permissions (`Approve` / `Deny` / `Approve All`) or `AskUserQuestion` prompts.
  - Quiet 24px bottom status bar with tabular metrics and a `--demo` fixture stress switcher (`Demo` / `Worst Case` / `Empty` / `Single`).
- **Interactive Floorplan HUD & Live Activity Timeline:**
  - Floorplan mouse-wheel zoom (`0.75×–3.0×`), drag-to-pan, `PointingHand` hover cursor, floating hover tooltips, and bottom-right HUD (`Fit`, `−`, `+`, `Labels`, `Zones`).
  - **Activity** dock pane (`DockPane::Activity`) combining chronological reports, Security Guard decisions, and alerts with source filters and click-to-inspect.
  - Three dock workspace presets: **Command Center**, **Focus Mode**, and **Ops Dashboard**.
- **TUI & Hygiene Parity:**
  - Direct `D` and `Space` → `D` **Clear Stale** support in TUI mode (`K` also opens when only stale desks exist), plus consistent singular/plural count formatting.

Includes `office`, `office_mode`, `office-hook`, and the native `office-desktop` GUI app (launch directly or via `office desktop`).

## Install

### macOS / Linux (Homebrew)
```sh
brew install Rossonerian/tap/office_mode
```

### macOS / Linux (`sudo` system install)
```sh
curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh | sudo sh
```
(Omit `sudo` to install into `~/.local/bin`, `~/.local/share/applications/`, and `~/Applications/` instead.)

### Windows (PowerShell)
```powershell
irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1 | iex
```

### Windows (Scoop)
```powershell
scoop install https://github.com/Rossonerian/agent-office/releases/latest/download/office_mode.json
```

## Quickstart
```sh
office setup
office doctor
office desktop --demo
office demo
office
```

## Checksums
All release archives include bundled sprite themes and are verified against `SHA256SUMS.txt`.
