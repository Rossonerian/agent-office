//! agy-route watcher: `ps` scan of live routers (1 s), slot/worker lock files, dry-run capacity (5 s),
//! and the audit log tail (~/.claude/run/agy-route.log.jsonl) for failed calls.
use super::basename;
#[cfg(unix)]
use office_core::model::{AgentKind, AgentState, QueueTicket};
use office_core::model::{Alert, AlertLevel, CreditsStatus, FailureInfo, ReportKind, RouterExtra, RouterStatus};
#[cfg(unix)]
use office_core::AgentId;
use office_core::{config::Config, paths, Event, EventKind, SourceKind};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SCAN_EVERY: Duration = Duration::from_secs(1);
const DRY_RUN_EVERY: Duration = Duration::from_secs(5);
const DRY_RUN_TIMEOUT: Duration = Duration::from_secs(4);

/// One `ps -axo pid=,ppid=,rss=,command=` row.
#[derive(Debug, Clone)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub rss_kb: u64,
    pub cmd: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RouterProc {
    pub pid: u32,
    pub role: String,
    /// `--domain` for manager calls (frontend, backend, …).
    pub domain: Option<String>,
    pub cwd: Option<String>,
    pub rss_mb: u32,
    /// `--rosso-job <job>`: the ROSSO job this call works for.
    pub rosso_job: Option<String>,
    /// `--as "<title>"`: the ROSSO office title this call plays.
    pub rosso_as: Option<String>,
}

/// Shared between the scan and audit threads.
#[derive(Default)]
struct Shared {
    /// role -> model as last seen in the audit log.
    models: HashMap<String, String>,
    /// routers without a slot (queued).
    queued: u32,
    /// (role, cwd) -> agent id of live/recent routers, to attribute audit alerts.
    recent: HashMap<(String, String), String>,
    /// role -> model from `--status` ROLE_MODELS.
    role_models: HashMap<String, String>,
    /// Last orphan count alerted on.
    orphans_alerted: u32,
    /// Recent quota exhaustion state from agy-route.log.jsonl.
    quota_exhausted: bool,
    quota_note: Option<String>,
    reset_hint: Option<String>,
}

pub fn spawn(cfg: &Config, tx: Sender<Event>) -> anyhow::Result<()> {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let run_dir = paths::agy_run_dir();

    #[cfg(unix)]
    {
        let (cfg, tx, shared, run_dir) = (cfg.clone(), tx.clone(), shared.clone(), run_dir.clone());
        std::thread::Builder::new().name("agy-scan".into()).spawn(move || scan_loop(cfg, tx, shared, run_dir))?;
    }
    {
        let (cfg_c, route, tx, shared) = (cfg.clone(), cfg.agy_route.clone(), tx.clone(), shared.clone());
        let projects_dir = paths::claude_dir().join("projects");
        std::thread::Builder::new().name("agy-dry-run".into()).spawn(move || {
            let mut cost_cache = TranscriptCostCache::default();
            loop {
                if Path::new(&route).exists() {
                    if let Some(text) = run_dry(&route) {
                        let mut st = parse_dry_run(&text);
                        let scan_queued = shared.lock().map(|s| s.queued).unwrap_or(0);
                        st.queued = st.queued.max(scan_queued);
                        let extra = parse_router_extra(&text);
                        let mut evs = vec![EventKind::Router(st)];
                        if let Ok(mut sh) = shared.lock() {
                            sh.role_models = extra.role_models.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                            if let Some(a) = orphan_alert(extra.orphans, sh.orphans_alerted, paths::now_ms()) {
                                evs.push(EventKind::Alert(a));
                            }
                            sh.orphans_alerted = extra.orphans;
                        }
                        evs.push(EventKind::RouterExtra(extra));
                        for k in evs {
                            if tx.send(Event::now(SourceKind::AgyRouter, k)).is_err() {
                                return;
                            }
                        }
                    }
                }
                let credits = build_credits_status(&cfg_c, &projects_dir, &shared, &mut cost_cache);
                if tx.send(Event::now(SourceKind::AgyRouter, EventKind::Credits(credits))).is_err() {
                    return;
                }
                std::thread::sleep(DRY_RUN_EVERY);
            }
        })?;
    }
    {
        let log = run_dir.join("agy-route.log.jsonl");
        std::thread::Builder::new().name("agy-audit".into()).spawn(move || audit_loop(log, tx, shared))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- ps scan

pub fn parse_ps(text: &str) -> Vec<Proc> {
    text.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let rss_kb = it.next()?.parse().ok()?;
            let cmd = it.collect::<Vec<_>>().join(" ");
            Some(Proc { pid, ppid, rss_kb, cmd })
        })
        .collect()
}

fn flag(cmd: &str, name: &str) -> Option<String> {
    let mut it = cmd.split_whitespace().peekable();
    while let Some(t) = it.next() {
        if t == name {
            if name == "--cwd" || name == "--as" {
                let mut parts = Vec::new();
                while let Some(&next) = it.peek() {
                    if next.starts_with("--") {
                        break;
                    }
                    parts.push(it.next().unwrap());
                }
                return (!parts.is_empty()).then(|| parts.join(" "));
            }
            return it.next().map(str::to_string);
        }
        if let Some(v) = t.strip_prefix(name).and_then(|r| r.strip_prefix('=')) {
            return Some(v.to_string());
        }
    }
    None
}

fn has_flag(cmd: &str, name: &str) -> bool {
    let mut it = cmd.split_whitespace();
    while let Some(t) = it.next() {
        if t == name || t.starts_with(&format!("{name}=")) {
            return true;
        }
        if t == "--prompt" || t == "--prompt-file" {
            let _ = it.next();
        }
    }
    false
}

fn children_map(procs: &[Proc]) -> HashMap<u32, Vec<&Proc>> {
    let mut kids: HashMap<u32, Vec<&Proc>> = HashMap::new();
    for p in procs {
        kids.entry(p.ppid).or_default().push(p);
    }
    kids
}

/// Walk descendants of `root`, returning summed descendant `rss_kb` and marking all visited PIDs
/// (including `root`) in `visited`. Cycle-safe and bounded.
fn walk_descendants(root: u32, kids: &HashMap<u32, Vec<&Proc>>, visited: &mut HashSet<u32>) -> u64 {
    let mut kb = 0u64;
    let mut stack = vec![root];
    visited.insert(root);
    let mut guard = 0usize;
    while let Some(x) = stack.pop() {
        guard += 1;
        if guard > 10_000 {
            break;
        }
        for k in kids.get(&x).into_iter().flatten() {
            if visited.insert(k.pid) {
                kb = kb.saturating_add(k.rss_kb);
                stack.push(k.pid);
            }
        }
    }
    kb
}

/// Live routers: `bun … agy-route --role <r> …` (not --dry-run), with summed descendant RSS.
pub fn find_routers(procs: &[Proc]) -> Vec<RouterProc> {
    let kids = children_map(procs);
    procs
        .iter()
        .filter(|p| {
            let first = p.cmd.split_whitespace().next().unwrap_or("");
            basename(first) == "bun"
                && p.cmd.contains("agy-route")
                && has_flag(&p.cmd, "--role")
                && !has_flag(&p.cmd, "--dry-run")
                && !has_flag(&p.cmd, "--status")
        })
        .map(|p| {
            let mut visited = HashSet::new();
            let kb = walk_descendants(p.pid, &kids, &mut visited);
            RouterProc {
                pid: p.pid,
                role: flag(&p.cmd, "--role").unwrap_or_else(|| "?".into()),
                domain: flag(&p.cmd, "--domain"),
                cwd: flag(&p.cmd, "--cwd"),
                rss_mb: (kb / 1024) as u32,
                rosso_job: flag(&p.cmd, "--rosso-job"),
                rosso_as: flag(&p.cmd, "--as"),
            }
        })
        .collect()
}

/// Standalone orphan `agy` CLI processes (`ppid == 1`, not inside any live router tree),
/// returning `(pid, inclusive_rss_mb)`. Never matches Electron / Antigravity Helper apps.
pub fn find_orphan_agy(procs: &[Proc], routers: &[RouterProc]) -> Vec<(u32, u32)> {
    let kids = children_map(procs);
    let mut router_tree = HashSet::new();
    for r in routers {
        if !router_tree.contains(&r.pid) {
            let _ = walk_descendants(r.pid, &kids, &mut router_tree);
        }
    }
    procs
        .iter()
        .filter(|p| {
            p.ppid == 1
                && basename(p.cmd.split_whitespace().next().unwrap_or("")) == "agy"
                && !router_tree.contains(&p.pid)
        })
        .map(|p| {
            let mut visited = HashSet::new();
            let kb = p.rss_kb.saturating_add(walk_descendants(p.pid, &kids, &mut visited));
            (p.pid, (kb / 1024) as u32)
        })
        .collect()
}

/// Parse the first whitespace token on line 1 of a lock file as a PID.
fn parse_first_pid(path: &Path) -> Option<u32> {
    let f = std::fs::File::open(path).ok()?;
    let mut s = String::new();
    f.take(4096).read_to_string(&mut s).ok()?;
    s.lines()
        .next()
        .and_then(|l| l.split_whitespace().next())
        .and_then(|p| p.parse().ok())
}

