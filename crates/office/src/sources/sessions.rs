//! Session metadata: reads `~/.claude/sessions/*.json` (`{pid, sessionId, entrypoint, cwd}`)
//! every 3 s, tracks live Claude processes + inclusive RSS via `ps`, and emits Gone when closed.
use office_core::model::AgentKind;
use office_core::{config::Config, paths, Event, EventKind, SourceKind};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::Duration;

const POLL_EVERY: Duration = Duration::from_secs(3);
const MAX_FILES: usize = 256;
const HEARTBEAT_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMeta {
    pub id: String,
    pub pid: u32,
    pub entrypoint: String,
    pub cwd: Option<String>,
}

/// `$OFFICE_SESSIONS_DIR`, else `~/.claude/sessions`.
pub fn sessions_dir() -> PathBuf {
    match std::env::var_os("OFFICE_SESSIONS_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => paths::claude_dir().join("sessions"),
    }
}

/// Sort by mtime descending (ties broken by path for determinism), keep at most `max` paths.
fn newest_first(mut entries: Vec<(std::time::SystemTime, PathBuf)>, max: usize) -> Vec<PathBuf> {
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    entries.into_iter().take(max).map(|(_, p)| p).collect()
}

/// Parsed metadata for every readable session file in `dir`.
pub fn scan_meta(dir: &Path) -> Vec<SessionMeta> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    let entries: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                return None;
            }
            let mtime = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            Some((mtime, p))
        })
        .collect();
    for p in newest_first(entries, MAX_FILES) {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let Some(sid) = v.get("sessionId").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let pid = v.get("pid").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
        let entrypoint = v.get("entrypoint").and_then(Value::as_str).unwrap_or("").to_string();
        let cwd = v.get("cwd").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        out.push(SessionMeta { id: sid.to_string(), pid, entrypoint, cwd });
    }
    out
}

/// `(cc:<sessionId>, entrypoint)` for every readable session file.
#[cfg(test)]
pub fn scan(dir: &Path) -> Vec<(String, String)> {
    scan_meta(dir)
        .into_iter()
        .filter(|m| !m.entrypoint.is_empty())
        .map(|m| (format!("cc:{}", m.id), m.entrypoint))
        .collect()
}

/// Parse `ps -axo pid=,ppid=,rss=,comm=` output and compute inclusive `self + descendants` RSS
/// in MB (`kb / 1024`) for every live PID present in `ps_text`.
pub fn rss_by_pid(ps_text: &str) -> HashMap<u32, u32> {
    let mut self_rss: HashMap<u32, u64> = HashMap::new();
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for line in ps_text.lines() {
        let mut it = line.split_whitespace();
        let (Some(pid_s), Some(ppid_s), Some(rss_s)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        let (Ok(pid), Ok(ppid), Ok(rss_kb)) = (pid_s.parse::<u32>(), ppid_s.parse::<u32>(), rss_s.parse::<u64>()) else {
            continue;
        };
        self_rss.insert(pid, rss_kb);
        kids.entry(ppid).or_default().push(pid);
    }

    // Post-order once per process: recomputing every descendant tree for every root made
    // snapshots quadratic in the number of running processes.
    let mut totals = HashMap::with_capacity(self_rss.len());
    let mut visiting = HashSet::new();
    let mut has_cycle = false;
    for &root in self_rss.keys() {
        if totals.contains_key(&root) {
            continue;
        }
        let mut stack = vec![(root, false)];
        while let Some((pid, expanded)) = stack.pop() {
            if totals.contains_key(&pid) {
                continue;
            }
            if expanded {
                visiting.remove(&pid);
                let mut total = self_rss.get(&pid).copied().unwrap_or(0);
                for child in kids.get(&pid).into_iter().flatten() {
                    total = total.saturating_add(totals.get(child).copied().unwrap_or(0));
                }
                totals.insert(pid, total);
            } else if visiting.insert(pid) {
                stack.push((pid, true));
                for &child in kids.get(&pid).into_iter().flatten().rev() {
                    if self_rss.contains_key(&child) {
                        if visiting.contains(&child) {
                            has_cycle = true;
                        } else {
                            stack.push((child, false));
                        }
                    }
                }
            }
        }
    }
    // Real process parentage is acyclic. Keep the old cycle-safe semantics for malformed
    // snapshots without slowing down the normal path.
    if has_cycle {
        for (&root, &root_kb) in &self_rss {
            let mut total = root_kb;
            let mut stack = vec![root];
            let mut visited = HashSet::from([root]);
            while let Some(pid) = stack.pop() {
                if let Some(children) = kids.get(&pid) {
                    for &child in children {
                        if visited.insert(child) {
                            total = total.saturating_add(self_rss.get(&child).copied().unwrap_or(0));
                            stack.push(child);
                        }
                    }
                }
            }
            totals.insert(root, total);
        }
    }
    totals.into_iter().map(|(pid, kb)| (pid, (kb / 1024) as u32)).collect()
}

/// Parse `ps -axo pid=,ppid=,rss=,command=` lines into `(pid, command)`.
pub fn parse_ps_commands(ps_text: &str) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for line in ps_text.lines() {
        let trimmed = line.trim_start();
        let Some((pid_s, rest)) = trimmed.split_once(char::is_whitespace) else { continue };
        let Ok(pid) = pid_s.parse::<u32>() else { continue };
        let rest = rest.trim_start();
        let Some((_, rest)) = rest.split_once(char::is_whitespace) else { continue };
        let rest = rest.trim_start();
        let Some((_, cmd)) = rest.split_once(char::is_whitespace) else { continue };
        let cmd = cmd.trim_start();
        if !cmd.is_empty() {
            out.push((pid, cmd.to_string()));
        }
    }
    out
}

