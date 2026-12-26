# office_mode user guide

A short, friendly tour. Press `?` in the office any time for the key list.

## What you are looking at

The office is a tiny pixel-art building where your AI agents work.

- **Each Claude Code session gets its own coloured floor** (a "zone") with a nameplate on top. The
  main agent sits at the desk pod, its helper subagents sit at the extra desks.
- **agy calls** (Antigravity helpers started through the router) show up as interns and, while
  waiting for a free slot, queue from the door through the lobby bench to the water cooler (`#pos` badge) checking watches, reading docs, sipping coffee, or fidgeting.
- **You are the CEO**, in the corner office at the top right. The office cat wanders the aisles, naps on keyboards, chases, and gets petted.
- The **sidebar** (toggle with `s`) lists every agent, a router gauge (free RAM, slots) and the
  alerts feed.

An agent's pose tells you what it is doing: typing, editing, reading, searching, running tests, thinking, or
waiting for you—plus peer chats and high-fives, error smoke puffs, cobweb/dimmed desks when stale (`>420s`), and day/dusk/night lighting. The small icon above its head says the same (`!` needs you, `?` question,
`…` thinking, `✓` done).

## Who is who (ROSSO titles)

If you use ROSSO, agents carry company titles instead of raw model names:

| Title | Job |
|---|---|
| Chief of Staff | your main Claude session: opens jobs, dispatches, arbitrates |
| Design Engineer | multi-file design and plans |
| Technician | makes the actual edits |
| `worker-med` | Senior Technician (medium-tier implementation edits) |
| Chief Inspector | reviews the changes |
| Test Inspector | runs checks and gives a PASS / FAIL verdict |
| Records Clerk | writes commit messages |
| Department Heads (`Backend Head`, `Frontend Head`, ...) | turn a plan into work orders for one area |
| Chief Architect and the Review Panel seats | the Strategy Council: propose and critique |

Council members sit together in the glass **council cabin**. Every agent has its own colour, and
each session its own floor colour, so you can follow who belongs where.

## Postmen, boss visits and votes

- A **postman** walks a **brief** (white envelope) from the sender's desk to the recipient, and
  a **report** (yellow folder) back. It means one agent just handed work to another.
- When a session finishes a turn, it **walks to your office** with a blue folder: that is a
  **result** for you. It shows up in your inbox.
- When a session asks you a question or presents a plan (AskUserQuestion / ExitPlanMode) it
  walks to you and waits. A **VOTE** ballot appears on your desk (approve or request changes)
  until you answer in the Claude session.

## Reading what agents say

- `r` opens **reports**: every brief, report and result. With an agent selected it shows that
  agent's; press `a` for all. `enter` opens one in full, `n` / `p` go to the next / previous.
- `i` opens your **inbox**: only things addressed to you. New ones also pop up as a small card
  at the bottom right (`enter` reads it, `esc` dismisses it) and add a `✉ N` badge in the header.
- The reader shows a one-line **status** (for example `✓ OK · Chief Architect (gemini-4-hydrogen-xhigh) ·
  3 m 58 s`), and four views (Summary, Full, Brief, Raw; see below). Errors and
  questions for you are shown in red or yellow right under the title. Use `↑` `↓` / `PgUp`
  `PgDn` to scroll, `g` to go to the sender, `o` to resume its session, `esc` to go back.
- When an agent is waiting on a question, select it and press `f`. The reply box opens in the
  office with the question copied into the prompt; add your answer and press `Enter` to send it
  to that session. The agent's response returns through the normal inbox/report flow.

### The report reader in detail

At the top of every report is a **header card**: a coloured verdict chip (green `PASS`, `APPROVE`,
`SUPPORT`, `OK`; red `FAIL`, `OBJECT`, `ERROR`, `TIMEOUT`, `BLOCKED`; yellow `INSUFFICIENT`,
`REVISE`; orange `CHANGES_REQUESTED`; magenta `NEEDS_USER_INPUT`), the ROSSO document type
(`Memo`, `Critique`, ...), whether it is a brief, report or result, the title, who sent it to
whom, how long ago, how long the call took and which model did it.

Below it are four **views**. Switch with `Tab` or `←` `→`:

