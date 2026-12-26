use crate::event::{Event, EventKind};
use crate::model::{AgentId, AgentState, Alert, AlertLevel, Scene};
use std::collections::BTreeMap;

/// Same tool + same summary this many times in a row => "loop".
pub const LOOP_REPEATS: u32 = 4;
/// Failed tool calls in a row => "tool_failures".
pub const FAILURE_STREAK: u32 = 3;
/// Max departed agents retained in `Detector::cost_alerted`.
const MAX_COST_ALERTED: usize = 512;

#[derive(Default)]
struct PerAgent {
    last_tool: Option<(String, String)>,
    repeats: u32,
    failures: u32,
    /// last_event_ms at which a stuck alert was raised (re-arms on new activity).
    stuck_alerted_at: Option<u64>,
}

/// Stateful detectors (loop, stuck, failure streak, needs_you, cost). Owned by workstream A.
pub struct Detector {
    cost_alert_usd: f64,
    stuck_after_ms: u64,
    per: BTreeMap<AgentId, PerAgent>,
    /// Highest multiple of `cost_alert_usd` already alerted per agent (re-fires at each multiple),
    /// paired with `last_seen_ms` for oldest-first eviction of departed agents.
    cost_alerted: BTreeMap<AgentId, (u64, u64)>,
}

impl Default for Detector {
    fn default() -> Self {
        Self::new(&crate::config::Config::default())
    }
}

fn alert(at_ms: u64, level: AlertLevel, agent: Option<&str>, code: &str, message: String) -> Alert {
    Alert { at_ms, level, agent: agent.map(str::to_string), code: code.into(), message }
}

fn label_of<'a>(scene: &'a Scene, id: &'a str) -> &'a str {
    scene.agents.get(id).map(|a| a.label.as_str()).unwrap_or(id)
}

fn is_needs_you(scene: &Scene, id: &str) -> bool {
    scene.agents.get(id).map(|a| a.state == AgentState::NeedsYou).unwrap_or(false)
}

impl Detector {
    pub fn new(cfg: &crate::config::Config) -> Self {
        Detector {
            cost_alert_usd: cfg.cost_alert_usd,
            stuck_after_ms: cfg.stuck_after_s.max(1) * 1000,
            per: BTreeMap::new(),
            cost_alerted: BTreeMap::new(),
        }
    }

