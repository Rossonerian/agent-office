//! Read-only tailer of Codex rollout files: `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`.
//!
//! Only metadata is used (session ids, model, tool names, token counts, task start/complete).
//! Message text, reasoning, tool arguments and tool outputs are never read into events.
//! A file seen for the first time is parsed silently and only its final state is emitted.
use super::{basename, short};
use office_core::model::{AgentKind, AgentState};
use office_core::{config::Config, Event, EventKind, SourceKind};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, SystemTime};

const POLL: Duration = Duration::from_secs(1);
const DISCOVER_EVERY_POLLS: u64 = 5;
const WINDOW: Duration = Duration::from_secs(30 * 60);
const IDLE_AFTER: Duration = Duration::from_secs(10 * 60);
const CHUNK: u64 = 8 << 20;
const MAX_CHUNKS_PER_POLL: usize = 4;
const MAX_PARTIAL_LINE: usize = 16 << 20;
const MAX_DEPTH: u32 = 4;

fn ev(kind: EventKind) -> Event {
    Event::now(SourceKind::CodexTranscript, kind)
}

/// Sessions root: `$OFFICE_CODEX_SESSIONS`, else `codex.sessions_dir`, else `~/.codex/sessions`.
pub fn sessions_root(cfg: &Config) -> PathBuf {
    if let Ok(p) = std::env::var("OFFICE_CODEX_SESSIONS") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Some(p) = cfg.codex.sessions_dir.as_deref().filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    dirs::home_dir().unwrap_or_default().join(".codex").join("sessions")
}

pub fn spawn(cfg: &Config, tx: Sender<Event>) -> anyhow::Result<()> {
    let mut t = Tailer::new(cfg.clone(), sessions_root(cfg));
    std::thread::Builder::new().name("codex-transcripts".into()).spawn(move || loop {
        for e in t.poll(SystemTime::now()) {
            if tx.send(e).is_err() {
                return;
            }
        }
        std::thread::sleep(POLL);
    })?;
    Ok(())
}

#[derive(Default, Clone, Copy)]
struct Tokens {
    input: u64,
    cached: u64,
    output: u64,
    ctx_pct: Option<f32>,
}

/// State rebuilt from one rollout file.
struct Session {
    id: String,
    cwd: Option<String>,
    parent: Option<String>,
    role: Option<String>,
    model: Option<String>,
    sub: bool,
    state: AgentState,
    activity: Option<String>,
    pending_tool: Option<String>,
    tokens: Option<Tokens>,
    meta_dirty: bool,
    usage_dirty: bool,
}

fn is_interesting_line(line: &[u8]) -> bool {
    let interesting = [
        &b"session_meta"[..],
        b"turn_context",
        b"task_started",
        b"task_complete",
        b"token_count",
        b"function_call",
        b"custom_tool_call",
    ];
    interesting.iter().any(|k| line.windows(k.len()).any(|w| w == *k))
}

impl Session {
    fn new(id: String) -> Self {
        Session {
            id,
            cwd: None,
            parent: None,
            role: None,
            model: None,
            sub: false,
            state: AgentState::Idle,
            activity: None,
            pending_tool: None,
            tokens: None,
            meta_dirty: true,
            usage_dirty: false,
        }
    }

    fn agent_id(&self) -> String {
        format!("cx:{}", self.id)
    }

    fn seen(&self) -> EventKind {
        EventKind::AgentSeen {
            id: self.agent_id(),
            kind: if self.sub { AgentKind::CodexSub } else { AgentKind::Codex },
            label: Some(format!("cx·{}", self.cwd.as_deref().map(basename).unwrap_or_else(|| "codex".into()))),
            parent: self.parent.clone(),
            cwd: self.cwd.clone(),
            role: self.role.clone(),
            model: self.model.clone(),
            slot: None,
            pid: None,
            resume_id: Some(self.id.clone()),
        }
    }

    fn usage(&self, cfg: &Config) -> Option<EventKind> {
        let t = self.tokens?;
        let fresh = t.input.saturating_sub(t.cached);
        let cost = self
            .model
            .as_deref()
            .filter(|m| cfg.price_for(m).is_some())
            .map(|m| cfg.cost_usd(m, fresh, t.output, 0, t.cached));
        Some(EventKind::Usage {
            id: self.agent_id(),
            tokens_in: fresh,
            tokens_out: t.output,
            tokens_cache_read: t.cached,
            tokens_cache_write: 0,
            cost_usd: cost,
            context_pct: t.ctx_pct,
            model: self.model.clone(),
        })
    }