/// pid -> slot index from agy-route.slot<i>.lock (line 1 starts with the router pid).
pub fn read_slots(run_dir: &Path) -> HashMap<u32, u32> {
    let mut m = HashMap::new();
    let Ok(rd) = std::fs::read_dir(run_dir) else { return m };
    for e in rd.flatten().take(16_384) {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(i) = name.strip_prefix("agy-route.slot").and_then(|r| r.strip_suffix(".lock")).and_then(|n| n.parse().ok())
        else {
            continue;
        };
        if let Some(pid) = parse_first_pid(&e.path()) {
            m.insert(pid, i);
        }
    }
    m
}

fn parse_ticket_name(name: &str) -> Option<(u64, u32)> {
    let (ms_part, pid_part) = name.split_once('-')?;
    if ms_part.len() < 13
        || pid_part.is_empty()
        || !ms_part.bytes().all(|b| b.is_ascii_digit())
        || !pid_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((ms_part.parse().ok()?, pid_part.parse().ok()?))
}

/// Read FIFO queue ticket files `<run_dir>/queue/<13+-digit-ms>-<pid>`, sorted ascending by `(ms, pid)`.
pub fn read_queue_tickets(run_dir: &Path) -> Vec<(u64, u32)> {
    let Ok(rd) = std::fs::read_dir(run_dir.join("queue")) else { return Vec::new() };
    let mut out: Vec<(u64, u32)> = rd
        .flatten()
        .take(4096)
        .filter_map(|e| parse_ticket_name(&e.file_name().to_string_lossy()))
        .collect();
    out.sort_unstable();
    out
}

/// Read PIDs from `<run_dir>/agy-route.worker-*.lock` (first whitespace token on line 1).
pub fn read_worker_locks(run_dir: &Path) -> HashSet<u32> {
    let mut out = HashSet::new();
    let Ok(rd) = std::fs::read_dir(run_dir) else { return out };
    for e in rd.flatten().take(16_384) {
        let name = e.file_name();
        let s = name.to_string_lossy();
        if s.starts_with("agy-route.worker-") && s.ends_with(".lock") {
            if let Some(pid) = parse_first_pid(&e.path()) {
                out.insert(pid);
            }
        }
    }
    out
}

/// Whether a queued worker router is waiting on the same repo as another running/locked worker.
pub fn is_repo_busy(r: &RouterProc, routers: &[RouterProc], slots: &HashMap<u32, u32>, worker_locks: &HashSet<u32>) -> bool {
    if r.role != "worker" {
        return false;
    }
    if let Some(my_cwd) = r.cwd.as_deref().filter(|c| !c.is_empty()).map(canon_cwd) {
        let same_repo_running = routers.iter().any(|other| {
            other.pid != r.pid
                && other.role == "worker"
                && (slots.contains_key(&other.pid) || other.rss_mb > 0)
                && other.cwd.as_deref().filter(|c| !c.is_empty()).map(canon_cwd).as_deref() == Some(my_cwd.as_str())
        });
        if same_repo_running {
            return true;
        }
    }
    slots.get(&r.pid).is_none()
        && worker_locks.iter().any(|&p| p != r.pid && routers.iter().any(|o| o.pid == p && o.role == "worker"))
}

/// "gemini-4-hydrogen-low" -> "hydrogen-low", "gemini-3.8-flash-medium" -> "flash-medium".
pub fn short_model(m: &str) -> String {
    let rest = m.strip_prefix("gemini-").unwrap_or(m);
    match rest.split_once('-') {
        Some((ver, tail)) if ver.chars().next().is_some_and(|c| c.is_ascii_digit()) => tail.to_string(),
        _ => rest.to_string(),
    }
}

#[cfg(unix)]
fn has_any_lock(run_dir: &Path) -> bool {
    let has_lock = std::fs::read_dir(run_dir).ok().is_some_and(|rd| {
        rd.flatten().take(16_384).any(|e| {
            let n = e.file_name();
            let s = n.to_string_lossy();
            s.starts_with("agy-route.") && s.ends_with(".lock")
        })
    });
    if has_lock {
        return true;
    }
    std::fs::read_dir(run_dir.join("queue"))
        .ok()
        .is_some_and(|rd| rd.flatten().take(4096).any(|e| parse_ticket_name(&e.file_name().to_string_lossy()).is_some()))
}

fn canon_cwd(p: &str) -> String {
    std::fs::canonicalize(p).map(|c| c.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string())
}

#[cfg(unix)]
#[derive(Clone, PartialEq)]
struct LiveRouter {
    slot: Option<u32>,
    rss_mb: u32,
    running: bool,
    model: Option<String>,
    queue_key: Option<(u32, bool)>,
}

#[cfg_attr(not(unix), allow(dead_code))]
fn resolve_model(
    role: &str,
    audit_models: &HashMap<String, String>,
    role_models: &HashMap<String, String>,
    cfg_models: &BTreeMap<String, String>,
) -> Option<String> {
    audit_models
        .get(role)
        .or_else(|| role_models.get(role))
        .or_else(|| cfg_models.get(role))
        .cloned()
}

#[cfg(unix)]
fn scan_loop(cfg: Config, tx: Sender<Event>, shared: Arc<Mutex<Shared>>, run_dir: PathBuf) {
    let mut live: BTreeMap<u32, LiveRouter> = BTreeMap::new();
    let mut live_orphans: HashSet<u32> = HashSet::new();
    let mut fallback_since: HashMap<u32, u64> = HashMap::new();
    let mut last_tickets: BTreeMap<AgentId, QueueTicket> = BTreeMap::new();
    let mut tick: u64 = 0;
    loop {
        let idle = live.is_empty() && live_orphans.is_empty() && !has_any_lock(&run_dir);
        if !idle || tick.is_multiple_of(3) {
            let out = Command::new("ps").args(["-axo", "pid=,ppid=,rss=,command="]).stderr(Stdio::null()).output();
            if let Some(out) = out.ok().filter(|o| o.status.success()) {
                let procs = parse_ps(&String::from_utf8_lossy(&out.stdout));
                let routers = find_routers(&procs);
                let slots = read_slots(&run_dir);
                let tickets = read_queue_tickets(&run_dir);
                let worker_locks = read_worker_locks(&run_dir);
                let mut ticket_by_pid: HashMap<u32, u64> = HashMap::new();
                for (ms, pid) in tickets {
                    ticket_by_pid.entry(pid).or_insert(ms);
                }

                let mut queued_routers: Vec<(u64, u32, &RouterProc)> = routers
                    .iter()
                    .filter(|r| !slots.contains_key(&r.pid) && r.rss_mb == 0)
                    .map(|r| (ticket_by_pid.get(&r.pid).copied().unwrap_or(u64::MAX), r.pid, r))
                    .collect();
                queued_routers.sort_unstable_by_key(|&(ms, pid, _)| (ms, pid));

                let mut queue_tickets: BTreeMap<AgentId, QueueTicket> = BTreeMap::new();
                let mut queued_by_pid: HashMap<u32, QueueTicket> = HashMap::new();
                for (idx, (ticket_ms, pid, r)) in queued_routers.into_iter().enumerate() {
                    let since_ms = if ticket_ms == u64::MAX {
                        *fallback_since.entry(pid).or_insert_with(paths::now_ms)
                    } else {
                        fallback_since.remove(&pid);
                        ticket_ms
                    };
                    let qt = QueueTicket {
                        pos: (idx + 1) as u32,
                        since_ms,
                        repo_busy: is_repo_busy(r, &routers, &slots, &worker_locks),
                    };
                    queue_tickets.insert(format!("agy:{pid}"), qt.clone());
                    queued_by_pid.insert(pid, qt);
                }
                fallback_since.retain(|pid, _| queued_by_pid.contains_key(pid));

                let mut evs = Vec::new();
                let queued = queued_by_pid.len() as u32;
                let (models, role_models) = shared.lock().map(|s| (s.models.clone(), s.role_models.clone())).unwrap_or_default();
                for r in &routers {
                    let id = format!("agy:{}", r.pid);
                    let slot = slots.get(&r.pid).copied();
                    let model = resolve_model(&r.role, &models, &role_models, &cfg.agy_models);
                    let running = slot.is_some() || r.rss_mb > 0;
                    let qt = queued_by_pid.get(&r.pid);
                    let queue_key = qt.map(|q| (q.pos, q.repo_busy));
                    let prev = live.get(&r.pid);
                    let identity_changed = prev.map(|p| (&p.slot, p.running, &p.model)) != Some((&slot, running, &model));
                    let state_changed = prev.map(|p| (p.slot, p.running, p.queue_key)) != Some((slot, running, queue_key));
                    let who = match &r.domain {
                        Some(d) => format!("{}:{}", r.role, d),
                        None => r.role.clone(),
                    };
                    let job_note = r.rosso_job.as_deref().map(|j| format!(" · job {j}")).unwrap_or_default();
                    if identity_changed {
                        let name = r
                            .rosso_as
                            .clone()
                            .or_else(|| office_core::rosso::title_for(&r.role, r.domain.as_deref()))
                            .unwrap_or_else(|| who.clone());
                        let label = match &model {
                            Some(m) => format!("{}·{}", name, short_model(m)),
                            None => name,
                        };
                        evs.push(EventKind::AgentSeen {
                            id: id.clone(),
                            kind: AgentKind::Agy,
                            label: Some(label),
                            parent: None,
                            cwd: r.cwd.clone(),
                            role: Some(r.role.clone()),
                            model: model.clone(),
                            slot,
                            pid: Some(r.pid),
                            resume_id: None,
                        });
                        if let (Ok(mut s), Some(c)) = (shared.lock(), &r.cwd) {
                            s.recent.insert((r.role.clone(), canon_cwd(c)), id.clone());
                        }
                    }
                    if state_changed {
                        let (state, act) = if let Some(q) = qt {
                            let act = if q.repo_busy {
                                format!("repo busy (#{})", q.pos)
                            } else {
                                format!("queued #{}", q.pos)
                            };
                            (AgentState::Queued, act)
                        } else if !running {
                            (AgentState::Queued, "waiting for a slot".to_string())
                        } else if r.role == "worker" {
                            (AgentState::Typing, format!("editing {}{job_note}", r.cwd.as_deref().map(basename).unwrap_or_default()))
                        } else {
                            (AgentState::Thinking, format!("{} {}{job_note}", who, r.cwd.as_deref().map(basename).unwrap_or_default()))
                        };
                        evs.push(EventKind::State { id: id.clone(), state, activity: Some(act.trim().to_string()) });
                    }
                    // Emit Resources each scan for live routers as heartbeat.
                    evs.push(EventKind::Resources { id: id.clone(), rss_mb: r.rss_mb });
                    live.insert(r.pid, LiveRouter { slot, rss_mb: r.rss_mb, running, model, queue_key });
                }
                let gone: Vec<u32> = live.keys().filter(|p| !routers.iter().any(|r| r.pid == **p)).copied().collect();
                for pid in gone {
                    live.remove(&pid);
                    evs.push(EventKind::Gone { id: format!("agy:{pid}") });
                }

                let orphans = find_orphan_agy(&procs, &routers);
                let mut seen_orphans: HashSet<u32> = HashSet::with_capacity(orphans.len());
                for (pid, rss_mb) in orphans {
                    seen_orphans.insert(pid);
                    let id = format!("ag-orphan:{pid}");
                    if live_orphans.insert(pid) {
                        evs.push(EventKind::AgentSeen {
                            id: id.clone(),
                            kind: AgentKind::Other,
                            label: Some("agy·orphan".into()),
                            parent: None,
                            cwd: None,
                            role: None,
                            model: None,
                            slot: None,
                            pid: Some(pid),
                            resume_id: None,
                        });
                        evs.push(EventKind::State {
                            id: id.clone(),
                            state: AgentState::Idle,
                            activity: Some("orphan process (K to free)".into()),
                        });
                    }
                    evs.push(EventKind::Resources { id, rss_mb });
                }
                let gone_orphans: Vec<u32> = live_orphans.iter().copied().filter(|p| !seen_orphans.contains(p)).collect();
                for pid in gone_orphans {
                    live_orphans.remove(&pid);
                    evs.push(EventKind::Gone { id: format!("ag-orphan:{pid}") });
                }

                if queue_tickets != last_tickets {
                    last_tickets = queue_tickets.clone();
                    evs.push(EventKind::QueueTickets(queue_tickets));
                }
                if let Ok(mut s) = shared.lock() {
                    s.queued = queued;
                    if s.recent.len() > 256 {
                        let live_ids: HashSet<String> = live.keys().map(|p| format!("agy:{p}")).collect();
                        s.recent.retain(|_, v| live_ids.contains(v));
                    }
                }
                for k in evs {
                    if tx.send(Event::now(SourceKind::AgyRouter, k)).is_err() {
                        return;
                    }
                }
            }
        }
        tick = tick.wrapping_add(1);
        std::thread::sleep(SCAN_EVERY);
    }
}

