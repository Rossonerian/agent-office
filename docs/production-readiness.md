# Production readiness: office_mode

Audit date: 2026-12-26. Mode: AUDIT, then Phase 2 (approved Fix items applied, uncommitted; see "Phase 2 results"). Code audited: branch `agy/platform-ci` at `261309b`, identical in tree to `main` after PR #1 merged as `5d7c275`. Version 2.1.3 (not yet tagged or released; 2.1.2 is the latest release).

## Summary

- **Profile:** local-first developer tool. No server, no accounts, no database, no web UI. Four units: `office` (terminal TUI and CLI), `office-desktop` (native eframe/egui app), `office-hook` (tiny binary run by Claude Code, Antigravity and OpenCode on every agent event), and the distribution pipeline (installers, Homebrew tap, Scoop manifest, GitHub release workflow). It reads local agent transcripts and talks only to loopback: its own hook socket, and Ollama on 127.0.0.1 by default.
- **Assumption:** single user per machine, developers on macOS, Linux and Windows, thousands of installs at most. Failure cost: a broken hook can stall or break the user's agent sessions, and a bad release reaches every Homebrew/Scoop user on their next upgrade.
- **Verdict: Ready with conditions.** No P0 is open. Four P1s remain, each with an owner and a workaround; the security gates that are applicable are not `Unknown` except the repository settings a human must check.
- **Top risks:**
  1. P1 G10/G4: `main` is not protected, so a merge does not require CI. Dependabot alerts, secret scanning and push protection are all off.
  2. P1 G10: release binaries are unsigned (no macOS codesign/notarization, no Windows Authenticode). Gatekeeper and SmartScreen warn or block direct downloads; Homebrew and Scoop users are unaffected.
  3. ~~P1 G4: no dependency vulnerability scan has ever run.~~ Fixed in Phase 2: `cargo audit` CI job added; the first run found 3 `serde_json` advisories, now patched.
  4. P1 8/G4: the scope of the `HOMEBREW_TAP_TOKEN` secret is unknown; it can push to `Rossonerian/homebrew-tap`.
  5. ~~P2 G7: the desktop app is built without AccessKit.~~ Fixed in Phase 2: `accesskit` enabled (+202,480 B, +2.5%).
- **Approvals needed:** none of the "Always ask" kind for the proposed Fix items. Human steps (repo settings, signing certificates, token scope) are listed at the end.

## Baseline (commands run from the repo root on macOS arm64)

| Command | Exit | Result |
|---|---|---|
| `cargo test --workspace --locked` | 0 | 468 passed, 0 failed, 0 ignored |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | |
| `cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-msvc -- -D warnings` | 0 | compile and lint only |
| `cargo fmt --all -- --check` | 1 | Pre-existing: 2,419 hunks differ from default rustfmt (code uses wider lines; no `rustfmt.toml`; CI does not run fmt). Not a defect; listed as P3 below |
| `bun test crates/office/tests/` | 0 | 10 pass, 0 fail (`node --test` on this Mac runs Bun, so Bun is used locally; CI uses Node 22) |
| `actionlint` | 0 | |
| `sh -n scripts/install.sh scripts/verify_release_unix.sh` | 0 | |
| `shellcheck -s sh -S warning scripts/install.sh scripts/verify_release_unix.sh` | 0 | |
| `cargo build --release --locked` | 0 | 251 s (full LTO); office 4,906,736 B, office-desktop 8,236,048 B, office-hook 866,816 B |
| `office-hook` latency, 100 runs after 5 warmups, isolated HOME, no listener | 0 | p50 2.53 ms, p95 3.15 ms (earlier runs today 1.8-2.1 ms p50; machine load varies) |
| GitHub CI on PR #1 head `261309b` | pass | 15/15 checks: tests on macOS, Ubuntu, Windows; 5 native release builds; assemble; 5 native verify jobs (installers, Scoop, Windows hook smoke) |

Pre-existing failures: only `cargo fmt --check` (style drift, not enforced in CI). Everything else passes.

Not exercised locally: Windows and Linux runtime (covered only by CI verify jobs), installer loopback mode (sandbox blocks local sockets here; passes in CI), long-session soak, visual review of the desktop app.