    /// Fold one JSONL line into the session; returns the events this line implies.
    fn apply(&mut self, line: &[u8]) -> Vec<EventKind> {
        let mut out = Vec::new();
        if !is_interesting_line(line) {
            return out;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else { return out };
        let Some(p) = v.get("payload") else { return out };
        let id = self.agent_id();
        let ptype = p.get("type").and_then(Value::as_str).unwrap_or("");
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "session_meta" => {
                if let Some(sid) = p.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    self.id = sid.to_string();
                }
                if let Some(c) = p.get("cwd").and_then(Value::as_str) {
                    self.cwd = Some(short(c, 300));
                }
                if let Some(tp) = p.get("source").and_then(|s| s.get("subagent")).and_then(|s| s.get("thread_spawn")) {
                    self.sub = true;
                    self.parent = tp.get("parent_thread_id").and_then(Value::as_str).map(|x| format!("cx:{x}"));
                    self.role = tp
                        .get("agent_nickname")
                        .and_then(Value::as_str)
                        .or_else(|| tp.get("agent_role").and_then(Value::as_str))
                        .map(|r| short(r, 40));
                }
                self.meta_dirty = true;
            }
            "turn_context" => {
                if let Some(m) = p.get("model").and_then(Value::as_str).filter(|m| !m.is_empty()) {
                    self.model = Some(short(m, 80));
                }
                if let Some(c) = p.get("cwd").and_then(Value::as_str) {
                    self.cwd = Some(short(c, 300));
                }
                self.meta_dirty = true;
            }
            "event_msg" => match ptype {
                "task_started" => {
                    self.set_state(AgentState::Thinking, None, &mut out);
                    self.pending_tool = None;
                }
                "task_complete" => {
                    self.pending_tool = None;
                    let failed = p.get("error").is_some_and(|e| !e.is_null());
                    if failed {
                        self.set_state(AgentState::Error, Some("failed".into()), &mut out);
                    } else {
                        self.set_state(AgentState::Done, None, &mut out);
                    }
                }
                "token_count" => {
                    if let Some(info) = p.get("info").filter(|i| i.is_object()) {
                        let n = |o: &Value, k: &str| o.get(k).and_then(Value::as_u64).unwrap_or(0);
                        if let Some(total) = info.get("total_token_usage") {
                            let window = info.get("model_context_window").and_then(Value::as_u64).filter(|w| *w > 0);
                            let last = info.get("last_token_usage").and_then(|l| l.get("input_tokens")).and_then(Value::as_u64);
                            let ctx_pct = window.map(|w| ((last.unwrap_or_else(|| n(total, "input_tokens")) as f64 / w as f64) * 100.0).min(100.0) as f32);
                            self.tokens = Some(Tokens {
                                input: n(total, "input_tokens"),
                                cached: n(total, "cached_input_tokens"),
                                output: n(total, "output_tokens"),
                                ctx_pct,
                            });
                            self.usage_dirty = true;
                        }
                    }
                }
                _ => {}
            },
            "response_item" => match ptype {
                "function_call" | "custom_tool_call" => {
                    let name = p.get("name").and_then(Value::as_str).unwrap_or("tool");
                    let name = short(name, 60);
                    self.pending_tool = Some(name.clone());
                    if name == "request_user_input" || name == "request_user_input_async" {
                        self.set_state(AgentState::NeedsYou, Some("question pending".into()), &mut out);
                    } else {
                        self.state = AgentState::Running;
                        self.activity = None;
                        out.push(EventKind::ToolStart { id, tool: name.clone(), summary: short(&name, 40) });
                    }
                }
                "function_call_output" | "custom_tool_call_output" => {
                    let tool = self.pending_tool.take().unwrap_or_else(|| "tool".into());
                    if self.state == AgentState::NeedsYou {
                        self.set_state(AgentState::Thinking, None, &mut out);
                    } else {
                        out.push(EventKind::ToolEnd { id, tool, ok: true });
                    }
                }
                _ => {}
            },
            _ => {}
        }
        out
    }

    fn set_state(&mut self, state: AgentState, activity: Option<String>, out: &mut Vec<EventKind>) {
        self.state = state;
        self.activity = activity.clone();
        out.push(EventKind::State { id: self.agent_id(), state, activity });
    }
}

struct FileState {
    offset: u64,
    partial: Vec<u8>,
    session: Session,
    announced_id: Option<String>,
    idled: bool,
    priming: bool,
}

