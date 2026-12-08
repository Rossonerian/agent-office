//! Demo-only stress fixtures (`Normal`, `WorstCase`, `Empty`, `Single`) for `break-ui` verification.

use office_core::model::{
    Agent, AgentId, AgentKind, AgentState, Alert, AlertLevel, GuardEvent, PendingQuestion,
    QuestionOption, QuestionPrompt, Report, ReportKind, RouterExtra, RouterStatus, Scene,
    SwarmMember, SwarmTeam,
};
use std::collections::BTreeMap;

/// Selectable fixture mode shown in the bottom status bar when launched with `--demo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DemoFixtureMode {
    #[default]
    Normal,
    WorstCase,
    Empty,
    Single,
}

impl DemoFixtureMode {
    pub const ALL: [DemoFixtureMode; 4] = [
        DemoFixtureMode::Normal,
        DemoFixtureMode::WorstCase,
        DemoFixtureMode::Empty,
        DemoFixtureMode::Single,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DemoFixtureMode::Normal => "Demo",
            DemoFixtureMode::WorstCase => "Worst Case",
            DemoFixtureMode::Empty => "Empty",
            DemoFixtureMode::Single => "Single",
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn mk_agent(
    id: &str,
    label: &str,
    kind: AgentKind,
    state: AgentState,
    cost: Option<f64>,
    tokens: u64,
    pid: Option<u32>,
    now_ms: u64,
) -> Agent {
    Agent {
        id: id.into(),
        kind,
        label: label.into(),
        parent: None,
        role: Some("engineer".into()),
        model: Some("claude-opus-4-5".into()),
        cwd: Some("/Users/rossonerian/Projects/northwind-billing-platform-monorepo".into()),
        state,
        current_tool: Some("Bash".into()),
        activity: "Typing".into(),
        started_ms: now_ms.saturating_sub(180_000),
        last_event_ms: now_ms.saturating_sub(2_000),
        tokens_in: tokens / 2,
        tokens_out: tokens / 2,
        tokens_cache_read: 0,
        tokens_cache_write: 0,
        cost_usd: cost,
        context_pct: Some(64.0),
        pid,
        rss_mb: pid.map(|_| 412),
        resume_id: Some(format!("res-{id}")),
        slot: None,
        pending_permission: None,
        pending_question: None,
        tool_calls: 0,
        tool_failures: 0,
        last_tool: None,
        last_tool_ok: Some(true),
    }
}

/// Construct a deterministic stress-test `Scene` for `WorstCase`, `Empty`, or `Single` modes.
pub fn build_fixture_scene(mode: DemoFixtureMode, now_ms: u64) -> Scene {
    match mode {
        DemoFixtureMode::Normal | DemoFixtureMode::Empty => Scene::default(),
        DemoFixtureMode::Single => {
            let mut agents = BTreeMap::new();
            let a = mk_agent(
                "cc:solo",
                "solo-agent",
                AgentKind::Claude,
                AgentState::Typing,
                Some(1.25),
                12_400,
                Some(4242),
                now_ms,
            );
            agents.insert(a.id.clone(), a);
            Scene {
                agents,
                reports: vec![Report {
                    id: 1,
                    at_ms: now_ms.saturating_sub(5_000),
                    from: "cc:solo".into(),
                    from_label: "solo-agent".into(),
                    to: None,
                    to_label: String::new(),
                    kind: ReportKind::Result,
                    title: "Single agent verification report".into(),
                    brief: "Check singular pluralization".into(),
                    body: "## Summary\n- Verified single agent renders cleanly.\n".into(),
                }],
                teams: vec![SwarmTeam {
                    id: "team-solo".into(),
                    title: "Solo Team".into(),
                    backend: "local".into(),
                    goal_title: Some("Single task".into()),
                    goal_line: None,
                    members: vec![SwarmMember {
                        name: "worker-1".into(),
                        role: "worker".into(),
                        model: "gemini-4-neon-medium".into(),
                        state: "working".into(),
                        killed: false,
                        conversation_id: "conv-1".into(),
                        last_post: Some("Running check".into()),
                    }],
                    tasks_total: 1,
                    tasks_done: 0,
                    recent_messages: vec!["worker-1 started".into()],
                    updated_ms: now_ms,
                }],
                total_cost_usd: 1.25,
                total_tokens: 12_400,
                ..Scene::default()
            }
        }
        DemoFixtureMode::WorstCase => {
            let mut agents: BTreeMap<AgentId, Agent> = BTreeMap::new();

            let mut long_perm = mk_agent(
                "cc:northwind",
                "northwind-billing-platform-monorepo/backend-worker",
                AgentKind::Claude,
                AgentState::NeedsYou,
                Some(1284.50),
                4_850_000,
                Some(9001),
                now_ms,
            );
            long_perm.pending_permission = Some("perm-worst-1".into());
            long_perm.activity = "Bash: cargo test --workspace --all-targets -- --nocapture && ./scripts/verify-billing-ledger-reconciliation.sh --env staging --strict --report-path target/reconcile-2026-12-07.json --fail-on-drift".into();
            agents.insert(long_perm.id.clone(), long_perm);

            let mut q_agent = mk_agent(
                "cc:lukasz",
                "Łukasz · 🚀 deployment-orchestrator",
                AgentKind::Claude,
                AgentState::NeedsYou,
                None,
                910_000,
                Some(9002),
                now_ms,
            );
            q_agent.pending_question = Some(PendingQuestion {
                request_id: "q-worst-1".into(),
                questions: vec![QuestionPrompt {
                    question: "Deploy migration 20261207_ledger_partitioning to staging?".into(),
                    header: "Staging Migration".into(),
                    options: vec![
                        QuestionOption {
                            label: "Approve migration".into(),
                            description: "Run zero-downtime lock check first".into(),
                        },
                        QuestionOption {
                            label: "Dry run only".into(),
                            description: "Print SQL plan without applying".into(),
                        },
                    ],
                    multi_select: false,
                }],
            });
            agents.insert(q_agent.id.clone(), q_agent);

            let mut jo = mk_agent(
                "cc:jo",
                "Jo",
                AgentKind::ClaudeSub,
                AgentState::Idle,
                Some(0.0),
                120,
                Some(9003),
                now_ms,
            );
            jo.parent = Some("cc:northwind".into());
            jo.last_event_ms = now_ms.saturating_sub(600_000);
            agents.insert(jo.id.clone(), jo);

            let stale = mk_agent(
                "cc:stale-no-pid",
                "stale-session-without-pid",
                AgentKind::Agy,
                AgentState::Done,
                None,
                0,
                None,
                now_ms,
            );
            agents.insert(stale.id.clone(), stale);

            for i in 0..41 {
                let id = format!("agy:stress-{i:02}");
                let state = match i % 5 {
                    0 => AgentState::Typing,
                    1 => AgentState::Reading,
                    2 => AgentState::Thinking,
                    3 => AgentState::Idle,
                    _ => AgentState::Done,
                };
                let pid = Some(9100 + i as u32);
                let mut a = mk_agent(
                    &id,
                    &format!("stress-worker-{i:02}"),
                    AgentKind::Agy,
                    state,
                    Some((i as f64) * 0.42),
                    15_000 * (i as u64 + 1),
                    pid,
                    now_ms,
                );
                a.last_event_ms = now_ms.saturating_sub(180_000 + i as u64 * 5_000);
                agents.insert(a.id.clone(), a);
            }

            let reports = vec![
                Report {
                    id: 101,
                    at_ms: now_ms.saturating_sub(15_000),
                    from: "cc:northwind".into(),
                    from_label: "northwind-billing-platform-monorepo/backend-worker".into(),
                    to: None,
                    to_label: String::new(),
                    kind: ReportKind::Result,
                    title: "Reconciliation stress report with long title and code".into(),
                    brief: "Verify UI survival under extreme label length, high agent count, and mixed known/unknown costs.".into(),
                    body: "## Summary\n- Processed 45 concurrent agents and 1,284 ledger entries.\n\n## Files Changed\n- `crates/office-desktop/src/panels.rs`\n- `crates/office-desktop/src/theme.rs`\n\n## Checks\n- 343 tests passed, 0 clippy warnings.\n\n## Risks\n- Narrow sidebar widths under 380px must scroll cleanly.\n".into(),
                },
            ];

            Scene {
                agents,
                reports,
                alerts: vec![Alert {
                    at_ms: now_ms.saturating_sub(4_000),
                    level: AlertLevel::Critical,
                    agent: Some("cc:northwind".into()),
                    code: "stuck".into(),
                    message: "Waiting on permission approval for 3m".into(),
                }],
                guard_allows: 128,
                guard_denials: 7,
                guard_events: vec![GuardEvent {
                    at_ms: now_ms.saturating_sub(9_000),
                    agent: "northwind-billing-platform-monorepo/backend-worker".into(),
                    tool: "Bash".into(),
                    decision: "deny".into(),
                    reason: "Blocked destructive flag in staging script".into(),
                }],
                router: RouterStatus {
                    capacity: Some(8),
                    free_mb: Some(1_024),
                    per_proc_mb: Some(380),
                    pressure: Some(3),
                    busy_slots: 7,
                    queued: 4,
                    max_concurrent: Some(8),
                    limit_text: Some("High memory pressure".into()),
                },
                router_extra: RouterExtra {
                    orphans: 3,
                    ..RouterExtra::default()
                },
                total_cost_usd: 1_284.50,
                total_tokens: 8_420_000,
                ..Scene::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stress_fixtures_produce_expected_counts() {
        let empty = build_fixture_scene(DemoFixtureMode::Empty, 10_000);
        assert!(empty.agents.is_empty());

        let single = build_fixture_scene(DemoFixtureMode::Single, 10_000);
        assert_eq!(single.agents.len(), 1);
        assert_eq!(single.teams.len(), 1);

        let worst = build_fixture_scene(DemoFixtureMode::WorstCase, 1_000_000);
        assert_eq!(worst.agents.len(), 45);
        assert!(worst.agents.contains_key("cc:jo"));
        assert!(worst.agents.contains_key("cc:northwind"));
        assert_eq!(worst.guard_denials, 7);
    }
}
