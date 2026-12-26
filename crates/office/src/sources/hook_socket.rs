//! Hook IPC listener for office-hook lines; decodes Claude Code and Antigravity hook payloads into Events.
use super::{basename, reports, short};
use office_core::model::{AgentKind, AgentState, OpenCodeUsageLimits, QuestionPrompt, ReportKind, UsageMeter};
use office_core::{config::Config, paths, Event, EventKind, SourceKind};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
#[cfg(windows)]
use std::net::{SocketAddr, TcpListener, TcpStream};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(unix)]
pub type Listener = UnixListener;
#[cfg(windows)]
pub type Listener = TcpListener;

/// Per-line cap (office-hook caps stdin at 1 MB; leave room for the envelope).
const MAX_LINE: u64 = (1 << 20) + 64 * 1024;
const CONN_WORKERS: usize = 4;
const CONN_QUEUE: usize = 64;
const CONN_DEADLINE: Duration = Duration::from_secs(5);

/// Removes the socket / IPC file (and our pid file) when the office exits cleanly.
pub struct SocketGuard(pub PathBuf);

impl Drop for SocketGuard {
    fn drop(&mut self) {
        let pf = pid_file(&self.0);
        if read_pid(&pf) == Some(std::process::id()) {
            let _ = std::fs::remove_file(&pf);
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// `office.pid` next to the socket: the pid of the office that owns the hook socket.
pub fn pid_file(sock: &Path) -> PathBuf {
    sock.with_file_name("office.pid")
}

fn read_small_regular_file(p: &Path, max_bytes: u64) -> Option<String> {
    let meta = std::fs::symlink_metadata(p).ok()?;
    if !paths::is_regular_non_link(&meta) {
        return None;
    }
    let mut s = String::new();
    std::fs::File::open(p).ok()?.take(max_bytes).read_to_string(&mut s).ok()?;
    Some(s)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_loopback_addr(raw: &str) -> Option<std::net::SocketAddr> {
    let addr: std::net::SocketAddr = raw.trim().parse().ok()?;
    (addr.ip().is_loopback() && addr.port() != 0).then_some(addr)
}

fn read_pid(p: &Path) -> Option<u32> {
    read_small_regular_file(p, 64)?.trim().parse().ok()
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    pid > 1 && unsafe { libc::kill(pid as libc::pid_t, 0) } == 0
}

#[cfg(unix)]
/// True when `pid` is an `office` or `office-desktop` process (never office-hook, never anything else).
fn is_office_process(pid: u32) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().rsplit('/').next().unwrap_or("").to_string())
        .is_some_and(|c| c == "office" || c == "office-desktop")
}

#[cfg(unix)]
/// Pids of `office` processes holding the socket: from the pid file, else from `lsof`
/// (older builds wrote no pid file).
fn socket_holders(sock: &Path) -> Vec<u32> {
    let me = std::process::id();
    let mut pids: Vec<u32> = read_pid(&pid_file(sock)).into_iter().collect();
    if pids.is_empty() {
        if let Ok(o) = std::process::Command::new("/usr/sbin/lsof").arg("-t").arg(sock).output() {
            pids = String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect();
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids.into_iter().filter(|&p| p != me && pid_alive(p) && is_office_process(p)).collect()
}

#[cfg(unix)]
/// The newest office wins: ask older office instances holding the socket to quit (SIGTERM,
/// then SIGKILL after ~1.5 s for orphans that no longer respond). Returns the pids asked.
fn take_over(sock: &Path) -> Vec<u32> {
    let holders = socket_holders(sock);
    for &p in &holders {
        unsafe { libc::kill(p as libc::pid_t, libc::SIGTERM) };
    }
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline && holders.iter().any(|&p| pid_alive(p)) {
        std::thread::sleep(Duration::from_millis(50));
    }
    for &p in &holders {
        if pid_alive(p) && is_office_process(p) {
            unsafe { libc::kill(p as libc::pid_t, libc::SIGKILL) };
        }
    }
    holders
}

#[cfg_attr(not(windows), allow(dead_code))]
fn is_office_tasklist_csv(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let Some(col0) = line.split(',').next() else {
            return false;
        };
        let exe = col0.trim().trim_matches('"').to_ascii_lowercase();
        exe == "office.exe" || exe == "office-desktop.exe"
    })
}

#[cfg(windows)]
fn is_office_process_win(pid: u32) -> bool {
    let filter = format!("PID eq {pid}");
    let mut cmd = std::process::Command::new(paths::win_system32_exe("tasklist.exe"));
    cmd.args(["/FI", &filter, "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null());
    super::output_with_timeout(&mut cmd, Duration::from_secs(2))
        .is_some_and(|o| o.status.success() && is_office_tasklist_csv(&String::from_utf8_lossy(&o.stdout)))
}

#[cfg(windows)]
fn read_loopback_addr(path: &Path) -> Option<SocketAddr> {
    let raw = read_small_regular_file(path, 128)?;
    parse_loopback_addr(&raw)
}

#[cfg(windows)]
fn take_over_windows(path: &Path) {
    let me = std::process::id();
    let Some(pid) = read_pid(&pid_file(path)) else { return };
    if pid <= 1 || pid == me || !is_office_process_win(pid) {
        return;
    }
    if let Ok(mut child) = std::process::Command::new(paths::win_system32_exe("taskkill.exe"))
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        let kill_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) if Instant::now() >= kill_deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            }
        }
    }
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline && is_office_process_win(pid) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn spawn(_cfg: &Config, tx: Sender<Event>) -> anyhow::Result<SocketGuard> {
    let sock = paths::hook_socket();
    let listener = bind(&sock)?;
    std::thread::Builder::new().name("hook-socket".into()).spawn(move || serve(listener, tx))?;
    Ok(SocketGuard(sock))
}

#[cfg(unix)]
/// Bind the socket: create `0700` `runtime_dir()` or verify any custom parent via read-only `is_private_dir`,
/// reject symlinked socket paths, and atomically write `office.pid`.
pub fn bind(path: &Path) -> anyhow::Result<Listener> {
    if let Some(dir) = path.parent() {
        if dir == paths::runtime_dir() {
            paths::ensure_runtime_dir()?;
        } else if !paths::is_private_dir(dir) {
            anyhow::bail!("refusing to bind hook socket in non-private directory: {}", dir.display());
        }
    }
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            anyhow::bail!("refusing to bind over symlinked hook socket: {}", path.display());
        }
        if UnixStream::connect(path).is_ok() {
            // Another office (often an orphan left behind by a closed terminal window) owns the
            // socket, so this one would get no hook events. Take it over.
            take_over(path);
            std::thread::sleep(Duration::from_millis(100));
            if UnixStream::connect(path).is_ok() {
                anyhow::bail!("another office is already listening on {} and did not hand over", path.display());
            }
        }
        let _ = std::fs::remove_file(path);
    }
    let l = UnixListener::bind(path)?;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    if let Err(e) = paths::atomic_write(&pid_file(path), std::process::id().to_string().as_bytes()) {
        let _ = std::fs::remove_file(path);
        return Err(e.into());
    }
    Ok(l)
}

