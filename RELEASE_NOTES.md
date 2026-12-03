# office_mode v1.4.1 Release Notes

Pixel-art native desktop & terminal office for your AI coding agents (**Claude Code** & **Antigravity**).

## What's New in v1.4.1

- **Cross-Platform Desktop Packaging:**
  - **macOS:** Release archives now bundle `Agent Office.app` (`Contents/MacOS/office-desktop`, `Info.plist`, `Resources/assets`), installed automatically to `~/Applications/` (or `/Applications/` with `sudo`) by `install.sh`.
  - **Linux:** Release archives include `office-desktop.desktop` (XDG Desktop Entry), installed to `~/.local/share/applications/` (or `/usr/local/share/applications/` with `sudo`) by `install.sh`.
  - **Windows:** Release archives include `Launch Agent Office.cmd` alongside `office-desktop.exe`, and `install.ps1` creates an **Agent Office** Start Menu shortcut when run interactively.
- **Modular Native Desktop App (`office-desktop`):** Componentized `eframe`/`egui` UI with docked tabs for **Agents & Teams**, **Inbox & Reports**, **Whiteboard**, and **CEO Outfit & Themes**, plus dedicated **Security Desk**, **Credits & Quota**, **Free RAM**, and **Interactive Question** modals.
- **Antigravity Native Team & Swarm Integration:** Automatically watches `~/.gemini/antigravity/brain/*/.system_generated/swarm/` and renders active swarm members on the floorplan and in the Teams view.
- **Upgraded Structured Report System:** Read hand-off reports and Boss Inbox messages across `Summary`, `Full`, `Brief`, and `Raw` tabs with structured sections, search/filter, command-free summaries, clipboard copy (`y`), and Markdown export (`w`).
- **Floorplan, Control & Hygiene:**
  - **Desk Hiding:** Hide finished or noisy desks (`H`) and unhide all (`U`).
  - **Interactive Permissions & Questions:** Approve/deny `PermissionRequest` prompts (`a` / `d` / `A`) and reply directly to `AskUserQuestion` prompts from inside the office.
  - **`rosso-auto` Pipeline Monitor:** Track `auto` jobs and waves in the `Jobs` tab (`R` resume, `X` abort).
  - **Security Desk & Credits Vault:** Inspect `agy-guard` allow/deny totals and recent blocks (`Space` → `S` or `S`) and local spend vs. budget (`Space` → `$` or `$`).
  - **Free RAM & Cleanup:** Reclaim memory with the idle-agent killer (`K` / `D`), orphan `agy` reaper (`Space` → `R`), and brain directory pruner (`Space` → `B`).
  - **Whiteboard & Custom Assets:** Interactive wall whiteboard checklist (`b`) and drag-and-drop or CLI (`office import`) support for custom themes, sprites, CEO outfits, and WAV sound slots.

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
