//! Antigravity native team/swarm watcher: scans `~/.gemini/antigravity/brain/*/.system_generated/swarm/`
//! for `members.json`, `swarm.json`, `plan.json`, `board.jsonl`, plus `walkthrough.md` / `implementation_plan.md`.
use super::short;
use office_core::model::{AgentKind, AgentState, ReportKind, SwarmMember, SwarmTeam};
use office_core::{config::Config, paths, Event, EventKind, SourceKind};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, UNIX_EPOCH};

const POLL_EVERY: Duration = Duration::from_secs(2);
const RECENT_MS: u64 = 15 * 60 * 1000;
const HEARTBEAT_MS: u64 = 30_000;
const BOARD_TAIL_LINES: usize = 20;
const MAX_REPORT_BYTES: usize = 16 * 1024;

pub fn brain_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".gemini/antigravity/brain")
}

fn short_conv(conv_id: &str) -> String {
    conv_id.chars().take(8).collect()
}

fn file_meta(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let mt = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
    Some((mt, meta.len()))
}

fn mtime_ms(path: &Path) -> Option<u64> {
    file_meta(path).map(|(mt, _)| mt)
}

fn read_json_bounded<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let f = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(1 << 20).read_to_end(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct SwarmMeta {
    backend: String,
    swarm_id: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct MembersFile {
    title: String,
    members: BTreeMap<String, RawMember>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct RawMember {
    conversation_id: String,
    role: String,
    model: String,
    applied_model: String,
    desired_model: String,
    phase: String,
    wake_mode: String,
    desired_state: String,
    killed: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct PlanFile {
    goal: Option<PlanGoal>,
    tasks: BTreeMap<String, Value>,
    threads: Vec<Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct PlanGoal {
    title: String,
    line: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct BoardEntry {
    seq: u64,
    agent: String,
    text: String,
    time: String,
}

fn read_board_tail(path: &Path) -> Vec<BoardEntry> {
    let Ok(mut f) = fs::File::open(path) else { return Vec::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let seek_start = len.saturating_sub(256 * 1024);
    if seek_start > 0 && f.seek(SeekFrom::Start(seek_start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if (&mut f).take(256 * 1024).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let slice = if seek_start > 0 {
        match buf.iter().position(|b| *b == b'\n') {
            Some(pos) => &buf[pos + 1..],
            None => return Vec::new(),
        }
    } else {
        &buf[..]
    };
    let raw = String::from_utf8_lossy(slice);
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(BOARD_TAIL_LINES);
    lines[start..]
        .iter()
        .filter_map(|l| serde_json::from_str::<BoardEntry>(l).ok())
        .collect()
}

fn pick_model(m: &RawMember) -> String {
    for candidate in [&m.applied_model, &m.model, &m.desired_model] {
        let t = candidate.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    String::new()
}

fn member_is_killed(m: &RawMember) -> bool {
    m.killed || m.phase.eq_ignore_ascii_case("KILLED") || m.desired_state.eq_ignore_ascii_case("KILLED")
}

fn member_state_str(m: &RawMember) -> String {
    if member_is_killed(m) {
        "killed".to_string()
    } else if m.wake_mode.eq_ignore_ascii_case("working") {
        "working".to_string()
    } else if !m.phase.is_empty() {
        m.phase.to_ascii_lowercase()
    } else {
        "idle".to_string()
    }
}

fn format_board_msg(entry: &BoardEntry) -> String {
    let time_part = entry
        .time
        .split_whitespace()
        .nth(1)
        .unwrap_or(entry.time.as_str())
        .trim();
    let body = short(&entry.text, 120);
    if time_part.is_empty() {
        format!("{}: {}", entry.agent, body)
    } else {
        format!("[{time_part}] {}: {body}", entry.agent)
    }
}

fn bounded_read(path: &Path) -> Option<String> {
    let f = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take((MAX_REPORT_BYTES + 4) as u64).read_to_end(&mut buf).ok()?;
    let raw = String::from_utf8_lossy(&buf);
    if raw.trim().is_empty() {
        return None;
    }
    if raw.len() <= MAX_REPORT_BYTES {
        Some(raw.into_owned())
    } else {
        let mut end = MAX_REPORT_BYTES;
        while !raw.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        Some(format!("{}\n\n… (truncated)", &raw[..end]))
    }
}

#[derive(Clone)]
struct ConvSnapshot {
    sig: [Option<(u64, u64)>; 4],
    swarm_meta: SwarmMeta,
    members_file: MembersFile,
    plan_file: PlanFile,
    board_entries: Vec<BoardEntry>,
}

#[derive(Clone, PartialEq, Eq)]
struct AgentSnapshot {
    label: Option<String>,
    parent: Option<String>,
    role: Option<String>,
    model: Option<String>,
    state: AgentState,
    activity: Option<String>,
}

#[derive(Default)]
pub struct SwarmScanner {
    last_teams: Vec<SwarmTeam>,
    active_agents: HashSet<String>,
    last_seq: HashMap<String, u64>,
    artifact_mtime: HashMap<PathBuf, u64>,
    conv_cache: HashMap<String, ConvSnapshot>,
    agent_snapshots: HashMap<String, AgentSnapshot>,
    agent_last_emit: HashMap<String, u64>,
    initialized: bool,
}

impl SwarmScanner {
    fn emit_agent_delta(&mut self, id: &str, snap: AgentSnapshot, now_ms: u64, out: &mut Vec<EventKind>) {
        let heartbeat_due = self
            .agent_last_emit
            .get(id)
            .is_none_or(|&last| now_ms.saturating_sub(last) >= HEARTBEAT_MS);
        let prev = self.agent_snapshots.get(id);
        let seen_changed = prev.is_none_or(|p| {
            p.label != snap.label || p.parent != snap.parent || p.role != snap.role || p.model != snap.model
        });
        let state_changed = prev.is_none_or(|p| p.state != snap.state || p.activity != snap.activity);

        if seen_changed || heartbeat_due {
            out.push(EventKind::AgentSeen {
                id: id.to_string(),
                kind: AgentKind::Agy,
                label: snap.label.clone(),
                parent: snap.parent.clone(),
                cwd: None,
                role: snap.role.clone(),
                model: snap.model.clone(),
                slot: None,
                pid: None,
                resume_id: None,
            });
        }
        if state_changed || heartbeat_due {
            out.push(EventKind::State {
                id: id.to_string(),
                state: snap.state,
                activity: snap.activity.clone(),
            });
        }
        if seen_changed || state_changed || heartbeat_due {
            self.agent_last_emit.insert(id.to_string(), now_ms);
        }
        self.agent_snapshots.insert(id.to_string(), snap);
    }

    /// Scan `brain_root` once and return all delta events.
    pub fn poll(&mut self, brain_root: &Path, now_ms: u64) -> Vec<EventKind> {
        let mut out = Vec::new();
        let mut teams: Vec<SwarmTeam> = Vec::new();
        let mut now_active: HashSet<String> = HashSet::new();
        let mut seen_convs: HashSet<String> = HashSet::new();

        let Ok(entries) = fs::read_dir(brain_root) else {
            return out;
        };

        let mut conv_dirs: Vec<(String, PathBuf)> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let path = e.path();
                if !path.is_dir() {
                    return None;
                }
                let conv_id = e.file_name().to_string_lossy().into_owned();
                Some((conv_id, path))
            })
            .collect();
        conv_dirs.sort_by(|a, b| a.0.cmp(&b.0));

        for (conv_id, conv_dir) in conv_dirs {
            let swarm_dir = conv_dir.join(".system_generated").join("swarm");
            let members_path = swarm_dir.join("members.json");
            let swarm_path = swarm_dir.join("swarm.json");
            let m_meta = file_meta(&members_path);
            let s_meta = file_meta(&swarm_path);
            if m_meta.is_none() && s_meta.is_none() {
                continue;
            }
            seen_convs.insert(conv_id.clone());

            let plan_path = swarm_dir.join("plan.json");
            let board_path = swarm_dir.join("board.jsonl");
            let p_meta = file_meta(&plan_path);
            let b_meta = file_meta(&board_path);

            let metas = [m_meta, s_meta, p_meta, b_meta];
            let updated_ms = metas.iter().flatten().map(|(mt, _)| *mt).max().unwrap_or(0);
            let sig = metas;

            let (swarm_meta, members_file, plan_file, board_entries) =
                if let Some(cached) = self.conv_cache.get(&conv_id).filter(|c| c.sig == sig) {
                    (
                        cached.swarm_meta.clone(),
                        cached.members_file.clone(),
                        cached.plan_file.clone(),
                        cached.board_entries.clone(),
                    )
                } else {
                    let prev = self.conv_cache.get(&conv_id);
                    let swarm_meta = if s_meta.is_some() {
                        read_json_bounded(&swarm_path)
                            .unwrap_or_else(|| prev.map(|c| c.swarm_meta.clone()).unwrap_or_default())
                    } else {
                        SwarmMeta::default()
                    };
                    let members_file = if m_meta.is_some() {
                        read_json_bounded(&members_path)
                            .unwrap_or_else(|| prev.map(|c| c.members_file.clone()).unwrap_or_default())
                    } else {
                        MembersFile::default()
                    };
                    let plan_file = if p_meta.is_some() {
                        read_json_bounded(&plan_path)
                            .unwrap_or_else(|| prev.map(|c| c.plan_file.clone()).unwrap_or_default())
                    } else {
                        PlanFile::default()
                    };
                    let board_entries = read_board_tail(&board_path);
                    self.conv_cache.insert(
                        conv_id.clone(),
                        ConvSnapshot {
                            sig,
                            swarm_meta: swarm_meta.clone(),
                            members_file: members_file.clone(),
                            plan_file: plan_file.clone(),
                            board_entries: board_entries.clone(),
                        },
                    );
                    (swarm_meta, members_file, plan_file, board_entries)
                };

            let mut last_posts: HashMap<String, String> = HashMap::new();
            let mut done_agents: HashSet<String> = HashSet::new();
            let mut max_seq = self.last_seq.get(&conv_id).copied().unwrap_or(0);
            let prev_seq = self.last_seq.get(&conv_id).copied();

            for entry in &board_entries {
                if !entry.text.trim().is_empty() {
                    last_posts.insert(entry.agent.clone(), short(&entry.text, 80));
                }
                if entry.text.contains("[done]") {
                    done_agents.insert(entry.agent.clone());
                }
                if entry.seq > max_seq {
                    max_seq = entry.seq;
                }
            }

            let sc = short_conv(&conv_id);
            let coord_id = format!("team:{sc}");
            let title = if members_file.title.trim().is_empty() {
                sc.clone()
            } else {
                members_file.title.trim().to_string()
            };
            let backend = if swarm_meta.backend.trim().is_empty() {
                "local".to_string()
            } else {
                swarm_meta.backend.trim().to_string()
            };
            let goal_title = plan_file
                .goal
                .as_ref()
                .map(|g| g.title.trim().to_string())
                .filter(|s| !s.is_empty());
            let goal_line = plan_file
                .goal
                .as_ref()
                .map(|g| g.line.trim().to_string())
                .filter(|s| !s.is_empty());

            let mut swarm_members: Vec<SwarmMember> = Vec::with_capacity(members_file.members.len());
            for (name, raw) in &members_file.members {
                let model = pick_model(raw);
                let state = member_state_str(raw);
                swarm_members.push(SwarmMember {
                    name: name.clone(),
                    role: raw.role.clone(),
                    model,
                    state,
                    killed: member_is_killed(raw),
                    conversation_id: raw.conversation_id.clone(),
                    last_post: last_posts.get(name).cloned(),
                });
            }
            // Coordinator first, then alphabetical.
            swarm_members.sort_by(|a, b| {
                let a_coord = a.role.eq_ignore_ascii_case("coordinator");
                let b_coord = b.role.eq_ignore_ascii_case("coordinator");
                b_coord.cmp(&a_coord).then_with(|| a.name.cmp(&b.name))
            });

            let has_live_member = swarm_members.iter().any(|m| !m.killed);
            let is_recent = updated_ms > 0 && now_ms.saturating_sub(updated_ms) <= RECENT_MS;
            let is_active = has_live_member || is_recent;

            let tasks_total = plan_file.tasks.len();
            let tasks_done = plan_file
                .tasks
                .keys()
                .filter(|task_name| {
                    done_agents.contains(*task_name)
                        || members_file
                            .members
                            .get(*task_name)
                            .is_some_and(|m| m.killed || m.phase.eq_ignore_ascii_case("DONE"))
                })
                .count();

            let recent_messages: Vec<String> = board_entries.iter().map(format_board_msg).collect();

            if is_active {
                teams.push(SwarmTeam {
                    id: conv_id.clone(),
                    title: title.clone(),
                    backend,
                    goal_title: goal_title.clone(),
                    goal_line: goal_line.clone(),
                    members: swarm_members.clone(),
                    tasks_total,
                    tasks_done,
                    recent_messages,
                    updated_ms,
                });

                // Emit coordinator AgentSeen + State.
                let coord_member = members_file.members.get("coordinator").or_else(|| {
                    members_file
                        .members
                        .values()
                        .find(|m| m.role.eq_ignore_ascii_case("coordinator"))
                });
                let any_worker_working = members_file
                    .members
                    .values()
                    .any(|m| !member_is_killed(m) && !m.role.eq_ignore_ascii_case("coordinator") && m.wake_mode.eq_ignore_ascii_case("working"));
                let coord_state = if !has_live_member {
                    AgentState::Done
                } else if coord_member.is_some_and(|m| m.wake_mode.eq_ignore_ascii_case("working")) {
                    AgentState::Thinking
                } else if any_worker_working {
                    AgentState::Delegating
                } else {
                    AgentState::Idle
                };
                let coord_activity = coord_member
                    .and_then(|_| last_posts.get("coordinator").cloned())
                    .or_else(|| goal_title.clone())
                    .unwrap_or_else(|| "coordinating".to_string());

                self.emit_agent_delta(
                    &coord_id,
                    AgentSnapshot {
                        label: Some(short(&title, 18)),
                        parent: None,
                        role: Some("coordinator".into()),
                        model: coord_member.map(pick_model).filter(|s| !s.is_empty()),
                        state: coord_state,
                        activity: Some(coord_activity),
                    },
                    now_ms,
                    &mut out,
                );
                now_active.insert(coord_id.clone());

                // Emit non-killed workers.
                for (name, raw) in &members_file.members {
                    if member_is_killed(raw) || raw.role.eq_ignore_ascii_case("coordinator") {
                        continue;
                    }
                    let wid = format!("team:{sc}:{name}");
                    let wstate = if raw.wake_mode.eq_ignore_ascii_case("working") {
                        AgentState::Running
                    } else if raw.phase.eq_ignore_ascii_case("DONE") {
                        AgentState::Done
                    } else {
                        AgentState::Idle
                    };
                    let wactivity = last_posts
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| raw.role.clone());
                    let model = pick_model(raw);

                    self.emit_agent_delta(
                        &wid,
                        AgentSnapshot {
                            label: Some(short(name, 18)),
                            parent: Some(coord_id.clone()),
                            role: Some(raw.role.clone()),
                            model: (!model.is_empty()).then_some(model),
                            state: wstate,
                            activity: Some(wactivity),
                        },
                        now_ms,
                        &mut out,
                    );
                    now_active.insert(wid);
                }
            }

            // Emit Handoff for new `[done]` board posts (only after initial scan).
            if self.initialized {
                let threshold = prev_seq.unwrap_or(0);
                for entry in &board_entries {
                    if entry.seq > threshold && entry.text.contains("[done]") {
                        let from = if entry.agent == "coordinator" {
                            coord_id.clone()
                        } else {
                            format!("team:{sc}:{}", entry.agent)
                        };
                        let to = if entry.agent == "coordinator" {
                            None
                        } else {
                            Some(coord_id.clone())
                        };
                        out.push(EventKind::Handoff {
                            from,
                            to,
                            kind: ReportKind::Report,
                            title: format!("{} — {} done", short(&title, 40), entry.agent),
                            body: entry.text.clone(),
                            brief: goal_line.clone().or_else(|| goal_title.clone()).unwrap_or_default(),
                        });
                    }
                }
            }
            self.last_seq.insert(conv_id.clone(), max_seq);

            // Emit Handoff for updated walkthrough.md / implementation_plan.md artifacts.
            for (fname, rkind) in [
                ("walkthrough.md", ReportKind::Result),
                ("implementation_plan.md", ReportKind::Report),
            ] {
                let art_path = conv_dir.join(fname);
                let Some(mt) = mtime_ms(&art_path) else { continue };
                let prev_mt = self.artifact_mtime.get(&art_path).copied();
                let should_emit = match prev_mt {
                    Some(prev) => mt > prev,
                    None => is_active && now_ms.saturating_sub(mt) <= RECENT_MS,
                };
                self.artifact_mtime.insert(art_path.clone(), mt);
                if should_emit {
                    if let Some(body) = bounded_read(&art_path) {
                        out.push(EventKind::Handoff {
                            from: coord_id.clone(),
                            to: None,
                            kind: rkind,
                            title: format!("{} — {fname}", short(&title, 48)),
                            body,
                            brief: goal_line.clone().or_else(|| goal_title.clone()).unwrap_or_default(),
                        });
                    }
                }
            }
        }

        // Emit Gone for any agent that dropped out of active set.
        let mut gone: Vec<String> = self.active_agents.difference(&now_active).cloned().collect();
        gone.sort();
        for id in gone {
            self.agent_snapshots.remove(&id);
            self.agent_last_emit.remove(&id);
            out.push(EventKind::Gone { id });
        }
        self.active_agents = now_active;
        self.conv_cache.retain(|cid, _| seen_convs.contains(cid));

        teams.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then_with(|| a.id.cmp(&b.id)));
        if teams != self.last_teams {
            self.last_teams = teams.clone();
            out.push(EventKind::TeamSync(teams));
        }

        self.initialized = true;
        out
    }
}

pub fn spawn(_cfg: &Config, tx: Sender<Event>) -> anyhow::Result<()> {
    let root = brain_dir();
    std::thread::Builder::new().name("agy-swarm".into()).spawn(move || {
        let mut scanner = SwarmScanner::default();
        loop {
            let now = paths::now_ms();
            for kind in scanner.poll(&root, now) {
                if tx.send(Event::now(SourceKind::AgyHook, kind)).is_err() {
                    return;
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

    fn write_fixture(root: &Path, conv_id: &str) -> PathBuf {
        let conv = root.join(conv_id);
        let swarm = conv.join(".system_generated").join("swarm");
        fs::create_dir_all(&swarm).unwrap();

        fs::write(
            swarm.join("swarm.json"),
            r#"{"version":1,"backend":"local","swarm_id":"abc12345-0000-0000-0000-000000000000"}"#,
        )
        .unwrap();

        fs::write(
            swarm.join("members.json"),
            r#"{
  "title": "Upgrade Office Swarm",
  "members": {
    "coordinator": {
      "conversation_id": "abc12345-0000-0000-0000-000000000000",
      "role": "coordinator",
      "phase": "RUNNING",
      "wake_mode": "mentions",
      "killed": false,
      "model": "gemini-4-hydrogen-medium",
      "applied_model": "gemini-4-hydrogen-medium"
    },
    "worker-a": {
      "conversation_id": "11111111-0000-0000-0000-000000000000",
      "role": "worker",
      "phase": "RUNNING",
      "wake_mode": "working",
      "killed": false,
      "model": "gemini-4-hydrogen-low"
    },
    "worker-b": {
      "conversation_id": "22222222-0000-0000-0000-000000000000",
      "role": "worker",
      "phase": "KILLED",
      "wake_mode": "working",
      "killed": true,
      "model": "gemini-4-hydrogen-low"
    }
  }
}"#,
        )
        .unwrap();

        fs::write(
            swarm.join("plan.json"),
            r#"{
  "goal": {
    "title": "Ship Swarm Watcher",
    "line": "Watch antigravity swarms and emit TeamSync."
  },
  "tasks": {
    "worker-a": "Build agy_swarm.rs",
    "worker-b": "Done task"
  },
  "threads": [{"id": "t1", "title": "Main"}]
}"#,
        )
        .unwrap();

        fs::write(
            swarm.join("board.jsonl"),
            concat!(
                r#"{"seq":1,"agent":"coordinator","text":"Starting swarm","time":"2026-12-01 10:00:00"}"#,
                "\n",
                r#"{"seq":2,"agent":"worker-a","text":"Implementing watcher","time":"2026-12-01 10:01:00"}"#,
                "\n"
            ),
        )
        .unwrap();

        conv
    }

    #[test]
    fn parses_swarm_fixtures_and_emits_team_sync_and_agents() {
        let dir = std::env::temp_dir().join(format!("office-agy-swarm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let conv = write_fixture(&dir, "abc12345-0000-0000-0000-000000000000");

        let mut scanner = SwarmScanner::default();
        let now = paths::now_ms();
        let events = scanner.poll(&dir, now);

        let teams = events
            .iter()
            .find_map(|e| match e {
                EventKind::TeamSync(t) => Some(t),
                _ => None,
            })
            .expect("expected TeamSync event");
        assert_eq!(teams.len(), 1);
        let team = &teams[0];
        assert_eq!(team.title, "Upgrade Office Swarm");
        assert_eq!(team.backend, "local");
        assert_eq!(team.goal_title.as_deref(), Some("Ship Swarm Watcher"));
        assert_eq!(team.tasks_total, 2);
        assert_eq!(team.tasks_done, 1); // worker-b is killed
        assert_eq!(team.members.len(), 3);
        assert_eq!(team.recent_messages.len(), 2);

        // Coordinator + non-killed worker-a emitted; killed worker-b omitted.
        let seen_ids: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                EventKind::AgentSeen { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert!(seen_ids.contains(&"team:abc12345"), "{seen_ids:?}");
        assert!(seen_ids.contains(&"team:abc12345:worker-a"), "{seen_ids:?}");
        assert!(!seen_ids.contains(&"team:abc12345:worker-b"), "{seen_ids:?}");

        // New [done] post emits Handoff.
        let board = conv.join(".system_generated/swarm/board.jsonl");
        let mut content = fs::read_to_string(&board).unwrap();
        content.push_str(
            r#"{"seq":3,"agent":"worker-a","text":"@coordinator [done] Watcher ready","time":"2026-12-01 10:02:00"}"#,
        );
        content.push('\n');
        fs::write(&board, content).unwrap();

        let events2 = scanner.poll(&dir, now + 2_000);
        let handoff = events2.iter().find_map(|e| match e {
            EventKind::Handoff { from, to, kind, title, body, .. } => Some((from, to, kind, title, body)),
            _ => None,
        });
        let (from, to, kind, title, body) = handoff.expect("expected Handoff for [done] post");
        assert_eq!(from, "team:abc12345:worker-a");
        assert_eq!(to.as_deref(), Some("team:abc12345"));
        assert_eq!(*kind, ReportKind::Report);
        assert!(title.contains("worker-a done"), "{title}");
        assert!(body.contains("[done]"), "{body}");

        // Killing all members + aging past 15 min emits AgentGone.
        fs::write(
            conv.join(".system_generated/swarm/members.json"),
            r#"{"title":"Upgrade Office Swarm","members":{"coordinator":{"role":"coordinator","killed":true},"worker-a":{"role":"worker","killed":true}}}"#,
        )
        .unwrap();
        let events3 = scanner.poll(&dir, now + RECENT_MS + 60_000);
        let gone: Vec<&str> = events3
            .iter()
            .filter_map(|e| match e {
                EventKind::Gone { id } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert!(gone.contains(&"team:abc12345"), "{gone:?}");
        assert!(gone.contains(&"team:abc12345:worker-a"), "{gone:?}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn handles_corrupt_missing_files_and_phase_killed_consistency() {
        let dir = std::env::temp_dir().join(format!("office-agy-swarm-edge-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let conv = dir.join("deadbeef-1111-2222-3333-444444444444");
        let swarm = conv.join(".system_generated").join("swarm");
        fs::create_dir_all(&swarm).unwrap();

        // Corrupt swarm.json + plan.json + mixed corrupt/valid board.jsonl; phase="KILLED" with killed=false.
        fs::write(swarm.join("swarm.json"), "{not-valid-json").unwrap();
        fs::write(swarm.join("plan.json"), "{also-broken").unwrap();
        fs::write(
            swarm.join("members.json"),
            r#"{"members":{"coordinator":{"role":"coordinator","killed":false},"w1":{"role":"worker","phase":"KILLED","killed":false},"w2":{"role":"worker","desired_state":"KILLED","killed":false}}}"#,
        )
        .unwrap();
        fs::write(
            swarm.join("board.jsonl"),
            "not-json\n{\"seq\":1,\"agent\":\"w1\",\"text\":\"@coordinator [done] old post\",\"time\":\"2026-12-01 10:00:00\"}\n",
        )
        .unwrap();

        let mut scanner = SwarmScanner::default();
        let now = paths::now_ms();
        let events = scanner.poll(&dir, now);

        // Initial scan must NOT emit Handoff for pre-existing [done] post.
        assert!(!events.iter().any(|e| matches!(e, EventKind::Handoff { .. })));

        // w1 and w2 have phase/desired_state KILLED, so neither is emitted as a live worker.
        let seen_ids: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                EventKind::AgentSeen { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(seen_ids, vec!["team:deadbeef"]);

        let teams = events
            .iter()
            .find_map(|e| match e {
                EventKind::TeamSync(t) => Some(t),
                _ => None,
            })
            .expect("TeamSync");
        assert_eq!(teams[0].backend, "local");
        assert!(teams[0].members.iter().filter(|m| m.name != "coordinator").all(|m| m.killed && m.state == "killed"));
        assert_eq!(teams[0].recent_messages.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_board_tail_seeks_handles_partial_first_line_and_invalid_utf8() {
        let dir = std::env::temp_dir().join(format!("office-agy-swarm-tail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let board = dir.join("board.jsonl");
        let mut data = Vec::new();
        // > 256 KiB prefix with invalid UTF-8 bytes so seek_start > 0 lands mid-file.
        data.extend(vec![b'x'; 270 * 1024]);
        data.extend_from_slice(&[0xff, 0xfe, b'\n']);
        for seq in 1..=3 {
            let line = format!(
                "{{\"seq\":{seq},\"agent\":\"worker-a\",\"text\":\"msg {seq}\",\"time\":\"2026-12-01 10:00:0{seq}\"}}\n"
            );
            data.extend_from_slice(line.as_bytes());
        }
        fs::write(&board, data).unwrap();

        let entries = read_board_tail(&board);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].seq, 1);
        assert_eq!(entries[2].seq, 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncated_json_retains_prior_snapshot_without_spurious_gone() {
        let dir = std::env::temp_dir().join(format!("office-agy-swarm-trunc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let conv = write_fixture(&dir, "abc12345-0000-0000-0000-000000000000");

        let mut scanner = SwarmScanner::default();
        let now = paths::now_ms();
        let ev1 = scanner.poll(&dir, now);
        assert!(ev1.iter().any(|e| matches!(e, EventKind::TeamSync(_))));

        // Truncate members.json (invalid JSON, different length) -> retain prior snapshot, no Gone.
        fs::write(conv.join(".system_generated/swarm/members.json"), "{broken").unwrap();
        let ev2 = scanner.poll(&dir, now + 2_000);
        assert!(!ev2.iter().any(|e| matches!(e, EventKind::Gone { .. })), "{ev2:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unchanged_active_poll_is_silent() {
        let dir = std::env::temp_dir().join(format!("office-agy-swarm-idle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _conv = write_fixture(&dir, "abc12345-0000-0000-0000-000000000000");

        let mut scanner = SwarmScanner::default();
        let now = paths::now_ms();
        assert!(!scanner.poll(&dir, now).is_empty());
        assert!(scanner.poll(&dir, now + 2_000).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn re_emits_agent_seen_and_state_after_gone() {
        let dir = std::env::temp_dir().join(format!("office-agy-swarm-revive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let conv = write_fixture(&dir, "abc12345-0000-0000-0000-000000000000");

        let mut scanner = SwarmScanner::default();
        let now = paths::now_ms();
        assert!(!scanner.poll(&dir, now).is_empty());

        // Kill all members and age past RECENT_MS -> Gone emitted.
        let members_path = conv.join(".system_generated/swarm/members.json");
        fs::write(
            &members_path,
            r#"{"title":"Upgrade Office Swarm","members":{"coordinator":{"role":"coordinator","killed":true},"worker-a":{"role":"worker","killed":true}}}"#,
        )
        .unwrap();
        let ev_gone = scanner.poll(&dir, now + RECENT_MS + 60_000);
        assert!(ev_gone.iter().any(|e| matches!(e, EventKind::Gone { id } if id == "team:abc12345:worker-a")));

        // Revive worker-a -> AgentSeen and State re-emitted.
        fs::write(
            &members_path,
            r#"{"title":"Upgrade Office Swarm","members":{"coordinator":{"role":"coordinator","killed":false},"worker-a":{"role":"worker","phase":"RUNNING","wake_mode":"working","killed":false}}}"#,
        )
        .unwrap();
        let ev_revive = scanner.poll(&dir, now + RECENT_MS + 62_000);
        assert!(ev_revive.iter().any(|e| matches!(e, EventKind::AgentSeen { id, .. } if id == "team:abc12345:worker-a")));
        assert!(ev_revive.iter().any(|e| matches!(e, EventKind::State { id, .. } if id == "team:abc12345:worker-a")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unchanged_agent_reemits_heartbeat_after_30s_and_not_before() {
        let dir = std::env::temp_dir().join(format!("office-agy-swarm-hb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _conv = write_fixture(&dir, "abc12345-0000-0000-0000-000000000000");

        let mut scanner = SwarmScanner::default();
        let now = paths::now_ms();
        assert!(!scanner.poll(&dir, now).is_empty());

        // Before HEARTBEAT_MS (30 s), unchanged agents must not be re-emitted.
        assert!(scanner.poll(&dir, now + 2_000).is_empty());
        assert!(scanner.poll(&dir, now + HEARTBEAT_MS - 1).is_empty());

        // At HEARTBEAT_MS, AgentSeen and State are re-emitted for each live agent.
        let hb = scanner.poll(&dir, now + HEARTBEAT_MS);
        for id in ["team:abc12345", "team:abc12345:worker-a"] {
            assert!(
                hb.iter().any(|e| matches!(e, EventKind::AgentSeen { id: eid, .. } if eid == id)),
                "expected AgentSeen heartbeat for {id}: {hb:?}"
            );
            assert!(
                hb.iter().any(|e| matches!(e, EventKind::State { id: eid, .. } if eid == id)),
                "expected State heartbeat for {id}: {hb:?}"
            );
        }

        // Next poll shortly after heartbeat is silent again.
        assert!(scanner.poll(&dir, now + HEARTBEAT_MS + 2_000).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn conv_snapshot_sig_detects_equal_sum_swap() {
        let dir = std::env::temp_dir().join(format!("office-agy-swarm-sig-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let conv = dir.join("abc12345-0000-0000-0000-000000000000");
        let swarm = conv.join(".system_generated").join("swarm");
        fs::create_dir_all(&swarm).unwrap();

        let members_path = swarm.join("members.json");
        let plan_path = swarm.join("plan.json");
        let swarm_path = swarm.join("swarm.json");

        fs::write(&swarm_path, r#"{"backend":"local"}"#).unwrap();
        let m1 = r#"{"title":"T","members":{"coordinator":{"role":"coordinator","wake_mode":"mentions","killed":false}}}"#;
        let p1 = r#"{"goal":{"title":"A","line":"L"}}"#;
        fs::write(&members_path, m1).unwrap();
        fs::write(&plan_path, p1).unwrap();

        // Keep max mtime identical across polls by anchoring swarm.json mtime in the future
        // and restoring members.json/plan.json mtimes after the equal-sum edit.
        let t_base = std::time::SystemTime::now() - Duration::from_secs(10);
        let t_max = t_base + Duration::from_secs(5);
        for (p, t) in [(&members_path, t_base), (&plan_path, t_base), (&swarm_path, t_max)] {
            fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
        }

        let mut scanner = SwarmScanner::default();
        let now = paths::now_ms();
        let ev1 = scanner.poll(&dir, now);
        assert!(ev1.iter().any(|e| matches!(e, EventKind::TeamSync(_))));

        // Swap 1 byte from members.json ("mentions" -> "working", -1) to plan.json ("A" -> "AB", +1)
        // so sum(len) and max(mtime) are unchanged.
        let m2 = r#"{"title":"T","members":{"coordinator":{"role":"coordinator","wake_mode":"working","killed":false}}}"#;
        let p2 = r#"{"goal":{"title":"AB","line":"L"}}"#;
        assert_eq!(m1.len() + p1.len(), m2.len() + p2.len());
        fs::write(&members_path, m2).unwrap();
        fs::write(&plan_path, p2).unwrap();
        for p in [&members_path, &plan_path] {
            fs::File::options().write(true).open(p).unwrap().set_modified(t_base).unwrap();
        }

        let ev2 = scanner.poll(&dir, now + 2_000);
        let teams = ev2
            .iter()
            .find_map(|e| match e {
                EventKind::TeamSync(t) => Some(t),
                _ => None,
            })
            .expect("equal-sum swap must invalidate ConvSnapshot cache");
        assert_eq!(teams[0].goal_title.as_deref(), Some("AB"));
        assert!(ev2.iter().any(|e| matches!(e, EventKind::State { id, state: AgentState::Thinking, .. } if id == "team:abc12345")));
        let _ = fs::remove_dir_all(&dir);
    }
}