#[cfg(windows)]
/// Bind a loopback TCP listener and write `127.0.0.1:<port>` to `path`.
pub fn bind(path: &Path) -> anyhow::Result<Listener> {
    if let Some(dir) = path.parent() {
        if dir == paths::runtime_dir() {
            paths::ensure_runtime_dir()?;
        } else {
            match std::fs::symlink_metadata(dir) {
                Ok(m) => {
                    if paths::is_reparse_or_symlink(&m) || !m.is_dir() {
                        anyhow::bail!("refusing to bind hook socket in reparse/non-dir parent: {}", dir.display());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::create_dir_all(dir)?;
                    let m = std::fs::symlink_metadata(dir)?;
                    if paths::is_reparse_or_symlink(&m) || !m.is_dir() {
                        anyhow::bail!("refusing to bind hook socket in reparse/non-dir parent: {}", dir.display());
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if !paths::is_regular_non_link(&m) {
            anyhow::bail!("refusing to bind over non-regular or linked hook socket: {}", path.display());
        }
        if let Some(addr) = read_loopback_addr(path) {
            if TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok() {
                take_over_windows(path);
                std::thread::sleep(Duration::from_millis(100));
                if TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok() {
                    anyhow::bail!("another office is already listening on {} ({addr}) and did not hand over", path.display());
                }
            }
        }
        let _ = std::fs::remove_file(path);
    }
    let l = TcpListener::bind("127.0.0.1:0")?;
    let addr = l.local_addr()?;
    let pf = pid_file(path);
    if let Err(e) = paths::atomic_write(path, addr.to_string().as_bytes()) {
        if read_pid(&pf) == Some(std::process::id()) {
            let _ = std::fs::remove_file(&pf);
        }
        return Err(e.into());
    }
    if let Err(e) = paths::atomic_write(&pf, std::process::id().to_string().as_bytes()) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(&pf);
        return Err(e.into());
    }
    Ok(l)
}

trait HookStream: Read + Send + 'static {
    fn set_timeout(&self, dur: Option<Duration>);
}

#[cfg(unix)]
impl HookStream for UnixStream {
    fn set_timeout(&self, dur: Option<Duration>) {
        let _ = self.set_read_timeout(dur);
    }
}

#[cfg(windows)]
impl HookStream for TcpStream {
    fn set_timeout(&self, dur: Option<Duration>) {
        let _ = self.set_read_timeout(dur);
    }
}

fn handle_conn<S: HookStream>(stream: S, tx: &Sender<Event>) -> bool {
    let deadline = Instant::now() + CONN_DEADLINE;
    stream.set_timeout(Some(Duration::from_millis(500)));
    let mut r = BufReader::new(stream.take(MAX_LINE * 4));
    let mut line = String::new();
    loop {
        if Instant::now() >= deadline {
            break;
        }
        line.clear();
        match (&mut r).take(MAX_LINE).read_line(&mut line) {
            Ok(0) => break,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                if !line.is_empty() && Instant::now() < deadline {
                    continue;
                }
                break;
            }
            Err(_) => break,
            Ok(_) => {
                for ev in decode_line(line.trim(), paths::now_ms()) {
                    if tx.send(ev).is_err() {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn spawn_workers<S: HookStream>(tx: Sender<Event>) -> SyncSender<S> {
    let (conn_tx, conn_rx) = mpsc::sync_channel::<S>(CONN_QUEUE);
    let conn_rx: Arc<Mutex<Receiver<S>>> = Arc::new(Mutex::new(conn_rx));
    for i in 0..CONN_WORKERS {
        let rx = conn_rx.clone();
        let tx = tx.clone();
        let _ = std::thread::Builder::new().name(format!("hook-worker-{i}")).spawn(move || loop {
            let stream = {
                let Ok(guard) = rx.lock() else { return };
                guard.recv()
            };
            let Ok(stream) = stream else { return };
            if !handle_conn(stream, &tx) {
                return;
            }
        });
    }
    conn_tx
}

use std::sync::mpsc::SyncSender;

#[cfg(unix)]
pub fn serve(listener: Listener, tx: Sender<Event>) {
    let conn_tx = spawn_workers::<UnixStream>(tx);
    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        if conn_tx.try_send(stream).is_err() {
            // Queue saturated: drop slow extra connection rather than exhausting OS threads.
        }
    }
}

#[cfg(windows)]
pub fn serve(listener: Listener, tx: Sender<Event>) {
    let conn_tx = spawn_workers::<TcpStream>(tx);
    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        if conn_tx.try_send(stream).is_err() {
            // Queue saturated: drop slow extra connection rather than exhausting OS threads.
        }
    }
}

fn s<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_str)).filter(|s| !s.is_empty())
}

/// Short human summary of a tool call: file basename, first 40 chars of a command, pattern, url…
pub fn tool_summary(tool: &str, input: &Value) -> String {
    if matches!(tool, "Grep" | "Glob" | "grep_search" | "find_by_name") {
        let pat = s(input, &["pattern", "Query", "query"]);
        let path = s(input, &["path", "Path", "SearchPath", "DirectoryPath"]);
        match (pat, path) {
            (Some(p), Some(dir)) => return short(&format!("{p} @ {}", basename(dir)), 40),
            (Some(p), None) => return short(p, 40),
            _ => {}
        }
    }
    if matches!(tool, "Agent" | "Task" | "invoke_subagent") {
        let role = s(input, &["subagent_type", "Role"]);
        let desc = s(input, &["description", "prompt"]);
        match (role, desc) {
            (Some(r), Some(d)) => return short(&format!("{r}: {d}"), 40),
            (Some(r), None) => return short(r, 40),
            (None, Some(d)) => return short(d, 40),
            (None, None) => {}
        }
    }
    if matches!(tool, "Bash" | "run_command") {
        if let Some(d) = s(input, &["description"]) {
            return short(d, 40);
        }
        if let Some(c) = s(input, &["command", "CommandLine"]) {
            return short(c, 40);
        }
    }
    if let Some((srv, t)) = tool.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")) {
        return short(&format!("{srv}:{t}"), 40);
    }
    if let Some(p) = s(
        input,
        &["file_path", "notebook_path", "path", "Path", "TargetFile", "AbsolutePath", "DirectoryPath", "SearchPath"],
    ) {
        return short(&basename(p), 40);
    }
    if let Some(c) = s(input, &["command", "CommandLine"]) {
        return short(c, 40);
    }
    if tool == "AskUserQuestion" {
        if let Some(q) = input.get("questions").and_then(|q| q.get(0)).and_then(|q| q.get("question")).and_then(Value::as_str) {
            return short(q, 200);
        }
    }
    if let Some(x) = s(input, &["pattern", "url", "query", "Query", "description", "prompt"]) {
        return short(x, 40);
    }
    String::new()
}

/// Decode one office-hook line into Events (empty on garbage).
pub fn decode_line(line: &str, now: u64) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return vec![] };
    let at = v.get("ts").and_then(Value::as_u64).unwrap_or(now);
    let payload = v.get("payload").cloned().unwrap_or(Value::Null);
    let hook_event = s(&v, &["hook_event"]).map(str::to_string);
    let request_id = s(&v, &["request_id"]).map(str::to_string);
    match s(&v, &["source"]).unwrap_or("claude") {
        "claude" => decode_claude(&payload, hook_event.as_deref(), request_id, at),
        "antigravity" | "agy" | "gemini" => decode_antigravity(&payload, hook_event.as_deref(), request_id, at),
        "opencode" => decode_opencode(&payload, at),
        "codex" => decode_generic("codex", &payload, at),
        other => {
            // Back-compat: unknown sources that send Claude-style payloads keep the Claude decoder.
            if hook_event.is_some() || payload.get("hook_event_name").is_some() {
                decode_claude(&payload, hook_event.as_deref(), request_id, at)
            } else {
                decode_generic(other, &payload, at)
            }
        }
    }
}

/// Generic hook protocol: any tool can report with `{event, session_id, ...}` metadata. Message
/// text and tool arguments are never part of the protocol; strings are clamped.
fn decode_generic(source: &str, p: &Value, at: u64) -> Vec<Event> {
    let Some(session) = s(p, &["session_id"]) else { return vec![] };
    let src = SourceKind::GenericHook;
    let slug = paths::sanitize_id(source);
    let (prefix, sub_prefix, prefix_label, kind_top, kind_sub) = match source {
        "codex" => ("cx".to_string(), "cx-sub".to_string(), "cx".to_string(), AgentKind::Codex, AgentKind::CodexSub),
        "ollama" => ("ol".to_string(), "ol-sub".to_string(), "ol".to_string(), AgentKind::Ollama, AgentKind::Ollama),
        _ => (
            slug.clone(),
            format!("{slug}-sub"),
            slug.chars().take(3).collect::<String>(),
            AgentKind::Other,
            AgentKind::Other,
        ),
    };
    let sess = paths::sanitize_id(session);
    let parent = s(p, &["parent_session_id"]).map(|ps| format!("{prefix}:{}", paths::sanitize_id(ps)));
    let child = parent.is_some();
    let id = if child { format!("{sub_prefix}:{sess}") } else { format!("{prefix}:{sess}") };
    let cwd = s(p, &["cwd"]).map(|c| short(c, 300));
    let model = s(p, &["model"]).map(|m| short(m, 80));
    let role = s(p, &["agent"]).map(|r| short(r, 40));
    let pid = p.get("pid").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
    let label = format!("{prefix_label}·{}", short(&cwd.as_deref().map(basename).unwrap_or_else(|| slug.clone()), 24));
    let mut out = vec![ev(
        at,
        src,
        EventKind::AgentSeen {
            id: id.clone(),
            kind: if child { kind_sub } else { kind_top },
            label: Some(label),
            parent,
            cwd,
            role,
            model: model.clone(),
            slot: None,
            pid,
            resume_id: None,
        },
    )];
    let summary = s(p, &["summary"]).map(|x| short(x, 80));
    let state = |state: AgentState, activity: Option<String>| EventKind::State { id: id.clone(), state, activity };
    match s(p, &["event"]).unwrap_or("") {
        "start" => {
            out.push(ev(
                at,
                src,
                match summary {
                    Some(sm) => state(AgentState::Thinking, Some(sm)),
                    None => state(AgentState::Idle, None),
                },
            ));
        }
        "thinking" => out.push(ev(at, src, state(AgentState::Thinking, summary))),
        "tool_start" => {
            let Some(tool) = s(p, &["tool"]).map(|t| short(t, 60)) else { return out };
            let summary = summary.unwrap_or_else(|| short(&tool, 40));
            out.push(ev(at, src, EventKind::ToolStart { id: id.clone(), tool, summary }));
        }
        "tool_end" => {
            let Some(tool) = s(p, &["tool"]).map(|t| short(t, 60)) else { return out };
            let ok = p.get("ok").and_then(Value::as_bool).unwrap_or(true);
            out.push(ev(at, src, EventKind::ToolEnd { id: id.clone(), tool, ok }));
        }
        "needs_input" => out.push(ev(at, src, state(AgentState::NeedsYou, Some(summary.unwrap_or_else(|| "input needed".into()))))),
        "idle" => out.push(ev(at, src, state(AgentState::Idle, summary))),
        "done" => out.push(ev(at, src, state(AgentState::Done, summary))),
        "error" => out.push(ev(at, src, state(AgentState::Error, Some(summary.unwrap_or_else(|| "failed".into()))))),
        "usage" => {
            let tokens = p.get("tokens").unwrap_or(&Value::Null);
            let n = |k: &str| tokens.get(k).and_then(Value::as_u64).unwrap_or(0);
            out.push(ev(
                at,
                src,
                EventKind::Usage {
                    id: id.clone(),
                    tokens_in: n("input"),
                    tokens_out: n("output"),
                    tokens_cache_read: n("cache_read"),
                    tokens_cache_write: n("cache_write"),
                    cost_usd: p.get("cost_usd").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 0.0),
                    context_pct: None,
                    model,
                },
            ));
        }
        "end" => out.push(ev(at, src, EventKind::Gone { id: id.clone() })),
        _ => {}
    }
    out
}

