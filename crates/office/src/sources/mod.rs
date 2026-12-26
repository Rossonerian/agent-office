//! Workstream A. Background producers of office_core::Event.
use office_core::model::{Alert, AlertLevel};
use office_core::{config::Config, Event, EventKind, SourceKind};
use std::sync::mpsc::Sender;

pub mod agy_guard;
pub mod agy_router;
pub mod agy_swarm;
pub mod claude_transcripts;
pub mod codex_transcripts;
pub mod control;
pub mod hook_socket;
pub mod ollama;
pub mod reports;
pub mod rosso;
pub mod sessions;

/// Start every source on its own thread(s): hook socket listener, Claude transcript tailer, agy router scanner.
/// Must never panic the caller; source failures become Alert events.
pub fn spawn_all(cfg: &Config, tx: Sender<Event>) -> Option<hook_socket::SocketGuard> {
    let guard = match hook_socket::spawn(cfg, tx.clone()) {
        Ok(g) => Some(g),
        Err(e) => {
            source_alert(&tx, SourceKind::ClaudeHook, "hook_socket", format!("hook socket unavailable: {e}"));
            None
        }
    };
    if let Err(e) = claude_transcripts::spawn(cfg, tx.clone()) {
        source_alert(&tx, SourceKind::ClaudeTranscript, "transcripts", format!("transcript tailer failed: {e}"));
    }
    if let Err(e) = agy_router::spawn(cfg, tx.clone()) {
        source_alert(&tx, SourceKind::AgyRouter, "agy_router", format!("agy router scanner failed: {e}"));
    }
    if let Err(e) = rosso::spawn(cfg, tx.clone()) {
        source_alert(&tx, SourceKind::Rosso, "rosso", format!("rosso watcher failed: {e}"));
    }
    if let Err(e) = agy_guard::spawn(cfg, tx.clone()) {
        source_alert(&tx, SourceKind::AgyRouter, "agy_guard", format!("security desk watcher failed: {e}"));
    }
    if let Err(e) = agy_swarm::spawn(cfg, tx.clone()) {
        source_alert(&tx, SourceKind::AgyHook, "agy_swarm", format!("agy swarm watcher failed: {e}"));
    }
    if let Err(e) = sessions::spawn(cfg, tx.clone()) {
        source_alert(&tx, SourceKind::ClaudeHook, "sessions", format!("session metadata watcher failed: {e}"));
    }
    if cfg.codex.enabled {
        if let Err(e) = codex_transcripts::spawn(cfg, tx.clone()) {
            source_alert(&tx, SourceKind::CodexTranscript, "codex", format!("codex tailer failed: {e}"));
        }
    }
    if cfg.ollama.enabled {
        if let Err(e) = ollama::spawn(cfg, tx.clone()) {
            source_alert(&tx, SourceKind::Ollama, "ollama", format!("ollama poller failed: {e}"));
        }
    }
    guard
}

pub(crate) fn source_alert(tx: &Sender<Event>, source: SourceKind, code: &str, message: String) {
    let a = Alert { at_ms: office_core::paths::now_ms(), level: AlertLevel::Warn, agent: None, code: code.into(), message };
    let _ = tx.send(Event::now(source, EventKind::Alert(a)));
}

/// Last path component (for labels like "cc·DICE").
pub(crate) fn basename(p: &str) -> String {
    let t = p.trim_end_matches(['/', '\\']);
    t.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or(t).to_string()
}

/// First `n` chars of a single-line version of `s` (adds "…" when cut).
pub(crate) fn short(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        let mut t: String = one.chars().take(n).collect();
        t.push('…');
        t
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
const OUTPUT_CAPTURE_CAP: usize = 256 * 1024;

#[cfg_attr(not(windows), allow(dead_code))]
fn spawn_bounded_reader<R: std::io::Read + Send + 'static>(
    mut reader: R,
    cap: usize,
) -> std::io::Result<std::sync::mpsc::Receiver<Vec<u8>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("cmd-output-reader".into())
        .spawn(move || {
            let mut retained = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let avail = cap.saturating_sub(retained.len());
                        if avail > 0 {
                            retained.extend_from_slice(&buf[..n.min(avail)]);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = tx.send(retained);
        })?;
    Ok(rx)
}

/// Run `cmd` with piped stdout/stderr, bounded capture (<= 256 KiB), and a wall-clock timeout.
/// Kills and reaps the child if it exceeds `timeout`, returning `None`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn output_with_timeout(
    cmd: &mut std::process::Command,
    timeout: std::time::Duration,
) -> Option<std::process::Output> {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().ok()?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let (Ok(stdout_rx), Ok(stderr_rx)) = (
        spawn_bounded_reader(stdout, OUTPUT_CAPTURE_CAP),
        spawn_bounded_reader(stderr, OUTPUT_CAPTURE_CAP),
    ) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };

    let remaining = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
    let Ok(stdout) = stdout_rx.recv_timeout(remaining) else {
        return None;
    };
    let remaining = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
    let stderr = stderr_rx.recv_timeout(remaining).unwrap_or_default();
    Some(std::process::Output { status, stdout, stderr })
}

#[cfg(all(test, unix))]
mod tests {
    use super::output_with_timeout;
    use std::process::Command;
    use std::time::{Duration, Instant};

    #[test]
    fn output_with_timeout_returns_stdout_for_fast_command() {
        let mut cmd = Command::new("echo");
        cmd.arg("hi");
        let out = output_with_timeout(&mut cmd, Duration::from_secs(2)).expect("echo should succeed");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hi");
    }

    #[test]
    fn output_with_timeout_kills_slow_command_and_returns_none() {
        let mut cmd = Command::new("sleep");
        cmd.arg("5");
        let start = Instant::now();
        let out = output_with_timeout(&mut cmd, Duration::from_millis(200));
        let elapsed = start.elapsed();
        assert!(out.is_none());
        assert!(elapsed < Duration::from_millis(2500), "took too long: {elapsed:?}");
    }
}
