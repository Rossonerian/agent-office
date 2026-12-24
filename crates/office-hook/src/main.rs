//! office-hook: called by agent CLIs per hook event. Owned by workstream A. MUST always exit 0 quickly.
//!
//! Reads the hook JSON on stdin (<= 1 MB, 200 ms), sends ONE line
//! `{"source":..,"payload":<raw>,"ts":..[,"hook_event":..][,"request_id":..]}` to the office socket
//! (150 ms budget) and exits 0 silently.
//! Flags: `--hook-event <Name>` (Antigravity hooks don't always name the event in the payload),
//! `--permission` (PermissionRequest: wait up to config.permission_timeout_s for a decision file).
use office_core::paths;
use serde_json::{json, Value};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MAX_STDIN: u64 = 1 << 20;
const TOTAL_BUDGET: Duration = Duration::from_millis(280);
// read_to_end returns as soon as the writer closes stdin, so this only costs time when stdin stays open.
const STDIN_TIMEOUT: Duration = Duration::from_millis(1000);
const SEND_CAP: Duration = Duration::from_millis(120);
const STALE_DECISION_AGE: Duration = Duration::from_secs(3600);

fn main() {
    // Never let a panic produce a non-zero exit or noise.
    std::panic::set_hook(Box::new(|_| {}));
    let _ = std::panic::catch_unwind(run);
    std::process::exit(0);
}

fn read_stdin(timeout: Duration) -> Option<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::stdin().take(MAX_STDIN).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx.recv_timeout(timeout).ok()
}

#[cfg(unix)]
fn connect_and_write(line: &str, timeout: Duration) -> std::io::Result<()> {
    let mut s = UnixStream::connect(paths::hook_socket())?;
    s.set_write_timeout(Some(timeout))?;
    s.write_all(line.as_bytes())?;
    s.write_all(b"\n")?;
    s.flush()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_loopback_endpoint(raw: &str) -> std::io::Result<std::net::SocketAddr> {
    let addr: std::net::SocketAddr = raw
        .trim()
        .parse()
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid hook endpoint"))?;
    if !addr.ip().is_loopback() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "non-loopback endpoint",
        ));
    }
    if addr.port() == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "zero port endpoint",
        ));
    }
    Ok(addr)
}

#[cfg(windows)]
fn connect_and_write(line: &str, timeout: Duration) -> std::io::Result<()> {
    let sock = paths::hook_socket();
    let meta = std::fs::symlink_metadata(&sock)?;
    if !paths::is_regular_non_link(&meta) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "hook endpoint is not a regular non-link file",
        ));
    }
    let mut raw = String::new();
    std::fs::File::open(&sock)?.take(128).read_to_string(&mut raw)?;
    let addr = parse_loopback_endpoint(&raw)?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, timeout)?;
    let _ = s.set_nodelay(true);
    s.set_write_timeout(Some(timeout))?;
    s.write_all(line.as_bytes())?;
    s.write_all(b"\n")?;
    s.flush()?;
    let _ = s.shutdown(std::net::Shutdown::Write);
    Ok(())
}

/// Send one line to the socket with an overall deadline (UnixStream has no connect timeout).
/// Returns true only if the office received it (i.e. the office is running).
fn send_line(line: String, timeout: Duration) -> bool {
    if timeout.is_zero() {
        return false;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let ok = connect_and_write(&line, timeout).is_ok();
        let _ = tx.send(ok);
    });
    rx.recv_timeout(timeout).unwrap_or(false)
}

fn is_ask_user_question(question_flag: bool, hook_event: Option<&str>, payload: &Value) -> bool {
    if question_flag {
        return true;
    }
    let is_pre_tool_use = hook_event == Some("PreToolUse")
        || payload.get("hook_event_name").and_then(|v| v.as_str()) == Some("PreToolUse");
    is_pre_tool_use && payload.get("tool_name").and_then(|v| v.as_str()) == Some("AskUserQuestion")
}

/// Wait for a decision only when the payload identifies a session (and, for permission, a tool).
/// A timed-out/garbled stdin yields a Null payload: nobody could answer, so fall back to Claude's prompt.
fn can_wait_for_decision(payload: &Value, permission: bool) -> bool {
    let nonempty = |k: &str| payload.get(k).and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty());
    nonempty("session_id") && (!permission || nonempty("tool_name"))
}

fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("office-hook {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let permission = args.iter().any(|a| a == "--permission");
    let question_flag = args.iter().any(|a| a == "--question");
    let hook_event = args.iter().position(|a| a == "--hook-event").and_then(|i| args.get(i + 1)).cloned();
    let source_arg = args.iter().position(|a| a == "--source").and_then(|i| args.get(i + 1)).cloned();

    let raw = read_stdin(STDIN_TIMEOUT).unwrap_or_default();
    // The send budget starts after stdin so a slow writer does not drop the event.
    let start = Instant::now();
    let payload: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(_) if raw.is_empty() || raw.len() as u64 >= MAX_STDIN => Value::Null,
        Err(_) => Value::String(String::from_utf8_lossy(&raw).into_owned()),
    };
    let source = source_arg
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("OFFICE_SOURCE").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "claude".into());

    let waitable = can_wait_for_decision(&payload, permission);
    let question = waitable && !permission && is_ask_user_question(question_flag, hook_event.as_deref(), &payload);
    let permission = permission && waitable;

    let mut line = json!({ "source": source, "payload": payload, "ts": paths::now_ms() });
    if let Some(e) = &hook_event {
        line["hook_event"] = json!(e);
    }
    let request_id = (permission || question).then(|| paths::permission_request_id(&payload));
    if let Some(id) = &request_id {
        line["request_id"] = json!(id);
    }
    let remaining = TOTAL_BUDGET.saturating_sub(start.elapsed()).min(SEND_CAP);
    let delivered = send_line(line.to_string(), remaining);

    // Non-permission observer hooks must exit 0 silently: printing `{}` on Antigravity
    // PreToolUse fails closed (missing `decision`), while `{"decision":"allow"}` would bypass prompts.
    let Some(request_id) = request_id else { return };
    // Office not running: never make the user wait; fall through to the normal Claude prompt.
    if !delivered {
        return;
    }

    let cfg = office_core::config::Config::load();
    if question {
        let answers = if cfg.question_timeout_s > 0 {
            wait_json_decision(&request_id, Duration::from_secs(cfg.question_timeout_s))
        } else {
            None
        };
        // Tell the office the question is no longer pending (answered, timed out, or question_timeout_s == 0).
        let mut done = json!({
            "hook_event_name": "OfficeQuestionResolved",
            "request_id": request_id,
            "session_id": payload.get("session_id").cloned().unwrap_or(Value::Null),
        });
        if let Some(a) = payload.get("agent_id") {
            done["agent_id"] = a.clone();
        }
        send_line(json!({ "source": source, "payload": done, "ts": paths::now_ms(), "request_id": request_id }).to_string(), SEND_CAP);

        if let Some(answers) = answers {
            let questions = payload
                .get("tool_input")
                .and_then(|ti| ti.get("questions"))
                .cloned()
                .unwrap_or_else(|| json!([]));
            let out = question_decision_json(questions, answers);
            let mut so = std::io::stdout();
            let _ = writeln!(so, "{out}");
            let _ = so.flush();
        }
        return;
    }

    let timeout_s = cfg.permission_timeout_s;
    let decision = if timeout_s > 0 {
        wait_decision(&request_id, Duration::from_secs(timeout_s))
    } else {
        None
    };
    // Tell the office the request is no longer pending (decided, timed out, or permission_timeout_s == 0).
    let mut done = json!({
        "hook_event_name": "OfficePermissionResolved",
        "request_id": request_id,
        "session_id": payload.get("session_id").cloned().unwrap_or(Value::Null),
    });
    if let Some(a) = payload.get("agent_id") {
        done["agent_id"] = a.clone();
    }
    send_line(json!({ "source": source, "payload": done, "ts": paths::now_ms(), "request_id": request_id }).to_string(), SEND_CAP);

    if let Some(allow) = decision {
        let out = decision_json(allow);
        let mut so = std::io::stdout();
        let _ = writeln!(so, "{out}");
        let _ = so.flush();
    }
}

fn read_regular_decision_file(path: &std::path::Path, max_bytes: u64) -> Option<String> {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| paths::is_regular_non_link(&m)) {
        return None;
    }
    let mut s = String::new();
    std::fs::File::open(path).ok()?.take(max_bytes).read_to_string(&mut s).ok()?;
    Some(s)
}