/// Decode the allowlisted metadata emitted by the OpenCode server plugin. The plugin never
/// forwards message text, tool inputs/results, or error bodies.
fn decode_opencode(p: &Value, at: u64) -> Vec<Event> {
    let p = if p.get("event").is_none() {
        if p.get("source").and_then(Value::as_str) == Some("opencode") {
            let Some(inner) = p.get("payload").filter(|v| v.is_object()) else {
                return vec![];
            };
            inner
        } else {
            return vec![];
        }
    } else {
        p
    };
    if s(p, &["event"]) == Some("opencode.usage.limits") {
        let window = |name: &str| -> Option<UsageMeter> {
            let meter = p.get(name)?;
            let percent = meter.get("percent")?.as_f64()?;
            let resets_at_ms = meter.get("resets_at_ms")?.as_u64()?;
            let limited = meter.get("limited")?.as_bool()?;
            if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
                return None;
            }
            Some(UsageMeter { percent: percent as f32, limited, resets_at_ms })
        };
        let status = match s(p, &["status"]).unwrap_or("") {
            "available" => "available",
            "unavailable" => "unavailable",
            _ => return vec![],
        };
        return vec![ev(
            at,
            SourceKind::OpenCodeHook,
            EventKind::OpenCodeUsage(OpenCodeUsageLimits {
                status: status.into(),
                rolling: window("rolling"),
                weekly: window("weekly"),
                monthly: window("monthly"),
            }),
        )];
    }
    let Some(session_raw) = s(p, &["session_id"]) else { return vec![] };
    let sess = paths::sanitize_id(session_raw);
    if sess.is_empty() {
        return vec![];
    }
    let parent = s(p, &["parent_session_id"])
        .map(paths::sanitize_id)
        .filter(|ps| !ps.is_empty())
        .map(|ps| format!("op:{ps}"));
    let id = if parent.is_some() { format!("op-sub:{sess}") } else { format!("op:{sess}") };
    let agent = s(p, &["agent"]).map(|r| short(r, 40));
    let model = s(p, &["model"]).map(|m| short(m, 80));
    let cwd = s(p, &["cwd"]).map(|c| short(c, 300));
    let child = parent.is_some();
    let kind = if child { AgentKind::OpenCodeSub } else { AgentKind::OpenCode };
    let label = Some(match cwd.as_deref().map(basename) {
        Some(project) => format!("oc·{}", short(&project, 24)),
        None => "oc·session".into(),
    });
    let mut out = vec![ev(
        at,
        SourceKind::OpenCodeHook,
        EventKind::AgentSeen {
            id: id.clone(),
            kind,
            label,
            parent,
            cwd,
            role: agent,
            model: model.clone(),
            slot: None,
            pid: None,
            resume_id: None,
        },
    )];

    let event = s(p, &["event"]).unwrap_or("");
    match event {
        "session.created" => {
            out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id: id.clone(), state: AgentState::Idle, activity: None }));
            if let Some(usage) = opencode_usage(p, &id, at, model) {
                out.push(usage);
            }
        }
        "session.agent.selected" | "session.model.selected" => {}
        "session.execution.started" | "session.step.started" => {
            let activity = (s(p, &["phase"]) == Some("planning")).then(|| "planning".into());
            out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Thinking, activity }));
        }
        "session.execution.succeeded" => {
            out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Done, activity: None }));
        }
        "session.execution.failed" | "session.step.failed" => {
            out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Error, activity: Some("failed".into()) }));
        }
        "session.execution.interrupted" => {
            out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Done, activity: Some("interrupted".into()) }));
        }
        "permission.asked" => {
            out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::NeedsYou, activity: Some("approval pending".into()) }));
        }
        "permission.replied" => {
            out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Thinking, activity: Some("approval resolved".into()) }));
        }
        "session.idle" => {
            out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Idle, activity: None }));
        }
        "session.status" => match s(p, &["status"]).unwrap_or("") {
            "idle" => out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Idle, activity: None })),
            "busy" => out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Thinking, activity: None })),
            "retry" => out.push(ev(at, SourceKind::OpenCodeHook, EventKind::State { id, state: AgentState::Thinking, activity: Some("retrying".into()) })),
            _ => {}
        },
        "session.tool.input.started" => {
            if let Some(tool) = s(p, &["tool_name"]).filter(|s| !s.is_empty()) {
                let tool = short(tool, 60);
                let summary = short(&tool, 40);
                out.push(ev(
                    at,
                    SourceKind::OpenCodeHook,
                    EventKind::ToolStart { id, tool, summary },
                ));
            }
        }
        "session.tool.success" | "session.tool.failed" => {
            if let Some(tool) = s(p, &["tool_name"]).filter(|s| !s.is_empty()) {
                out.push(ev(at, SourceKind::OpenCodeHook, EventKind::ToolEnd {
                    id,
                    tool: short(tool, 60),
                    ok: event == "session.tool.success",
                }));
            }
        }
        "session.usage.updated" => {
            if let Some(usage) = opencode_usage(p, &id, at, model) {
                out.push(usage);
            }
        }
        "session.deleted" => out.push(ev(at, SourceKind::OpenCodeHook, EventKind::Gone { id })),
        _ => return vec![],
    }
    out
}

fn opencode_usage(p: &Value, id: &str, at: u64, model: Option<String>) -> Option<Event> {
    let tokens = p.get("tokens")?;
    let number = |v: Option<&Value>| v.and_then(Value::as_u64).unwrap_or(0);
    let cache = tokens.get("cache");
    Some(ev(
        at,
        SourceKind::OpenCodeHook,
        EventKind::Usage {
            id: id.into(),
            tokens_in: number(tokens.get("input")),
            tokens_out: number(tokens.get("output")),
            tokens_cache_read: number(cache.and_then(|c| c.get("read"))),
            tokens_cache_write: number(cache.and_then(|c| c.get("write"))),
            cost_usd: p.get("cost").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 0.0),
            context_pct: None,
            model,
        },
    ))
}

fn ev(at: u64, source: SourceKind, kind: EventKind) -> Event {
    Event { at_ms: at, source, kind }
}

fn parse_questions(input: &Value) -> Vec<QuestionPrompt> {
    input
        .get("questions")
        .and_then(|q| serde_json::from_value::<Vec<QuestionPrompt>>(q.clone()).ok())
        .unwrap_or_default()
}

