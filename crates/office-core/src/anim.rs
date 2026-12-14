//! Deterministic A1 animation, queue, interaction, and pacing helpers.
//!
//! Pure functions over `(&Scene, &Agent, now_ms, reduced_motion)` using seeded FNV-1a hashing.

use crate::model::{Agent, AgentId, AgentState, QueueTicket, Scene};

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Seeded FNV-1a 64-bit hash for deterministic per-agent/per-phase animation selection.
pub fn fnv1a_seeded(seed: u64, bytes: &[u8]) -> u64 {
    let mut h = FNV_OFFSET_BASIS ^ seed;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QueueActivity {
    LineWait,
    CheckWatch,
    ReadDoc,
    SipCoffee,
    Fidget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEntry {
    pub agent_id: AgentId,
    pub pos: u32,
    pub since_ms: u64,
    pub repo_busy: bool,
    pub activity: QueueActivity,
}

/// Ordered list of queued agents combining `AgentState::Queued` and `Scene::queue_tickets`.
pub fn queue_entries(scene: &Scene, now_ms: u64, reduced_motion: bool) -> Vec<QueueEntry> {
    let mut items: Vec<(&Agent, Option<&QueueTicket>)> = scene
        .agents
        .values()
        .filter(|a| a.state == AgentState::Queued)
        .map(|a| (a, scene.queue_tickets.get(&a.id)))
        .collect();

    items.sort_by(|(a, ta), (b, tb)| {
        let pa = ta.map(|t| t.pos).unwrap_or(u32::MAX);
        let pb = tb.map(|t| t.pos).unwrap_or(u32::MAX);
        pa.cmp(&pb)
            .then_with(|| a.last_event_ms.cmp(&b.last_event_ms))
            .then_with(|| a.id.cmp(&b.id))
    });

    items
        .into_iter()
        .enumerate()
        .map(|(idx, (agent, ticket))| {
            let pos = ticket.map(|t| t.pos).unwrap_or((idx + 1) as u32);
            let since_ms = ticket.map(|t| t.since_ms).unwrap_or(agent.last_event_ms);
            let repo_busy = ticket.map(|t| t.repo_busy).unwrap_or(false);
            let activity = queue_activity(agent, now_ms, reduced_motion);
            QueueEntry {
                agent_id: agent.id.clone(),
                pos,
                since_ms,
                repo_busy,
                activity,
            }
        })
        .collect()
}

pub fn queue_activity(agent: &Agent, now_ms: u64, reduced_motion: bool) -> QueueActivity {
    let bucket = if reduced_motion { 0 } else { now_ms / 4_000 };
    let h = fnv1a_seeded(bucket, agent.id.as_bytes());
    match h % 5 {
        0 => QueueActivity::LineWait,
        1 => QueueActivity::CheckWatch,
        2 => QueueActivity::ReadDoc,
        3 => QueueActivity::SipCoffee,
        _ => QueueActivity::Fidget,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkAnim {
    TypeCode,
    Edit,
    Read,
    Search,
    RunTests,
}

/// Classify an agent's active work animation from `current_tool` and `activity`.
pub fn work_anim(agent: &Agent) -> WorkAnim {
    let tool = agent
        .current_tool
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let act = agent.activity.to_ascii_lowercase();

    if tool.contains("grep")
        || tool.contains("glob")
        || tool.contains("search")
        || tool.contains("find")
        || act.contains("search")
        || act.contains("grep")
    {
        return WorkAnim::Search;
    }
    if tool.contains("bash")
        || tool.contains("test")
        || tool.contains("cargo")
        || tool.contains("pytest")
        || act.contains("test")
        || act.contains("cargo test")
    {
        return WorkAnim::RunTests;
    }
    if tool.contains("read")
        || tool.contains("view")
        || tool.contains("fetch")
        || agent.state == AgentState::Reading
    {
        return WorkAnim::Read;
    }
    if tool.contains("edit")
        || tool.contains("write")
        || tool.contains("patch")
        || act.contains("edit")
    {
        return WorkAnim::Edit;
    }
    WorkAnim::TypeCode
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdleStage {
    Active,
    Yawn,
    Doze,
    Cobweb,
}

/// Classify idle staleness (`Cobweb` when stale > 420s).
pub fn idle_stage(agent: &Agent, now_ms: u64) -> IdleStage {
    let idle_ms = agent.idle_ms(now_ms);
    if idle_ms > 420_000 {
        IdleStage::Cobweb
    } else if idle_ms > 180_000 {
        IdleStage::Doze
    } else if idle_ms > 60_000 {
        IdleStage::Yawn
    } else {
        IdleStage::Active
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CatInteraction {
    WalkDesk,
    SleepKeyboard,
    Petted,
    Chase,
}

pub fn cat_interaction(scene: &Scene, agent: &Agent, now_ms: u64, reduced_motion: bool) -> CatInteraction {
    let bucket = if reduced_motion { 0 } else { now_ms / 8_000 };
    let seed = bucket ^ (scene.agents.len() as u64);
    let h = fnv1a_seeded(seed, agent.id.as_bytes());
    match h % 4 {
        0 => CatInteraction::WalkDesk,
        1 => CatInteraction::SleepKeyboard,
        2 => CatInteraction::Petted,
        _ => CatInteraction::Chase,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PeerInteraction {
    Chat,
    HighFive,
}

pub fn peer_interaction(scene: &Scene, agent: &Agent, now_ms: u64, reduced_motion: bool) -> PeerInteraction {
    let bucket = if reduced_motion { 0 } else { now_ms / 6_000 };
    let seed = bucket ^ (scene.agents.len() as u64);
    let h = fnv1a_seeded(seed, agent.id.as_bytes());
    if h.is_multiple_of(3) {
        PeerInteraction::HighFive
    } else {
        PeerInteraction::Chat
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DayPhase {
    Day,
    Dusk,
    Night,
}

/// Derive day/dusk/night phase from wall-clock `now_ms` (UTC hour).
pub fn day_phase(now_ms: u64) -> DayPhase {
    let secs = now_ms / 1000;
    let hour = (secs / 3600) % 24;
    match hour {
        6..=17 => DayPhase::Day,
        18..=20 => DayPhase::Dusk,
        _ => DayPhase::Night,
    }
}

/// Repaint throttling interval in milliseconds (idle <= 150ms, reduced-motion slower).
pub fn frame_interval_ms(scene: &Scene, reduced_motion: bool) -> u64 {
    if reduced_motion {
        return 500;
    }
    let any_active = scene.agents.values().any(|a| {
        matches!(
            a.state,
            AgentState::Arriving
                | AgentState::Thinking
                | AgentState::Typing
                | AgentState::Reading
                | AgentState::Running
                | AgentState::Delegating
                | AgentState::Leaving
        )
    });
    if any_active {
        50
    } else {
        150
    }
}

/// Deterministic scene frame signature (tick quantized to `0` when `reduced_motion`, coarse when idle).
pub fn frame_signature(scene: &Scene, now_ms: u64, reduced_motion: bool) -> u64 {
    let any_active = scene.agents.values().any(|a| {
        matches!(
            a.state,
            AgentState::Arriving
                | AgentState::Thinking
                | AgentState::Typing
                | AgentState::Reading
                | AgentState::Running
                | AgentState::Delegating
                | AgentState::Leaving
        )
    });
    let tick = if reduced_motion {
        0
    } else if any_active {
        now_ms / 100
    } else {
        now_ms / 1_000
    };
    let mut h = fnv1a_seeded(tick, &(scene.agents.len() as u64).to_le_bytes());
    for a in scene.agents.values() {
        h = fnv1a_seeded(h, a.id.as_bytes());
        h = fnv1a_seeded(h, &[a.state as u8]);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AgentKind;

    fn mk_agent(id: &str, state: AgentState, last_event_ms: u64) -> Agent {
        Agent {
            id: id.into(),
            kind: AgentKind::Claude,
            label: id.into(),
            parent: None,
            cwd: None,
            role: None,
            model: None,
            slot: None,
            pid: None,
            state,
            activity: String::new(),
            started_ms: 0,
            last_event_ms,
            tokens_in: 0,
            tokens_out: 0,
            tokens_cache_read: 0,
            tokens_cache_write: 0,
            cost_usd: None,
            context_pct: None,
            rss_mb: None,
            tool_calls: 0,
            tool_failures: 0,
            current_tool: None,
            last_tool: None,
            last_tool_ok: None,
            resume_id: None,
            pending_permission: None,
            pending_question: None,
        }
    }

    #[test]
    fn queue_entries_orders_by_ticket_pos() {
        let mut scene = Scene::default();
        scene.agents.insert("a2".into(), mk_agent("a2", AgentState::Queued, 200));
        scene.agents.insert("a1".into(), mk_agent("a1", AgentState::Queued, 100));
        scene.queue_tickets.insert("a2".into(), QueueTicket { pos: 1, since_ms: 50, repo_busy: true });
        scene.queue_tickets.insert("a1".into(), QueueTicket { pos: 2, since_ms: 60, repo_busy: false });

        let entries = queue_entries(&scene, 10_000, false);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].agent_id, "a2");
        assert_eq!(entries[0].pos, 1);
        assert!(entries[0].repo_busy);
        assert_eq!(entries[1].agent_id, "a1");
        assert_eq!(entries[1].pos, 2);
    }

    #[test]
    fn idle_stage_cobweb_after_420s() {
        let a = mk_agent("a1", AgentState::Idle, 1_000);
        assert_eq!(idle_stage(&a, 10_000), IdleStage::Active);
        assert_eq!(idle_stage(&a, 100_000), IdleStage::Yawn);
        assert_eq!(idle_stage(&a, 250_000), IdleStage::Doze);
        assert_eq!(idle_stage(&a, 422_000), IdleStage::Cobweb);
    }

    #[test]
    fn work_anim_classifies_tools() {
        let mut a = mk_agent("a1", AgentState::Typing, 0);
        a.current_tool = Some("Grep".into());
        assert_eq!(work_anim(&a), WorkAnim::Search);
        a.current_tool = Some("Bash".into());
        assert_eq!(work_anim(&a), WorkAnim::RunTests);
        a.current_tool = Some("Read".into());
        assert_eq!(work_anim(&a), WorkAnim::Read);
        a.current_tool = Some("Edit".into());
        assert_eq!(work_anim(&a), WorkAnim::Edit);
    }

    #[test]
    fn frame_interval_and_signature_respect_reduced_motion() {
        let mut scene = Scene::default();
        assert!(frame_interval_ms(&scene, false) <= 150);
        assert!(frame_interval_ms(&scene, true) > frame_interval_ms(&scene, false));

        scene.agents.insert("a1".into(), mk_agent("a1", AgentState::Typing, 0));
        let s1 = frame_signature(&scene, 100, true);
        let s2 = frame_signature(&scene, 999_999, true);
        assert_eq!(s1, s2);
    }
}