| View | What it shows |
|---|---|
| Summary | the status line, the first readable paragraph, and short bullet cards for key lists (Findings, Required changes, Risks, Open issues, Next steps, numbered items or the first table). Fenced code and standalone shell commands are omitted. Words like critical, major, minor, high or low colour the bullet. |
| Full | the whole text, formatted |
| Brief | what the agent was asked |
| Raw | the unformatted text, exactly as received |

File references such as `crates/x/y.rs:123` show in cyan and links are underlined. A scrollbar on
the right and an `n/N` counter in the title show where you are in the list. `y` copies the
current view as plain text to the clipboard, `w` saves the whole report as Markdown to
`~/Downloads/rosso-report-<number>.md` (a message at the bottom tells you the path).

## The sidebar tabs

The bar at the top of the sidebar has four tabs. Press `1` to `4` or click one (the theme picker
keeps its own `1`-`9` while it is open). With the sidebar hidden, pressing a number brings it back.

| Tab | What it shows |
|---|---|
| `1 Agents` | the agent list, the selected agent's inspector, the router gauge and the alerts (the original view) |
| `2 Jobs` | one block per ROSSO job: its name, the subject, how many documents it has, who sent the last one, a status (`active`, `idle`, `done`, `blocked`, `failed`), the latest verdict, how long ago, and a progress bar. The bar shows how far the job got through the pipeline: memo, task card, critique, decision, work order, sign-off, inspection. An `AUTO` job runs the configured autonomous pipeline; its phase and call count show what it is doing and how much of its call budget it has used. `execute` means the pipeline is carrying out approved work. `R` resumes a paused/failed job; `X` aborts a running job. `↑` `↓` pick a job, `enter` opens its latest document. |
| `3 Activity` | a timeline, newest first: `✉` a brief, `📁` a report, `⬆` a result for you, `⚠` an escalation, `✓` / `✗` a passed / failed verdict, `●` an agent that needs you, hit an error or finished. `↑` `↓` pick a line, `enter` reads the document. |
| `4 Stats` | the router's busy slots against its capacity (green, then yellow, then red as it fills), memory pressure and queue, alert counts by level, token totals, a small graph of total cost over the last 30 minutes, another of how many agents were active, and bars for what each session has cost (top six). The graphs fill in as time passes: a point is taken every 10 seconds. |

### Security Desk

Security Desk watches the local `agy-guard` decision log. Denials appear as warnings with the
agent, tool, and reason; command contents are deliberately not copied into alerts or summaries.
The guard character reacts briefly to a denial. Use the Activity tab to review the alert history,
and the Stats tab to see the cumulative denial count and the most recent blocked agent/tool. The log watcher starts at
the end of the existing file, so old decisions are not replayed when the office opens.

The header also shows a compact strip on the right when the window is wide enough:
`● 3 active · ✉ 2 · $4.12 · router 2/5` (agents working, unread inbox items, total cost, busy and
total router slots).

## Native Desktop App (`office desktop` / `office-desktop`)

In addition to the terminal TUI (`office` / `office_mode`), `office_mode` ships a standalone native desktop GUI application (`office-desktop`, built with `eframe`/`egui`) for macOS, Linux, and Windows:

```sh
office desktop          # launch live native desktop office
office desktop --demo   # preview with synthetic agents
```

You can also run `office-desktop` directly. For `office desktop` to launch it safely, `office-desktop` must be installed in the same directory as `office` (Homebrew, Scoop, and the install scripts do this automatically).

- **Shared live state:** Both the desktop app and the terminal TUI read the same `~/.config/agent-office/config.toml` (or `$OFFICE_CONFIG_DIR`), themes, CEO outfits, whiteboard checklist, and live hook socket.
- **Minimal TUI-aligned workspace:** A single full-bleed **Office** canvas with the TUI-matched **Office** default theme (plus `Linear Obsidian` and `Catppuccin`), a collapsible persisted right sidebar (`[desktop_layout]`) with 5 sections (**Agents & Queue**, **Activity & Logs**, **Usage & Budget**, **Board & Teams**, **Settings & Customize**), and a collapsible bottom status strip.
- **Empty-office onboarding:** When no live agents are running, the canvas shows an in-app **Start Demo** button (render-only synthetic overlay that never disrupts live sources) and a copyable `office setup` command.
- **Direct interaction:** Click agents, the wall whiteboard, Security Desk, Credits Vault, or CEO Desk directly to open and expand the matching sidebar section—no Kitty Graphics or Sixel terminal support needed.
- **Drag-and-drop asset import:** Drag a theme folder, `.png` sprite or CEO outfit, or `.wav` chime directly onto the desktop window to validate and import it into `~/.config/agent-office/`.