fn decode_claude(p: &Value, hook_event: Option<&str>, request_id: Option<String>, at: u64) -> Vec<Event> {
    let Some(session) = s(p, &["session_id"]) else { return vec![] };
    let name = s(p, &["hook_event_name"]).or(hook_event).unwrap_or("");
    let cwd = s(p, &["cwd"]).map(str::to_string);
    let agent_id = s(p, &["agent_id"]);
    let agent_type = s(p, &["agent_type"]).map(str::to_string);
    let src = SourceKind::ClaudeHook;
    let parent_id = format!("cc:{session}");
    let mut out = Vec::new();

    let id = match agent_id {
        Some(aid) => {
            let id = format!("cc-sub:{session}/{aid}");
            out.push(ev(
                at,
                src,
                EventKind::AgentSeen {
                    id: id.clone(),
                    kind: AgentKind::ClaudeSub,
                    label: Some(
                        agent_type
                            .as_deref()
                            .and_then(|t| office_core::rosso::title_for(t, None))
                            .or_else(|| agent_type.clone())
                            .unwrap_or_else(|| "sub".into()),
                    ),
                    parent: Some(parent_id.clone()),
                    cwd: cwd.clone(),
                    role: agent_type.clone(),
                    model: None,
                    slot: None,
                    pid: None,
                    resume_id: None,
                },
            ));
            id
        }
        None => {
            out.push(ev(
                at,
                src,
                EventKind::AgentSeen {
                    id: parent_id.clone(),
                    kind: AgentKind::Claude,
                    label: cwd.as_deref().map(|c| format!("cc·{}", basename(c))),
                    parent: None,
                    cwd: cwd.clone(),
                    role: agent_type.clone(),
                    model: None,
                    slot: None,
                    pid: None,
                    resume_id: Some(session.to_string()),
                },
            ));
            parent_id.clone()
        }
    };
    let tool = s(p, &["tool_name"]).unwrap_or("").to_string();
    let input = p.get("tool_input").cloned().unwrap_or(Value::Null);
    let state = |st: AgentState, act: Option<String>| EventKind::State { id: id.clone(), state: st, activity: act };
    match name {
        "SessionStart" => {}
        "SubagentStart" => {
            out.push(ev(at, src, state(AgentState::Thinking, Some("starting…".into()))));
        }
        "UserPromptSubmit" => {
            let prompt = s(p, &["prompt"]).map(|x| short(x, 40));
            out.push(ev(at, src, state(AgentState::Thinking, prompt)));
        }
        "PreToolUse" => {
            out.push(ev(at, src, EventKind::ToolStart { id: id.clone(), tool: tool.clone(), summary: tool_summary(&tool, &input) }));
            if tool == "AskUserQuestion" {
                if let Some(req_id) = request_id {
                    let questions = parse_questions(&input);
                    out.push(ev(at, src, EventKind::QuestionRequested { id: id.clone(), request_id: req_id, questions }));
                }
            }
        }
        "PostToolUse" => out.push(ev(at, src, EventKind::ToolEnd { id: id.clone(), tool, ok: true })),
        "PostToolUseFailure" => {
            let interrupted = p.get("is_interrupt").and_then(Value::as_bool).unwrap_or(false);
            out.push(ev(at, src, EventKind::ToolEnd { id: id.clone(), tool, ok: interrupted }));
        }
        "Notification" => {
            let ntype = s(p, &["notification_type"]).unwrap_or("");
            let msg = s(p, &["message"]).unwrap_or("").to_string();
            let needs = matches!(ntype, "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input")
                || (ntype.is_empty() && msg.to_ascii_lowercase().contains("permission"));
            if needs {
                out.push(ev(at, src, state(AgentState::NeedsYou, Some(short(&msg, 60)))));
            } else if ntype == "idle_prompt" {
                out.push(ev(at, src, state(AgentState::Idle, Some(String::new()))));
            }
        }
        "PermissionRequest" => {
            let request_id = request_id.unwrap_or_else(|| paths::permission_request_id(p));
            let summary = format!("{tool} {}", tool_summary(&tool, &input)).trim().to_string();
            out.push(ev(at, src, EventKind::PermissionRequested { id: id.clone(), request_id, summary }));
        }
        "OfficePermissionResolved" => {
            if let Some(r) = request_id.or_else(|| s(p, &["request_id"]).map(str::to_string)) {
                out.push(ev(at, src, EventKind::PermissionResolved { id: id.clone(), request_id: r }));
            }
        }
        "OfficeQuestionResolved" => {
            if let Some(r) = request_id.or_else(|| s(p, &["request_id"]).map(str::to_string)) {
                out.push(ev(at, src, EventKind::QuestionResolved { id: id.clone(), request_id: r }));
            }
        }
        "Stop" => {
            out.push(ev(at, src, state(AgentState::Idle, Some(String::new()))));
            // A top-level session finished a turn: its answer goes to you (the boss).
            if agent_id.is_none() {
                let body = s(p, &["last_assistant_message"])
                    .map(str::to_string)
                    .or_else(|| s(p, &["transcript_path"]).and_then(|t| reports::last_report(Path::new(t))));
                if let Some(body) = body.filter(|b| !b.trim().is_empty()) {
                    out.push(ev(at, src, EventKind::Handoff {
                        from: id.clone(),
                        to: None,
                        kind: ReportKind::Result,
                        title: reports::title_of(&body, 60),
                        body,
                        brief: String::new(),
                    }));
                }
            }
        }
        "StopFailure" => out.push(ev(at, src, state(AgentState::Error, s(p, &["error", "message"]).map(|x| short(x, 40))))),
        "SubagentStop" => {
            out.push(ev(at, src, state(AgentState::Done, None)));
            // The subagent's report travels back to the session that briefed it.
            let path = s(p, &["agent_transcript_path"]).map(PathBuf::from).or_else(|| {
                let t = s(p, &["transcript_path"])?;
                Some(reports::subagent_transcript(Path::new(t), agent_id?))
            });
            let body = s(p, &["last_assistant_message"])
                .map(str::to_string)
                .or_else(|| path.as_deref().and_then(reports::last_report))
                .unwrap_or_default();
            let brief = path.as_deref().and_then(reports::first_brief).unwrap_or_default();
            let title = path
                .as_deref()
                .and_then(reports::subagent_description)
                .unwrap_or_else(|| if body.is_empty() { "finished".into() } else { reports::title_of(&body, 60) });
            out.push(ev(at, src, EventKind::Handoff { from: id.clone(), to: Some(parent_id.clone()), kind: ReportKind::Report, title, body, brief }));
        }
        "SessionEnd" => out.push(ev(at, src, EventKind::Gone { id: id.clone() })),
        _ => {}
    }
    out
}

fn cwd_hash6(c: &str) -> u32 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in c.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    (h & 0x00ff_ffff) as u32
}

/// Antigravity CLI hook payloads: protojson camelCase + snake_case variants.
fn decode_antigravity(p: &Value, hook_event: Option<&str>, _request_id: Option<String>, at: u64) -> Vec<Event> {
    let name = hook_event.or_else(|| s(p, &["hook_event_name", "hookEventName", "event"])).unwrap_or("");
    let cwd = s(p, &["cwd", "workspace", "workspaceRoot"])
        .or_else(|| {
            p.get("workspacePaths")
                .and_then(Value::as_array)
                .and_then(|arr| arr.iter().filter_map(Value::as_str).find(|x| !x.is_empty()))
        })
        .map(str::to_string);
    let raw_sid = s(p, &["conversationId", "conversation_id", "sessionId", "session_id"]);
    let sid = raw_sid
        .map(str::to_string)
        .or_else(|| cwd.clone().map(|c| format!("cwd-{}-{:06x}", paths::sanitize_id(&basename(&c)), cwd_hash6(&c))));
    let Some(sid) = sid else { return vec![] };
    let resume_id = raw_sid.map(str::to_string);
    let model = s(p, &["modelName", "model"]).filter(|m| *m != "auto").map(str::to_string);
    let id = format!("ag:{sid}");
    let src = SourceKind::AgyHook;
    let mut out = vec![ev(
        at,
        src,
        EventKind::AgentSeen {
            id: id.clone(),
            kind: AgentKind::Other,
            label: Some(format!("ag·{}", cwd.as_deref().map(basename).unwrap_or_else(|| "agy".into()))),
            parent: None,
            cwd,
            role: None,
            model,
            slot: None,
            pid: p.get("pid").and_then(Value::as_u64).map(|x| x as u32),
            resume_id,
        },
    )];
    let tool_call = p.get("toolCall");
    let tool = tool_call
        .and_then(|tc| s(tc, &["name"]))
        .or_else(|| s(p, &["tool_name", "toolName", "tool"]))
        .unwrap_or("")
        .to_string();
    let input = tool_call
        .and_then(|tc| tc.get("args"))
        .or_else(|| p.get("tool_input"))
        .or_else(|| p.get("toolInput"))
        .or_else(|| p.get("args"))
        .cloned()
        .unwrap_or(Value::Null);
    match name {
        "PreToolUse" | "BeforeTool" => {
            out.push(ev(at, src, EventKind::ToolStart { id: id.clone(), tool: tool.clone(), summary: tool_summary(&tool, &input) }));
        }
        "PostToolUse" | "AfterTool" => {
            let ok = match p.get("error") {
                None | Some(Value::Null) | Some(Value::Bool(false)) => true,
                Some(Value::String(st)) => st.trim().is_empty(),
                _ => false,
            };
            out.push(ev(at, src, EventKind::ToolEnd { id: id.clone(), tool, ok }));
        }
        "UserPromptSubmit" | "PreInvocation" | "BeforeAgent" => {
            let activity = s(p, &["lastUserInput", "prompt"]).map(|x| short(x, 40));
            out.push(ev(at, src, EventKind::State { id: id.clone(), state: AgentState::Thinking, activity }));
        }
        "PostInvocation" => {
            out.push(ev(at, src, EventKind::State { id: id.clone(), state: AgentState::Thinking, activity: None }));
        }
        "Stop" | "AfterAgent" => {
            let err_str = s(p, &["error"]).filter(|e| !e.trim().is_empty());
            let term = s(p, &["terminationReason"]).unwrap_or("");
            if err_str.is_some() || term == "ERROR" {
                let activity = err_str.or((!term.is_empty()).then_some(term)).map(|x| short(x, 40));
                out.push(ev(at, src, EventKind::State { id: id.clone(), state: AgentState::Error, activity }));
            } else {
                out.push(ev(at, src, EventKind::State { id: id.clone(), state: AgentState::Idle, activity: Some(String::new()) }));
            }
            let tp = s(p, &["transcriptPath", "transcript_path"]);
            if let Some(tp_str) = tp {
                if let Some((ti, cr, to, um)) = reports::agy_usage(Path::new(tp_str)) {
                    out.push(ev(
                        at,
                        src,
                        EventKind::Usage {
                            id: id.clone(),
                            tokens_in: ti,
                            tokens_out: to,
                            tokens_cache_read: cr,
                            tokens_cache_write: 0,
                            cost_usd: None,
                            context_pct: None,
                            model: um,
                        },
                    ));
                }
            }
            let body = s(p, &["last_assistant_message", "lastAssistantMessage", "response"])
                .filter(|b| !b.trim().is_empty())
                .map(str::to_string)
                .or_else(|| tp.and_then(|t| reports::last_agy_report(Path::new(t))));
            if let Some(body) = body.filter(|b| !b.trim().is_empty()) {
                out.push(ev(
                    at,
                    src,
                    EventKind::Handoff {
                        from: id.clone(),
                        to: None,
                        kind: ReportKind::Result,
                        title: reports::title_of(&body, 60),
                        body,
                        brief: s(p, &["lastUserInput", "prompt"]).unwrap_or("").to_string(),
                    },
                ));
            }
            out.push(ev(at, src, EventKind::Gone { id }));
        }
        "SessionEnd" => out.push(ev(at, src, EventKind::Gone { id })),
        _ => {}
    }
    out
}