/// Poll <runtime_dir>/decisions/<id> for "allow"/"deny". None on timeout.
fn wait_decision(request_id: &str, timeout: Duration) -> Option<bool> {
    let dir = paths::decisions_dir();
    let path = dir.join(request_id);
    // Drop any stale decision file left by an earlier aborted run with the same id.
    let _ = std::fs::remove_file(&path);
    let deadline = Instant::now() + timeout;
    let mut res = None;
    while Instant::now() < deadline {
        if let Some(s) = read_regular_decision_file(&path, 64) {
            let s = s.trim().to_ascii_lowercase();
            if s == "allow" || s == "deny" {
                let _ = std::fs::remove_file(&path);
                res = Some(s == "allow");
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    prune_old_decisions(&dir);
    res
}

/// Poll <runtime_dir>/decisions/<id>.json for a JSON answer payload. None on timeout.
fn wait_json_decision(request_id: &str, timeout: Duration) -> Option<Value> {
    let dir = paths::decisions_dir();
    let path = dir.join(format!("{request_id}.json"));
    // Drop any stale decision file left by an earlier aborted run with the same id.
    let _ = std::fs::remove_file(&path);
    let deadline = Instant::now() + timeout;
    let mut res = None;
    while Instant::now() < deadline {
        if let Some(s) = read_regular_decision_file(&path, 65_536) {
            if let Ok(v) = serde_json::from_str::<Value>(&s) {
                let _ = std::fs::remove_file(&path);
                res = Some(v);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    prune_old_decisions(&dir);
    res
}

fn prune_old_decisions(dir: &std::path::Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if let Ok(age) = e.metadata().and_then(|m| m.modified()).and_then(|m| m.elapsed().map_err(std::io::Error::other)) {
            if age > STALE_DECISION_AGE {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// Claude Code PermissionRequest hook output (hookSpecificOutput.decision.behavior).
fn decision_json(allow: bool) -> Value {
    let decision = if allow {
        json!({ "behavior": "allow" })
    } else {
        json!({ "behavior": "deny", "message": "Denied from agent-office" })
    };
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })
}

/// Claude Code PreToolUse hook output for `AskUserQuestion`.
fn question_decision_json(questions: Value, answers: Value) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
            "updatedInput": {
                "questions": questions,
                "answers": answers,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decision_wait_requires_session_and_tool() {
        assert!(!can_wait_for_decision(&Value::Null, true));
        assert!(!can_wait_for_decision(&json!({}), false));
        assert!(!can_wait_for_decision(&json!({ "session_id": "" , "tool_name": "Bash" }), true));
        assert!(!can_wait_for_decision(&json!({ "session_id": "s" }), true));
        assert!(can_wait_for_decision(&json!({ "session_id": "s" }), false));
        assert!(can_wait_for_decision(&json!({ "session_id": "s", "tool_name": "Bash" }), true));
    }

    #[test]
    fn decision_shapes() {
        let a = decision_json(true);
        assert_eq!(a["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(a["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert_eq!(decision_json(false)["hookSpecificOutput"]["decision"]["behavior"], "deny");
    }

    #[test]
    fn question_detection_and_decision_shape() {
        let ask = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "AskUserQuestion",
            "tool_input": { "questions": [{ "question": "Pick one" }] }
        });
        assert!(is_ask_user_question(false, None, &ask));
        assert!(is_ask_user_question(true, None, &json!({})));

        let bash = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash" });
        assert!(!is_ask_user_question(false, None, &bash));
        assert!(!is_ask_user_question(false, Some("PostToolUse"), &json!({ "tool_name": "AskUserQuestion" })));
        assert!(is_ask_user_question(false, Some("PreToolUse"), &json!({ "tool_name": "AskUserQuestion" })));

        let out = question_decision_json(
            json!([{ "question": "Pick one" }]),
            json!({ "Pick one": "Option A" }),
        );
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "allow");
        assert_eq!(out["hookSpecificOutput"]["updatedInput"]["questions"][0]["question"], "Pick one");
        assert_eq!(out["hookSpecificOutput"]["updatedInput"]["answers"]["Pick one"], "Option A");

        let multi = question_decision_json(
            json!([{ "question": "Q1" }, { "question": "Q2" }]),
            json!({ "Q1": "A", "Q2": "B, C" }),
        );
        assert_eq!(multi["hookSpecificOutput"]["updatedInput"]["questions"].as_array().unwrap().len(), 2);
        assert_eq!(multi["hookSpecificOutput"]["updatedInput"]["answers"]["Q2"], "B, C");
    }

    #[test]
    fn parse_loopback_endpoint_validates_loopback_and_port() {
        assert_eq!(
            parse_loopback_endpoint(" 127.0.0.1:8080 \n").unwrap(),
            "127.0.0.1:8080".parse::<std::net::SocketAddr>().unwrap()
        );
        assert_eq!(
            parse_loopback_endpoint("[::1]:8080").unwrap(),
            "[::1]:8080".parse::<std::net::SocketAddr>().unwrap()
        );
        assert_eq!(
            parse_loopback_endpoint("127.0.0.1:0").unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(
            parse_loopback_endpoint("10.0.0.1:8080").unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            parse_loopback_endpoint("not-an-addr").unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn read_regular_decision_file_caps_oversized_and_rejects_symlinks() {
        let dir = std::env::temp_dir().join(format!("office-hook-decision-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("missing");
        assert_eq!(read_regular_decision_file(&missing, 64), None);

        let small = dir.join("small");
        std::fs::write(&small, "allow\n").unwrap();
        assert_eq!(read_regular_decision_file(&small, 64).as_deref(), Some("allow\n"));

        let over = dir.join("over");
        std::fs::write(&over, "abcdefghij").unwrap();
        assert_eq!(read_regular_decision_file(&over, 4).as_deref(), Some("abcd"));

        #[cfg(unix)]
        {
            let link = dir.join("link");
            std::os::unix::fs::symlink(&small, &link).unwrap();
            assert_eq!(read_regular_decision_file(&link, 64), None);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