// ---------------------------------------------------------------- dry run

const MAX_DRY_RUN_READERS: usize = 2;
const MAX_DRY_RUN_BYTES: usize = 256 * 1024;
static DRY_RUN_READERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn kill_child_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        if let Ok(mut tk) = Command::new(paths::win_system32_exe("taskkill.exe"))
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
        {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match tk.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
                    _ => {
                        let _ = tk.kill();
                        let _ = tk.wait();
                        break;
                    }
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn run_dry(route: &str) -> Option<String> {
    let reader_guard = DetachedReaderGuard::try_acquire(&DRY_RUN_READERS, MAX_DRY_RUN_READERS)?;
    let mut cmd = Command::new(route);
    cmd.args(["--status"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().ok()?;
    let Some(mut stdout) = child.stdout.take() else {
        kill_child_tree(&mut child);
        return None;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    if std::thread::Builder::new()
        .name("agy-dry-run-reader".into())
        .spawn(move || {
            let _guard = reader_guard;
            let mut out = Vec::new();
            let mut buf = [0u8; 4096];
            let mut ok = true;
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let rem = MAX_DRY_RUN_BYTES.saturating_sub(out.len());
                        if rem > 0 {
                            out.extend_from_slice(&buf[..n.min(rem)]);
                        }
                    }
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            let _ = tx.send(ok.then_some(out));
        })
        .is_err()
    {
        kill_child_tree(&mut child);
        return None;
    }
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() < DRY_RUN_TIMEOUT => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                kill_child_tree(&mut child);
                return None;
            }
        }
    }
    let bytes = rx.recv_timeout(Duration::from_millis(200)).ok().flatten()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn first_num<T: std::str::FromStr>(s: &str) -> Option<T> {
    let t: String = s.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    t.parse().ok()
}

/// Parse CAPACITY/FREE_MB/PER_PROC_MB/PRESSURE/SLOTS/QUEUE/LIMIT/MAX_CONCURRENT from the dry-run block.
pub fn parse_dry_run(text: &str) -> RouterStatus {
    let mut st = RouterStatus::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        match k.trim() {
            "CAPACITY" => st.capacity = first_num(v),
            "MAX_CONCURRENT" => st.max_concurrent = first_num(v),
            "FREE_MB" => st.free_mb = first_num(v),
            "PER_PROC_MB" => st.per_proc_mb = first_num(v),
            "PRESSURE" => st.pressure = first_num(v),
            "QUEUE" => st.queued = first_num(v).unwrap_or(0),
            "SLOTS" => {
                // "0/5 slots busy"
                st.busy_slots = first_num(v).unwrap_or(0);
                if st.max_concurrent.is_none() {
                    st.max_concurrent = v.split_once('/').and_then(|(_, r)| first_num(r));
                }
            }
            "LIMIT" if !v.is_empty() => st.limit_text = Some(v.to_string()),
            "RESPONSE" => break,
            _ => {}
        }
    }
    st
}

/// Parse ORPHAN_AGY / RESERVED_MB / WOULD_START / ROLE_MODELS (`role=model/300s role=model/120s`).
pub fn parse_router_extra(text: &str) -> RouterExtra {
    let mut x = RouterExtra::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        match k.trim() {
            "ORPHAN_AGY" => x.orphans = first_num(v).unwrap_or(0),
            "RESERVED_MB" => x.reserved_mb = first_num(v),
            "WOULD_START" => x.would_start = Some(v.to_ascii_lowercase().starts_with("yes") || v.starts_with("true")),
            "ROLE_MODELS" => {
                for tok in v.split_whitespace() {
                    let Some((role, rest)) = tok.split_once('=') else { continue };
                    let model = rest.split('/').next().unwrap_or("");
                    if !role.is_empty() && !model.is_empty() && x.role_models.len() < 32 {
                        x.role_models.insert(role.to_string(), model.to_string());
                    }
                }
            }
            "RESPONSE" => break,
            _ => {}
        }
    }
    x
}

/// Warn when the orphan count rises above what was last alerted on.
pub fn orphan_alert(orphans: u32, last: u32, now: u64) -> Option<Alert> {
    (orphans > 0 && orphans > last).then(|| Alert {
        at_ms: now,
        level: AlertLevel::Warn,
        agent: None,
        code: "orphan_agy".into(),
        message: format!("{orphans} orphan agy process(es) running without a router"),
    })
}

// ---------------------------------------------------------------- audit log

/// Turn one audit line into an alert (failed calls / needs input). Also returns (role, model).
#[cfg(test)]
pub fn audit_alert(v: &Value, agent: Option<String>, now: u64) -> Option<Alert> {
    audit_alert_hint(v, agent, now, None)
}

/// `audit_alert` with the failure hint ("stalled: retry once") appended when known.
pub fn audit_alert_hint(v: &Value, agent: Option<String>, now: u64, hint: Option<&str>) -> Option<Alert> {
    let role = v.get("role").and_then(Value::as_str).unwrap_or("?");
    let cwd = v.get("cwd").and_then(Value::as_str).map(basename).unwrap_or_default();
    let who = format!("agy {role}{}", if cwd.is_empty() { String::new() } else { format!(" ({cwd})") });
    if let Some(code) = v.get("errorCode").and_then(Value::as_str) {
        let (c, level, what) = match code {
            "TOOL_DENIED" => ("tool_denied", AlertLevel::Warn, "tool call denied"),
            "TIMEOUT" => ("timeout", AlertLevel::Critical, "timed out"),
            "EMPTY_RESPONSE" => ("empty_response", AlertLevel::Warn, "empty response"),
            "BUSY" => ("router_busy", AlertLevel::Warn, "router busy (queued too long)"),
            "PROVIDER_ERROR" => ("provider_error", AlertLevel::Warn, "provider error"),
            "INTERRUPTED" => ("interrupted", AlertLevel::Warn, "interrupted"),
            "BLOCKED" => ("blocked", AlertLevel::Warn, "blocked"),
            _ => ("agy_error", AlertLevel::Warn, code),
        };
        let message = match hint.filter(|h| !h.is_empty()) {
            Some(h) => format!("{who}: {what} ({h})"),
            None => format!("{who}: {what}"),
        };
        return Some(Alert { at_ms: now, level, agent, code: c.into(), message });
    }
    if v.get("needsInput").and_then(Value::as_bool) == Some(true) {
        return Some(Alert { at_ms: now, level: AlertLevel::Warn, agent, code: "needs_you".into(), message: format!("{who}: NEEDS_USER_INPUT") });
    }
    None
}