/// Build office-hook once per test binary (avoids parallel cargo build lock contention) and return its path.
#[cfg(test)]
fn office_hook_bin() -> &'static Path {
    static BIN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BIN.get_or_init(|| {
        let out = std::process::Command::new(env!("CARGO"))
            .args(["build", "-q", "-p", "office-hook", "--message-format=json"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo build office-hook");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["target"]["name"] == "office-hook")
            .find_map(|v| v["executable"].as_str().map(PathBuf::from))
            .expect("office-hook executable path")
    })
    .as_path()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn kinds(evs: &[Event]) -> Vec<String> {
        evs.iter().map(|e| format!("{:?}", e.kind).split([' ', '{', '(']).next().unwrap().to_string()).collect()
    }

    #[test]
    fn decodes_pre_tool_use() {
        let line = r#"{"source":"claude","ts":5,"payload":{"session_id":"s1","cwd":"/a/DICE","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"cargo test -p office-core --all-features --verbose please"}}}"#;
        let evs = decode_line(line, 0);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "ToolStart"]);
        match &evs[0].kind {
            EventKind::AgentSeen { id, label, resume_id, .. } => {
                assert_eq!(id, "cc:s1");
                assert_eq!(label.as_deref(), Some("cc·DICE"));
                assert_eq!(resume_id.as_deref(), Some("s1"));
            }
            _ => unreachable!(),
        }
        match &evs[1].kind {
            EventKind::ToolStart { tool, summary, .. } => {
                assert_eq!(tool, "Bash");
                assert!(summary.starts_with("cargo test -p office-core") && summary.ends_with('…'));
            }
            _ => unreachable!(),
        }
        assert_eq!(evs[1].at_ms, 5);
    }

    #[test]
    fn generic_codex_and_sub() {
        let top = r#"{"source":"codex","ts":3,"payload":{"event":"tool_start","session_id":"s1","cwd":"/w/app","tool":"shell","summary":"ls"}}"#;
        let evs = decode_line(top, 0);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "ToolStart"]);
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { id, kind: AgentKind::Codex, label: Some(l), .. }
            if id == "cx:s1" && l == "cx·app"));
        let sub = r#"{"source":"codex","payload":{"event":"start","session_id":"c2","parent_session_id":"s1","agent":"worker"}}"#;
        let evs = decode_line(sub, 0);
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { id, kind: AgentKind::CodexSub, parent: Some(p), role: Some(r), .. }
            if id == "cx-sub:c2" && p == "cx:s1" && r == "worker"));
        assert!(matches!(&evs[1].kind, EventKind::State { state: AgentState::Idle, .. }));
    }

    #[test]
    fn generic_other_source_events() {
        let mk = |body: &str| format!(r#"{{"source":"my tool","payload":{{"session_id":"a/b",{body}}}}}"#);
        let evs = decode_line(&mk(r#""event":"usage","model":"m","tokens":{"input":5,"output":6,"cache_read":7,"cache_write":8},"cost_usd":0.5"#), 0);
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { id, kind: AgentKind::Other, label: Some(l), .. }
            if id == "my_tool:a_b" && l == "my_·my_tool"));
        assert!(matches!(&evs[1].kind, EventKind::Usage { tokens_in: 5, tokens_out: 6, tokens_cache_read: 7, tokens_cache_write: 8, cost_usd: Some(c), .. } if *c == 0.5));
        let evs = decode_line(&mk(r#""event":"tool_end","tool":"x","ok":false"#), 0);
        assert!(matches!(&evs[1].kind, EventKind::ToolEnd { ok: false, .. }));
        for (name, want) in [("needs_input", AgentState::NeedsYou), ("done", AgentState::Done), ("error", AgentState::Error), ("idle", AgentState::Idle), ("thinking", AgentState::Thinking)] {
            let evs = decode_line(&mk(&format!(r#""event":"{name}""#)), 0);
            assert!(matches!(&evs[1].kind, EventKind::State { state, .. } if *state == want), "{name}");
        }
        let evs = decode_line(&mk(r#""event":"end""#), 0);
        assert!(matches!(&evs[1].kind, EventKind::Gone { .. }));
        let evs = decode_line(&mk(r#""event":"start","summary":"planning""#), 0);
        assert!(matches!(&evs[1].kind, EventKind::State { state: AgentState::Thinking, activity: Some(a), .. } if a == "planning"));
    }

    #[test]
    fn generic_requires_session_and_claude_style_unknown_source_back_compat() {
        assert!(decode_line(r#"{"source":"foo","payload":{"event":"start"}}"#, 0).is_empty());
        let evs = decode_line(
            r#"{"source":"foo","payload":{"session_id":"s1","cwd":"/a/DICE","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"ls"}}}"#,
            0,
        );
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { id, .. } if id == "cc:s1"));
    }

    #[test]
    fn decodes_opencode_session_and_child_without_content() {
        let root = r#"{"source":"opencode","ts":11,"payload":{"event":"session.created","session_id":"s-root","cwd":"/work/app","agent":"foreman","model":"ollama/granite4:micro-h"}}"#;
        let child = r#"{"source":"opencode","payload":{"event":"session.created","session_id":"s-child","parent_session_id":"s-root","cwd":"/work/app","agent":"local-coder","model":"ollama/granite4:micro-h"}}"#;
        let root_events = decode_line(root, 0);
        let child_events = decode_line(child, 0);
        assert!(matches!(&root_events[0].kind, EventKind::AgentSeen {
            id, kind: AgentKind::OpenCode, role: Some(role), model: Some(model), ..
        } if id == "op:s-root" && role == "foreman" && model == "ollama/granite4:micro-h"));
        assert!(matches!(&child_events[0].kind, EventKind::AgentSeen {
            id, kind: AgentKind::OpenCodeSub, parent: Some(parent), role: Some(role), ..
        } if id == "op-sub:s-child" && parent == "op:s-root" && role == "local-coder"));
        assert_eq!(root_events[0].at_ms, 11);
    }

    #[test]
    fn opencode_usage_and_tool_events_keep_only_allowlisted_metadata() {
        let usage = r#"{"source":"opencode","payload":{"event":"session.usage.updated","session_id":"s1","tokens":{"input":101,"output":23,"reasoning":2,"cache":{"read":17,"write":9}},"cost":0.004,"model":"amazon-bedrock/nemotron-32k"}}"#;
        let tool = r#"{"source":"opencode","payload":{"event":"session.tool.input.started","session_id":"s1","tool_name":"write","tool_input":{"content":"PRIVATE_SOURCE_SHOULD_NOT_APPEAR"}}}"#;
        let usage_events = decode_line(usage, 1);
        let tool_events = decode_line(tool, 2);
        assert!(matches!(usage_events.last().map(|e| &e.kind), Some(EventKind::Usage {
            id, tokens_in: 101, tokens_out: 23, tokens_cache_read: 17, tokens_cache_write: 9,
            cost_usd: Some(cost), model: Some(model), ..
        }) if id == "op:s1" && (*cost - 0.004).abs() < f64::EPSILON && model == "amazon-bedrock/nemotron-32k"));
        assert!(matches!(&tool_events[0].kind, EventKind::AgentSeen { .. }));
        assert!(matches!(&tool_events[1].kind, EventKind::ToolStart { tool, summary, .. } if tool == "write" && summary == "write"));
        assert!(!format!("{tool_events:?}").contains("PRIVATE_SOURCE_SHOULD_NOT_APPEAR"));
    }

    #[test]
    fn opencode_execution_events_map_to_office_lifecycle() {
        let started = decode_line(r#"{"source":"opencode","payload":{"event":"session.execution.started","session_id":"s1","phase":"planning"}}"#, 1);
        let finished = decode_line(r#"{"source":"opencode","payload":{"event":"session.execution.succeeded","session_id":"s1"}}"#, 2);
        let deleted = decode_line(r#"{"source":"opencode","payload":{"event":"session.deleted","session_id":"s1"}}"#, 3);
        assert!(matches!(started.last().map(|e| &e.kind), Some(EventKind::State { id, state: AgentState::Thinking, activity: Some(activity) }) if id == "op:s1" && activity == "planning"));
        assert!(matches!(finished.last().map(|e| &e.kind), Some(EventKind::State { id, state: AgentState::Done, .. }) if id == "op:s1"));
        assert!(matches!(deleted.last().map(|e| &e.kind), Some(EventKind::Gone { id }) if id == "op:s1"));
        assert!(decode_line(r#"{"source":"opencode","payload":{"event":"session.text.ended","session_id":"s1","text":"do not retain"}}"#, 4).is_empty());
    }

    #[test]
    fn opencode_permission_and_idle_events_map_to_non_actionable_states() {
        let asked = decode_line(r#"{"source":"opencode","payload":{"event":"permission.asked","session_id":"s1"}}"#, 1);
        let replied = decode_line(r#"{"source":"opencode","payload":{"event":"permission.replied","session_id":"s1"}}"#, 2);
        let idle = decode_line(r#"{"source":"opencode","payload":{"event":"session.idle","session_id":"s1"}}"#, 3);
        assert!(matches!(asked.last().map(|e| &e.kind), Some(EventKind::State { id, state: AgentState::NeedsYou, activity: Some(label) }) if id == "op:s1" && label == "approval pending"));
        assert!(matches!(replied.last().map(|e| &e.kind), Some(EventKind::State { id, state: AgentState::Thinking, activity: Some(label) }) if id == "op:s1" && label == "approval resolved"));
        assert!(matches!(idle.last().map(|e| &e.kind), Some(EventKind::State { id, state: AgentState::Idle, .. }) if id == "op:s1"));
    }

    #[test]
    fn opencode_status_events_map_to_live_states_without_error_content() {
        let busy = decode_line(r#"{"source":"opencode","payload":{"event":"session.status","session_id":"s1","status":"busy"}}"#, 1);
        let retry = decode_line(r#"{"source":"opencode","payload":{"event":"session.status","session_id":"s1","status":"retry"}}"#, 2);
        let idle = decode_line(r#"{"source":"opencode","payload":{"event":"session.status","session_id":"s1","status":"idle"}}"#, 3);
        assert!(matches!(busy.last().map(|e| &e.kind), Some(EventKind::State { state: AgentState::Thinking, .. })));
        assert!(matches!(retry.last().map(|e| &e.kind), Some(EventKind::State { state: AgentState::Thinking, activity: Some(activity), .. }) if activity == "retrying"));
        assert!(matches!(idle.last().map(|e| &e.kind), Some(EventKind::State { state: AgentState::Idle, .. })));
    }

    #[test]
    fn opencode_usage_limits_keep_only_three_go_meters() {
        let events = decode_line(
            r#"{"source":"opencode","hook_event":"opencode.usage.limits","payload":{"event":"opencode.usage.limits","status":"available","workspace":"PRIVATE_WORKSPACE","rolling":{"percent":100,"limited":true,"resets_at_ms":1800000000000},"weekly":{"percent":40,"limited":false,"resets_at_ms":1800100000000},"monthly":{"percent":20,"limited":false,"resets_at_ms":1800200000000}}}"#,
            77,
        );
        assert!(matches!(events.as_slice(), [Event { kind: EventKind::OpenCodeUsage(snapshot), .. }]
            if snapshot.status == "available"
                && snapshot.rolling.as_ref().is_some_and(|m| m.percent == 100.0 && m.limited && m.resets_at_ms == 1_800_000_000_000)
                && snapshot.weekly.as_ref().is_some_and(|m| m.percent == 40.0 && !m.limited)
                && snapshot.monthly.as_ref().is_some_and(|m| m.percent == 20.0)));
        assert!(!format!("{events:?}").contains("PRIVATE_WORKSPACE"));
    }

    #[test]
    fn decodes_subagent_and_edit_summary() {
        let line = r#"{"source":"claude","payload":{"session_id":"s1","agent_id":"a9","agent_type":"Explore","hook_event_name":"PreToolUse","tool_name":"Edit","tool_input":{"file_path":"/x/y/main.rs"}}}"#;
        let evs = decode_line(line, 1);
        match &evs[0].kind {
            EventKind::AgentSeen { id, kind, parent, role, .. } => {
                assert_eq!(id, "cc-sub:s1/a9");
                assert_eq!(*kind, AgentKind::ClaudeSub);
                assert_eq!(parent.as_deref(), Some("cc:s1"));
                assert_eq!(role.as_deref(), Some("Explore"));
            }
            _ => unreachable!(),
        }
        assert!(matches!(&evs[1].kind, EventKind::ToolStart { summary, .. } if summary == "main.rs"));
        let stop = r#"{"source":"claude","payload":{"session_id":"s1","agent_id":"a9","hook_event_name":"SubagentStop"}}"#;
        assert_eq!(kinds(&decode_line(stop, 1)), vec!["AgentSeen", "State", "Handoff"]);
    }

    #[test]
    fn decodes_permission_notification_and_end() {
        let n = r#"{"source":"claude","payload":{"session_id":"s","hook_event_name":"Notification","notification_type":"permission_prompt","message":"Claude needs your permission to use Bash"}}"#;
        assert!(matches!(decode_line(n, 0)[1].kind, EventKind::State { state: AgentState::NeedsYou, .. }));
        let pr = r#"{"source":"claude","request_id":"rq","payload":{"session_id":"s","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"rm -rf x"}}}"#;
        assert!(matches!(&decode_line(pr, 0)[1].kind, EventKind::PermissionRequested { request_id, summary, .. } if request_id == "rq" && summary == "Bash rm -rf x"));
        let end = r#"{"source":"claude","payload":{"session_id":"s","hook_event_name":"SessionEnd"}}"#;
        assert!(matches!(decode_line(end, 0)[1].kind, EventKind::Gone { .. }));
        assert!(decode_line("not json", 0).is_empty());
    }

    #[test]
    fn decodes_ask_user_question_and_resolution() {
        let ask = serde_json::json!({
            "source": "claude",
            "ts": 42,
            "request_id": "q-123",
            "payload": {
                "session_id": "s1",
                "hook_event_name": "PreToolUse",
                "tool_name": "AskUserQuestion",
                "tool_input": {
                    "questions": [
                        {
                            "question": "Which database should we use?",
                            "header": "Database",
                            "multiSelect": true,
                            "options": [
                                {"label": "Postgres", "description": "Relational DB"},
                                {"label": "SQLite", "description": "Embedded DB"}
                            ]
                        }
                    ]
                }
            }
        })
        .to_string();
        let evs = decode_line(&ask, 0);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "ToolStart", "QuestionRequested"]);
        match &evs[2].kind {
            EventKind::QuestionRequested { id, request_id, questions } => {
                assert_eq!(id, "cc:s1");
                assert_eq!(request_id, "q-123");
                assert_eq!(questions.len(), 1);
                assert_eq!(questions[0].question, "Which database should we use?");
                assert_eq!(questions[0].header, "Database");
                assert!(questions[0].multi_select);
                assert_eq!(questions[0].options.len(), 2);
                assert_eq!(questions[0].options[0].label, "Postgres");
                assert_eq!(questions[0].options[0].description, "Relational DB");
            }
            k => panic!("expected QuestionRequested, got {k:?}"),
        }

        // Without request_id, PreToolUse AskUserQuestion does not emit QuestionRequested
        let no_req = r#"{"source":"claude","payload":{"session_id":"s1","hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[]}}}"#;
        assert_eq!(kinds(&decode_line(no_req, 0)), vec!["AgentSeen", "ToolStart"]);

        let resolved = r#"{"source":"claude","request_id":"q-123","payload":{"session_id":"s1","hook_event_name":"OfficeQuestionResolved"}}"#;
        let evs = decode_line(resolved, 99);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "QuestionResolved"]);
        assert!(matches!(
            &evs[1].kind,
            EventKind::QuestionResolved { id, request_id } if id == "cc:s1" && request_id == "q-123"
        ));
    }

    #[test]
    fn decodes_antigravity() {
        let l = r#"{"source":"antigravity","hook_event":"PreToolUse","payload":{"cwd":"/p/agent-office","tool_name":"Read","tool_input":{"path":"/p/a.rs"}}}"#;
        let evs = decode_line(l, 0);
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { kind: AgentKind::Other, label: Some(l), .. } if l == "ag·agent-office"));
        assert!(matches!(&evs[1].kind, EventKind::ToolStart { summary, .. } if summary == "a.rs"));
    }

    #[test]
    fn antigravity_stop_and_session_end_retire_separate_agents_on_shared_workspace() {
        let cwd = std::env::temp_dir().to_string_lossy().into_owned();
        let mut reducer = office_core::Reducer::new();
        let route_agent = |at_ms, id: &str, pid: u32| Event {
            at_ms,
            source: SourceKind::AgyRouter,
            kind: EventKind::AgentSeen {
                id: id.into(),
                kind: AgentKind::Agy,
                label: Some("worker".into()),
                parent: None,
                cwd: Some(cwd.clone()),
                role: Some("worker".into()),
                model: Some("gemini".into()),
                slot: Some(1),
                pid: Some(pid),
                resume_id: None,
            },
        };
        reducer.apply(route_agent(1, "agy:42", 42));
        reducer.apply(route_agent(2, "agy:43", 43));
        reducer.apply(Event { at_ms: 2, source: SourceKind::AgyRouter, kind: EventKind::State {
            id: "agy:42".into(),
            state: AgentState::Thinking,
            activity: None,
        }});

        let tool = serde_json::json!({
            "source": "antigravity",
            "hook_event": "PreToolUse",
            "payload": {
                "conversationId": "conv-123",
                "workspacePaths": [cwd.clone()],
                "toolCall": { "name": "Read", "args": { "path": "/work/my-proj/main.rs" } }
            }
        }).to_string();
        for event in decode_line(&tool, 3) {
            reducer.apply(event);
        }
        // Both routed calls share the cwd; the hook has no verified router process id.
        let line = serde_json::json!({
            "source": "antigravity",
            "hook_event": "Stop",
            "payload": { "conversationId": "conv-123", "workspacePaths": [cwd.clone()] }
        }).to_string();
        for event in decode_line(&line, 4) {
            reducer.apply(event);
        }

        let session_end = serde_json::json!({
            "source": "antigravity",
            "hook_event": "SessionEnd",
            "payload": { "conversationId": "conv-456", "workspacePaths": [cwd] }
        }).to_string();
        for event in decode_line(&session_end, 5) {
            reducer.apply(event);
        }

        assert_eq!(reducer.scene().agents.len(), 4);
        assert_eq!(reducer.scene().agents["ag:conv-123"].tool_calls, 1);
        assert_eq!(reducer.scene().agents["ag:conv-123"].state, AgentState::Leaving);
        assert_eq!(reducer.scene().agents["agy:42"].state, AgentState::Thinking);
        assert_eq!(reducer.scene().agents["ag:conv-456"].state, AgentState::Leaving);
        for id in ["agy:42", "agy:43"] {
            reducer.apply(Event { at_ms: 6, source: SourceKind::AgyRouter, kind: EventKind::Gone { id: id.into() } });
        }
        reducer.sweep(6 + office_core::reducer::LEAVE_MS + 1);
        assert!(reducer.scene().agents.is_empty());
    }

    #[test]
    fn decodes_antigravity_camel_case_events() {
        // PreInvocation with conversationId, workspacePaths, lastUserInput, modelName
        let pre_inv = r#"{"source":"antigravity","hook_event":"PreInvocation","payload":{"conversationId":"conv-123","workspacePaths":["/work/my-proj"],"lastUserInput":"fix the login bug","modelName":"gemini-4-neon-high"}}"#;
        let evs = decode_line(pre_inv, 10);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "State"]);
        assert!(matches!(
            &evs[0].kind,
            EventKind::AgentSeen { id, cwd: Some(cwd), label: Some(label), model: Some(model), resume_id: Some(rid), .. }
            if id == "ag:conv-123" && cwd == "/work/my-proj" && label == "ag·my-proj" && model == "gemini-4-neon-high" && rid == "conv-123"
        ));
        assert!(matches!(
            &evs[1].kind,
            EventKind::State { id, state: AgentState::Thinking, activity: Some(act) }
            if id == "ag:conv-123" && act == "fix the login bug"
        ));

        // PreToolUse with toolCall
        let pre_tool = r#"{"source":"antigravity","hook_event":"PreToolUse","payload":{"conversationId":"conv-123","workspacePaths":["/work/my-proj"],"toolCall":{"name":"run_command","args":{"CommandLine":"cargo test"}}}}"#;
        let evs = decode_line(pre_tool, 11);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "ToolStart"]);
        assert!(matches!(
            &evs[1].kind,
            EventKind::ToolStart { id, tool, summary }
            if id == "ag:conv-123" && tool == "run_command" && summary == "cargo test"
        ));

        // PostToolUse: empty string error -> ok: true; non-empty error -> ok: false
        let post_ok = r#"{"source":"antigravity","hook_event":"PostToolUse","payload":{"conversationId":"conv-123","toolCall":{"name":"run_command"},"error":""}}"#;
        let evs = decode_line(post_ok, 12);
        assert!(matches!(&evs[1].kind, EventKind::ToolEnd { tool, ok: true, .. } if tool == "run_command"));

        let post_err = r#"{"source":"antigravity","hook_event":"PostToolUse","payload":{"conversationId":"conv-123","toolCall":{"name":"run_command"},"error":"exit 1"}}"#;
        let evs = decode_line(post_err, 13);
        assert!(matches!(&evs[1].kind, EventKind::ToolEnd { tool, ok: false, .. } if tool == "run_command"));

        // Stop with transcriptPath -> Usage + Boss Inbox Handoff
        let dir = std::env::temp_dir().join(format!("office-ag-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tp = dir.join("transcript.jsonl");
        let t_lines = [
            r###"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","model":"gemini-4-neon-high","input_tokens":100,"cache_read_tokens":500,"output_tokens":40,"content":"## All fixed\nPatched auth."}"###,
        ];
        std::fs::write(&tp, t_lines.join("\n")).unwrap();
        let stop = serde_json::json!({
            "source": "antigravity",
            "hook_event": "Stop",
            "payload": {
                "conversationId": "conv-123",
                "workspacePaths": ["/work/my-proj"],
                "modelName": "auto",
                "lastUserInput": "fix the login bug",
                "transcriptPath": tp.to_string_lossy(),
            }
        })
        .to_string();
        let evs = decode_line(&stop, 14);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "State", "Usage", "Handoff", "Gone"]);
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { model: None, .. }));
        assert!(matches!(&evs[1].kind, EventKind::State { state: AgentState::Idle, .. }));
        let usage = serde_json::to_value(&evs[2].kind).unwrap();
        assert_eq!(usage["Usage"]["cost_usd"], Value::Null);
        assert!(matches!(
            &evs[2].kind,
            EventKind::Usage { id, tokens_in: 100, tokens_out: 40, tokens_cache_read: 500, model: Some(m), .. }
            if id == "ag:conv-123" && m == "gemini-4-neon-high"
        ));
        assert!(matches!(
            &evs[3].kind,
            EventKind::Handoff { from, to: None, kind: ReportKind::Result, title, body, brief }
            if from == "ag:conv-123" && title == "All fixed" && body == "## All fixed\nPatched auth." && brief == "fix the login bug"
        ));

        let after_err = serde_json::json!({
            "source": "antigravity",
            "hook_event": "AfterAgent",
            "payload": {
                "conversationId": "conv-err",
                "workspacePaths": ["/work/my-proj"],
                "terminationReason": "ERROR"
            }
        })
        .to_string();
        let err_evs = decode_line(&after_err, 15);
        assert_eq!(kinds(&err_evs), vec!["AgentSeen", "State", "Gone"]);
        assert!(matches!(&err_evs[1].kind, EventKind::State { state: AgentState::Error, .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Integration: listener on a temp socket <- built office-hook binary <- sample PreToolUse JSON.
    #[test]
    fn office_hook_binary_delivers_event() {
        let bin = office_hook_bin();
        let dir = std::env::temp_dir().join(format!("office-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let sock = dir.join("t.sock");
        let listener = bind(&sock).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || serve(listener, tx));

        // Warm-up exec: the first launch of a freshly built binary on macOS pays a one-off scan cost.
        let _ = Command::new(bin).env("OFFICE_SOCKET", dir.join("none.sock")).stdin(Stdio::null()).output();

        let mut child = Command::new(bin)
            .env("OFFICE_SOCKET", &sock)
            .env("OFFICE_SOURCE", "claude")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let sample = r#"{"session_id":"itest","cwd":"/tmp/proj","hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"/tmp/proj/lib.rs"},"tool_use_id":"toolu_1"}"#;
        child.stdin.take().unwrap().write_all(sample.as_bytes()).unwrap();
        let t0 = std::time::Instant::now();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "office-hook must be silent");
        let max_hook_elapsed = if cfg!(windows) { Duration::from_millis(1500) } else { Duration::from_millis(300) };
        assert!(t0.elapsed() < max_hook_elapsed, "office-hook too slow: {:?}", t0.elapsed());

        let mut got = Vec::new();
        while let Ok(e) = rx.recv_timeout(Duration::from_secs(2)) {
            let done = matches!(e.kind, EventKind::ToolStart { .. });
            got.push(e);
            if done {
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            got.iter().any(|e| matches!(&e.kind, EventKind::ToolStart { id, tool, summary } if id == "cc:itest" && tool == "Read" && summary == "lib.rs")),
            "no ToolStart received: {got:?}"
        );
    }

    #[test]
    fn office_hook_exits_zero_without_listener() {
        let bin = office_hook_bin();
        let missing = std::env::temp_dir().join("nonexistent-office-dir").join("x.sock");
        let mut child = Command::new(bin)
            .env("OFFICE_SOCKET", &missing)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"{}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success() && out.stdout.is_empty());
    }

    #[test]
    fn office_hook_antigravity_exits_silently() {
        let bin = office_hook_bin();
        let missing = std::env::temp_dir().join("nonexistent-office-dir").join("x.sock");
        let mut child = Command::new(bin)
            .env("OFFICE_SOCKET", &missing)
            .env("OFFICE_SOURCE", "antigravity")
            .args(["--hook-event", "Stop"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"{}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert!(out.stdout.is_empty());
        assert!(out.stderr.is_empty());
    }

    #[test]
    fn tool_summary_formats_grep_agent_bash_and_mcp() {
        assert_eq!(
            tool_summary("Grep", &serde_json::json!({"pattern": "foo", "path": "/a/b/src"})),
            "foo @ src"
        );
        assert_eq!(
            tool_summary("Agent", &serde_json::json!({"subagent_type": "Explore", "description": "find routes"})),
            "Explore: find routes"
        );
        assert_eq!(
            tool_summary("Bash", &serde_json::json!({"description": "run tests", "command": "cargo test"})),
            "run tests"
        );
        assert_eq!(
            tool_summary("Bash", &serde_json::json!({"command": "cargo test"})),
            "cargo test"
        );
        assert_eq!(tool_summary("mcp__github__list_issues", &serde_json::json!({})), "github:list_issues");
    }

    #[test]
    fn parse_tasklist_csv_col0() {
        assert!(is_office_tasklist_csv("\"office.exe\",\"1234\",\"Console\",\"1\",\"12,000 K\"\r\n"));
        assert!(is_office_tasklist_csv("\"office-desktop.exe\",\"5678\",\"Console\",\"1\",\"24,000 K\"\r\n"));
        assert!(is_office_tasklist_csv("\"OFFICE.EXE\",\"999\",\"Console\",\"1\",\"10,000 K\""));
        assert!(!is_office_tasklist_csv("\"backoffice.exe\",\"1234\",\"Console\",\"1\",\"12,000 K\"\r\n"));
        assert!(!is_office_tasklist_csv("\"office-hook.exe\",\"1234\",\"Console\",\"1\",\"12,000 K\"\r\n"));
        assert!(!is_office_tasklist_csv("INFO: No tasks are running which match the specified criteria.\r\n"));
        assert!(!is_office_tasklist_csv(""));
    }

    #[test]
    fn decode_opencode_legacy_and_bounds() {
        // Unwrapped OpenCode payload
        let unwrapped = serde_json::json!({
            "source": "opencode",
            "payload": {
                "event": "session.created",
                "session_id": "oc-1",
                "cwd": "/work/myproj"
            }
        })
        .to_string();
        let evs = decode_line(&unwrapped, 10);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "State"]);
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { id, label: Some(lbl), .. } if id == "op:oc-1" && lbl == "oc·myproj"));

        // Single-wrapped legacy OpenCode payload
        let wrapped = serde_json::json!({
            "source": "opencode",
            "payload": {
                "source": "opencode",
                "payload": {
                    "event": "session.created",
                    "session_id": "oc-legacy",
                    "cwd": "/work/legacy"
                }
            }
        })
        .to_string();
        let evs = decode_line(&wrapped, 11);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "State"]);
        assert!(matches!(&evs[0].kind, EventKind::AgentSeen { id, label: Some(lbl), .. } if id == "op:oc-legacy" && lbl == "oc·legacy"));

        // Reject mismatched nested source
        let mismatched = serde_json::json!({
            "source": "opencode",
            "payload": {
                "source": "claude",
                "payload": {
                    "event": "session.created",
                    "session_id": "oc-bad"
                }
            }
        })
        .to_string();
        assert!(decode_line(&mismatched, 12).is_empty());

        // Reject depth > 2 (payload.payload inside payload)
        let overdeep = serde_json::json!({
            "source": "opencode",
            "payload": {
                "source": "opencode",
                "payload": {
                    "source": "opencode",
                    "payload": {
                        "event": "session.created",
                        "session_id": "oc-deep"
                    }
                }
            }
        })
        .to_string();
        assert!(decode_line(&overdeep, 13).is_empty());

        // Sanitize ids and clamp fields
        let long_agent = "a".repeat(80);
        let long_model = "m".repeat(120);
        let long_base = "b".repeat(50);
        let long_cwd = format!("/{}/{}", "dir/".repeat(90), long_base);
        let long_tool = "t".repeat(100);
        let bounded = serde_json::json!({
            "source": "opencode",
            "payload": {
                "event": "session.tool.input.started",
                "session_id": "../s/1",
                "parent_session_id": "p/2",
                "agent": long_agent,
                "model": long_model,
                "cwd": long_cwd,
                "tool_name": long_tool
            }
        })
        .to_string();
        let evs = decode_line(&bounded, 14);
        assert_eq!(kinds(&evs), vec!["AgentSeen", "ToolStart"]);
        match &evs[0].kind {
            EventKind::AgentSeen { id, parent, role, model, cwd, label, .. } => {
                assert_eq!(id, "op-sub:___s_1");
                assert_eq!(parent.as_deref(), Some("op:p_2"));
                assert_eq!(role.as_ref().unwrap().chars().count(), 41);
                assert!(role.as_ref().unwrap().ends_with('…'));
                assert_eq!(model.as_ref().unwrap().chars().count(), 81);
                assert!(model.as_ref().unwrap().ends_with('…'));
                assert_eq!(cwd.as_ref().unwrap().chars().count(), 301);
                assert!(cwd.as_ref().unwrap().ends_with('…'));
                let lbl = label.as_ref().unwrap();
                assert!(lbl.starts_with("oc·"));
                assert!(lbl.chars().count() <= 3 + 25);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        match &evs[1].kind {
            EventKind::ToolStart { id, tool, summary } => {
                assert_eq!(id, "op-sub:___s_1");
                assert_eq!(tool.chars().count(), 61);
                assert!(tool.ends_with('…'));
                assert_eq!(summary.chars().count(), 41);
                assert!(summary.ends_with('…'));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // End-to-end via office-hook binary
        let bin = office_hook_bin();
        let dir = std::env::temp_dir().join(format!("office-opencode-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let sock = dir.join("oc.sock");
        let listener = bind(&sock).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || serve(listener, tx));

        let mut child = Command::new(bin)
            .env("OFFICE_SOCKET", &sock)
            .args(["--source", "opencode", "--hook-event", "session.created"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let sample = r#"{"event":"session.created","session_id":"oc-e2e","cwd":"/tmp/ocproj"}"#;
        child.stdin.take().unwrap().write_all(sample.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());

        let mut got = Vec::new();
        while let Ok(e) = rx.recv_timeout(Duration::from_secs(2)) {
            let done = matches!(e.kind, EventKind::State { .. });
            got.push(e);
            if done {
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            got.iter().any(|e| matches!(&e.kind, EventKind::AgentSeen { id, .. } if id == "op:oc-e2e")),
            "no OpenCode AgentSeen received: {got:?}"
        );
    }

    #[test]
    fn read_small_regular_file_respects_cap_and_rejects_links() {
        let dir = std::env::temp_dir().join(format!("office-hook-read-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("missing.txt");
        assert_eq!(read_small_regular_file(&missing, 64), None);

        let small = dir.join("small.txt");
        std::fs::write(&small, "12345\n").unwrap();
        assert_eq!(read_small_regular_file(&small, 64).as_deref(), Some("12345\n"));

        let over = dir.join("over.txt");
        std::fs::write(&over, "abcdefghij").unwrap();
        assert_eq!(read_small_regular_file(&over, 4).as_deref(), Some("abcd"));

        #[cfg(unix)]
        {
            let link = dir.join("link.txt");
            std::os::unix::fs::symlink(&small, &link).unwrap();
            assert_eq!(read_small_regular_file(&link, 64), None);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_loopback_addr_validates_ip_port_and_syntax() {
        assert_eq!(
            parse_loopback_addr(" 127.0.0.1:4321 \n"),
            Some("127.0.0.1:4321".parse().unwrap())
        );
        assert_eq!(parse_loopback_addr("127.0.0.1:0"), None);
        assert_eq!(parse_loopback_addr("192.168.1.10:4321"), None);
        assert_eq!(parse_loopback_addr("invalid"), None);
    }
}