fn is_claude_cmd(cmd: &str) -> bool {
    super::control::is_killable_agent_cmd("", cmd) && (cmd.contains("claude") || cmd.contains("Claude"))
}

/// True when `cmd` contains `cwd` as a whole path token (optionally after `--flag=` and quotes,
/// ignoring a trailing slash). Substring matches such as `/a/repo` in `/a/repo-two` do not count.
fn cmd_has_cwd_token(cmd: &str, cwd: &str) -> bool {
    let want = cwd.trim_end_matches('/');
    if want.is_empty() {
        return false;
    }
    cmd.split_whitespace().any(|tok| {
        let tok = tok.split_once('=').map_or(tok, |(_, v)| v);
        tok.trim_matches(|c| c == '"' || c == '\'').trim_end_matches('/') == want
    })
}

fn is_live_claude(pid: u32, cmds: &[(u32, String)], rss: &HashMap<u32, u32>) -> bool {
    pid > 1 && rss.contains_key(&pid) && cmds.iter().any(|(p, cmd)| *p == pid && is_claude_cmd(cmd))
}

/// Like `resolve_live_pid`, but never returns a pid in `claimed`.
fn resolve_live_pid_excluding(
    meta: &SessionMeta,
    cmds: &[(u32, String)],
    rss: &HashMap<u32, u32>,
    claimed: &HashSet<u32>,
) -> u32 {
    let usable = |pid: u32| !claimed.contains(&pid) && is_live_claude(pid, cmds, rss);
    if usable(meta.pid) {
        return meta.pid;
    }
    if !meta.id.is_empty() {
        if let Some((pid, _)) = cmds.iter().find(|(pid, cmd)| usable(*pid) && cmd.contains(&meta.id)) {
            return *pid;
        }
    }
    if let Some(cwd) = meta.cwd.as_deref().filter(|c| c.len() > 1 && !c.trim_end_matches('/').is_empty()) {
        if let Some((pid, _)) = cmds.iter().find(|(pid, cmd)| usable(*pid) && cmd_has_cwd_token(cmd, cwd)) {
            return *pid;
        }
    }
    0
}

/// Resolve a live PID for `meta`: returns `meta.pid` when it is alive in `rss` and its command line
/// is a Claude process (guards against pid reuse), otherwise searches `cmds` for a live Claude
/// process whose command line contains `meta.id` or the exact `meta.cwd` path token.
pub fn resolve_live_pid(meta: &SessionMeta, cmds: &[(u32, String)], rss: &HashMap<u32, u32>) -> u32 {
    resolve_live_pid_excluding(meta, cmds, rss, &HashSet::new())
}

/// Assign a live pid to each meta (0 = none) so that no pid is mapped to two sessions.
/// Direct pid matches are claimed first (earlier metas win); fallbacks only use unclaimed pids.
fn assign_pids(metas: &[SessionMeta], cmds: &[(u32, String)], rss: &HashMap<u32, u32>) -> Vec<u32> {
    let mut claimed = HashSet::new();
    let mut out = vec![0u32; metas.len()];
    for (i, m) in metas.iter().enumerate() {
        if is_live_claude(m.pid, cmds, rss) && claimed.insert(m.pid) {
            out[i] = m.pid;
        }
    }
    for (i, m) in metas.iter().enumerate() {
        if out[i] == 0 {
            let pid = resolve_live_pid_excluding(m, cmds, rss, &claimed);
            if pid != 0 {
                claimed.insert(pid);
                out[i] = pid;
            }
        }
    }
    out
}