pub struct Tailer {
    cfg: Config,
    root: PathBuf,
    files: HashMap<PathBuf, FileState>,
    poll_count: u64,
    chunk: u64,
}

impl Tailer {
    pub fn new(cfg: Config, root: PathBuf) -> Self {
        Tailer { cfg, root, files: HashMap::new(), poll_count: 0, chunk: CHUNK }
    }

    pub fn poll(&mut self, now: SystemTime) -> Vec<Event> {
        let mut out = Vec::new();
        let mut found: Vec<(PathBuf, SystemTime)> = Vec::new();
        let full_scan = self.poll_count.is_multiple_of(DISCOVER_EVERY_POLLS);
        self.poll_count = self.poll_count.wrapping_add(1);
        if full_scan {
            collect(&self.root, 0, &mut found);
        } else {
            let tracked: Vec<PathBuf> = self.files.keys().cloned().collect();
            for p in tracked {
                match std::fs::metadata(&p) {
                    Ok(m) => {
                        if let Ok(mt) = m.modified() {
                            found.push((p, mt));
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => found.push((p, SystemTime::UNIX_EPOCH)),
                    Err(_) => {}
                }
            }
        }
        for (path, mtime) in found {
            let age = now.duration_since(mtime).unwrap_or_default();
            if age > WINDOW {
                if let Some(st) = self.files.remove(&path) {
                    if st.announced_id.is_some() {
                        out.push(ev(EventKind::Gone { id: st.session.agent_id() }));
                    }
                }
                continue;
            }
            if !self.files.contains_key(&path) {
                let id = id_from_filename(&path);
                self.files.insert(
                    path.clone(),
                    FileState {
                        offset: 0,
                        partial: Vec::new(),
                        session: Session::new(id),
                        announced_id: None,
                        idled: false,
                        priming: true,
                    },
                );
            }
            let (evs, eof) = self.read_new(&path);
            let Some(st) = self.files.get_mut(&path) else { continue };
            if st.priming {
                if !eof {
                    continue;
                }
                st.priming = false;
                st.idled = false;
                // Final state only: no history replay.
                st.session.meta_dirty = true;
                out.push(ev(st.session.seen()));
                st.announced_id = Some(st.session.agent_id());
                st.session.meta_dirty = false;
                out.push(ev(EventKind::State { id: st.session.agent_id(), state: st.session.state, activity: st.session.activity.clone() }));
                if let (Some(tool), AgentState::Running) = (&st.session.pending_tool, st.session.state) {
                    out.push(ev(EventKind::ToolStart { id: st.session.agent_id(), tool: tool.clone(), summary: short(tool, 40) }));
                }
                if let Some(u) = st.session.usage(&self.cfg) {
                    out.push(ev(u));
                }
                st.session.usage_dirty = false;
            } else {
                let grew = !evs.is_empty() || st.session.meta_dirty || st.session.usage_dirty;
                if grew {
                    st.idled = false;
                }
                if st.session.meta_dirty {
                    st.session.meta_dirty = false;
                    out.push(ev(st.session.seen()));
                    st.announced_id = Some(st.session.agent_id());
                }
                out.extend(evs.into_iter().map(ev));
                if st.session.usage_dirty {
                    st.session.usage_dirty = false;
                    if let Some(u) = st.session.usage(&self.cfg) {
                        out.push(ev(u));
                    }
                }
            }
            if age > IDLE_AFTER && !st.idled && !matches!(st.session.state, AgentState::Done | AgentState::Idle) {
                st.idled = true;
                st.session.state = AgentState::Idle;
                st.session.activity = None;
                out.push(ev(EventKind::State { id: st.session.agent_id(), state: AgentState::Idle, activity: None }));
            }
        }
        out
    }

    /// Read bytes appended since the last offset and fold complete lines into the session.
    /// Returns `(events, eof)` where `eof` is true when all bytes up to `len` have been consumed.
    fn read_new(&mut self, path: &Path) -> (Vec<EventKind>, bool) {
        let mut evs = Vec::new();
        let Some(st) = self.files.get_mut(path) else { return (evs, false) };
        let Ok(mut f) = std::fs::File::open(path) else { return (evs, false) };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < st.offset {
            st.offset = 0;
            st.partial.clear();
        }
        if len == st.offset {
            return (evs, true);
        }
        if f.seek(SeekFrom::Start(st.offset)).is_err() {
            return (evs, false);
        }
        let chunk = self.chunk.max(1);
        let mut buf = Vec::with_capacity(chunk.min(64 * 1024) as usize);
        let mut eof = false;
        for _ in 0..MAX_CHUNKS_PER_POLL {
            buf.clear();
            let n = (&mut f).take(chunk).read_to_end(&mut buf).unwrap_or(0) as u64;
            if n == 0 {
                eof = true;
                break;
            }
            st.offset += n;
            st.partial.extend_from_slice(&buf);
            if let Some(nl) = st.partial.iter().rposition(|b| *b == b'\n') {
                let complete: Vec<u8> = st.partial.drain(..=nl).collect();
                for line in complete.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                    if is_interesting_line(line) {
                        evs.extend(st.session.apply(line));
                    }
                }
            } else if st.partial.len() > MAX_PARTIAL_LINE {
                st.partial.clear();
            }
            if st.offset >= len || n < chunk {
                eof = true;
                break;
            }
        }
        (evs, eof)
    }
}

/// `rollout-2025-01-02T03-04-05-<uuid>.jsonl` -> `<uuid>` (last 36 chars), else the stem.
fn id_from_filename(p: &Path) -> String {
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("session");
    if stem.len() > 36 && stem.is_char_boundary(stem.len() - 36) {
        stem[stem.len() - 36..].to_string()
    } else {
        stem.to_string()
    }
}

fn collect(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, SystemTime)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if depth < MAX_DEPTH {
                collect(&p, depth + 1, out);
            }
        } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl")
            && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rollout-"))
        {
            if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                out.push((p, m));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("office-codex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("2026/01/02")).unwrap();
        d
    }

    fn append(p: &Path, lines: &[&str]) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }

    const META: &str = r#"{"type":"session_meta","payload":{"id":"sess-1","cwd":"/w/app","cli_version":"1","originator":"x","source":"cli"}}"#;
    const CTX: &str = r#"{"type":"turn_context","payload":{"model":"gpt-5","cwd":"/w/app"}}"#;
    const START: &str = r#"{"type":"event_msg","payload":{"type":"task_started"}}"#;
    const TOK: &str = r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"output_tokens":50,"reasoning_output_tokens":10},"last_token_usage":{"input_tokens":1000},"model_context_window":10000}}}"#;
    const CALL: &str = r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"cmd\":\"SECRET\"}"}}"#;
    const OUT: &str = r#"{"type":"response_item","payload":{"type":"function_call_output","output":"SECRET"}}"#;
    const DONE: &str = r#"{"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"SECRET"}}"#;

    fn kinds(evs: &[Event]) -> Vec<&'static str> {
        evs.iter()
            .map(|e| match &e.kind {
                EventKind::AgentSeen { .. } => "seen",
                EventKind::State { .. } => "state",
                EventKind::ToolStart { .. } => "tool_start",
                EventKind::ToolEnd { .. } => "tool_end",
                EventKind::Usage { .. } => "usage",
                EventKind::Gone { .. } => "gone",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn first_sight_emits_final_state_only_then_tails() {
        let root = tmp("tail");
        let f = root.join("2026/01/02/rollout-2026-01-02T00-00-00-aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.jsonl");
        append(&f, &[META, CTX, START, CALL, OUT, TOK, CALL, OUT, DONE]);
        let mut t = Tailer::new(Config::default(), root.clone());
        let evs = t.poll(SystemTime::now());
        assert_eq!(kinds(&evs), vec!["seen", "state", "usage"]);
        match &evs[0].kind {
            EventKind::AgentSeen { id, kind, label, model, resume_id, .. } => {
                assert_eq!(id, "cx:sess-1");
                assert_eq!(*kind, AgentKind::Codex);
                assert_eq!(label.as_deref(), Some("cx·app"));
                assert_eq!(model.as_deref(), Some("gpt-5"));
                assert_eq!(resume_id.as_deref(), Some("sess-1"));
            }
            _ => unreachable!(),
        }
        assert!(matches!(&evs[1].kind, EventKind::State { state: AgentState::Done, .. }));
        match &evs[2].kind {
            EventKind::Usage { tokens_in, tokens_out, tokens_cache_read, context_pct, .. } => {
                assert_eq!((*tokens_in, *tokens_out, *tokens_cache_read), (600, 50, 400));
                assert_eq!(context_pct.map(|p| p.round() as i32), Some(10));
            }
            _ => unreachable!(),
        }
        // No new bytes: nothing to say.
        assert!(t.poll(SystemTime::now()).is_empty());
        // Live append.
        append(&f, &[START, CALL, OUT]);
        let evs = t.poll(SystemTime::now());
        assert_eq!(kinds(&evs), vec!["state", "tool_start", "tool_end"]);
        let dump = format!("{evs:?}");
        assert!(!dump.contains("SECRET"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn subagent_meta_and_question_pending() {
        let root = tmp("sub");
        let f = root.join("2026/01/02/rollout-x-sub.jsonl");
        let meta = r#"{"type":"session_meta","payload":{"id":"child","cwd":"/w/app","source":{"subagent":{"thread_spawn":{"parent_thread_id":"par","agent_nickname":"Nova","agent_role":"explorer"}}}}}"#;
        let ask = r#"{"type":"response_item","payload":{"type":"function_call","name":"request_user_input","arguments":"{}"}}"#;
        append(&f, &[meta, START, ask]);
        let mut t = Tailer::new(Config::default(), root.clone());
        let evs = t.poll(SystemTime::now());
        match &evs[0].kind {
            EventKind::AgentSeen { id, kind, parent, role, .. } => {
                assert_eq!(id, "cx:child");
                assert_eq!(*kind, AgentKind::CodexSub);
                assert_eq!(parent.as_deref(), Some("cx:par"));
                assert_eq!(role.as_deref(), Some("Nova"));
            }
            _ => unreachable!(),
        }
        assert!(matches!(&evs[1].kind, EventKind::State { state: AgentState::NeedsYou, activity: Some(a), .. } if a == "question pending"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn error_idle_and_gone() {
        let root = tmp("life");
        let f = root.join("2026/01/02/rollout-y.jsonl");
        let fail = r#"{"type":"event_msg","payload":{"type":"task_complete","error":{"message":"x"}}}"#;
        append(&f, &[META, START, fail]);
        let mut t = Tailer::new(Config::default(), root.clone());
        let evs = t.poll(SystemTime::now());
        assert!(matches!(&evs[1].kind, EventKind::State { state: AgentState::Error, .. }));
        let _ = std::fs::remove_dir_all(&root);

        let root = tmp("life2");
        let f = root.join("2026/01/02/rollout-z.jsonl");
        append(&f, &[META, START]);
        let mut t = Tailer::new(Config::default(), root.clone());
        let _ = t.poll(SystemTime::now());
        // 11 minutes later with no writes: Idle once.
        let later = SystemTime::now() + Duration::from_secs(11 * 60);
        let evs = t.poll(later);
        assert_eq!(kinds(&evs), vec!["state"]);
        assert!(matches!(&evs[0].kind, EventKind::State { state: AgentState::Idle, .. }));
        assert!(t.poll(later).is_empty());
        // 31 minutes: Gone (poll_count forces a metadata pass on tracked files).
        let gone = SystemTime::now() + Duration::from_secs(31 * 60);
        let evs = t.poll(gone);
        assert_eq!(kinds(&evs), vec!["gone"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn root_env_and_config_override() {
        let mut cfg = Config::default();
        cfg.codex.sessions_dir = Some("/cfg/dir".into());
        if std::env::var("OFFICE_CODEX_SESSIONS").is_err() {
            assert_eq!(sessions_root(&cfg), PathBuf::from("/cfg/dir"));
        }
        assert_eq!(id_from_filename(Path::new("rollout-2026-01-02T00-00-00-aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.jsonl")), "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
    }

    #[test]
    fn multi_poll_priming_suppresses_history_until_eof() {
        let root = tmp("priming");
        let f = root.join("2026/01/02/rollout-2026-01-02T00-00-00-aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.jsonl");
        append(&f, &[META, CTX, START, CALL, OUT, CALL, OUT, TOK, DONE]);

        let mut t = Tailer::new(Config::default(), root.clone());
        t.chunk = 128; // 4 * 128 = 512 bytes per poll -> requires multiple polls to reach EOF

        // Poll 1 & 2: still priming -> no events emitted
        let evs1 = t.poll(SystemTime::now());
        assert!(evs1.is_empty(), "expected no events while priming, got {evs1:?}");
        assert!(t.files[&f].priming);

        // Drain remaining polls until EOF
        let mut final_evs = Vec::new();
        for _ in 0..10 {
            let evs = t.poll(SystemTime::now());
            if !evs.is_empty() {
                final_evs = evs;
                break;
            }
        }
        assert!(!t.files[&f].priming);
        assert_eq!(kinds(&final_evs), vec!["seen", "state", "usage"]);
        assert!(matches!(&final_evs[1].kind, EventKind::State { state: AgentState::Done, .. }));

        // Subsequent poll with no new bytes is silent
        assert!(t.poll(SystemTime::now()).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