## Any-Terminal Mode & Global Flags

`office` adapts automatically to Kitty Graphics, Sixel/iTerm2, 24-bit/256/16/mono half-blocks, `tmux`, GNU `screen`, and `TERM=dumb`. You can also pass global flags before or after any subcommand:

- `--text`: force the full-parity text-mode dashboard (agent states, `#pos` queue line, cat/peer interactions, alerts/approvals, and cost/router summary) with no pixel graphics.
- `--ascii`: use ASCII box borders and icon glyphs instead of Unicode.
- `--color=<auto|truecolor|256|16|mono>`: override terminal color depth.
- `--reduced-motion`: freeze animation phases and slow UI repaint cadence.

## Office Whiteboard Checklist & Progress Tracker

The office wall includes an interactive **Whiteboard** that tracks your checklist and displays a live completion progress bar both on the pixel-art wall and inside the popup.

- **Open it:** Press `b`, click the wall whiteboard directly, or pick `b` from the Command Center palette (`Space`).
- **Manage tasks:**
  - `a` — add a new manual task (`Enter` saves, `Esc` cancels)
  - `Space` or `Enter` — toggle the selected task done / not done
  - `d` / `Delete` / `Backspace` — remove the selected task
  - `C` — clear all completed manual tasks
  - `w` — toggle automatic **ROSSO wave sync** (`sync_waves`), which mirrors active pipeline wave items onto the board alongside your manual tasks
  - `Esc` / `b` / `q` — close the whiteboard
- **Persistence:** Saved atomically to `~/.config/agent-office/whiteboard.json` and checked by `office doctor`.

## Keys

| Key | What it does |
|---|---|
| `↑ ↓` / `j k`, `g G` | pick an agent (or click one), first / last |
| `Tab` | jump to the next agent that needs attention |
| `enter` | agent details (scroll with `PgUp` / `PgDn`) |
| `1` `2` `3` `4` | sidebar tabs: Agents, Jobs, Activity, Stats |
| `r` / `i` | reports / inbox |
| `Tab` `←` `→`, `y`, `w` | inside a report: change view, copy the view, save as Markdown |
| `b` | open the Whiteboard checklist (or click the wall whiteboard) |
| `Space` | Command Center quick-actions palette (`p`, `f`, `K`, `R`, `A`, `i`, `o`, `B`, `b`, `O`) |
| `p` / `f` | dispatch a new task (`agy` / `claude` / `rosso-auto`) / follow-up reply to selected agent |
| `a` / `d` / `A` | approve / deny pending permission, or `A` to approve all pending |
| `x` | stop / cancel the selected agent or router call (asks `y`/`n`) |
| `K` | Free RAM dialog: stop idle agents or orphan `agy` processes |
| `R` / `X` *(Jobs tab)* | resume / abort the selected `rosso-auto` job |
| `o` | resume the selected session in a terminal |
| `v` | View menu: choose what the office shows (`c` clean, `a` all, `h` hide) |
| `z` | toggle fill-viewport vs pixel-exact scaling |
| `L` | show / hide name tags and speech bubbles |
| `t`, `[` `]`, `T` | theme picker, previous / next theme, theme mixer |
| `Space` → `O` | CEO Outfit picker (`(procedural)` or imported outfits) |
| `s` | show / hide the sidebar (persisted) |
| `n` | desktop notifications on / off |
| `m` | cross-platform sound chimes on / off |
| `c` / `C` | clear alerts / bring them back |
| `?` | help |
| `q` / `ctrl-c` | quit (agents keep working) |

## The View menu (`v`)

Move with `↑` `↓`, toggle with `space`, `c` applies the clean preset (labels on selected/alerting agents only), `a` shows everything, `h` hides the overlays, `esc` saves.
The highlighted row is explained at the bottom.