#[derive(Default)]
struct PollCache {
    seen_live: HashMap<String, u32>,
    last_meta: HashMap<String, (u32, Option<String>, String)>,
    last_rss: HashMap<String, u32>,
    last_nonlive_ep: HashMap<String, String>,
    last_emit_ms: HashMap<String, u64>,
}

fn poll_step(
    metas: Vec<SessionMeta>,
    ps_text: &str,
    now_ms: u64,
    cache: &mut PollCache,
    tx: &Sender<Event>,
) -> bool {
    let rss = rss_by_pid(ps_text);
    let cmds = parse_ps_commands(ps_text);
    let pids = assign_pids(&metas, &cmds, &rss);
    let mut current_ids = HashSet::with_capacity(metas.len());
    for (meta, pid) in metas.into_iter().zip(pids) {
        let id = format!("cc:{}", meta.id);
        current_ids.insert(id.clone());
        if pid > 1 && rss.contains_key(&pid) {
            let rss_mb = rss[&pid];
            cache.last_nonlive_ep.remove(&id);
            let meta_key = (pid, meta.cwd.clone(), meta.entrypoint.clone());
            let heartbeat_due = cache
                .last_emit_ms
                .get(&id)
                .is_none_or(|&last| now_ms.saturating_sub(last) >= HEARTBEAT_MS);
            let meta_changed = cache.last_meta.get(&id) != Some(&meta_key);
            if meta_changed || heartbeat_due {
                if tx
                    .send(Event::now(
                        SourceKind::ClaudeHook,
                        EventKind::AgentSeen {
                            id: id.clone(),
                            kind: AgentKind::Claude,
                            label: None,
                            parent: None,
                            cwd: meta.cwd,
                            role: None,
                            model: None,
                            slot: None,
                            pid: Some(pid),
                            resume_id: Some(meta.id),
                        },
                    ))
                    .is_err()
                {
                    return false;
                }
                if meta_changed
                    && !meta.entrypoint.is_empty()
                    && tx
                        .send(Event::now(
                            SourceKind::ClaudeHook,
                            EventKind::Entrypoint {
                                id: id.clone(),
                                entrypoint: meta.entrypoint.clone(),
                            },
                        ))
                        .is_err()
                {
                    return false;
                }
                cache.last_meta.insert(id.clone(), meta_key);
            }
            let rss_changed = cache.last_rss.get(&id).copied() != Some(rss_mb);
            if rss_changed {
                if tx
                    .send(Event::now(
                        SourceKind::ClaudeHook,
                        EventKind::Resources { id: id.clone(), rss_mb },
                    ))
                    .is_err()
                {
                    return false;
                }
                cache.last_rss.insert(id.clone(), rss_mb);
            }
            if meta_changed || rss_changed || heartbeat_due {
                cache.last_emit_ms.insert(id.clone(), now_ms);
            }
            cache.seen_live.insert(id, pid);
        } else if pid == 0
            && !meta.entrypoint.is_empty()
            && cache.last_nonlive_ep.get(&id).map(String::as_str) != Some(meta.entrypoint.as_str())
        {
            if tx
                .send(Event::now(
                    SourceKind::ClaudeHook,
                    EventKind::Entrypoint {
                        id: id.clone(),
                        entrypoint: meta.entrypoint.clone(),
                    },
                ))
                .is_err()
            {
                return false;
            }
            cache.last_nonlive_ep.insert(id, meta.entrypoint);
        }
    }

    let gone: Vec<String> = cache
        .seen_live
        .iter()
        .filter(|(_, pid)| !rss.contains_key(pid))
        .map(|(id, _)| id.clone())
        .collect();
    for id in gone {
        cache.seen_live.remove(&id);
        cache.last_meta.remove(&id);
        cache.last_rss.remove(&id);
        cache.last_nonlive_ep.remove(&id);
        cache.last_emit_ms.remove(&id);
        if tx
            .send(Event::now(SourceKind::ClaudeHook, EventKind::Gone { id }))
            .is_err()
        {
            return false;
        }
    }
    cache
        .last_nonlive_ep
        .retain(|id, _| current_ids.contains(id) || cache.seen_live.contains_key(id));
    true
}