/// Idle seconds from which a timeout counts as a stall (no activity) rather than a too-big task.
const STALL_IDLE_S: f64 = 90.0;

/// Diagnose a failed call from the audit line and (optionally) its failure file.
/// Returns None when the call did not fail.
pub fn failure_info(audit: &Value, file: Option<&Value>, now: u64) -> Option<FailureInfo> {
    let code = audit.get("errorCode").and_then(Value::as_str).unwrap_or("");
    let has_file = audit.get("failureFile").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
    if code.is_empty() && !has_file && file.is_none() {
        return None;
    }
    let outcome = file
        .and_then(|f| f.get("outcome").and_then(Value::as_str))
        .filter(|o| !o.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| if code.is_empty() { "ERROR".into() } else { code.to_string() });
    let timeout = outcome.contains("TIMEOUT") || code == "TIMEOUT";
    let explicit = file.and_then(|f| f.get("TIMEOUT_DIAGNOSIS")).and_then(|d| match d {
        Value::String(s) => Some(s.to_ascii_uppercase()),
        Value::Object(o) => o.values().find_map(|x| x.as_str().map(str::to_ascii_uppercase)),
        _ => None,
    });
    let idle = file.and_then(|f| f.get("idleS")).or_else(|| audit.get("idleS")).and_then(Value::as_f64);
    let diagnosis = if let Some(d) = explicit.filter(|d| d.contains("STALL") || d.contains("ACTIVE") || d.contains("BIG")) {
        if d.contains("STALL") { "STALLED" } else { "ACTIVE_TOO_BIG" }.to_string()
    } else if timeout {
        match idle {
            Some(i) if i >= STALL_IDLE_S => "STALLED".to_string(),
            _ => "ACTIVE_TOO_BIG".to_string(),
        }
    } else {
        String::new()
    };
    let hint = match diagnosis.as_str() {
        "STALLED" => "stalled: retry once",
        "ACTIVE_TOO_BIG" => "too big: split the task",
        _ => "failed: see the run log",
    };
    Some(FailureInfo { at_ms: now, outcome, diagnosis, hint: hint.to_string() })
}