## Assessment

Units: **TUI** = `office`, **Desktop** = `office-desktop`, **Hook** = `office-hook`, **Dist** = installers + release pipeline. Web-only items are N/A: there is no server, HTTP endpoint, account, cookie, or database.

| # | Item | Status | Layer | Priority | Verification | Evidence | Decision and next step |
|---|---|---|---|---|---|---|---|
| 1 | Caching | Implemented | App | - | Passed | TUI: transcript, ROSSO, swarm and router cost caches are bounded (`claude_transcripts.rs` `MAX_SEEN_IDS = 16_384`, `agy_router.rs` `MAX_SEEN_KEYS`, `agy_swarm.rs` per-conversation snapshot cache); tests in those modules pass | None |
| 2 | Pagination | Implemented | App | - | Passed | Growing inputs are tail-read and capped: `agy_swarm.rs` `read_board_tail` 256 KiB, `rosso.rs` 4 MiB chunk skip, codex `MAX_CHUNKS_PER_POLL`; no list endpoints exist | None |
| 3 | Compression | N/A | - | - | - | No HTTP responses served | None |
| 4 | Lazy-load images | N/A | - | - | - | No web pages; desktop canvas is one composed texture | None |
| 5 | N+1 queries | N/A | - | - | - | No database | None |
| 6 | Image formats | Partial | App | P3 | Passed | Desktop/TUI import user PNG theme packs and WAV sounds; WAV validated before playback (`chime.rs` `validate_wav_bytes`); PNG decoding via `image` crate with size caps on theme files (`render/theme.rs` test with oversized pack) | Defer: add pixel-dimension cap when users report crashes from huge imported PNGs |
| 7 | Debounced search | N/A | - | - | - | Command palette filters an in-memory list; no network search | None |
| 8 | Secrets | Implemented | Both | - | Passed | No secret patterns in tree or full git history (grep for `sk-`, `ghp_`, `AKIA`, `xox[bp]-`, private keys, quoted key assignments: 0 hits); no tracked `.env`/key files. CI uses `HOMEBREW_TAP_TOKEN` only in `release.yml` release job via env and a temp `GIT_ASKPASS` (`release.yml` "Commit and publish Homebrew formula"), `persist-credentials: false` everywhere | Human: confirm the token is a fine-grained PAT limited to `Rossonerian/homebrew-tap` contents:write (P1, see G4) |
| 9 | Rate limiting | N/A | - | - | - | No network service; hook socket is local-only | None |
| 10 | Password hashing | N/A | - | - | - | No passwords or accounts | None |
| 11 | Cookies and CSRF | N/A | - | - | - | No web sessions | None |
| 12 | Injection | Implemented | App | - | Passed | Shell: hook commands quoted with `sh_quote` (Unix) and validated for `cmd.exe`/Git Bash specials and UNC paths (`cli.rs` `format_windows_hook_command`, tests); subprocesses use `Command` with argv, not a shell; PowerShell toast is a fixed script fed by env vars (`control.rs` `WINDOWS_TOAST_PS`); Windows tools resolved from System32 (`paths::win_system32_exe`); path inputs sanitized (`paths::sanitize_id`) | None |
| 13 | Authorization | Implemented | App | - | Passed | Unix hook socket and runtime dir private to the user (`paths.rs` `is_private_dir` 0700 owner checks); permission decisions are files in `<runtime_dir>/decisions` written only by the owner (`control.rs` `write_decision`, `office-hook/src/main.rs` `read_regular_decision_file`, rejects links, size-capped, test passes). Windows uses an unauthenticated TCP listener on `127.0.0.1:0` (`hook_socket.rs:266`): any local process can inject display events, but cannot approve a real permission request (decisions are per-user files under `%LOCALAPPDATA%`) | Defer (P2): add a per-run random token in the Windows endpoint file and require it on connect, when a multi-user Windows report appears or before advertising multi-user support |
| 14 | Rollback | Partial | Infra | P2 | Not run | Users roll back with `brew install` of a previous formula commit, `install.sh --version vX.Y.Z`, or `install.ps1 -Version`; release workflow never overwrites assets (`gh release create`, no `--clobber`) and refuses an existing tag (preflight). Phase 2: `docs/GUIDE.md` "Rolling back a bad release" documents per-install-method pinning and the maintainer steps (mark `vBAD` pre-release so `releases/latest` falls back, revert the tap formula commit, never delete the tag). Still `Partial`: written steps only, not rehearsed | Defer: rehearse the steps on the next patch release (trigger: next release) |
| 15 | p95 latency | Partial | App | P3 | Passed | Hook p50/p95 measured (baseline above); no runtime metrics, which is expected for a local app | None |
| 16 | Timeouts | Implemented | App | - | Passed | Hook: stdin 1 s, 1 MiB cap, connect/write timeouts (`office-hook/src/main.rs:16-83`); subprocesses bounded (`sources/mod.rs` `output_with_timeout`, `agy_router.rs` provider command timeout and detached-reader cap, `control.rs` bounded `taskkill`); Ollama connect timeout (`ollama.rs:133`); CI jobs `timeout-minutes: 60` and apt retries | None |
| 17 | Backups / export | Partial | App | P2 | Passed | Before editing `~/.claude/settings.json` the installer keeps `settings.json.bak-office-<ts>` (`cli.rs` backup prefix, test); config written atomically (`paths::atomic_write`). No one-step export of office's own config/whiteboard/outfits | Defer: add `office config export` when users ask to move setups between machines |
| 18 | Tracing | N/A | - | - | - | Single process, no cross-service requests; events carry `request_id` and `ts` already | None |
| 19 | Integration tests | Implemented | Both | - | Passed | 458+ unit/integration tests incl. `office-hook/tests/antigravity_silent.rs`; CI build-verify installs each built archive with the real installers on 5 native runners, runs Scoop on Windows and a Windows hook install/deliver/doctor/uninstall smoke (`scripts/verify_release_*.{sh,ps1}`, `.github/workflows/build-verify.yml`) | None |
| 20 | Structured logs | N/A | - | - | - | CLI/TUI: human-readable output and in-app alerts, as intended for a CLI | None |
| 21 | Responsive | Implemented | App | - | Not run | TUI: safe `40x12` small-pane layout and `--text` mode (2.1.0 notes, tests in `app/ui.rs`); desktop: resizable, collapsible sidebar, min size 840x520 (`office-desktop/src/main.rs` viewport builder). No automated visual check | None |
| 22 | Transitions | Implemented | App | - | Passed | `--reduced-motion` and `[terminal] reduced_motion` freeze animation (TUI) and slow repaint (desktop); desktop flag is session-only and not persisted (test `desktop_layout_collapse_state_toml_roundtrip`) | None |
| 23 | Loading states | Implemented | App | - | Not run | Desktop empty-office onboarding overlay with Start Demo; TUI shows sources starting | None |
| 24 | Empty states | Implemented | App | - | Not run | Desktop onboarding overlay; `office doctor` explains missing hooks with the fix command | None |
| 25 | Optimistic UI | N/A | - | - | - | No server round trips; approvals write a local file | None |
| 26 | Layout stability | N/A | - | - | - | Native/terminal UI, no web CLS | None |
| 27 | Background jobs | N/A | - | - | - | Source pollers are threads in-process; no job queue | None |
| 28 | Horizontal scaling | N/A | - | - | - | Desktop/CLI app | None |
| 29 | Load balancing / health | N/A | - | - | - | No service; `office doctor` is the health check | None |
| 30 | Circuit breakers | N/A | - | - | - | Only loopback dependencies, all with timeouts | None |
| 31 | Idempotency | Implemented | App | - | Passed | `install-hooks` is idempotent (CI runs it twice and checks no duplicates or verbatim paths); hook events deduplicated by request id and message id | None |
| 32 | Stateless servers | N/A | - | - | - | No server | None |
| G1 | Input and output | Implemented | App | - | Passed | All external input bounded and parsed defensively: hook stdin cap, OpenCode payload unwrap limited to one level and fields clamped (`hook_socket.rs` `decode_opencode`, test `decode_opencode_legacy_and_bounds`), transcript/ROSSO/swarm reads capped, theme/WAV validation; no URLs fetched from user input | None |
| G2 | Web hardening | N/A | - | - | - | No web surface | None |
| G3 | Account lifecycle | N/A | - | - | - | No accounts | None |
| G4 | Supply chain | Partial | Infra | P1 | Passed | `Cargo.lock` committed and builds use `--locked`; all GitHub Actions pinned to commit SHAs; workflow `permissions` minimal, `contents: write` only on the release job. Phase 2: `cargo audit` 0.23.0 against the RustSec DB found RUSTSEC-2026-0649, -0650, -0659 in `serde_json` 1.0.154 (stack overflow on deeply nested untrusted JSON; `office-hook` parses agent JSON from stdin) plus yanked `serde`, `pin-project-lite`, `owned_ttf_parser`; lockfile updated (`serde_json` 1.0.157, `serde` 1.0.230, `ab_glyph` 0.2.33 to match `owned_ttf_parser` 0.25.3), re-run exit 0. New CI job `audit` in `.github/workflows/ci.yml` fails on any vulnerability; `.cargo/audit.toml` ignores only RUSTSEC-2026-0194/0195 (`quick-xml` 0.30, Linux-only, compile-time use by AccessKit's `atspi-common`) with a removal trigger. Remaining warnings: unmaintained `paste`, `ttf-parser`, `zbus_names`, `zvariant*`; unsound `lru` 0.12.5 via `ratatui` 0.29 (RUSTSEC-2026-0253, -0002). Still missing: Dependabot alerts disabled (HTTP 403), secret scanning and push protection disabled | Defer `lru`: upgrade `ratatui` once a release depends on `lru` >= 0.16.3 (trigger: next ratatui upgrade); Human: enable Dependabot alerts, secret scanning and push protection in repo Settings > Code security |
| G5 | Data integrity | Implemented | App | - | Passed | No database; config, settings and plugin files written with atomic replace (`paths::atomic_write`, Windows access-denied retry), backups before editing third-party settings, reparse/symlink checks before writes | None |
| G6 | Failure handling | Partial | App | P2 | Passed | TUI restores the terminal on panic (`app/mod.rs:158` `catch_unwind`, `:248` `disable_raw_mode`); `office-hook` always exits 0 so a crash never blocks the agent. No crash reporting with release versions | Defer: add opt-in crash log file when bug reports lack enough detail |
| G7 | Accessibility | Partial | App | P2 | Not run | TUI is keyboard-only with `--ascii`, `--color=mono` and `--text` modes. Desktop: `eframe` built with `default-features = false` and without the `accesskit` feature (`crates/office-desktop/Cargo.toml:18`), so screen readers got nothing. Phase 2: `accesskit` enabled; macOS release binary 8,236,048 -> 8,438,528 B (+2.5%); clippy clean for macOS, `x86_64-pc-windows-msvc`, `aarch64-unknown-linux-gnu`; `office-desktop --demo` starts and runs. Not done: VoiceOver/NVDA/Orca and manual keyboard pass | Human: one screen-reader and keyboard pass per OS on the core journey (open office, read a report, approve/deny) |
| G8 | Privacy | Implemented | App | - | Passed | Reads local agent transcripts and hook payloads; nothing leaves the machine (only network calls are loopback: hook socket and Ollama default `127.0.0.1:11434`, `config.rs:75`); OpenCode plugin forwards allowlisted metadata only, no message text (`hook_socket.rs` doc comment on `decode_opencode`) | Human: README should state "no telemetry, local only" so users know (no legal question found) |
| G9 | Cost and abuse | Implemented | App | - | Passed | The app can start paid agent work (`control.rs` `dispatch_task`, `resume_rosso_auto`); destructive and cost actions need explicit confirmation (`app/state.rs` tests `cancel_agy_requires_confirmation`, `jobs_tab_r_resumes_and_x_aborts_auto_job_with_confirm`); `dispatch_task` validates inputs (test `dispatch_and_followup_validate_inputs`) | None |
| G10 | Operability | Partial | Infra | P1 | Passed | Reproducible locked builds; CI on PRs and `main`; release gated on 5 native verify jobs; setup via `office setup`/`office doctor`. Missing: `main` not protected (API: "Branch not protected"), so merges do not require CI; release binaries unsigned (no `codesign`, `notarytool` or `signtool` anywhere in `.github`, `packaging`, `scripts`); no crash reporting (see G6); owner implied (single maintainer) | Human: protect `main` requiring the CI checks; Human: obtain Apple Developer ID and Windows code-signing certificates, then Fix: add signing/notarization steps (needs approval: paid service/credentials) |

## Other findings

- P3 maintainability: `cargo fmt --check` fails across the workspace (2,419 hunks). Decision: Defer; either add a `rustfmt.toml` matching the current width or run `cargo fmt` once in a dedicated commit, then enforce it in CI. Trigger: before accepting outside contributions.

## Not inspected

- Rendering on real Windows and Linux desktops (fonts, HiDPI, terminal emulators other than CI runners).
- The Homebrew tap repository contents beyond the formula checksums, and the GitHub release history before 2.1.2.
- `crates/office/src/app/state.rs` and `app/ui.rs` (8,000 lines of UI state) were sampled for confirmation flows, not read in full.

## Fix items (approved 2026-12-26; results under "Phase 2 results")

1. G4: add a `cargo audit` CI job (rustsec advisory DB), failing on reachable advisories.
2. G7: enable `accesskit` on `eframe` in `office-desktop`, measure the size change, and do a keyboard pass.
3. 14: document release rollback in `docs/GUIDE.md`.

## Human steps, in order

1. Repo Settings > Branches: protect `main`, require the CI checks (`ubuntu-latest`, `macos-latest`, `windows-latest`, `package-verify / *`).
2. Repo Settings > Code security: enable Dependabot alerts, secret scanning and push protection.
3. Settings > Secrets: confirm `HOMEBREW_TAP_TOKEN` is a fine-grained token limited to `Rossonerian/homebrew-tap` with contents:write and an expiry; rotate if it is a classic PAT with wider scope.
4. Decide on code signing: Apple Developer ID ($99/year) for codesign + notarization, and a Windows code-signing certificate. Approval is needed before adding either.
5. Add one sentence to the README stating office_mode sends no data off the machine.

## Deferred items and triggers

- 6: PNG pixel-dimension cap, when a crash from a huge imported PNG is reported.
- 13 (Windows): token-authenticated loopback endpoint, when multi-user Windows use is reported or advertised.
- 17: config export command, when users ask to move setups.
- G6: opt-in crash log, when bug reports lack detail.

## Phase 2 results (2026-12-26, uncommitted)

| Fix | Status | Verification | Files |
|---|---|---|---|
| G4 `cargo audit` CI job | Passed | `cargo audit` 0.23.0 (RustSec DB shallow clone, `--no-fetch`): exit 1 before (3 vulnerabilities), exit 0 after the lockfile update; `actionlint` exit 0. The new CI job has not run on GitHub yet | `.github/workflows/ci.yml`, `.cargo/audit.toml`, `Cargo.lock` |
| G7 AccessKit in desktop | Passed (build) | Release build exit 0, +202,480 B; clippy `-D warnings` exit 0 on 3 targets; demo launch still running after 6 s. Screen-reader behavior not exercised | `crates/office-desktop/Cargo.toml`, `Cargo.lock` |
| 14 Rollback docs | Passed (written) | Commands checked against `scripts/install.sh` (`--version`, `v?X.Y.Z`), `scripts/install.ps1` (`-Version`), the README Scoop URL and the `release.yml` tap commit message. Not rehearsed | `docs/GUIDE.md` |

Baseline after Phase 2: `cargo test --workspace --locked` exit 0 (468 passed, 0 failed, same as before); `cargo clippy --workspace --all-targets --locked -- -D warnings` exit 0; `bun test` 10 pass; `actionlint` exit 0. No regressions. `cargo fmt --check` not re-run (pre-existing drift, P3).

For human security review before release: the `serde_json` upgrade (fixes stack overflow on deeply nested JSON reaching `office-hook`) and the two `quick-xml` ignores in `.cargo/audit.toml`.