pub fn spawn(_cfg: &Config, tx: Sender<Event>) -> anyhow::Result<()> {
    let dir = sessions_dir();
    std::thread::Builder::new().name("sessions".into()).spawn(move || {
        let mut cache = PollCache::default();
        loop {
            let metas = scan_meta(&dir);
            if !metas.is_empty() || !cache.seen_live.is_empty() {
                let ps_out = Command::new("/bin/ps")
                    .args(["-axo", "pid=,ppid=,rss=,command="])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output();
                if let Ok(out) = ps_out {
                    if out.status.success() {
                        let ps_text = String::from_utf8_lossy(&out.stdout);
                        if !poll_step(metas, &ps_text, paths::now_ms(), &mut cache, &tx) {
                            return;
                        }
                    }
                }
            }
            std::thread::sleep(POLL_EVERY);
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_session_files() {
        let d = std::env::temp_dir().join(format!("office-sessions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("1.json"), r#"{"pid":1,"sessionId":"abc","entrypoint":"claude-desktop","cwd":"/x"}"#).unwrap();
        std::fs::write(d.join("2.json"), r#"{"pid":2,"sessionId":"def","entrypoint":"cli"}"#).unwrap();
        std::fs::write(d.join("3.json"), "junk").unwrap();
        std::fs::write(d.join("4.json"), r#"{"pid":4}"#).unwrap();
        let mut v = scan(&d);
        v.sort();
        assert_eq!(v, vec![("cc:abc".to_string(), "claude-desktop".to_string()), ("cc:def".to_string(), "cli".to_string())]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn scans_session_meta_with_optional_fields() {
        let d = std::env::temp_dir().join(format!("office-sessions-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("1.json"), r#"{"pid":42,"sessionId":"abc","entrypoint":"claude-desktop","cwd":"/x/repo"}"#).unwrap();
        std::fs::write(d.join("2.json"), r#"{"sessionId":"def","entrypoint":"cli"}"#).unwrap();
        std::fs::write(d.join("3.json"), r#"{"pid":99,"sessionId":"ghi"}"#).unwrap();
        std::fs::write(d.join("4.json"), r#"{"pid":4}"#).unwrap();
        let mut metas = scan_meta(&d);
        metas.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(
            metas,
            vec![
                SessionMeta { id: "abc".into(), pid: 42, entrypoint: "claude-desktop".into(), cwd: Some("/x/repo".into()) },
                SessionMeta { id: "def".into(), pid: 0, entrypoint: "cli".into(), cwd: None },
                SessionMeta { id: "ghi".into(), pid: 99, entrypoint: String::new(), cwd: None },
            ]
        );
        let mut pairs = scan(&d);
        pairs.sort();
        assert_eq!(pairs, vec![("cc:abc".into(), "claude-desktop".into()), ("cc:def".into(), "cli".into())]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn computes_inclusive_rss_and_guards_cycles() {
        let ps = "\
  100     1  2048 claude
  101   100  1024 node
  102   101  4096 rg
  200     1   512 zsh
  300   301  1024 loop_a
  301   300  2048 loop_b
";
        let rss = rss_by_pid(ps);
        assert_eq!(rss.get(&100), Some(&7)); // 2 + 1 + 4 MB
        assert_eq!(rss.get(&101), Some(&5)); // 1 + 4 MB
        assert_eq!(rss.get(&102), Some(&4));
        assert_eq!(rss.get(&200), Some(&0)); // < 1024 KB still present as 0 MB
        assert_eq!(rss.get(&300), Some(&3)); // cycle-safe: 1 + 2 MB
        assert_eq!(rss.get(&301), Some(&3));
        assert_eq!(rss.get(&999), None);
    }

    #[test]
    fn resolves_live_pid_from_ps_commands_when_missing() {
        let ps = "\
  100     1  4096 /bin/zsh -lic claude --resume sid-1
  101     1  8192 /Users/u/Library/Application Support/Claude/claude-code/2.1.330/abc/claude --resume sid-1
  102     1  6144 /opt/homebrew/bin/claude --cwd /Users/u/repo-two
";
        let rss = rss_by_pid(ps);
        let cmds = parse_ps_commands(ps);

        let by_sid = SessionMeta {
            id: "sid-1".into(),
            pid: 0,
            entrypoint: "cli".into(),
            cwd: Some("/Users/u/other".into()),
        };
        assert_eq!(resolve_live_pid(&by_sid, &cmds, &rss), 101);

        let by_cwd = SessionMeta {
            id: "sid-2".into(),
            pid: 0,
            entrypoint: "cli".into(),
            cwd: Some("/Users/u/repo-two".into()),
        };
        assert_eq!(resolve_live_pid(&by_cwd, &cmds, &rss), 102);

        let explicit = SessionMeta {
            id: "sid-3".into(),
            pid: 102,
            entrypoint: "cli".into(),
            cwd: None,
        };
        assert_eq!(resolve_live_pid(&explicit, &cmds, &rss), 102);

        // Dead pid / pid <= 1 / non-claude command must not match.
        let non_claude_ps = "  201     1   1024 /bin/zsh -c 'cd /Users/u/repo-three && echo sid-4'\n";
        let non_claude_rss = rss_by_pid(non_claude_ps);
        let non_claude_cmds = parse_ps_commands(non_claude_ps);
        let dead = SessionMeta {
            id: "sid-4".into(),
            pid: 9999,
            entrypoint: "cli".into(),
            cwd: Some("/Users/u/repo-three".into()),
        };
        assert_eq!(resolve_live_pid(&dead, &non_claude_cmds, &non_claude_rss), 0);

        let init_pid = SessionMeta {
            id: "sid-4".into(),
            pid: 1,
            entrypoint: "cli".into(),
            cwd: None,
        };
        let mut rss_with_1 = non_claude_rss;
        rss_with_1.insert(1, 500);
        assert_eq!(resolve_live_pid(&init_pid, &non_claude_cmds, &rss_with_1), 0);
    }

    #[test]
    fn newest_first_keeps_most_recent() {
        use std::time::{Duration, UNIX_EPOCH};
        let e: Vec<_> = (0..5u64).map(|i| (UNIX_EPOCH + Duration::from_secs(i), PathBuf::from(format!("{i}.json")))).collect();
        assert_eq!(newest_first(e, 2), vec![PathBuf::from("4.json"), PathBuf::from("3.json")]);
    }

    #[test]
    fn cwd_token_is_exact() {
        assert!(cmd_has_cwd_token("claude --cwd /a/repo", "/a/repo"));
        assert!(cmd_has_cwd_token("claude --cwd=/a/repo/", "/a/repo"));
        assert!(!cmd_has_cwd_token("claude --cwd /a/repo-two", "/a/repo"));
        assert!(!cmd_has_cwd_token("claude /a/repo/sub", "/a/repo"));
        assert!(!cmd_has_cwd_token("claude /", "/"));
    }

    #[test]
    fn reused_pid_with_non_claude_cmd_rejected() {
        let ps = "  300     1  1024 /usr/bin/vim notes.txt\n";
        let rss = rss_by_pid(ps);
        let cmds = parse_ps_commands(ps);
        let m = SessionMeta { id: "s".into(), pid: 300, entrypoint: "cli".into(), cwd: None };
        assert_eq!(resolve_live_pid(&m, &cmds, &rss), 0);
    }

    #[test]
    fn one_pid_never_maps_to_two_sessions() {
        let ps = "  400     1  2048 /opt/homebrew/bin/claude --cwd /w/proj\n";
        let rss = rss_by_pid(ps);
        let cmds = parse_ps_commands(ps);
        let a = SessionMeta { id: "a".into(), pid: 0, entrypoint: "cli".into(), cwd: Some("/w/proj".into()) };
        let b = SessionMeta { id: "b".into(), pid: 0, entrypoint: "cli".into(), cwd: Some("/w/proj".into()) };
        assert_eq!(assign_pids(&[a.clone(), b.clone()], &cmds, &rss), vec![400, 0]);
        // direct pid owner beats an earlier cwd-fallback claimant
        let c = SessionMeta { id: "c".into(), pid: 400, ..b };
        assert_eq!(assign_pids(&[a, c], &cmds, &rss), vec![0, 400]);
    }

    #[test]
    fn poll_step_emits_only_resources_on_rss_delta_and_clears_caches_on_gone() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut cache = PollCache::default();
        let meta = SessionMeta {
            id: "s1".into(),
            pid: 500,
            entrypoint: "cli".into(),
            cwd: Some("/p/repo".into()),
        };
        let ps1 = "  500     1  2048 /opt/homebrew/bin/claude --cwd /p/repo\n";
        assert!(poll_step(vec![meta.clone()], ps1, 1_000, &mut cache, &tx));
        let evs1: Vec<_> = rx.try_iter().map(|e| e.kind).collect();
        assert_eq!(evs1.len(), 3);
        assert!(matches!(evs1[0], EventKind::AgentSeen { .. }));
        assert!(matches!(evs1[1], EventKind::Entrypoint { .. }));
        assert!(matches!(evs1[2], EventKind::Resources { rss_mb: 2, .. }));

        // Identical poll emits nothing
        assert!(poll_step(vec![meta.clone()], ps1, 4_000, &mut cache, &tx));
        assert_eq!(rx.try_iter().count(), 0);

        // RSS-only delta emits only Resources
        let ps2 = "  500     1  4096 /opt/homebrew/bin/claude --cwd /p/repo\n";
        assert!(poll_step(vec![meta], ps2, 7_000, &mut cache, &tx));
        let evs2: Vec<_> = rx.try_iter().map(|e| e.kind).collect();
        assert_eq!(evs2.len(), 1);
        assert!(matches!(evs2[0], EventKind::Resources { rss_mb: 4, .. }));

        // Process gone emits Gone and clears all caches
        assert!(poll_step(vec![], "", 10_000, &mut cache, &tx));
        let evs3: Vec<_> = rx.try_iter().map(|e| e.kind).collect();
        assert_eq!(evs3.len(), 1);
        assert!(matches!(&evs3[0], EventKind::Gone { id } if id == "cc:s1"));
        assert!(cache.seen_live.is_empty());
        assert!(cache.last_meta.is_empty());
        assert!(cache.last_rss.is_empty());
        assert!(cache.last_nonlive_ep.is_empty());
        assert!(cache.last_emit_ms.is_empty());
    }

    #[test]
    fn poll_step_reemits_live_session_heartbeat_after_30s_and_not_before() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut cache = PollCache::default();
        let meta = SessionMeta {
            id: "s-hb".into(),
            pid: 501,
            entrypoint: "cli".into(),
            cwd: Some("/p/repo".into()),
        };
        let ps = "  501     1  2048 /opt/homebrew/bin/claude --cwd /p/repo\n";
        let t0 = 10_000;
        assert!(poll_step(vec![meta.clone()], ps, t0, &mut cache, &tx));
        assert_eq!(rx.try_iter().count(), 3);

        // Before 30 s, unchanged session is silent.
        assert!(poll_step(vec![meta.clone()], ps, t0 + 3_000, &mut cache, &tx));
        assert!(poll_step(vec![meta.clone()], ps, t0 + HEARTBEAT_MS - 1, &mut cache, &tx));
        assert_eq!(rx.try_iter().count(), 0);

        // At 30 s, AgentSeen heartbeat is re-emitted.
        assert!(poll_step(vec![meta.clone()], ps, t0 + HEARTBEAT_MS, &mut cache, &tx));
        let evs: Vec<_> = rx.try_iter().map(|e| e.kind).collect();
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0], EventKind::AgentSeen { id, .. } if id == "cc:s-hb"));

        // Silent again right after heartbeat.
        assert!(poll_step(vec![meta], ps, t0 + HEARTBEAT_MS + 3_000, &mut cache, &tx));
        assert_eq!(rx.try_iter().count(), 0);
    }

    #[test]
    fn poll_step_prunes_nonlive_entrypoint_when_session_disappears() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut cache = PollCache::default();
        let dead = SessionMeta {
            id: "s-dead".into(),
            pid: 0,
            entrypoint: "cli".into(),
            cwd: None,
        };
        assert!(poll_step(vec![dead.clone()], "", 1_000, &mut cache, &tx));
        assert_eq!(rx.try_iter().count(), 1);
        assert_eq!(cache.last_nonlive_ep.get("cc:s-dead").map(String::as_str), Some("cli"));

        // Session disappears without ever going live -> pruned from last_nonlive_ep.
        assert!(poll_step(vec![], "", 4_000, &mut cache, &tx));
        assert!(cache.last_nonlive_ep.is_empty());

        // If it reappears later, Entrypoint is emitted again.
        assert!(poll_step(vec![dead], "", 7_000, &mut cache, &tx));
        let evs: Vec<_> = rx.try_iter().map(|e| e.kind).collect();
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0], EventKind::Entrypoint { id, entrypoint } if id == "cc:s-dead" && entrypoint == "cli"));
    }
}