/// Read the failure file named by an audit line (bounded, JSON only).
fn read_failure_file(audit: &Value) -> Option<Value> {
    let p = audit.get("failureFile").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let f = std::fs::File::open(p).ok()?;
    let mut buf = Vec::new();
    f.take(512 * 1024).read_to_end(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

/// Verdict, failure and alert events for one audit line. `agent` is the agent the call belongs to
/// (Verdict/Failure need it; the alert does not).
pub fn audit_events(v: &Value, agent: Option<String>, now: u64, failure_file: Option<&Value>) -> Vec<EventKind> {
    let mut out = Vec::new();
    if let (Some(id), Some(verdict)) = (agent.clone(), v.get("verdict").and_then(Value::as_str).filter(|s| !s.is_empty())) {
        out.push(EventKind::Verdict { id, verdict: verdict.to_string() });
    }
    let fail = failure_info(v, failure_file, now);
    if let (Some(id), Some(info)) = (agent.clone(), fail.clone()) {
        out.push(EventKind::Failure { id, info });
    }
    let hint = fail.as_ref().map(|f| f.hint.as_str());
    match audit_alert_hint(v, agent.clone(), now, hint) {
        Some(a) => out.push(EventKind::Alert(a)),
        None => {
            if let Some(f) = &fail {
                let role = v.get("role").and_then(Value::as_str).unwrap_or("?");
                out.push(EventKind::Alert(Alert {
                    at_ms: now,
                    level: AlertLevel::Warn,
                    agent,
                    code: "agy_failure".into(),
                    message: format!("agy {role}: call failed ({})", f.hint),
                }));
            }
        }
    }
    out
}

const SEED_MAX_REPORTS: usize = 10;
const SEED_MAX_AGE: Duration = Duration::from_secs(2 * 3600);

/// A finished agy call's result, handed back to the relay that started it (or the Boss Inbox for
/// standalone `agy-route` calls). The full response text is included when the router saved it.
pub fn audit_report(v: &Value, from: String, kind: ReportKind) -> EventKind {
    let g = |k: &str| v.get(k).map(|x| match x {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    }).unwrap_or_default();
    let status = g("status");
    let code = g("errorCode");
    let secs = v.get("durationMs").and_then(Value::as_u64).unwrap_or(0) / 1000;
    let mut body = format!(
        "STATUS: {status}{}\nROLE: {}\nMODEL: {}\nDURATION: {secs} s (queued {} ms)\nRESPONSE: {} chars",
        if code.is_empty() { String::new() } else { format!(" ({code})") },
        g("role"),
        g("model"),
        g("queuedMs"),
        g("responseChars"),
    );
    let file = g("fullResponseFile");
    if !file.is_empty() {
        if let Ok(text) = std::fs::read_to_string(&file) {
            body.push_str("\n\n");
            body.push_str(&text.chars().take(15_000).collect::<String>());
        }
    }
    let title = format!("{} {}{}", g("role"), status, if code.is_empty() { String::new() } else { format!(" {code}") });
    EventKind::Handoff { from, to: None, kind, title, body, brief: String::new() }
}

fn audit_report_for(v: &Value, agent: Option<&str>, role: &str) -> EventKind {
    let is_rosso = v.get("rossoJob").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
    let (from, kind) = match agent {
        Some(id) => (id.to_string(), ReportKind::Report),
        None => {
            let run = v.get("run").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(role);
            let kind = if is_rosso { ReportKind::Report } else { ReportKind::Result };
            (format!("agy-audit:{run}"), kind)
        }
    };
    audit_report(v, from, kind)
}

fn has_fresh_response_file(v: &Value) -> bool {
    let Some(path) = v.get("fullResponseFile").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file() && meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age <= SEED_MAX_AGE)
}

fn audit_loop(log: PathBuf, tx: Sender<Event>, shared: Arc<Mutex<Shared>>) {
    let mut offset: Option<u64> = None;
    let mut partial = Vec::new();
    loop {
        if let Ok(mut f) = std::fs::File::open(&log) {
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            let start = match offset {
                // first sight: seed models + recent response files from the last 64 KB, don't replay old alerts
                None => len.saturating_sub(64 * 1024),
                Some(o) if o > len => 0,
                Some(o) => o,
            };
            let replay = offset.is_some();
            if f.seek(SeekFrom::Start(start)).is_ok() {
                let mut buf = Vec::new();
                let _ = f.take(4 << 20).read_to_end(&mut buf);
                offset = Some(start + buf.len() as u64);
                partial.extend_from_slice(&buf);
                if let Some(nl) = partial.iter().rposition(|b| *b == b'\n') {
                    let lines: Vec<u8> = partial.drain(..=nl).collect();
                    let mut seed: std::collections::VecDeque<(Value, Option<String>, String)> = std::collections::VecDeque::new();
                    for l in lines.split(|b| *b == b'\n') {
                        let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
                        let role = v.get("role").and_then(Value::as_str).unwrap_or("").to_string();
                        let cwd = v.get("cwd").and_then(Value::as_str).unwrap_or("").to_string();
                        let mut agent = None;
                        if let Ok(mut s) = shared.lock() {
                            if let Some(m) = v.get("model").and_then(Value::as_str) {
                                s.models.insert(role.clone(), m.to_string());
                            }
                            let (mut qe, mut qn, mut rh) = (s.quota_exhausted, s.quota_note.take(), s.reset_hint.take());
                            update_quota_from_audit(&v, &mut qe, &mut qn, &mut rh);
                            s.quota_exhausted = qe;
                            s.quota_note = qn;
                            s.reset_hint = rh;
                            agent = s.recent.get(&(role.clone(), canon_cwd(&cwd))).cloned();
                        }
                        if replay {
                            if tx.send(Event::now(SourceKind::AgyRouter, audit_report_for(&v, agent.as_deref(), &role))).is_err() {
                                return;
                            }
                            let ff = read_failure_file(&v);
                            for k in audit_events(&v, agent, paths::now_ms(), ff.as_ref()) {
                                if tx.send(Event::now(SourceKind::AgyRouter, k)).is_err() {
                                    return;
                                }
                            }
                        } else if has_fresh_response_file(&v) {
                            if seed.len() == SEED_MAX_REPORTS {
                                seed.pop_front();
                            }
                            seed.push_back((v, agent, role));
                        }
                    }
                    if !replay {
                        for (v, agent, role) in seed {
                            if tx.send(Event::now(SourceKind::AgyRouter, audit_report_for(&v, agent.as_deref(), &role))).is_err() {
                                return;
                            }
                        }
                    }
                } else if partial.len() > (8 << 20) {
                    partial.clear();
                }
                if !replay {
                    partial.clear(); // the seed window may start mid-line
                }
            }
        }
        std::thread::sleep(SCAN_EVERY);
    }
}

fn build_credits_status(
    cfg: &Config,
    projects_dir: &Path,
    shared: &Arc<Mutex<Shared>>,
    cost_cache: &mut TranscriptCostCache,
) -> CreditsStatus {
    let (quota_exhausted, quota_note, reset_hint) = shared
        .lock()
        .map(|s| (s.quota_exhausted, s.quota_note.clone(), s.reset_hint.clone()))
        .unwrap_or_default();
    if cost_cache
        .last_scan
        .is_none_or(|t| t.elapsed() >= CREDITS_REFRESH_EVERY)
    {
        cost_cache.last_total = cost_cache.refresh(cfg, projects_dir);
        cost_cache.last_scan = Some(Instant::now());
    }
    let today_cost_usd = cost_cache.last_total;
    let extra_label = cfg.credits.provider_cmd.as_deref().and_then(run_provider_cmd);
    CreditsStatus {
        today_cost_usd,
        daily_budget_usd: cfg.credits.daily_budget_usd,
        quota_exhausted,
        quota_note,
        reset_hint,
        extra_label,
    }
}

/// Update quota exhaustion and reset hints from a single `agy-route.log.jsonl` entry.
pub fn update_quota_from_audit(
    v: &Value,
    quota_exhausted: &mut bool,
    quota_note: &mut Option<String>,
    reset_hint: &mut Option<String>,
) {
    let code = v.get("errorCode").and_then(Value::as_str).unwrap_or("");
    let status = v.get("status").and_then(Value::as_str).unwrap_or("");
    let err_txt = v
        .get("error")
        .or_else(|| v.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let lower = err_txt.to_ascii_lowercase();
    let exhausted = code.eq_ignore_ascii_case("QUOTA_EXHAUSTED")
        || status.eq_ignore_ascii_case("QUOTA_EXHAUSTED")
        || lower.contains("quota_exhausted")
        || lower.contains("quota exhausted");
    if exhausted {
        *quota_exhausted = true;
        *quota_note = Some(if !err_txt.is_empty() {
            super::short(err_txt, 80)
        } else {
            "QUOTA_EXHAUSTED".into()
        });
        let explicit_reset = v
            .get("resetHint")
            .or_else(|| v.get("resetAt"))
            .or_else(|| v.get("reset"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| super::short(s, 60));
        *reset_hint = explicit_reset.or_else(|| {
            lower
                .find("reset")
                .map(|idx| super::short(&err_txt[idx..], 60))
        });
    } else if (status.eq_ignore_ascii_case("OK") || status.eq_ignore_ascii_case("SUCCESS"))
        && code.is_empty()
    {
        *quota_exhausted = false;
        *quota_note = None;
        *reset_hint = None;
    }
}

fn local_day_start_secs(now_secs: u64, hour: u16, min: u16, sec: u16) -> u64 {
    let elapsed_today = u64::from(hour) * 3600 + u64::from(min) * 60 + u64::from(sec);
    now_secs.saturating_sub(elapsed_today)
}

fn today_start_system_time() -> std::time::SystemTime {
    #[cfg(unix)]
    {
        let now = std::time::SystemTime::now();
        if let Ok(d) = now.duration_since(std::time::UNIX_EPOCH) {
            let secs = d.as_secs() as libc::time_t;
            let mut tm: libc::tm = unsafe { std::mem::zeroed() };
            unsafe { libc::localtime_r(&secs, &mut tm) };
            let day_start_secs = local_day_start_secs(
                d.as_secs(),
                tm.tm_hour.max(0) as u16,
                tm.tm_min.max(0) as u16,
                tm.tm_sec.max(0) as u16,
            );
            return std::time::UNIX_EPOCH + Duration::from_secs(day_start_secs);
        }
        now.checked_sub(Duration::from_secs(24 * 3600)).unwrap_or(now)
    }
    #[cfg(windows)]
    {
        let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        let mut now = std::time::SystemTime::now();
        for _ in 0..2 {
            let mut st_before: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
            unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st_before) };
            now = std::time::SystemTime::now();
            unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
            if st_before.wYear == st.wYear && st_before.wMonth == st.wMonth && st_before.wDay == st.wDay {
                break;
            }
        }
        if let Ok(d) = now.duration_since(std::time::UNIX_EPOCH) {
            let day_start_secs = local_day_start_secs(d.as_secs(), st.wHour, st.wMinute, st.wSecond);
            return std::time::UNIX_EPOCH + Duration::from_secs(day_start_secs);
        }
        now.checked_sub(Duration::from_secs(24 * 3600)).unwrap_or(now)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let now = std::time::SystemTime::now();
        now.checked_sub(Duration::from_secs(24 * 3600)).unwrap_or(now)
    }
}

const MAX_SEEN_KEYS: usize = 16_384;
const CREDITS_REFRESH_EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct FileCostState {
    offset: u64,
    len: u64,
    mtime: Option<std::time::SystemTime>,
    total: f64,
    seen: HashMap<Arc<str>, (u64, u64, u64, u64)>,
    seen_order: VecDeque<Arc<str>>,
}

#[derive(Default)]
struct TranscriptCostCache {
    day_cutoff: Option<std::time::SystemTime>,
    files: HashMap<PathBuf, FileCostState>,
    last_scan: Option<Instant>,
    last_total: f64,
}

impl TranscriptCostCache {
    fn refresh(&mut self, cfg: &Config, projects_dir: &Path) -> f64 {
        self.refresh_with_cutoff(cfg, projects_dir, today_start_system_time())
    }

    fn refresh_with_cutoff(
        &mut self,
        cfg: &Config,
        projects_dir: &Path,
        cutoff: std::time::SystemTime,
    ) -> f64 {
        let day_changed = match (
            self.day_cutoff,
            cutoff.duration_since(std::time::UNIX_EPOCH).ok(),
        ) {
            (Some(prev), Some(cur_d)) => prev
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .is_none_or(|prev_d| prev_d.as_secs().abs_diff(cur_d.as_secs()) >= 120),
            _ => true,
        };
        if day_changed {
            self.files.clear();
            self.day_cutoff = Some(cutoff);
        }

        let mut files = Vec::new();
        collect_recent_jsonl(projects_dir, 0, cutoff, &mut files);
        let live_paths: HashSet<PathBuf> = files.iter().map(|(p, _, _)| p.clone()).collect();
        self.files.retain(|p, _| live_paths.contains(p));

        let mut sum = 0.0;
        for (p, mtime, len) in files {
            let entry = self.files.entry(p.clone()).or_default();
            if entry.mtime == Some(mtime) && entry.len == len {
                sum += entry.total;
                continue;
            }
            if entry.mtime.is_none() || len < entry.offset {
                entry.offset = 0;
                entry.total = 0.0;
                entry.seen.clear();
                entry.seen_order.clear();
            }
            if let Ok(mut f) = std::fs::File::open(&p) {
                if entry.offset > 0 && f.seek(SeekFrom::Start(entry.offset)).is_err() {
                    entry.offset = 0;
                    entry.total = 0.0;
                    entry.seen.clear();
                    entry.seen_order.clear();
                }
                let budget = (16u64 << 20).saturating_sub(entry.offset);
                let mut reader = std::io::BufReader::new(f.take(budget));
                let read_bytes = accumulate_transcript_cost(
                    &mut reader,
                    &mut entry.seen,
                    &mut entry.seen_order,
                    &mut entry.total,
                    cfg,
                    true,
                );
                entry.offset += read_bytes;
                entry.len = len;
                entry.mtime = Some(mtime);
            }
            sum += entry.total;
        }
        sum
    }
}

fn collect_recent_jsonl(dir: &Path, depth: u32, cutoff: std::time::SystemTime, out: &mut Vec<(PathBuf, std::time::SystemTime, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() && depth < 3 {
            collect_recent_jsonl(&p, depth + 1, cutoff, out);
        } else if meta.is_file() && p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            if let Ok(mtime) = meta.modified() {
                if mtime >= cutoff {
                    out.push((p, mtime, meta.len()));
                }
            }
        }
    }
}

fn accumulate_transcript_cost(
    reader: &mut impl std::io::BufRead,
    seen: &mut HashMap<Arc<str>, (u64, u64, u64, u64)>,
    seen_order: &mut VecDeque<Arc<str>>,
    total: &mut f64,
    cfg: &Config,
    require_newline: bool,
) -> u64 {
    let mut buf = Vec::new();
    let mut consumed = 0u64;
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if require_newline && !buf.ends_with(b"\n") {
            break;
        }
        consumed += buf.len() as u64;
        if !buf.windows(7).any(|w| w == b"\"usage\"") {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&buf) else { continue };
        let Some(msg) = v.get("message") else { continue };
        let model = msg.get("model").and_then(Value::as_str).unwrap_or("");
        if model == "<synthetic>" {
            continue;
        }
        let Some(u) = msg.get("usage") else { continue };
        let inp = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
        let out = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
        let cw = u.get("cache_creation_input_tokens").and_then(Value::as_u64).unwrap_or(0);
        let cr = u.get("cache_read_input_tokens").and_then(Value::as_u64).unwrap_or(0);
        let key_str = msg
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| v.get("uuid").and_then(Value::as_str))
            .unwrap_or("");
        let prev = if key_str.is_empty() {
            (0, 0, 0, 0)
        } else {
            seen.get(key_str).copied().unwrap_or((0, 0, 0, 0))
        };
        if prev == (inp, out, cw, cr) {
            continue;
        }
        let (di, do_, dcw, dcr) = (
            inp.saturating_sub(prev.0),
            out.saturating_sub(prev.1),
            cw.saturating_sub(prev.2),
            cr.saturating_sub(prev.3),
        );
        if !key_str.is_empty() {
            let next = (prev.0.max(inp), prev.1.max(out), prev.2.max(cw), prev.3.max(cr));
            if let Some(entry) = seen.get_mut(key_str) {
                *entry = next;
            } else {
                let key: Arc<str> = Arc::from(key_str);
                seen.insert(Arc::clone(&key), next);
                seen_order.push_back(key);
                while seen_order.len() > MAX_SEEN_KEYS {
                    if let Some(old) = seen_order.pop_front() {
                        seen.remove(&old);
                    }
                }
            }
        }
        *total += cfg.cost_usd(model, di, do_, dcw, dcr);
    }
    consumed
}