    /// Inspect an event before it's applied; return any alerts it triggers.
    pub fn observe(&mut self, ev: &Event, scene: &Scene) -> Vec<Alert> {
        let at = ev.at_ms;
        let mut out = Vec::new();
        match &ev.kind {
            EventKind::Alert(a) => out.push(a.clone()),
            EventKind::ToolStart { id, tool, summary } => {
                let p = self.per.entry(id.clone()).or_default();
                p.stuck_alerted_at = None;
                let key = (tool.clone(), summary.clone());
                if p.last_tool.as_ref() == Some(&key) {
                    p.repeats += 1;
                } else {
                    p.last_tool = Some(key);
                    p.repeats = 1;
                }
                if p.repeats == LOOP_REPEATS {
                    out.push(alert(
                        at,
                        AlertLevel::Warn,
                        Some(id),
                        "loop",
                        format!("{} repeated {tool} {summary} {LOOP_REPEATS}x", label_of(scene, id)),
                    ));
                }
                if tool == "AskUserQuestion" && !is_needs_you(scene, id) {
                    out.push(alert(at, AlertLevel::Warn, Some(id), "needs_you", format!("{} asks a question", label_of(scene, id))));
                }
            }
            EventKind::ToolEnd { id, tool, ok } => {
                let p = self.per.entry(id.clone()).or_default();
                p.stuck_alerted_at = None;
                if *ok {
                    p.failures = 0;
                } else {
                    p.failures += 1;
                    if p.failures == FAILURE_STREAK {
                        out.push(alert(
                            at,
                            AlertLevel::Warn,
                            Some(id),
                            "tool_failures",
                            format!("{}: {FAILURE_STREAK} failed tool calls in a row (last: {tool})", label_of(scene, id)),
                        ));
                    }
                }
            }
            EventKind::State { id, state, activity } => {
                if let Some(p) = self.per.get_mut(id) {
                    p.stuck_alerted_at = None;
                }
                if *state == AgentState::NeedsYou && !is_needs_you(scene, id) {
                    let what = activity.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "needs your input".into());
                    out.push(alert(at, AlertLevel::Warn, Some(id), "needs_you", format!("{}: {what}", label_of(scene, id))));
                }
            }
            EventKind::PermissionRequested { id, summary, .. } => {
                if !is_needs_you(scene, id) {
                    out.push(alert(
                        at,
                        AlertLevel::Warn,
                        Some(id),
                        "needs_you",
                        format!("{} asks permission: {summary}", label_of(scene, id)),
                    ));
                }
            }
            EventKind::Usage { id, cost_usd: Some(cost_usd), .. } => {
                // fire once per multiple crossed: $50, $100, $150, …
                let step = self.cost_alert_usd;
                let level = if step > 0.0 && cost_usd.is_finite() { (*cost_usd / step).floor() as u64 } else { 0 };
                let done = self.cost_alerted.get(id).map(|&(l, _)| l).unwrap_or(0);
                if level > done {
                    self.cost_alerted.insert(id.clone(), (level, at));
                    out.push(alert(
                        at,
                        AlertLevel::Critical,
                        Some(id),
                        "cost",
                        format!("{} passed ${:.2} (now ${cost_usd:.2})", label_of(scene, id), step * level as f64),
                    ));
                } else if let Some((_, last_seen_ms)) = self.cost_alerted.get_mut(id) {
                    *last_seen_ms = (*last_seen_ms).max(at);
                }
            }
            EventKind::Gone { id } => {
                self.per.remove(id);
            }
            _ => {}
        }
        out
    }

    /// Time-based checks (stuck). Called from Reducer::sweep.
    pub fn tick(&mut self, scene: &Scene, now_ms: u64) -> Vec<Alert> {
        let mut out = Vec::new();
        self.per.retain(|id, _| scene.agents.contains_key(id));
        if self.cost_alerted.len() > MAX_COST_ALERTED {
            let excess = self.cost_alerted.len() - MAX_COST_ALERTED;
            let mut departed: Vec<(u64, AgentId)> = self
                .cost_alerted
                .iter()
                .filter(|(id, _)| !scene.agents.contains_key(*id))
                .map(|(id, &(_, last_seen_ms))| (last_seen_ms, id.clone()))
                .collect();
            departed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            for (_, id) in departed.into_iter().take(excess) {
                self.cost_alerted.remove(&id);
            }
        }
        for (id, a) in &scene.agents {
            let watched = !matches!(
                a.state,
                AgentState::Idle
                    | AgentState::Done
                    | AgentState::NeedsYou
                    | AgentState::Queued
                    | AgentState::Leaving
                    | AgentState::Arriving
                    | AgentState::Error
            );
            if !watched
                || now_ms.saturating_sub(a.last_event_ms) < self.stuck_after_ms
                || crate::reducer::has_live_active_children(scene, id)
            {
                continue;
            }
            let p = self.per.entry(id.clone()).or_default();
            if p.stuck_alerted_at == Some(a.last_event_ms) {
                continue;
            }
            p.stuck_alerted_at = Some(a.last_event_ms);
            let secs = now_ms.saturating_sub(a.last_event_ms) / 1000;
            out.push(alert(
                now_ms,
                AlertLevel::Warn,
                Some(id),
                "stuck",
                format!("{}: no activity for {secs}s while {:?}", a.label, a.state),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::event::SourceKind;
    use crate::model::{Agent, AgentKind};

    fn make_agent(id: &str) -> Agent {
        Agent {
            id: id.to_string(),
            kind: AgentKind::Other,
            label: id.to_string(),
            parent: None,
            cwd: None,
            role: None,
            model: None,
            slot: None,
            pid: None,
            state: AgentState::Idle,
            activity: String::new(),
            started_ms: 0,
            last_event_ms: 0,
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

    fn usage_event(id: &str, at_ms: u64, cost_usd: f64) -> Event {
        Event {
            at_ms,
            source: SourceKind::Demo,
            kind: EventKind::Usage {
                id: id.to_string(),
                tokens_in: 0,
                tokens_out: 0,
                tokens_cache_read: 0,
                tokens_cache_write: 0,
                cost_usd: Some(cost_usd),
                context_pct: None,
                model: None,
            },
        }
    }

    #[test]
    fn cost_alerted_preserves_more_than_512_live_agents_without_refire() {
        let cfg = Config { cost_alert_usd: 50.0, ..Default::default() };
        let mut det = Detector::new(&cfg);
        let mut scene = Scene::default();

        for i in 0..600 {
            let id = format!("live-{i:03}");
            scene.agents.insert(id.clone(), make_agent(&id));
            let alerts = det.observe(&usage_event(&id, 1_000 + i as u64, 55.0), &scene);
            assert_eq!(alerts.len(), 1);
            assert_eq!(alerts[0].code, "cost");
        }

        let tick_alerts = det.tick(&scene, 10_000);
        assert!(tick_alerts.is_empty());
        assert_eq!(det.cost_alerted.len(), 600);

        for i in 0..600 {
            let id = format!("live-{i:03}");
            let alerts = det.observe(&usage_event(&id, 20_000 + i as u64, 55.0), &scene);
            assert!(alerts.is_empty(), "live agent {id} re-fired cost alert");
        }
    }

    #[test]
    fn cost_alerted_evicts_oldest_departed_agents_to_bound_512() {
        let cfg = Config { cost_alert_usd: 50.0, ..Default::default() };
        let mut det = Detector::new(&cfg);
        let mut scene = Scene::default();

        // Insert 10 live agents with the oldest timestamps so we verify they are never evicted.
        for i in 0..10 {
            let id = format!("live-{i:02}");
            scene.agents.insert(id.clone(), make_agent(&id));
            let alerts = det.observe(&usage_event(&id, 100 + i as u64, 55.0), &scene);
            assert_eq!(alerts.len(), 1);
        }

        // Observe 590 departed agents (absent from scene.agents).
        for i in 0..590 {
            let id = format!("gone-{i:03}");
            let alerts = det.observe(&usage_event(&id, 1_000 + i as u64, 55.0), &scene);
            assert_eq!(alerts.len(), 1);
        }

        det.tick(&scene, 10_000);
        assert_eq!(det.cost_alerted.len(), MAX_COST_ALERTED);

        // All 10 live agents remain despite having the oldest timestamps.
        for i in 0..10 {
            let id = format!("live-{i:02}");
            assert!(det.cost_alerted.contains_key(&id), "live agent {id} was evicted");
        }

        // Oldest 88 departed agents (gone-000..gone-087) were evicted; newest 502 remain.
        assert!(!det.cost_alerted.contains_key("gone-000"));
        assert!(!det.cost_alerted.contains_key("gone-087"));
        assert!(det.cost_alerted.contains_key("gone-088"));
        assert!(det.cost_alerted.contains_key("gone-589"));
    }
}
