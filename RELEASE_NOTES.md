# office_mode v2.0.0 Release Notes

Pixel-art native desktop studio (`office-desktop`) and terminal office (`office` / `office_mode`) for your AI coding agents (**Claude Code**, **Antigravity**, and **OpenCode**).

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
scoop install https://raw.githubusercontent.com/Rossonerian/agent-office/main/packaging/scoop/office_mode.json
```

## Quickstart
```sh
office install-hooks
office doctor
office desktop --demo
office demo
office
```

## Checksums
All release archives include bundled sprite themes and are verified against `SHA256SUMS.txt`.