fn transcript_file_cost(cfg: &Config, path: &Path) -> f64 {
    let Ok(f) = std::fs::File::open(path) else { return 0.0 };
    let mut reader = std::io::BufReader::new(f.take(16 << 20));
    let mut seen: HashMap<Arc<str>, (u64, u64, u64, u64)> = HashMap::new();
    let mut seen_order: VecDeque<Arc<str>> = VecDeque::new();
    let mut total = 0.0;
    accumulate_transcript_cost(&mut reader, &mut seen, &mut seen_order, &mut total, cfg, false);
    total
}

/// Sum today's Claude transcript cost (cached by file mtime+len).
pub fn today_transcript_cost(
    cfg: &Config,
    projects_dir: &Path,
    cache: &mut HashMap<PathBuf, (std::time::SystemTime, u64, f64)>,
) -> f64 {
    let cutoff = today_start_system_time();
    let mut files = Vec::new();
    collect_recent_jsonl(projects_dir, 0, cutoff, &mut files);
    let mut sum = 0.0;
    for (p, mtime, len) in files {
        let cost = match cache.get(&p) {
            Some(&(cm, cl, c)) if cm == mtime && cl == len => c,
            _ => {
                let c = transcript_file_cost(cfg, &p);
                cache.insert(p, (mtime, len, c));
                c
            }
        };
        sum += cost;
    }
    sum
}

const MAX_DETACHED_READERS: usize = 4;
static DETACHED_READERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct DetachedReaderGuard<'a>(&'a std::sync::atomic::AtomicUsize);

impl<'a> DetachedReaderGuard<'a> {
    fn try_acquire(counter: &'a std::sync::atomic::AtomicUsize, max: usize) -> Option<Self> {
        let mut cur = counter.load(std::sync::atomic::Ordering::Acquire);
        loop {
            if cur >= max {
                return None;
            }
            match counter.compare_exchange_weak(
                cur,
                cur + 1,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self(counter)),
                Err(next) => cur = next,
            }
        }
    }
}

impl Drop for DetachedReaderGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::Release);
    }
}

fn run_provider_cmd(cmd: &str) -> Option<String> {
    run_provider_cmd_with_timeout(cmd, Duration::from_secs(2))
}