| Option | What it is |
|---|---|
| names | the name tag above each agent |
| bubbles | what each agent is doing right now (speech bubble) |
| icons | small `!`, `?`, `…` and `✓` above heads |
| nameplates | the session name on each coloured floor |
| zones | the coloured floor under each session |
| couriers | postmen carrying briefs and reports |
| boss visits | sessions walking to your office with results or plans |
| cat | the office cat |
| CEO corner | your corner office |
| council cabin | meeting room for council members |
| ambient | coffee steam, server lights, kanban, idle walks |
| selected only | show tags and bubbles only for the selected agent and for alerts |
| ambient lighting & glow | monitor glow and subtle room lighting |
| fill viewport | scale the office to fill the pane (`z` shortcut) |
| CRT scanlines | optional subtle retro scanline overlay |
| theme-matched TUI chrome | tint borders and accents to match the active theme |

`L` is a shortcut for names + bubbles together ("name tags + bubbles").

## Themes, Sprites & CEO Outfit Import

`t` opens the picker (arrow keys preview live, `enter` keeps, `esc` undoes). `[` and `]` step
through presets. `T` lets you pick a different theme for the floor, walls, furniture, decor and
characters. Your choice is saved.

### Importing custom themes, sprites, and CEO outfits

Use `office import` (or drag and drop files onto the `office-desktop` window) to install custom
validated assets into `~/.config/agent-office/`:

```sh
office import theme <dir> <name>                                # -> ~/.config/agent-office/themes/<name>/
office import sprite <theme> <sprite> <png>                     # override one sprite in a theme
office import ceo-outfit <png-or-dir> <name> [--mode torso|full] # -> ~/.config/agent-office/outfits/<name>/
```

- Supported sprite names for `office import sprite`: `floor`, `wall`, `window`, `door`, `desk`,
  `monitor_off`, `monitor_on`, `chair`, `plant`, `sofa`, `cooler`, `whiteboard`, `lamp`, `rug`.
- Pack names must match `^[a-z0-9][a-z0-9_-]{0,47}$`; PNGs are validated before copying.

### Switching your CEO Outfit (`Space` → `O`)

Open the Command Center palette with `Space` and press `O` to open the **CEO Outfit** picker:

- Pick `(procedural)` or any installed outfit pack from `~/.config/agent-office/outfits/`.
- Press `Tab` (or `t`) to switch between **`torso`** mode (overlay on the CEO's jersey/shirt) and **`full`** mode (full character outfit sprite).
- Press `r` to reload themes and newly imported outfits from disk without restarting.
- Press `Enter` to apply and persist `outfit` / `outfit_mode` to `[ceo]` in `~/.config/agent-office/config.toml` (where you can also set `primary_color` and `secondary_color` hex overrides).

## Sound and notifications

- `n` toggles **desktop notifications** (agent needs you, critical alerts, new inbox items).
- `m` toggles **cross-platform sound chimes**. Turning it on plays a short test chime so you know
  it works (or shows a warning toast if no playback backend is available). At most one chime plays
  every 3 seconds.
- **Platforms & backends:**
  - **macOS:** `afplay` — uses system `.aiff` chimes (`Pop` = test, `Glass` = agent needs you, `Ping` = inbox item, `Basso` = error/escalation) when `mode = "system"`, or synthesized WAVs when `mode = "synth"`.
  - **Linux:** auto-detects `paplay`, `pw-play`, `aplay`, or `canberra-gtk-play` and plays built-in pure-Rust synthesized WAV chimes.
  - **Windows:** plays synthesized or custom WAV chimes directly in memory via Win32 `PlaySoundW`.
- **Custom WAV slots:** Import your own `.wav` files (up to 4 MiB, validated RIFF/WAVE) with:

  ```sh
  office import sound <test|needs-you|inbox|error> <wav>
  ```

  Files are stored under `~/.config/agent-office/sounds/` and configured under `[sounds]` in `~/.config/agent-office/config.toml`:

  ```toml
  sound = true

  [sounds]
  mode = "system"          # "system" | "synth"
  # test = "test.wav"
  # needs_you = "needs-you.wav"
  # inbox = "inbox.wav"
  # error = "error.wav"
  ```

- Both `notifications` and `sound` are saved in `~/.config/agent-office/config.toml` and work independently of each other.

## Troubleshooting

Run `office doctor`. It checks `TermCaps`, `$OFFICE_CONFIG_DIR` validation, config, hooks, OpenCode metadata plugin, socket, themes, `office-desktop`, audio backend,
custom WAVs, CEO outfits, whiteboard JSON, `agy-route` router, Codex/Ollama/ROSSO readiness, and transcripts, and tells you what
to fix. Common cases:

- **First-time setup or missing agents**: run `office setup` (interactive onboarding; add `--yes` in non-TTY scripts, or `--permission` to enable remote approve/deny), then restart your agent session.
- **Stale binaries from an older install**: run `office cleanup-legacy` (dry-run by default) to audit legacy user-dir binaries without touching active binaries or Homebrew Cellar installs.
- **OpenCode agents do not appear**: run `office setup` or `office install-hooks --opencode`, confirm the plugin check in `office doctor`, and restart OpenCode to load plugin updates. The plugin syncs recent sessions every 10 seconds, then follows planning, busy/retry/idle status, tool activity, approvals, and completion. OpenCode support is observe-only; it does not dispatch tasks or send replies.
- **`office desktop` says `office-desktop not installed next to office`**: ensure `office-desktop` is installed in the same bin directory as `office` (re-run the installer, `brew upgrade office_mode`, or `cargo install --path crates/office-desktop`).
- **No sound**: press `m` and listen for the test chime, then run `office doctor` to inspect the detected audio backend. On macOS, check `afplay /System/Library/Sounds/Glass.aiff`; on Linux, ensure one of `paplay`, `pw-play`, `aplay`, or `canberra-gtk-play` is in `PATH`.
- **Approve / deny does nothing**: set `permission_timeout_s` above 0 in the config and run
  `office setup --permission` (or `office install-hooks --permission`).
- **Blocky picture or unsupported terminal**: pass `office --text` for full-parity text mode, `office --ascii` for ASCII glyphs, or launch the native desktop app with `office desktop`.
- `office config` prints the settings that are actually in effect; `office demo` (or `office desktop --demo`) runs with fake
  agents so you can try every key safely.

## Rolling back a bad release

office_mode has no server, so a rollback means two things: point users back at the last good
version, and stop new installs from picking up the bad one. Replace `vX.Y.Z` with the last good tag
and `vBAD` with the bad one.

### Pin a single machine to the last good version

| Install method | Command |
|---|---|
| Shell (macOS/Linux) | `curl -fsSL https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.sh \| sh -s -- --version vX.Y.Z` |
| PowerShell (Windows) | `& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Rossonerian/agent-office/main/scripts/install.ps1))) -Version vX.Y.Z` |
| Scoop (Windows) | `scoop uninstall office_mode`, then `scoop install https://github.com/Rossonerian/agent-office/releases/download/vX.Y.Z/office_mode.json` |
| Homebrew | Wait for the tap rollback below, then `brew update && brew reinstall office_mode`. |

Your config, themes, sprites and whiteboard live in the config directory, not next to the
binaries, so reinstalling an older version keeps them. Run `office install-hooks` after the
reinstall so the agent hooks point at the restored `office-hook`, then run `office doctor`.

### Stop new installs from getting the bad version (maintainer)

1. Mark the bad release as a pre-release so `releases/latest` (used by `install.sh`,
   `install.ps1` and the Scoop URL) falls back to the last good one:
   `gh release edit vBAD --prerelease --repo Rossonerian/agent-office`.
   Check it: `gh release view --repo Rossonerian/agent-office` must show `vX.Y.Z`.
2. Roll the Homebrew formula back. In `Rossonerian/homebrew-tap`, revert the
   `chore: update office_mode to BAD` commit (`git revert <sha>`) and push it.
   Check it: `brew update && brew info office_mode` shows `X.Y.Z`.
3. Do not delete the bad tag or its assets: existing Scoop and pinned installs still reference
   them by URL. Ship the fix as a new patch version instead of re-using `vBAD`.
4. Say what happened in the release notes of `vBAD` and of the fix release.