fn run_provider_cmd_with_timeout(cmd: &str, timeout: Duration) -> Option<String> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    let reader_guard = DetachedReaderGuard::try_acquire(&DETACHED_READERS, MAX_DETACHED_READERS)?;
    #[cfg(unix)]
    let mut child = Command::new("sh")
        .args(["-c", trimmed])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    #[cfg(windows)]
    let mut child = Command::new(paths::win_system32_exe("cmd.exe"))
        .args(["/C", trimmed])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;

    // Drain stdout to EOF in a detached reader thread so large output never deadlocks or
    // triggers SIGPIPE, and grandchildren holding stdout open never hang us on timeout.
    // Cap concurrent detached readers so timed-out grandchildren cannot pile up threads.
    let Some(mut stdout) = child.stdout.take() else {
        kill_child_tree(&mut child);
        return None;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    if std::thread::Builder::new()
        .name("provider-stdout-reader".into())
        .spawn(move || {
            let _guard = reader_guard;
            let mut head = Vec::with_capacity(4096);
            let mut buf = [0u8; 4096];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let rem = 4096usize.saturating_sub(head.len());
                        if rem > 0 {
                            head.extend_from_slice(&buf[..n.min(rem)]);
                        }
                    }
                }
            }
            let _ = tx.send(head);
        })
        .is_err()
    {
        kill_child_tree(&mut child);
        return None;
    }

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                let bytes = rx.recv_timeout(remaining).ok()?;
                let out = String::from_utf8_lossy(&bytes);
                let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
                return Some(super::short(line, 60));
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                kill_child_tree(&mut child);
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dry_run_block() {
        let t = "STATUS: DRY_RUN\nMAX_CONCURRENT: 5\nSLOTS: 1/5 slots busy\nCAPACITY: 2\nFREE_MB: 1571\nPER_PROC_MB: 300\nPRESSURE: 2 (warn)\nQUEUE: 2 waiting\nLIMIT: memory pressure warn (level 2) -> capacity 2\nRESPONSE:\nCAPACITY: 99\n";
        let s = parse_dry_run(t);
        assert_eq!(s.capacity, Some(2));
        assert_eq!(s.max_concurrent, Some(5));
        assert_eq!(s.busy_slots, 1);
        assert_eq!(s.free_mb, Some(1571));
        assert_eq!(s.per_proc_mb, Some(300));
        assert_eq!(s.pressure, Some(2));
        assert_eq!(s.queued, 2);
        assert_eq!(s.limit_text.as_deref(), Some("memory pressure warn (level 2) -> capacity 2"));
    }

    #[test]
    fn prefers_live_role_models_over_config_and_strips_timeout() {
        let extra = parse_router_extra("ROLE_MODELS: architect=gemini-4-neon-high/360s worker=gemini-4-hydrogen-low/540s tester=gemini-4-flash\n");
        assert_eq!(extra.role_models.get("architect").map(String::as_str), Some("gemini-4-neon-high"));
        assert_eq!(extra.role_models.get("worker").map(String::as_str), Some("gemini-4-hydrogen-low"));
        assert_eq!(extra.role_models.get("tester").map(String::as_str), Some("gemini-4-flash"));

        let role_models: HashMap<String, String> = extra.role_models.into_iter().collect();
        let cfg_models = BTreeMap::from([
            ("architect".into(), "stale-cfg-arch".into()),
            ("worker".into(), "stale-cfg-worker".into()),
            ("manager".into(), "cfg-manager".into()),
        ]);
        let audit_models = HashMap::from([("worker".into(), "audit-worker".into())]);

        assert_eq!(resolve_model("worker", &audit_models, &role_models, &cfg_models).as_deref(), Some("audit-worker"));
        assert_eq!(resolve_model("architect", &audit_models, &role_models, &cfg_models).as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(resolve_model("manager", &audit_models, &role_models, &cfg_models).as_deref(), Some("cfg-manager"));
        assert_eq!(resolve_model("unknown", &audit_models, &role_models, &cfg_models), None);
    }

    #[test]
    fn finds_routers_and_descendant_rss() {
        let ps = "\
  100     1  50000 /opt/homebrew/bin/bun /Users/u/.claude/bin/agy-route --role worker --cwd /p/repo --prompt-file /tmp/x
  101   100 204800 /opt/homebrew/bin/agy -p x --model gemini-4-hydrogen-low
  102   101 102400 node helper
  200     1  40000 /opt/homebrew/bin/bun /Users/u/.claude/bin/agy-route --role fallback --prompt x --dry-run
  201     1  40000 /opt/homebrew/bin/bun /Users/u/.claude/bin/agy-route --role worker --status
  300     1   1000 /bin/zsh -c grep agy-route --role
";
        let r = find_routers(&parse_ps(ps));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0], RouterProc { pid: 100, role: "worker".into(), domain: None, cwd: Some("/p/repo".into()), rss_mb: 300, rosso_job: None, rosso_as: None });
        let mgr = "  500 1 1000 /opt/homebrew/bin/bun /Users/u/.claude/bin/agy-route --role manager --domain frontend --cwd /p/repo\n";
        let m = find_routers(&parse_ps(mgr));
        assert_eq!(m[0].domain.as_deref(), Some("frontend"));
        let ro = "  600 1 1000 /opt/homebrew/bin/bun agy-route --role council-advisor --rosso-job demo --as Security Seat --cwd /p/repo --prompt-file /tmp/x\n";
        let rr = find_routers(&parse_ps(ro));
        assert_eq!(rr[0].rosso_job.as_deref(), Some("demo"));
        assert_eq!(rr[0].rosso_as.as_deref(), Some("Security Seat"));
        assert_eq!(rr[0].cwd.as_deref(), Some("/p/repo"));
        let spaced = "  400 1 1000 /opt/homebrew/bin/bun agy-route --role worker --cwd /Users/u/My App --prompt-file /tmp/x\n";
        let rs = find_routers(&parse_ps(spaced));
        assert_eq!(rs[0].cwd.as_deref(), Some("/Users/u/My App"));
    }

    #[test]
    fn short_models_and_audit_alerts() {
        assert_eq!(short_model("gemini-4-hydrogen-low"), "hydrogen-low");
        assert_eq!(short_model("gemini-3.8-flash-medium"), "flash-medium");
        let v: Value = serde_json::from_str(r#"{"role":"worker","cwd":"/p/DICE","errorCode":"TIMEOUT"}"#).unwrap();
        let a = audit_alert(&v, None, 1).unwrap();
        assert_eq!(a.code, "timeout");
        assert_eq!(a.level, AlertLevel::Critical);
        let ok: Value = serde_json::from_str(r#"{"role":"worker","errorCode":null,"needsInput":false}"#).unwrap();
        assert!(audit_alert(&ok, None, 1).is_none());
    }

    #[test]
    fn reads_slot_locks() {
        let d = std::env::temp_dir().join(format!("office-slots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("agy-route.slot2.lock"), "4242").unwrap();
        std::fs::write(d.join("agy-route.slot3.lock"), "5150 5140 1700000000\n{\"role\":\"worker\"}").unwrap();
        std::fs::write(d.join("agy-route.worker-abc.lock"), "4242").unwrap();
        let m = read_slots(&d);
        assert_eq!(m.get(&4242), Some(&2));
        assert_eq!(m.get(&5150), Some(&3));
        assert_eq!(m.len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reads_queue_tickets_fifo_and_worker_locks() {
        let d = std::env::temp_dir().join(format!("office-queue-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("queue")).unwrap();
        // Valid tickets out of order, plus tie-break on pid, plus invalid filenames
        for name in [
            "1700000000200-30",
            "1700000000100-50",
            "1700000000100-20",
            "123456789012-99",   // 12 digits (< 13) -> ignored
            "1700000000100-abc", // non-digit pid -> ignored
            "not-a-ticket",
            "1700000000100-+10", // '+' sign -> ignored
        ] {
            std::fs::write(d.join("queue").join(name), "").unwrap();
        }
        #[cfg(unix)]
        assert!(has_any_lock(&d));
        assert_eq!(
            read_queue_tickets(&d),
            vec![
                (1_700_000_000_100, 20),
                (1_700_000_000_100, 50),
                (1_700_000_000_200, 30),
            ]
        );

        std::fs::write(d.join("agy-route.worker-repo1.lock"), "701 700 12345\n{}").unwrap();
        std::fs::write(d.join("agy-route.worker-repo2.lock"), "702").unwrap();
        std::fs::write(d.join("agy-route.slot0.lock"), "999").unwrap();
        let locks = read_worker_locks(&d);
        assert_eq!(locks, HashSet::from([701, 702]));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn detects_repo_busy_for_workers() {
        let proc = |pid: u32, role: &str, cwd: Option<&str>, rss_mb: u32| RouterProc {
            pid,
            role: role.into(),
            domain: None,
            cwd: cwd.map(str::to_string),
            rss_mb,
            rosso_job: None,
            rosso_as: None,
        };
        let queued_worker = proc(10, "worker", Some("/p/repo-a"), 0);
        let running_same_repo = proc(11, "worker", Some("/p/repo-a"), 120);
        let running_other_repo = proc(12, "worker", Some("/p/repo-b"), 120);
        let queued_advisor = proc(13, "council-advisor", Some("/p/repo-a"), 0);

        let slots = HashMap::new();
        let locks = HashSet::new();

        // Same-repo running worker marks queued worker as busy, but not non-worker
        let routers = vec![queued_worker.clone(), running_same_repo.clone(), queued_advisor.clone()];
        assert!(is_repo_busy(&queued_worker, &routers, &slots, &locks));
        assert!(!is_repo_busy(&queued_advisor, &routers, &slots, &locks));

        // Different-repo running worker does not mark queued worker as busy
        let routers_diff = vec![queued_worker.clone(), running_other_repo.clone()];
        assert!(!is_repo_busy(&queued_worker, &routers_diff, &slots, &locks));

        // Another live worker holding a worker lock marks unslotted worker as busy
        let other_worker_idle_rss = proc(14, "worker", Some("/p/repo-c"), 0);
        let locks_other = HashSet::from([14]);
        let routers_locked = vec![queued_worker.clone(), other_worker_idle_rss];
        assert!(is_repo_busy(&queued_worker, &routers_locked, &slots, &locks_other));

        // If the worker itself holds a slot and no same-repo worker is running, worker lock alone doesn't trigger
        let slots_self = HashMap::from([(10, 0)]);
        assert!(!is_repo_busy(&queued_worker, &routers_locked, &slots_self, &locks_other));
    }

    #[test]
    fn status_extras_parse_and_orphans_alert() {
        let t = "STATUS: OK\nRESERVED_MB: 640\nORPHAN_AGY: 2\nWOULD_START: yes\nROLE_MODELS: architect=gemini-4-neon-high/360s worker=gemini-4-hydrogen-low/540s odd\nDOMAINS: a\n";
        let x = parse_router_extra(t);
        assert_eq!((x.orphans, x.reserved_mb, x.would_start), (2, Some(640), Some(true)));
        assert_eq!(x.role_models.get("worker").map(String::as_str), Some("gemini-4-hydrogen-low"));
        assert_eq!(x.role_models.len(), 2);
        assert!(parse_router_extra("WOULD_START: no (low RAM)\n").would_start == Some(false));
        let a = orphan_alert(2, 0, 9).unwrap();
        assert_eq!((a.code.as_str(), a.level), ("orphan_agy", AlertLevel::Warn));
        assert!(orphan_alert(2, 2, 9).is_none());
        assert!(orphan_alert(0, 1, 9).is_none());
        // a real status block parses without clobbering the plain router fields
        assert_eq!(parse_dry_run("CAPACITY: 3\nORPHAN_AGY: 1\n").capacity, Some(3));
    }

    #[test]
    fn provider_errors_and_failures_get_alerts_hints_and_verdicts() {
        for (code, expect) in [("PROVIDER_ERROR", "provider_error"), ("INTERRUPTED", "interrupted"), ("BLOCKED", "blocked")] {
            let v: Value = serde_json::from_str(&format!(r#"{{"role":"worker","cwd":"/p/X","errorCode":"{code}"}}"#)).unwrap();
            assert_eq!(audit_alert(&v, None, 1).unwrap().code, expect);
        }
        let audit: Value = serde_json::from_str(r#"{"role":"tester","cwd":"/p/X","errorCode":"TIMEOUT","failureFile":"/nonexistent/f.json","verdict":"FAIL"}"#).unwrap();
        let stalled: Value = serde_json::from_str(r#"{"outcome":"ERROR/TIMEOUT","idleS":240}"#).unwrap();
        let big: Value = serde_json::from_str(r#"{"outcome":"ERROR/TIMEOUT","idleS":3}"#).unwrap();
        let explicit: Value = serde_json::from_str(r#"{"outcome":"TIMEOUT","TIMEOUT_DIAGNOSIS":"ACTIVE_TOO_BIG","idleS":900}"#).unwrap();
        assert_eq!(failure_info(&audit, Some(&stalled), 1).unwrap().hint, "stalled: retry once");
        assert_eq!(failure_info(&audit, Some(&big), 1).unwrap().diagnosis, "ACTIVE_TOO_BIG");
        assert_eq!(failure_info(&audit, Some(&explicit), 1).unwrap().hint, "too big: split the task");
        let ok: Value = serde_json::from_str(r#"{"role":"tester","errorCode":null,"verdict":"PASS"}"#).unwrap();
        assert!(failure_info(&ok, None, 1).is_none());
        let evs = audit_events(&audit, Some("agy:7".into()), 5, Some(&stalled));
        assert!(matches!(&evs[0], EventKind::Verdict { id, verdict } if id == "agy:7" && verdict == "FAIL"));
        assert!(matches!(&evs[1], EventKind::Failure { info, .. } if info.diagnosis == "STALLED"));
        match &evs[2] {
            EventKind::Alert(a) => {
                assert_eq!(a.code, "timeout");
                assert!(a.message.contains("stalled: retry once"));
            }
            k => panic!("{k:?}"),
        }
        // a PASS with no failure: verdict only
        let evs = audit_events(&ok, Some("agy:7".into()), 5, None);
        assert_eq!(evs.len(), 1);
        // verdict without an attributed agent is dropped
        assert!(audit_events(&ok, None, 5, None).is_empty());
    }

    #[test]
    fn finds_orphan_agy_and_ignores_electron_and_router_trees() {
        let ps = "\
  100     1  50000 /opt/homebrew/bin/bun /Users/u/.claude/bin/agy-route --role worker --cwd /p/repo --prompt-file /tmp/x
  101   100 204800 /opt/homebrew/bin/agy -p x --model gemini-4-hydrogen-low
  102   101  51200 node child
  200     1 102400 /opt/homebrew/bin/agy -p orphan-task
  201   200 102400 node orphan-helper
  300     1 300000 /Applications/Antigravity.app/Contents/Frameworks/Antigravity Helper.app/Contents/MacOS/Antigravity Helper --type=renderer
  301     1 200000 /Applications/Antigravity.app/Contents/MacOS/Electron
  400    50  90000 /opt/homebrew/bin/agy -p non-orphan-parent
";
        let procs = parse_ps(ps);
        let routers = find_routers(&procs);
        let orphans = find_orphan_agy(&procs, &routers);
        assert_eq!(orphans, vec![(200, 200)]);
    }

    #[test]
    fn standalone_audit_report_routes_to_boss_inbox() {
        let v: Value = serde_json::from_str(
            r#"{"run":"r-123","role":"worker","model":"gemini-4-hydrogen-low","status":"OK","durationMs":4000,"queuedMs":12,"responseChars":50}"#,
        )
        .unwrap();
        match audit_report_for(&v, None, "worker") {
            EventKind::Handoff { from, to, kind, title, body, .. } => {
                assert_eq!(from, "agy-audit:r-123");
                assert_eq!(to, None);
                assert_eq!(kind, ReportKind::Result);
                assert_eq!(title, "worker OK");
                assert!(body.contains("STATUS: OK"));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        let rosso: Value = serde_json::from_str(
            r#"{"run":"r-456","role":"worker","status":"OK","rossoJob":"demo"}"#,
        )
        .unwrap();
        match audit_report_for(&rosso, None, "worker") {
            EventKind::Handoff { kind, .. } => assert_eq!(kind, ReportKind::Report),
            other => panic!("unexpected event: {other:?}"),
        }

        match audit_report(&v, "agy:99".into(), ReportKind::Result) {
            EventKind::Handoff { from, to, kind, .. } => {
                assert_eq!(from, "agy:99");
                assert_eq!(to, None);
                assert_eq!(kind, ReportKind::Result);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn credits_aggregates_quota_hints_and_transcript_cost() {
        let mut qe = false;
        let mut qn = None;
        let mut rh = None;
        let exhausted: Value = serde_json::from_str(
            r#"{"errorCode":"QUOTA_EXHAUSTED","error":"Quota exhausted; resets at 00:00 UTC","resetHint":"00:00 UTC"}"#,
        )
        .unwrap();
        update_quota_from_audit(&exhausted, &mut qe, &mut qn, &mut rh);
        assert!(qe);
        assert!(qn.as_deref().unwrap().contains("Quota exhausted"));
        assert_eq!(rh.as_deref(), Some("00:00 UTC"));

        let ok: Value = serde_json::from_str(r#"{"status":"OK","responseChars":42}"#).unwrap();
        update_quota_from_audit(&ok, &mut qe, &mut qn, &mut rh);
        assert!(!qe);
        assert!(qn.is_none());
        assert!(rh.is_none());

        let dir = std::env::temp_dir().join(format!("office-credits-{}", std::process::id()));
        let proj = dir.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let tf = proj.join("sess.jsonl");
        std::fs::write(
            &tf,
            concat!(
                r#"{"uuid":"u1","message":{"id":"m1","model":"claude-sonnet-4-6","usage":{"input_tokens":1000000,"output_tokens":0}}}"#,
                "\n",
                r#"{"uuid":"u2","message":{"id":"m1","model":"claude-sonnet-4-6","usage":{"input_tokens":1000000,"output_tokens":0}}}"#,
                "\n"
            ),
        )
        .unwrap();
        let cfg = Config::default();
        let mut cache = HashMap::new();
        let cost = today_transcript_cost(&cfg, &dir, &mut cache);
        assert!(cost > 0.0, "expected positive transcript cost, got {cost}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn run_provider_cmd_handles_large_stdout_without_sigpipe_or_deadlock() {
        let out = run_provider_cmd("awk 'BEGIN{for(i=0;i<20000;i++) print \"ok-line\"}'");
        assert_eq!(out.as_deref(), Some("ok-line"));
    }

    #[cfg(unix)]
    #[test]
    fn run_provider_cmd_detaches_on_timeout_with_grandchild_holding_stdout() {
        let start = Instant::now();
        let out = run_provider_cmd_with_timeout("sleep 5 & echo hello", Duration::from_millis(150));
        assert!(out.is_none());
        assert!(start.elapsed() < Duration::from_secs(2), "hung waiting on grandchild stdout");
    }

    #[test]
    fn transcript_cost_cache_handles_append_truncation_and_rollover() {
        let dir = std::env::temp_dir().join(format!("office-tcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let proj = dir.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let tf = proj.join("sess.jsonl");
        let l1 = "{\"uuid\":\"u1\",\"message\":{\"id\":\"m1\",\"model\":\"claude-sonnet-4-6\",\"usage\":{\"input_tokens\":1000000,\"output_tokens\":0}}}\n";
        let l2 = "{\"uuid\":\"u2\",\"message\":{\"id\":\"m2\",\"model\":\"claude-sonnet-4-6\",\"usage\":{\"input_tokens\":1000000,\"output_tokens\":0}}}\n";
        std::fs::write(&tf, l1).unwrap();

        let cfg = Config::default();
        let cutoff = today_start_system_time();
        let mut cache = TranscriptCostCache::default();

        let c1 = cache.refresh_with_cutoff(&cfg, &dir, cutoff);
        assert!(c1 > 0.0);

        // Append a second message
        std::fs::write(&tf, format!("{l1}{l2}")).unwrap();
        let c2 = cache.refresh_with_cutoff(&cfg, &dir, cutoff);
        assert!((c2 - 2.0 * c1).abs() < 1e-6, "expected doubled cost after append: c1={c1}, c2={c2}");

        // Truncate back to l1
        std::fs::write(&tf, l1).unwrap();
        let c3 = cache.refresh_with_cutoff(&cfg, &dir, cutoff);
        assert!((c3 - c1).abs() < 1e-6, "expected reset cost after truncation: c1={c1}, c3={c3}");

        // Day rollover clears cache and excludes older files
        let next_day = cutoff + Duration::from_secs(86_400);
        let c4 = cache.refresh_with_cutoff(&cfg, &dir, next_day);
        assert_eq!(c4, 0.0);
        assert!(cache.files.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn accumulate_transcript_cost_evicts_fifo_without_double_counting_newest() {
        use std::fmt::Write as _;
        let mut jsonl = String::with_capacity((MAX_SEEN_KEYS + 10) * 120);
        for i in 0..=MAX_SEEN_KEYS {
            let _ = writeln!(
                jsonl,
                r#"{{"message":{{"id":"m{i}","model":"claude-sonnet-4-6","usage":{{"input_tokens":1000,"output_tokens":0}}}}}}"#
            );
        }
        // Duplicate of the newest message must not be double-counted.
        let _ = writeln!(
            jsonl,
            r#"{{"message":{{"id":"m{MAX_SEEN_KEYS}","model":"claude-sonnet-4-6","usage":{{"input_tokens":1000,"output_tokens":0}}}}}}"#
        );

        let cfg = Config::default();
        let mut seen: HashMap<Arc<str>, (u64, u64, u64, u64)> = HashMap::new();
        let mut seen_order: VecDeque<Arc<str>> = VecDeque::new();
        let mut total = 0.0;
        let mut reader = std::io::BufReader::new(jsonl.as_bytes());
        accumulate_transcript_cost(&mut reader, &mut seen, &mut seen_order, &mut total, &cfg, false);

        let expected = (MAX_SEEN_KEYS + 1) as f64 * cfg.cost_usd("claude-sonnet-4-6", 1000, 0, 0, 0);
        assert!(
            (total - expected).abs() < 1e-9,
            "newest message was double-counted: total={total}, expected={expected}"
        );
        assert_eq!(seen.len(), MAX_SEEN_KEYS);
        assert_eq!(seen_order.len(), MAX_SEEN_KEYS);
        assert!(!seen.contains_key("m0"), "oldest key must be evicted");
        assert!(
            seen.contains_key(format!("m{MAX_SEEN_KEYS}").as_str()),
            "newest key must be retained"
        );
    }

    #[test]
    fn detached_reader_guard_caps_and_releases() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let counter = AtomicUsize::new(0);
        let g1 = DetachedReaderGuard::try_acquire(&counter, 2).expect("1st");
        let g2 = DetachedReaderGuard::try_acquire(&counter, 2).expect("2nd");
        assert_eq!(counter.load(Ordering::Acquire), 2);
        assert!(
            DetachedReaderGuard::try_acquire(&counter, 2).is_none(),
            "3rd must be rejected at cap"
        );
        drop(g1);
        assert_eq!(counter.load(Ordering::Acquire), 1);
        let g3 = DetachedReaderGuard::try_acquire(&counter, 2).expect("re-acquire after drop");
        assert_eq!(counter.load(Ordering::Acquire), 2);
        drop(g2);
        drop(g3);
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }

    #[test]
    fn local_day_start_secs_subtracts_hms_and_saturates() {
        let base = 1_700_000_000u64;
        assert_eq!(local_day_start_secs(base, 0, 0, 0), base);
        assert_eq!(local_day_start_secs(base, 13, 45, 30), base - (13 * 3600 + 45 * 60 + 30));
        assert_eq!(local_day_start_secs(base, 23, 59, 59), base - 86_399);
        assert_eq!(local_day_start_secs(100, 1, 0, 0), 0);
    }

    #[test]
    fn transcript_cost_cache_preserves_entries_within_120s_cutoff_jitter() {
        let dir = std::env::temp_dir().join(format!("office-tjitter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let proj = dir.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let tf = proj.join("sess.jsonl");
        let l1 = "{\"uuid\":\"u1\",\"message\":{\"id\":\"m1\",\"model\":\"claude-sonnet-4-6\",\"usage\":{\"input_tokens\":1000000,\"output_tokens\":0}}}\n";
        std::fs::write(&tf, l1).unwrap();

        let cfg = Config::default();
        let cutoff = std::time::SystemTime::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap();
        let mut cache = TranscriptCostCache::default();

        let c1 = cache.refresh_with_cutoff(&cfg, &dir, cutoff);
        assert!(c1 > 0.0);
        assert_eq!(cache.day_cutoff, Some(cutoff));

        let jitter = cutoff + Duration::from_secs(119);
        let c2 = cache.refresh_with_cutoff(&cfg, &dir, jitter);
        assert!((c2 - c1).abs() < 1e-9, "expected jitter <120s to preserve cache: c1={c1}, c2={c2}");
        assert_eq!(cache.day_cutoff, Some(cutoff));

        let rollover = cutoff + Duration::from_secs(120);
        let _c3 = cache.refresh_with_cutoff(&cfg, &dir, rollover);
        assert_eq!(cache.day_cutoff, Some(rollover));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
