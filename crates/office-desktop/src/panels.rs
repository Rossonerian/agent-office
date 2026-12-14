//! Right-docked inspector panels built with `crate::components` and `crate::theme`.

use crate::components::{
    action_button, badge, card_frame, card_frame_styled, empty_state, empty_state_with_action,
    fmt_plural, metric_tile, search_bar, section_header, status_pill, tab_strip, truncate_end,
};
use crate::dock::SidebarSection;
use crate::theme::{self, ThemePalette, UiTheme};
use crate::ui::{
    parse_hex_color32, render_markdown_preview, ActivityFilter, AgentStatusFilter, AgentsViewMode,
    DesktopState, ImportKind, ReportSourceFilter, ReportViewMode, UiAction,
};
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};
use egui_commonmark::CommonMarkViewer;
use egui_extras::{Column, TableBuilder};
use egui_phosphor::regular as icons;
use egui_plot::{Bar, BarChart, Legend, Line, Plot, PlotPoints};
use office::app::fmt;
use office::app::panels as app_panels;
use office::app::reader;
use office::app::state::{idle_kill_candidates, report_list_for};
use office_core::anim::{queue_entries, QueueActivity};
use office_core::model::{Agent, AgentId, AgentState, AlertLevel, Report, ReportKind, Scene, SwarmTeam};
use office_core::whiteboard::TaskSource;

/// Returns the team title if `agent_id` matches a member of any active `SwarmTeam`.
pub fn team_for_agent<'a>(scene: &'a Scene, agent_id: &str) -> Option<&'a str> {
    for team in &scene.teams {
        if team.members.iter().any(|m| {
            (!m.conversation_id.is_empty() && agent_id.contains(&m.conversation_id))
                || (!m.name.is_empty() && agent_id.ends_with(&m.name))
        }) {
            return Some(team.title.as_str());
        }
    }
    None
}

/// Classify a report's origin for filtering (`Claude`, `Agy`, `Rosso`, `Teams`).
pub fn report_source(scene: &Scene, r: &Report) -> ReportSourceFilter {
    if scene.report_jobs.contains_key(&r.id)
        || r.from.starts_with("rosso:")
        || r.from.starts_with("rosso-auto:")
    {
        return ReportSourceFilter::Rosso;
    }
    if r.from.starts_with("team:") || r.from_label.to_ascii_lowercase().contains("team") {
        return ReportSourceFilter::Teams;
    }
    if r.from.starts_with("agy:") || r.from_label.to_ascii_lowercase().contains("agy") {
        return ReportSourceFilter::Agy;
    }
    ReportSourceFilter::Claude
}

/// Filter reports by `inbox_only_boss`, `source_filter`, and case-insensitive search `query`.
pub fn filter_reports<'a>(
    scene: &'a Scene,
    only_boss: bool,
    source_filter: ReportSourceFilter,
    query: &str,
) -> Vec<&'a Report> {
    let q = query.trim().to_ascii_lowercase();
    report_list_for(scene, None, only_boss)
        .into_iter()
        .filter(|r| {
            if source_filter != ReportSourceFilter::All && report_source(scene, r) != source_filter {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            r.title.to_ascii_lowercase().contains(&q)
                || r.from_label.to_ascii_lowercase().contains(&q)
                || r.body.to_ascii_lowercase().contains(&q)
                || r.brief.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

/// A parsed markdown section for structured report rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportSection {
    pub heading: String,
    pub body: String,
}

/// Split markdown report content into structured sections (Summary, Changes, Checks, Risks, Next Steps, etc.).
pub fn parse_structured_sections(content: &str) -> Vec<ReportSection> {
    let mut sections: Vec<ReportSection> = Vec::new();
    let mut current_heading = "Summary".to_string();
    let mut current_lines: Vec<&str> = Vec::new();
    let mut in_fence = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            current_lines.push(line);
            continue;
        }
        if !in_fence {
            if let Some(h) = trimmed
                .strip_prefix("### ")
                .or_else(|| trimmed.strip_prefix("## "))
                .or_else(|| trimmed.strip_prefix("# "))
            {
                let body = current_lines.join("\n").trim().to_string();
                if !body.is_empty() {
                    sections.push(ReportSection {
                        heading: current_heading,
                        body,
                    });
                }
                current_heading = normalize_section_heading(h.trim());
                current_lines.clear();
                continue;
            }
        }
        current_lines.push(line);
    }

    let tail = current_lines.join("\n").trim().to_string();
    if !tail.is_empty() {
        sections.push(ReportSection {
            heading: current_heading,
            body: tail,
        });
    }
    sections
}

fn normalize_section_heading(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("summary") || low.contains("overview") || low.contains("tl;dr") {
        "Summary".into()
    } else if low.contains("change") || low.contains("files") || low.contains("diff") {
        "Changes".into()
    } else if low.contains("check") || low.contains("test") || low.contains("verif") {
        "Checks".into()
    } else if low.contains("risk") || low.contains("warn") || low.contains("caveat") {
        "Risks".into()
    } else if low.contains("next") || low.contains("todo") || low.contains("follow") {
        "Next Steps".into()
    } else {
        raw.to_string()
    }
}

/// Right-docked Agents inspector panel.
pub struct AgentsPanel;

impl AgentsPanel {
    pub fn draw(
        ui: &mut egui::Ui,
        state: &mut DesktopState,
        scene: &Scene,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        // Router capacity & RAM bar.
        let r = &scene.router;
        card_frame(ui, None, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Router").strong().size(12.0).color(theme::TEXT_PRIMARY));
                if let Some(free) = r.free_mb {
                    ui.label(RichText::new(format!("{free} MB free")).monospace().size(11.0).color(theme::TEXT_SECONDARY));
                }
                if let Some(p) = r.pressure {
                    let (plbl, pcol) = match p {
                        v if v >= 4 => ("RAM CRIT", theme::STATUS_ERROR),
                        v if v >= 2 => ("RAM WARN", theme::STATUS_WAITING),
                        _ => ("RAM OK", theme::STATUS_WORKING),
                    };
                    status_pill(ui, plbl, pcol);
                }
                if r.queued > 0 {
                    badge(ui, &format!("Q:{}", r.queued), theme::BG_ELEVATED, theme::STATUS_WAITING);
                }
            });

            let max_slots = r.max_concurrent.or(r.capacity).unwrap_or(0);
            if max_slots > 0 {
                let frac = (r.busy_slots as f32 / max_slots as f32).clamp(0.0, 1.0);
                let cap_note = r.capacity.map(|c| format!(" (cap {c})")).unwrap_or_default();
                ui.add_space(theme::SPACE_XS);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!("Slots {}/{max_slots}{cap_note}", r.busy_slots))
                        .desired_height(15.0),
                );
            }

            ui.add_space(theme::SPACE_XS);
            ui.horizontal_wrapped(|ui| {
                let cands = idle_kill_candidates(scene, now_ms);
                let idle_count = cands.len();
                let idle_mb: u32 = cands.iter().map(|c| c.rss_mb).sum();
                let kill_lbl = if idle_mb > 0 {
                    format!("Kill Idle ({idle_count} · ~{idle_mb} MB)")
                } else {
                    format!("Kill Idle ({idle_count})")
                };
                if ui.add_enabled(idle_count > 0, egui::Button::new(kill_lbl)).clicked() {
                    actions.push(UiAction::KillIdleAgents);
                }
                let stale_ids: Vec<String> = scene
                    .agents
                    .values()
                    .filter(|a| {
                        a.pid.is_none_or(|p| p <= 1)
                            && matches!(a.state, AgentState::Idle | AgentState::Done | AgentState::Error)
                            && !state.hidden_agents.contains(&a.id)
                    })
                    .map(|a| a.id.clone())
                    .collect();
                if !stale_ids.is_empty() && ui.button(format!("Clear Stale ({})", stale_ids.len())).clicked() {
                    let n = stale_ids.len();
                    for id in stale_ids {
                        if !state.hidden_agents.contains(&id) {
                            state.hidden_agents.push(id);
                        }
                    }
                    if state
                        .selected_agent
                        .as_ref()
                        .is_some_and(|s| state.hidden_agents.contains(s))
                    {
                        state.selected_agent = None;
                    }
                    state.persist_now(now_ms);
                    actions.push(UiAction::ApplyHiddenAgents);
                    state.push_toast(AlertLevel::Info, format!("Cleared {n} stale desk(s)"), now_ms);
                }
                if scene.router_extra.orphans > 0
                    && ui.button(format!("Reap Orphans ({})", scene.router_extra.orphans)).clicked()
                {
                    actions.push(UiAction::ReapOrphans);
                }
                if action_button(ui, "Dispatch…", theme::ACCENT_PRIMARY).clicked() {
                    state.show_dispatch_modal = true;
                }
                if action_button(ui, "Free RAM…", theme::STATUS_WAITING).clicked() {
                    state.show_free_ram_modal = true;
                }
            });
        });

        ui.add_space(theme::SPACE_SM);

        // Search, status filter strip, and Cards / Table view toggle.
        search_bar(ui, &mut state.agent_search, "Filter agents by name, role, activity…");
        ui.add_space(theme::SPACE_XS);
        ui.horizontal_wrapped(|ui| {
            let filter_items = [
                (AgentStatusFilter::All, "All".to_string()),
                (AgentStatusFilter::Working, "Working".to_string()),
                (AgentStatusFilter::NeedsYou, "Needs You".to_string()),
                (AgentStatusFilter::Done, "Done".to_string()),
            ];
            tab_strip(ui, &mut state.agent_status_filter, &filter_items);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.selectable_value(
                    &mut state.agents_view_mode,
                    AgentsViewMode::Table,
                    format!("{} Table", icons::TABLE),
                );
                ui.selectable_value(
                    &mut state.agents_view_mode,
                    AgentsViewMode::Cards,
                    format!("{} Cards", icons::SQUARES_FOUR),
                );
            });
        });

        ui.add_space(theme::SPACE_SM);

        // Selected agent quick action strip.
        let pal = ThemePalette::from_ctx(ui.ctx());
        if let Some(sel_id) = state.selected_agent.clone() {
            if let Some(agent) = scene.agents.get(&sel_id) {
                card_frame_styled(
                    ui,
                    None,
                    pal.selected,
                    Stroke::new(1.0_f32, pal.border_selected),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(truncate_end(&agent.label, 36))
                                    .strong()
                                    .color(theme::kind_badge_color(agent.kind)),
                            )
                            .on_hover_text(&agent.label);
                            status_pill(ui, fmt::state_name(agent.state), pal.state_color(agent.state));
                        });
                        if !agent.activity.is_empty() {
                            ui.label(
                                RichText::new(truncate_end(&agent.activity, 140))
                                    .size(11.5)
                                    .color(pal.text_secondary),
                            )
                            .on_hover_text(&agent.activity);
                        }
                        ui.add_space(theme::SPACE_XS);
                        ui.horizontal_wrapped(|ui| {
                            if let Some(ref req_id) = agent.pending_permission {
                                if action_button(ui, "Approve", theme::STATUS_WORKING).clicked() {
                                    actions.push(UiAction::ApprovePermission {
                                        id: agent.id.clone(),
                                        request_id: req_id.clone(),
                                    });
                                }
                                if action_button(ui, "Deny", theme::STATUS_ERROR).clicked() {
                                    actions.push(UiAction::DenyPermission {
                                        id: agent.id.clone(),
                                        request_id: req_id.clone(),
                                    });
                                }
                            }
                            if agent.state == AgentState::NeedsYou
                                && agent.pending_question.is_some()
                                && action_button(ui, "Answer Modal…", theme::STATUS_WAITING).clicked()
                            {
                                state.question_modal_open = true;
                            }
                            if agent.resume_id.is_some() && ui.button("Resume").clicked() {
                                actions.push(UiAction::ResumeAgent { id: agent.id.clone() });
                            }
                            if let Some(pid) = agent.pid.filter(|&p| p > 1) {
                                let is_idle = matches!(agent.state, AgentState::Idle | AgentState::Done | AgentState::Error);
                                let clicked = if is_idle {
                                    action_button(ui, "Kill Switch", theme::STATUS_ERROR).clicked()
                                } else {
                                    ui.button("Cancel").clicked()
                                };
                                if clicked {
                                    actions.push(UiAction::CancelAgent { id: agent.id.clone(), pid });
                                }
                            } else if matches!(agent.state, AgentState::Idle | AgentState::Done | AgentState::Error)
                                && action_button(ui, "Dismiss", theme::STATUS_WAITING).clicked()
                            {
                                actions.push(UiAction::DismissAgent { id: agent.id.clone() });
                            }
                            if ui.button("Hide").clicked() {
                                if !state.hidden_agents.contains(&agent.id) {
                                    state.hidden_agents.push(agent.id.clone());
                                    state.persist_now(now_ms);
                                    actions.push(UiAction::ApplyHiddenAgents);
                                }
                                state.selected_agent = None;
                            }
                        });
                    },
                );
                ui.add_space(theme::SPACE_SM);
            }
        }

        // Live agent list (filtering out hidden desks + search/status filters).
        let q = state.agent_search.trim().to_ascii_lowercase();
        let rows: Vec<(AgentId, usize)> = fmt::agent_rows(scene)
            .into_iter()
            .filter(|(id, _)| !state.hidden_agents.contains(id))
            .filter(|(id, _)| {
                let Some(a) = scene.agents.get(id) else {
                    return false;
                };
                let status_ok = match state.agent_status_filter {
                    AgentStatusFilter::All => true,
                    AgentStatusFilter::Working => app_panels::is_active(a.state),
                    AgentStatusFilter::NeedsYou => a.state == AgentState::NeedsYou,
                    AgentStatusFilter::Done => matches!(a.state, AgentState::Done | AgentState::Idle),
                };
                if !status_ok {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                a.label.to_ascii_lowercase().contains(&q)
                    || a.activity.to_ascii_lowercase().contains(&q)
                    || fmt::role_or_model(a).to_ascii_lowercase().contains(&q)
            })
            .collect();

        if rows.is_empty() {
            if scene.agents.is_empty() {
                if empty_state_with_action(
                    ui,
                    "No active agents",
                    "Run Claude Code / Antigravity, or dispatch a task directly.",
                    "Dispatch Task…",
                ) {
                    state.show_dispatch_modal = true;
                }
            } else if !state.hidden_agents.is_empty()
                && q.is_empty()
                && state.agent_status_filter == AgentStatusFilter::All
            {
                if empty_state_with_action(
                    ui,
                    "All agents are hidden",
                    &format!("{} currently hidden.", fmt_plural(state.hidden_agents.len(), "desk is", "desks are")),
                    "Unhide All",
                ) {
                    state.hidden_agents.clear();
                    state.persist_now(now_ms);
                    actions.push(UiAction::ApplyHiddenAgents);
                }
            } else if empty_state_with_action(
                ui,
                "No matching agents",
                "No agents match the active search or status filter.",
                "Clear Filters",
            ) {
                state.agent_search.clear();
                state.agent_status_filter = AgentStatusFilter::All;
            }
        } else if state.agents_view_mode == AgentsViewMode::Table {
            draw_agents_table(ui, state, scene, &rows, now_ms, actions);
        } else {
            egui::ScrollArea::vertical()
                .id_salt("agents_scroll")
                .max_height(320.0)
                .show(ui, |ui| {
                    for (id, depth) in rows {
                        let Some(agent) = scene.agents.get(&id) else {
                            continue;
                        };
                        let is_sel = state.selected_agent.as_deref() == Some(id.as_str());
                        let team_name = team_for_agent(scene, &agent.id);
                        draw_agent_card(ui, agent, depth, is_sel, team_name, now_ms, &mut state.selected_agent, actions);
                        ui.add_space(theme::SPACE_XS);
                    }
                });
        }

        if !state.hidden_agents.is_empty() {
            ui.add_space(theme::SPACE_XS);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Hidden ({})", state.hidden_agents.len()))
                        .size(11.5)
                        .color(theme::STATUS_WAITING),
                );
                if ui.small_button("Unhide All").clicked() {
                    state.hidden_agents.clear();
                    state.persist_now(now_ms);
                    actions.push(UiAction::ApplyHiddenAgents);
                }
            });
        }

        let job_rows = app_panels::jobs(scene);
        if !job_rows.is_empty() {
            ui.add_space(theme::SPACE_SM);
            ui.separator();
            section_header(ui, &format!("ROSSO Jobs ({})", job_rows.len()), None);
            for j in job_rows.iter().take(6) {
                ui.add_space(3.0);
                card_frame(ui, None, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&j.name).strong().size(12.0));
                        badge(ui, j.status.label(), theme::BG_ELEVATED, theme::STATUS_READING);
                    });
                    if let Some(desc) = j.stage_desc {
                        ui.label(RichText::new(desc).size(11.0).color(theme::TEXT_SECONDARY));
                    }
                    ui.label(RichText::new(fmt::trunc(&j.title, 60)).size(11.0).color(theme::TEXT_MUTED));
                    ui.horizontal(|ui| {
                        if j.last_report > 0 && ui.small_button("View Report").clicked() {
                            state.selected_report_id = Some(j.last_report);
                            state.inbox_only_boss = false;
                            state.open_section(SidebarSection::ActivityLogs);
                        }
                        if let Some(ref aj) = j.auto {
                            if ui.small_button("Resume").clicked() {
                                actions.push(UiAction::ResumeAuto(aj.job.clone()));
                            }
                            if ui.small_button("Abort").clicked() {
                                actions.push(UiAction::AbortAuto(aj.job.clone()));
                            }
                        }
                    });
                });
            }
        }
    }
}

fn draw_agents_table(
    ui: &mut egui::Ui,
    state: &mut DesktopState,
    scene: &Scene,
    rows: &[(AgentId, usize)],
    now_ms: u64,
    actions: &mut Vec<UiAction>,
) {
    let text_height = 24.0;
    egui::ScrollArea::horizontal()
        .id_salt("agents_table_hscroll")
        .show(ui, |ui| {
            TableBuilder::new(ui)
                .id_salt("agents_table")
                .striped(true)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::initial(110.0).at_least(70.0)) // Agent
                .column(Column::initial(72.0).at_least(50.0))  // Team
                .column(Column::initial(70.0).at_least(55.0))  // State
                .column(Column::initial(54.0).at_least(42.0))  // Cost
                .column(Column::initial(58.0).at_least(44.0))  // Tokens
                .column(Column::initial(56.0).at_least(42.0))  // RAM
                .column(Column::initial(54.0).at_least(42.0))  // Elapsed
                .column(Column::remainder().at_least(130.0))   // Actions
                .header(22.0, |mut header| {
                    for title in ["Agent", "Team", "State", "Cost", "Tokens", "RAM", "Elapsed", "Actions"] {
                        header.col(|ui| {
                            ui.strong(title);
                        });
                    }
                })
                .body(|mut body| {
                    for (id, depth) in rows {
                        let Some(agent) = scene.agents.get(id) else {
                            continue;
                        };
                        let is_sel = state.selected_agent.as_deref() == Some(id.as_str());
                        let team_name = team_for_agent(scene, &agent.id).unwrap_or("-");
                        body.row(text_height, |mut row| {
                            row.col(|ui| {
                                let name = fmt::tree_label(&agent.label, *depth);
                                if ui
                                    .selectable_label(
                                        is_sel,
                                        RichText::new(name)
                                            .strong()
                                            .color(theme::kind_badge_color(agent.kind)),
                                    )
                                    .clicked()
                                {
                                    state.selected_agent = Some(agent.id.clone());
                                }
                            });
                            row.col(|ui| {
                                ui.label(RichText::new(team_name).size(11.0).color(theme::TEXT_SECONDARY));
                            });
                            row.col(|ui| {
                                status_pill(
                                    ui,
                                    fmt::state_short(agent.state),
                                    theme::state_badge_color(agent.state),
                                );
                            });
                            row.col(|ui| {
                                ui.label(
                                    RichText::new(format!("${}", fmt::fmt_cost_short_optional(agent.cost_usd)))
                                        .monospace()
                                        .size(11.0),
                                );
                            });
                            row.col(|ui| {
                                ui.label(
                                    RichText::new(fmt::fmt_tokens(agent.tokens_shown()))
                                        .monospace()
                                        .size(11.0),
                                );
                            });
                            row.col(|ui| {
                                let ram = agent
                                    .rss_mb
                                    .map(|m| format!("{m}M"))
                                    .unwrap_or_else(|| "-".into());
                                ui.label(RichText::new(ram).monospace().size(11.0));
                            });
                            row.col(|ui| {
                                let elapsed = fmt::fmt_elapsed_short(now_ms.saturating_sub(agent.started_ms));
                                ui.label(RichText::new(elapsed).monospace().size(11.0));
                            });
                            row.col(|ui| {
                                ui.horizontal(|ui| {
                                    if let Some(pid) = agent.pid.filter(|&p| p > 1) {
                                        let is_idle = matches!(
                                            agent.state,
                                            AgentState::Idle | AgentState::Done | AgentState::Error
                                        );
                                        let lbl = if is_idle {
                                            format!("{} Kill Switch", icons::SKULL)
                                        } else {
                                            format!("{} Cancel", icons::STOP)
                                        };
                                        if ui.small_button(lbl).clicked() {
                                            actions.push(UiAction::CancelAgent {
                                                id: agent.id.clone(),
                                                pid,
                                            });
                                        }
                                    } else if matches!(
                                        agent.state,
                                        AgentState::Idle | AgentState::Done | AgentState::Error
                                    ) && ui.small_button("Dismiss").clicked()
                                    {
                                        actions.push(UiAction::DismissAgent {
                                            id: agent.id.clone(),
                                        });
                                    }
                                    if agent.resume_id.is_some()
                                        && ui.small_button(format!("{} Resume", icons::PLAY)).clicked()
                                    {
                                        actions.push(UiAction::ResumeAgent {
                                            id: agent.id.clone(),
                                        });
                                    }
                                    if ui.small_button(format!("{} Hide", icons::EYE_SLASH)).clicked() {
                                        if !state.hidden_agents.contains(&agent.id) {
                                            state.hidden_agents.push(agent.id.clone());
                                            state.persist_now(now_ms);
                                            actions.push(UiAction::ApplyHiddenAgents);
                                        }
                                        if state.selected_agent.as_deref() == Some(agent.id.as_str()) {
                                            state.selected_agent = None;
                                        }
                                    }
                                });
                            });
                        });
                    }
                });
        });
}

#[allow(clippy::too_many_arguments)]
fn draw_agent_card(
    ui: &mut egui::Ui,
    agent: &Agent,
    depth: usize,
    is_sel: bool,
    team_name: Option<&str>,
    now_ms: u64,
    selected: &mut Option<AgentId>,
    actions: &mut Vec<UiAction>,
) {
    let pal = ThemePalette::from_ctx(ui.ctx());
    let fill = if is_sel { pal.selected } else { pal.card };
    let stroke = if is_sel {
        Stroke::new(1.2_f32, pal.border_selected)
    } else if agent.state == AgentState::NeedsYou {
        Stroke::new(1.2_f32, pal.status_error)
    } else {
        Stroke::new(1.0_f32, pal.border_subtle)
    };

    let indent = (depth.min(4) as f32) * 10.0;
    ui.push_id(&agent.id, |ui| {
        ui.horizontal(|ui| {
            if indent > 0.0 {
                ui.add_space(indent);
            }
            let resp = card_frame_styled(ui, None, fill, stroke, |ui| {
            ui.horizontal(|ui| {
                let badge_col = pal.state_color(agent.state);
                let name = truncate_end(&fmt::tree_label(&agent.label, depth), 28);
                let lbl_resp = ui.selectable_label(
                    is_sel,
                    RichText::new(name).strong().color(theme::kind_badge_color(agent.kind)),
                );
                if lbl_resp.clicked() {
                    *selected = Some(agent.id.clone());
                }
                if agent.label.chars().count() > 26 {
                    lbl_resp.on_hover_text(&agent.label);
                }
                if let Some(tname) = team_name {
                    badge(ui, &truncate_end(tname, 14), pal.elevated, pal.status_reading);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let elapsed = fmt::fmt_elapsed_short(now_ms.saturating_sub(agent.started_ms));
                    ui.label(RichText::new(elapsed).monospace().size(11.0).color(pal.text_muted));
                    status_pill(ui, fmt::state_short(agent.state), badge_col);
                });
            });

            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "${} · {} tok",
                        fmt::fmt_cost_short_optional(agent.cost_usd),
                        fmt::fmt_tokens(agent.tokens_shown())
                    ))
                    .monospace()
                    .size(11.0)
                    .color(theme::TEXT_SECONDARY),
                );
                if let Some(rss) = agent.rss_mb {
                    ui.label(RichText::new(format!("{rss} MB")).monospace().size(11.0).color(theme::TEXT_MUTED));
                }
                let rm = fmt::role_or_model(agent);
                if rm != "-" {
                    ui.label(RichText::new(rm).size(11.0).color(theme::TEXT_MUTED));
                }
            });

            if let Some(ctx_pct) = agent.context_pct {
                let frac = (ctx_pct / 100.0).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!("Context {ctx_pct:.0}%"))
                        .desired_height(13.0),
                );
            }

            if !agent.activity.is_empty() {
                ui.label(
                    RichText::new(fmt::trunc(&agent.activity, 64))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
            }

            if let Some(ref req_id) = agent.pending_permission {
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    if action_button(ui, "✓ Approve", theme::STATUS_WORKING).clicked() {
                        actions.push(UiAction::ApprovePermission {
                            id: agent.id.clone(),
                            request_id: req_id.clone(),
                        });
                    }
                    if action_button(ui, "✕ Deny", theme::STATUS_ERROR).clicked() {
                        actions.push(UiAction::DenyPermission {
                            id: agent.id.clone(),
                            request_id: req_id.clone(),
                        });
                    }
                });
            }
        })
            .response;
            if resp.clicked() {
                *selected = Some(agent.id.clone());
            }
        });
    });
}

/// Right-docked Teams inspector panel (`DockTab::Teams`).
pub struct TeamsPanel;

impl TeamsPanel {
    pub fn draw(ui: &mut egui::Ui, scene: &Scene, now_ms: u64) {
        section_header(ui, "Swarm Teams", Some("Active Antigravity & multi-agent teams"));
        ui.add_space(theme::SPACE_SM);

        if scene.teams.is_empty() {
            empty_state(
                ui,
                "No active teams",
                "Teams appear here when an Antigravity swarm or team session is running.",
            );
            return;
        }

        let total_members: usize = scene.teams.iter().map(|t| t.members.len()).sum();
        let total_done: usize = scene.teams.iter().map(|t| t.tasks_done).sum();
        let total_tasks: usize = scene.teams.iter().map(|t| t.tasks_total).sum();

        ui.horizontal_wrapped(|ui| {
            metric_tile(ui, "Teams", &scene.teams.len().to_string(), theme::ACCENT_PRIMARY);
            metric_tile(ui, "Members", &total_members.to_string(), theme::STATUS_READING);
            metric_tile(ui, "Tasks", &format!("{total_done}/{total_tasks}"), theme::STATUS_WORKING);
        });
        ui.add_space(theme::SPACE_SM);

        egui::ScrollArea::vertical().id_salt("teams_scroll").show(ui, |ui| {
            for team in &scene.teams {
                draw_team_card(ui, team, now_ms);
                ui.add_space(theme::SPACE_SM);
            }
        });
    }
}

fn draw_team_card(ui: &mut egui::Ui, team: &SwarmTeam, now_ms: u64) {
    card_frame(ui, None, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&team.title).strong().size(13.0).color(theme::TEXT_PRIMARY));
            if !team.backend.is_empty() {
                badge(ui, &team.backend, theme::BG_ELEVATED, theme::STATUS_READING);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ago = fmt::fmt_ago(now_ms, team.updated_ms);
                ui.label(RichText::new(ago).monospace().size(10.5).color(theme::TEXT_MUTED));
            });
        });

        if let Some(ref gtitle) = team.goal_title {
            ui.label(RichText::new(gtitle).strong().size(11.5).color(theme::ACCENT_PRIMARY));
        }
        if let Some(ref gline) = team.goal_line {
            ui.label(RichText::new(gline).size(11.0).color(theme::TEXT_SECONDARY));
        }

        if team.tasks_total > 0 {
            ui.add_space(theme::SPACE_XS);
            let frac = (team.tasks_done as f32 / team.tasks_total as f32).clamp(0.0, 1.0);
            ui.add(
                egui::ProgressBar::new(frac)
                    .text(format!("Tasks {}/{}", team.tasks_done, team.tasks_total))
                    .desired_height(14.0),
            );
        }

        if !team.members.is_empty() {
            ui.add_space(theme::SPACE_SM);
            ui.label(RichText::new("Members").strong().size(11.5).color(theme::TEXT_MUTED));
            for m in &team.members {
                ui.add_space(2.0);
                card_frame_styled(
                    ui,
                    None,
                    theme::BG_ELEVATED,
                    Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&m.name).strong().size(11.5).color(theme::TEXT_PRIMARY));
                            if !m.role.is_empty() {
                                badge(ui, &m.role, theme::BG_CARD, theme::TEXT_SECONDARY);
                            }
                            if m.killed {
                                badge(ui, "KILLED", Color32::from_rgb(78, 26, 28), theme::STATUS_ERROR);
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let st_col = if m.killed {
                                    theme::STATUS_ERROR
                                } else if m.state.eq_ignore_ascii_case("working")
                                    || m.state.eq_ignore_ascii_case("running")
                                {
                                    theme::STATUS_WORKING
                                } else {
                                    theme::STATUS_MUTED
                                };
                                status_pill(ui, &m.state, st_col);
                            });
                        });
                        if !m.model.is_empty() {
                            ui.label(RichText::new(&m.model).monospace().size(10.5).color(theme::TEXT_MUTED));
                        }
                        if let Some(ref post) = m.last_post {
                            if !post.is_empty() {
                                ui.label(RichText::new(fmt::trunc(post, 80)).size(11.0).color(theme::TEXT_SECONDARY));
                            }
                        }
                    },
                );
            }
        }

        if !team.recent_messages.is_empty() {
            ui.add_space(theme::SPACE_SM);
            ui.label(RichText::new("Recent Board Messages").strong().size(11.5).color(theme::TEXT_MUTED));
            for msg in team.recent_messages.iter().rev().take(5) {
                ui.label(RichText::new(format!("• {}", fmt::trunc(msg, 110))).size(11.0).color(theme::TEXT_SECONDARY));
            }
        }
    });
}

/// Right-docked Boss Inbox, Structured Reports & Alerts panel (`DockTab::Inbox`).
pub struct ReportsPanel;

impl ReportsPanel {
    pub fn draw(ui: &mut egui::Ui, state: &mut DesktopState, scene: &Scene, now_ms: u64) {
        ui.horizontal(|ui| {
            section_header(ui, "Boss Inbox & Reports", None);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.selectable_value(&mut state.inbox_only_boss, false, "All");
                ui.selectable_value(&mut state.inbox_only_boss, true, "Boss Only");
            });
        });

        ui.add_space(theme::SPACE_XS);
        search_bar(ui, &mut state.report_search, "Search reports…");
        ui.add_space(theme::SPACE_XS);

        let src_items = [
            (ReportSourceFilter::All, "All".to_string()),
            (ReportSourceFilter::Claude, "Claude".to_string()),
            (ReportSourceFilter::Agy, "Agy".to_string()),
            (ReportSourceFilter::Rosso, "Rosso".to_string()),
            (ReportSourceFilter::Teams, "Teams".to_string()),
        ];
        tab_strip(ui, &mut state.report_source_filter, &src_items);
        ui.add_space(theme::SPACE_XS);

        let reports = filter_reports(
            scene,
            state.inbox_only_boss,
            state.report_source_filter,
            &state.report_search,
        );

        if reports.is_empty() {
            empty_state(
                ui,
                "No matching reports",
                "Reports from agents, ROSSO jobs, and teams appear here.",
            );
        } else {
            if state
                .selected_report_id
                .is_none_or(|id| !reports.iter().any(|r| r.id == id))
            {
                state.selected_report_id = Some(reports[0].id);
            }

            egui::ScrollArea::vertical()
                .id_salt("inbox_list_scroll")
                .max_height(145.0)
                .show(ui, |ui| {
                    for r in &reports {
                        let is_sel = state.selected_report_id == Some(r.id);
                        let kind_tag = match r.kind {
                            ReportKind::Result => "RESULT",
                            ReportKind::Report => "REPORT",
                            ReportKind::Task => "TASK",
                        };
                        let ago = fmt::fmt_ago(now_ms, r.at_ms);
                        let label = format!("[{kind_tag}] {} · {} ({ago})", r.from_label, fmt::trunc(&r.title, 28));
                        ui.push_id(r.id, |ui| {
                            if ui.selectable_label(is_sel, label).clicked() {
                                state.selected_report_id = Some(r.id);
                            }
                        });
                    }
                });

            ui.add_space(theme::SPACE_XS);
            if let Some(sel_id) = state.selected_report_id {
                if let Some(report) = reports.iter().find(|r| r.id == sel_id) {
                    let src = report_source(scene, report);
                    let mut toast_msg: Option<String> = None;

                    card_frame(ui, None, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&report.title).strong().size(13.0).color(theme::TEXT_PRIMARY));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                badge(ui, src.label(), theme::BG_ELEVATED, theme::ACCENT_PRIMARY);
                            });
                        });
                        ui.label(
                            RichText::new(format!("From {} → {}", report.from_label, report.to_label))
                                .size(11.0)
                                .color(theme::TEXT_MUTED),
                        );
                        ui.add_space(theme::SPACE_XS);

                        ui.horizontal_wrapped(|ui| {
                            let view_items = [
                                (ReportViewMode::Structured, "Structured".to_string()),
                                (ReportViewMode::Summary, "Summary".to_string()),
                                (ReportViewMode::Brief, "Brief".to_string()),
                                (ReportViewMode::Full, "Full".to_string()),
                                (ReportViewMode::Raw, "Raw".to_string()),
                            ];
                            tab_strip(ui, &mut state.report_view_mode, &view_items);
                        });

                        ui.horizontal(|ui| {
                            if ui.small_button("Copy Markdown").clicked() {
                                let md = format!("# {}\n\n{}", report.title, report.body);
                                ui.ctx().copy_text(md);
                                toast_msg = Some("Copied report markdown to clipboard".into());
                            }
                            if ui.small_button("Export .md…").clicked() {
                                let default_name = format!("report-{}.md", report.id);
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_title("Export Report as Markdown")
                                    .set_file_name(&default_name)
                                    .add_filter("Markdown", &["md"])
                                    .save_file()
                                {
                                    let md = format!("# {}\n\nFrom: {}\nTo: {}\n\n{}\n", report.title, report.from_label, report.to_label, report.body);
                                    match std::fs::write(&path, md) {
                                        Ok(()) => toast_msg = Some(format!("Exported to {}", path.display())),
                                        Err(e) => toast_msg = Some(format!("Export failed: {e}")),
                                    }
                                }
                            }
                        });

                        ui.separator();
                        egui::ScrollArea::vertical()
                            .id_salt("inbox_preview_scroll")
                            .max_height(210.0)
                            .show(ui, |ui| {
                                let parsed = reader::parse_body(&report.body);
                                match state.report_view_mode {
                                    ReportViewMode::Structured => {
                                        if !parsed.fields.is_empty() {
                                            card_frame_styled(
                                                ui,
                                                Some("Metadata"),
                                                theme::BG_ELEVATED,
                                                Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                                                |ui| {
                                                    for (k, v) in &parsed.fields {
                                                        ui.label(
                                                            RichText::new(format!("{k}: {v}"))
                                                                .size(11.0)
                                                                .color(theme::ACCENT_PRIMARY),
                                                        );
                                                    }
                                                },
                                            );
                                            ui.add_space(theme::SPACE_XS);
                                        }
                                        let sections = parse_structured_sections(&parsed.content);
                                        if sections.is_empty() {
                                            render_markdown_preview(ui, &parsed.content);
                                        } else {
                                            for sec in sections {
                                                card_frame_styled(
                                                    ui,
                                                    Some(&sec.heading),
                                                    theme::BG_ELEVATED,
                                                    Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                                                    |ui| {
                                                        render_markdown_preview(ui, &sec.body);
                                                    },
                                                );
                                                ui.add_space(theme::SPACE_XS);
                                            }
                                        }
                                    }
                                    ReportViewMode::Summary => {
                                        let sum = reader::summary_of(&report.body);
                                        render_markdown_preview(ui, &sum);
                                    }
                                    ReportViewMode::Brief => {
                                        let brief_src = if report.kind == ReportKind::Task && report.brief.trim().is_empty() {
                                            parsed.content.as_str()
                                        } else {
                                            report.brief.as_str()
                                        };
                                        if brief_src.trim().is_empty() {
                                            ui.label(
                                                RichText::new("(no task brief attached)")
                                                    .italics()
                                                    .color(theme::TEXT_MUTED),
                                            );
                                        } else {
                                            CommonMarkViewer::new().show(
                                                ui,
                                                &mut state.markdown_cache,
                                                brief_src,
                                            );
                                        }
                                    }
                                    ReportViewMode::Full => {
                                        for (k, v) in &parsed.fields {
                                            ui.label(
                                                RichText::new(format!("{k}: {v}"))
                                                    .size(11.0)
                                                    .color(theme::ACCENT_PRIMARY),
                                            );
                                        }
                                        CommonMarkViewer::new().show(
                                            ui,
                                            &mut state.markdown_cache,
                                            &parsed.content,
                                        );
                                    }
                                    ReportViewMode::Raw => {
                                        ui.label(RichText::new(&report.body).monospace().size(11.0));
                                    }
                                }
                            });
                    });

                    if let Some(msg) = toast_msg {
                        state.push_toast(AlertLevel::Info, msg, now_ms);
                    }
                }
            }
        }

        ui.add_space(theme::SPACE_MD);
        ui.separator();

        // Section 2: Active Alerts
        let alerts = state.visible_alerts(scene);
        ui.horizontal(|ui| {
            section_header(ui, &format!("Alerts ({})", alerts.len()), None);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!alerts.is_empty(), egui::Button::new("Clear")).clicked() {
                    state.clear_alerts(now_ms);
                }
            });
        });

        if alerts.is_empty() {
            ui.label(RichText::new("No active alerts.").italics().color(theme::TEXT_MUTED));
        } else {
            egui::ScrollArea::vertical().id_salt("alerts_scroll").show(ui, |ui| {
                for a in alerts {
                    let col = theme::alert_color(a.level);
                    let ago = fmt::fmt_ago(now_ms, a.at_ms);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(fmt::level_tag(a.level)).strong().size(11.0).color(col));
                        ui.label(RichText::new(format!("[{ago}]")).monospace().size(11.0).color(theme::TEXT_MUTED));
                        ui.label(RichText::new(&a.message).size(11.5));
                    });
                }
            });
        }
    }
}

/// Interactive Telemetry panel (`DockPane::Telemetry`) with `egui_plot` charts.
pub struct TelemetryPanel;

impl TelemetryPanel {
    pub fn draw(ui: &mut egui::Ui, state: &DesktopState, scene: &Scene, now_ms: u64) {
        egui::ScrollArea::vertical()
            .id_salt("telemetry_scroll")
            .show(ui, |ui| {
                section_header(
                    ui,
                    "Live Telemetry (30-min Window)",
                    Some("Cost, agent activity, and router RAM/slot utilization"),
                );
                ui.add_space(theme::SPACE_XS);

                let active_count = scene
                    .agents
                    .values()
                    .filter(|a| app_panels::is_active(a.state))
                    .count();
                let max_slots = scene.router.max_concurrent.or(scene.router.capacity).unwrap_or(0);
                let free_ram = scene
                    .router
                    .free_mb
                    .map(|m| format!("{m} MB"))
                    .unwrap_or_else(|| "—".into());

                ui.horizontal_wrapped(|ui| {
                    metric_tile(
                        ui,
                        "Total Cost",
                        &fmt::fmt_cost(scene.total_cost_usd),
                        theme::STATUS_DONE,
                    );
                    metric_tile(
                        ui,
                        "Tokens",
                        &fmt::fmt_tokens(scene.total_tokens),
                        theme::ACCENT_PRIMARY,
                    );
                    metric_tile(
                        ui,
                        "Active",
                        &format!("{active_count}/{}", scene.agents.len()),
                        theme::STATUS_WORKING,
                    );
                    metric_tile(
                        ui,
                        "Slots",
                        &format!("{}/{max_slots}", scene.router.busy_slots),
                        theme::STATUS_THINKING,
                    );
                    metric_tile(ui, "Free RAM", &free_ram, theme::STATUS_WAITING);
                });

                ui.add_space(theme::SPACE_SM);

                // Plot 1: 30-min Cost & Active Agents
                card_frame(ui, Some("30-min Cost ($) & Active Agents"), |ui| {
                    let mut cost_pts: Vec<[f64; 2]> = Vec::new();
                    let mut act_pts: Vec<[f64; 2]> = Vec::new();
                    if state.telemetry_history.is_empty() {
                        cost_pts.push([0.0, scene.total_cost_usd]);
                        act_pts.push([0.0, active_count as f64]);
                    } else {
                        for s in &state.telemetry_history {
                            let mins_ago = -((now_ms.saturating_sub(s.at_ms)) as f64 / 60_000.0);
                            cost_pts.push([mins_ago, s.total_cost_usd]);
                            act_pts.push([mins_ago, s.active_agents as f64]);
                        }
                    }

                    Plot::new("telemetry_cost_activity_plot")
                        .height(170.0)
                        .legend(Legend::default())
                        .x_axis_label("Minutes from now")
                        .show(ui, |plot_ui| {
                            plot_ui.line(
                                Line::new(PlotPoints::from(cost_pts))
                                    .name("Cost (USD)")
                                    .color(theme::STATUS_DONE),
                            );
                            plot_ui.line(
                                Line::new(PlotPoints::from(act_pts))
                                    .name("Active Agents")
                                    .color(theme::ACCENT_PRIMARY),
                            );
                        });
                });

                ui.add_space(theme::SPACE_SM);

                // Plot 2: Router RAM & Slot Usage
                card_frame(ui, Some("Router RAM & Slot Usage"), |ui| {
                    let free_mb = scene.router.free_mb.unwrap_or(0) as f64;
                    let reserved_mb = scene.router_extra.reserved_mb.unwrap_or(0) as f64;
                    let agent_rss_mb: f64 = scene
                        .agents
                        .values()
                        .filter_map(|a| a.rss_mb)
                        .map(|m| m as f64)
                        .sum();
                    let busy_slots = scene.router.busy_slots as f64;
                    let cap_slots = max_slots.saturating_sub(scene.router.busy_slots) as f64;

                    let bars = vec![
                        Bar::new(0.0, free_mb)
                            .name("Free RAM (MB)")
                            .fill(theme::STATUS_WORKING),
                        Bar::new(1.0, reserved_mb)
                            .name("Reserved RAM (MB)")
                            .fill(theme::STATUS_WAITING),
                        Bar::new(2.0, agent_rss_mb)
                            .name("Agent RSS (MB)")
                            .fill(theme::ACCENT_PRIMARY),
                        Bar::new(3.5, busy_slots * 100.0)
                            .name(format!("Busy Slots ({})", scene.router.busy_slots))
                            .fill(theme::STATUS_THINKING),
                        Bar::new(4.5, cap_slots * 100.0)
                            .name(format!("Free Slots ({})", max_slots.saturating_sub(scene.router.busy_slots)))
                            .fill(theme::STATUS_MUTED),
                    ];

                    Plot::new("telemetry_router_ram_plot")
                        .height(170.0)
                        .legend(Legend::default())
                        .show(ui, |plot_ui| {
                            plot_ui.bar_chart(BarChart::new(bars).width(0.65));
                        });
                });
            });
    }
}

/// Right-docked Whiteboard panel (`DockTab::Whiteboard`).
pub struct WhiteboardPanel;

impl WhiteboardPanel {
    pub fn draw(
        ui: &mut egui::Ui,
        state: &mut DesktopState,
        scene: &Scene,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        let (done, total) = state.whiteboard.counts();
        let pct = state.whiteboard.completion_pct();
        let frac = if total == 0 { 0.0 } else { done as f32 / total as f32 };

        section_header(ui, "Office Whiteboard", Some("Synced to the back-wall pixel whiteboard"));
        ui.add_space(theme::SPACE_XS);
        ui.add(
            egui::ProgressBar::new(frac)
                .text(format!("{pct}% ({done}/{total})"))
                .desired_height(18.0),
        );
        ui.add_space(theme::SPACE_SM);

        let mut wb_changed = false;
        ui.horizontal(|ui| {
            let mut sync_waves = state.whiteboard.sync_waves;
            if ui.checkbox(&mut sync_waves, "Sync ROSSO waves").changed()
                && state.wb_set_sync_waves(sync_waves, scene, now_ms)
            {
                wb_changed = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let has_done_manual = state
                    .whiteboard
                    .items
                    .iter()
                    .any(|i| i.done && i.source == TaskSource::Manual);
                if ui.add_enabled(has_done_manual, egui::Button::new("Clear Done")).clicked() {
                    let removed = state.wb_clear_done(now_ms);
                    if removed > 0 {
                        wb_changed = true;
                        state.push_toast(AlertLevel::Info, format!("Cleared {removed} done task(s)"), now_ms);
                    }
                }
            });
        });

        ui.add_space(theme::SPACE_SM);

        ui.horizontal(|ui| {
            let te = ui.add(
                egui::TextEdit::singleline(&mut state.wb_new_title)
                    .hint_text("Add a whiteboard task…")
                    .desired_width(ui.available_width() - 56.0),
            );
            let submit = (te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Add").clicked();
            if submit && state.wb_add(now_ms) {
                wb_changed = true;
            }
        });

        ui.separator();

        let mut toggle_idx = None;
        let mut remove_idx = None;
        let mut save_edit: Option<(usize, String)> = None;
        if state.whiteboard.items.is_empty() {
            empty_state(
                ui,
                "No tasks yet",
                "Add one above to draw it on the back-wall whiteboard.",
            );
        } else {
            egui::ScrollArea::vertical().id_salt("whiteboard_scroll").show(ui, |ui| {
                for (idx, item) in state.whiteboard.items.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut checked = item.done;
                        if ui.checkbox(&mut checked, "").changed() {
                            toggle_idx = Some(idx);
                        }
                        if state.wb_edit_idx == Some(idx) {
                            let te = ui.add(
                                egui::TextEdit::singleline(&mut state.wb_edit_title)
                                    .desired_width(ui.available_width() - 90.0),
                            );
                            if (te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                || ui.small_button("Save").clicked()
                            {
                                save_edit = Some((idx, state.wb_edit_title.clone()));
                                state.wb_edit_idx = None;
                            }
                            if ui.small_button("Esc").clicked() {
                                state.wb_edit_idx = None;
                            }
                        } else {
                            let text = if item.done {
                                RichText::new(&item.title).strikethrough().color(theme::TEXT_MUTED)
                            } else {
                                RichText::new(&item.title).color(theme::TEXT_PRIMARY)
                            };
                            ui.label(text);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("×").on_hover_text("Delete task").clicked() {
                                    remove_idx = Some(idx);
                                }
                                if item.source == TaskSource::Manual
                                    && ui.small_button("✎").on_hover_text("Edit title").clicked()
                                {
                                    state.wb_edit_idx = Some(idx);
                                    state.wb_edit_title = item.title.clone();
                                }
                                if item.source == TaskSource::Wave {
                                    badge(ui, "auto", theme::BG_ELEVATED, theme::STATUS_READING);
                                }
                            });
                        }
                    });
                }
            });
        }

        if let Some((idx, new_title)) = save_edit {
            if state.whiteboard.edit_title(idx, &new_title) {
                state.save_whiteboard(now_ms);
                wb_changed = true;
            }
        }
        if let Some(i) = toggle_idx {
            if state.wb_toggle(i, now_ms) {
                wb_changed = true;
            }
        }
        if let Some(i) = remove_idx {
            if state.wb_remove(i, now_ms) {
                wb_changed = true;
            }
        }
        if wb_changed {
            actions.push(UiAction::SyncWhiteboardToRenderer);
        }
    }
}

/// Right-docked CEO Outfit, Theme Presets & Preferences panel (`DockTab::CeoOutfit`).
pub struct CeoOutfitPanel;

impl CeoOutfitPanel {
    pub fn draw(
        ui: &mut egui::Ui,
        state: &mut DesktopState,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        egui::ScrollArea::vertical().id_salt("ceo_outfit_scroll").show(ui, |ui| {
            card_frame(ui, None, |ui| {
                ui.horizontal(|ui| {
                    section_header(ui, "CEO Outfit & Colors", None);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Refresh").clicked() {
                            actions.push(UiAction::RefreshOutfits);
                        }
                    });
                });
                ui.add_space(theme::SPACE_XS);

                ui.label("Installed Outfit Pack:");
                let current_text = state
                    .outfit_draft_name
                    .as_deref()
                    .unwrap_or("(procedural)")
                    .to_string();
                egui::ComboBox::from_id_salt("ceo_outfit_combo")
                    .selected_text(&current_text)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(state.outfit_draft_name.is_none(), "(procedural)")
                            .clicked()
                        {
                            state.outfit_draft_name = None;
                        }
                        for name in &state.available_outfits {
                            let is_sel = state.outfit_draft_name.as_deref() == Some(name.as_str());
                            if ui.selectable_label(is_sel, name).clicked() {
                                state.outfit_draft_name = Some(name.clone());
                            }
                        }
                    });

                ui.add_space(theme::SPACE_SM);
                ui.label("Overlay Mode:");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut state.outfit_draft_full, false, "Torso (keep procedural head)");
                    ui.radio_value(&mut state.outfit_draft_full, true, "Full sprite");
                });

                ui.add_space(theme::SPACE_SM);
                ui.label("Optional Color Overrides (#rrggbb):");
                ui.horizontal(|ui| {
                    ui.label("Primary:    ");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.outfit_draft_primary)
                            .hint_text("#d0202a")
                            .desired_width(110.0),
                    );
                    if let Some(c) = parse_hex_color32(&state.outfit_draft_primary) {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 3.0, c);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Secondary:");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.outfit_draft_secondary)
                            .hint_text("#18181b")
                            .desired_width(110.0),
                    );
                    if let Some(c) = parse_hex_color32(&state.outfit_draft_secondary) {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 3.0, c);
                    }
                });

                if let Some(ref err) = state.outfit_error {
                    ui.add_space(theme::SPACE_XS);
                    ui.label(RichText::new(err).color(theme::STATUS_ERROR).size(11.5));
                }

                ui.add_space(theme::SPACE_SM);
                ui.horizontal(|ui| {
                    if action_button(ui, "Apply & Save", theme::STATUS_WORKING).clicked() {
                        match state.apply_outfit_draft(now_ms) {
                            Ok(act) => actions.push(act),
                            Err(e) => state.outfit_error = Some(e),
                        }
                    }
                    if ui.button("Reset Colors").clicked() {
                        state.outfit_draft_primary.clear();
                        state.outfit_draft_secondary.clear();
                        state.outfit_error = None;
                    }
                });
            });

            ui.add_space(theme::SPACE_SM);

            card_frame(ui, Some("Theme Presets"), |ui| {
                let current_label = state.active_theme_label().to_string();
                let mut picked: Option<String> = None;
                ui.horizontal_wrapped(|ui| {
                    for name in &state.available_themes {
                        if ui.selectable_label(current_label == *name, name).clicked() {
                            picked = Some(name.clone());
                        }
                    }
                });
                if let Some(name) = picked {
                    actions.extend(state.select_theme_preset(&name, now_ms));
                }
            });

            ui.add_space(theme::SPACE_SM);

            card_frame(ui, Some("Audio & Display"), |ui| {
                let mut snd = state.sound;
                if ui.checkbox(&mut snd, "Sound effects").changed() {
                    state.sound = snd;
                    state.persist_now(now_ms);
                    actions.push(UiAction::ToggleSound(snd));
                }
                let mut notif = state.notifications;
                if ui.checkbox(&mut notif, "Desktop notifications").changed() {
                    state.notifications = notif;
                    state.persist_now(now_ms);
                    actions.push(UiAction::ToggleNotifications(notif));
                }

                ui.separator();
                let mut show_changed = false;
                show_changed |= ui.checkbox(&mut state.show.names, "Show agent names").changed();
                show_changed |= ui.checkbox(&mut state.show.bubbles, "Show speech bubbles").changed();
                show_changed |= ui.checkbox(&mut state.show.cat, "Show office cat").changed();
                show_changed |= ui.checkbox(&mut state.show.scanlines, "CRT scanlines").changed();
                if show_changed {
                    state.persist_now(now_ms);
                    actions.push(UiAction::ApplyShow);
                }
            });

            ui.add_space(theme::SPACE_SM);
            ui.label(
                RichText::new("Tip: Drag a PNG or outfit folder onto the window (or use Import…) to install new CEO outfits.")
                    .size(11.5)
                    .color(theme::TEXT_MUTED),
            );
        });
    }
}

/// Live Activity Timeline combining reports, guard decisions, and system alerts.
pub struct ActivityPanel;

impl ActivityPanel {
    pub fn draw(ui: &mut egui::Ui, state: &mut DesktopState, scene: &Scene, now_ms: u64) {
        let pal = ThemePalette::from_ctx(ui.ctx());
        section_header(
            ui,
            "Live Activity Timeline",
            Some("Chronological reports, Security Guard events, and alerts"),
        );
        ui.add_space(theme::SPACE_XS);

        let filter_items = [
            (ActivityFilter::All, "All".to_string()),
            (ActivityFilter::Reports, "Reports".to_string()),
            (ActivityFilter::Security, "Security".to_string()),
            (ActivityFilter::Alerts, "Alerts".to_string()),
        ];
        tab_strip(ui, &mut state.activity_filter, &filter_items);
        ui.add_space(theme::SPACE_SM);

        #[derive(Clone)]
        enum TimelineKind {
            Report(u64),
            Security,
            Alert(Option<String>),
        }
        struct TimelineRow {
            at_ms: u64,
            tag: &'static str,
            color: Color32,
            title: String,
            detail: String,
            kind: TimelineKind,
        }

        let mut rows: Vec<TimelineRow> = Vec::new();
        if matches!(state.activity_filter, ActivityFilter::All | ActivityFilter::Reports) {
            for r in &scene.reports {
                rows.push(TimelineRow {
                    at_ms: r.at_ms,
                    tag: "REPORT",
                    color: pal.accent,
                    title: format!("{}: {}", r.from_label, truncate_end(&r.title, 48)),
                    detail: r.brief.clone(),
                    kind: TimelineKind::Report(r.id),
                });
            }
        }
        if matches!(state.activity_filter, ActivityFilter::All | ActivityFilter::Security) {
            for g in &scene.guard_events {
                let is_deny = g.decision.eq_ignore_ascii_case("deny");
                rows.push(TimelineRow {
                    at_ms: g.at_ms,
                    tag: if is_deny { "DENY" } else { "ALLOW" },
                    color: if is_deny { pal.status_error } else { pal.status_working },
                    title: format!("{} · {}", g.agent, g.tool),
                    detail: g.reason.clone(),
                    kind: TimelineKind::Security,
                });
            }
        }
        if matches!(state.activity_filter, ActivityFilter::All | ActivityFilter::Alerts) {
            for a in state.visible_alerts(scene) {
                rows.push(TimelineRow {
                    at_ms: a.at_ms,
                    tag: fmt::level_tag(a.level),
                    color: pal.alert_color(a.level),
                    title: a.code.clone(),
                    detail: a.message.clone(),
                    kind: TimelineKind::Alert(a.agent.clone()),
                });
            }
        }
        rows.sort_by_key(|a| std::cmp::Reverse(a.at_ms));

        if rows.is_empty() {
            if state.activity_filter != ActivityFilter::All {
                if empty_state_with_action(
                    ui,
                    "No activity in this filter",
                    "Try viewing all activity categories.",
                    "Show All Activity",
                ) {
                    state.activity_filter = ActivityFilter::All;
                }
            } else {
                empty_state(
                    ui,
                    "No activity yet",
                    "Tool hand-offs, guard decisions, and alerts appear here live.",
                );
            }
            return;
        }

        egui::ScrollArea::vertical()
            .id_salt("activity_timeline_scroll")
            .max_height(260.0)
            .show(ui, |ui| {
                for (idx, row) in rows.into_iter().take(80).enumerate() {
                    ui.push_id(idx, |ui| {
                        card_frame(ui, None, |ui| {
                            ui.horizontal(|ui| {
                                badge(ui, row.tag, pal.elevated, row.color);
                                ui.label(
                                    RichText::new(truncate_end(&row.title, 54))
                                        .strong()
                                        .size(12.0)
                                        .color(pal.text_primary),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(fmt::fmt_elapsed_short(now_ms.saturating_sub(row.at_ms)))
                                            .monospace()
                                            .size(10.5)
                                            .color(pal.text_muted),
                                    );
                                });
                            });
                            if !row.detail.trim().is_empty() {
                                ui.label(
                                    RichText::new(truncate_end(&row.detail, 110))
                                        .size(11.0)
                                        .color(pal.text_secondary),
                                );
                            }
                            match row.kind {
                                TimelineKind::Report(id) => {
                                    if ui.small_button("Open Report →").clicked() {
                                        state.selected_report_id = Some(id);
                                        state.inbox_only_boss = false;
                                        state.open_section(SidebarSection::ActivityLogs);
                                    }
                                }
                                TimelineKind::Security => {
                                    if ui.small_button("Filter Security →").clicked() {
                                        state.activity_filter = ActivityFilter::Security;
                                        state.open_section(SidebarSection::ActivityLogs);
                                    }
                                }
                                TimelineKind::Alert(Some(agent_id)) => {
                                    if scene.agents.contains_key(&agent_id)
                                        && ui.small_button("Inspect Agent →").clicked()
                                    {
                                        state.selected_agent = Some(agent_id);
                                        state.open_section(SidebarSection::AgentsQueue);
                                    }
                                }
                                TimelineKind::Alert(None) => {}
                            }
                        });
                        ui.add_space(theme::SPACE_XS);
                    });
                }
            });
    }
}

fn queue_activity_label(act: QueueActivity) -> &'static str {
    match act {
        QueueActivity::LineWait => "waiting in line",
        QueueActivity::CheckWatch => "checking watch",
        QueueActivity::ReadDoc => "reading docs",
        QueueActivity::SipCoffee => "sipping coffee",
        QueueActivity::Fidget => "fidgeting",
    }
}

/// Consolidated Section 1: Agents + Queue line (`#pos` + `QueueActivity`).
pub struct AgentsQueueSection;

impl AgentsQueueSection {
    pub fn draw(
        ui: &mut egui::Ui,
        state: &mut DesktopState,
        scene: &Scene,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        let q_entries = queue_entries(scene, now_ms, state.reduced_motion);
        if !q_entries.is_empty() {
            let pal = ThemePalette::from_ctx(ui.ctx());
            card_frame(ui, Some(&format!("Queue ({})", q_entries.len())), |ui| {
                for entry in &q_entries {
                    let label = scene
                        .agents
                        .get(&entry.agent_id)
                        .map(|a| a.label.as_str())
                        .unwrap_or(entry.agent_id.as_str());
                    let busy_tag = if entry.repo_busy { " · repo busy" } else { "" };
                    ui.horizontal_wrapped(|ui| {
                        badge(ui, &format!("#{}", entry.pos), pal.elevated, pal.status_waiting);
                        ui.label(
                            RichText::new(truncate_end(label, 24))
                                .strong()
                                .size(11.5)
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} ({}){}",
                                queue_activity_label(entry.activity),
                                fmt::fmt_ago(now_ms, entry.since_ms),
                                busy_tag
                            ))
                            .size(11.0)
                            .color(pal.text_muted),
                        );
                    });
                }
            });
            ui.add_space(theme::SPACE_XS);
        }
        AgentsPanel::draw(ui, state, scene, now_ms, actions);
    }
}

/// Consolidated Section 2: Merged Reports, Activity Timeline & Security Guard log.
pub struct ActivityLogsSection;

impl ActivityLogsSection {
    pub fn draw(ui: &mut egui::Ui, state: &mut DesktopState, scene: &Scene, now_ms: u64) {
        let pal = ThemePalette::from_ctx(ui.ctx());
        ActivityPanel::draw(ui, state, scene, now_ms);
        ui.add_space(theme::SPACE_SM);
        ui.separator();

        // Security Guard summary & log (replaces SecurityModal).
        card_frame(ui, Some("Security Desk (agy_guard)"), |ui| {
            ui.horizontal_wrapped(|ui| {
                status_pill(ui, &format!("{} Allows", scene.guard_allows), pal.status_working);
                status_pill(
                    ui,
                    &format!("{} Denials", scene.guard_denials),
                    if scene.guard_denials > 0 {
                        pal.status_error
                    } else {
                        pal.status_muted
                    },
                );
            });
            ui.add_space(theme::SPACE_XS);
            if scene.guard_events.is_empty() {
                ui.label(RichText::new("No guard events").italics().size(11.0).color(pal.text_muted));
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("security_log_scroll")
                    .max_height(130.0)
                    .show(ui, |ui| {
                        for ev in scene.guard_events.iter().rev().take(25) {
                            let is_deny = ev.decision.eq_ignore_ascii_case("deny");
                            let col = if is_deny { pal.status_error } else { pal.status_working };
                            let tag = if is_deny { "DENY" } else { "ALLOW" };
                            ui.horizontal_wrapped(|ui| {
                                badge(ui, tag, pal.elevated, col);
                                ui.label(
                                    RichText::new(format!("{} · {} — {}", ev.agent, ev.tool, ev.reason))
                                        .size(11.0),
                                );
                            });
                        }
                    });
            }
        });

        ui.add_space(theme::SPACE_SM);
        ui.separator();
        ReportsPanel::draw(ui, state, scene, now_ms);
    }
}

/// Consolidated Section 3: Merged Usage/Credits/Quota & Live Telemetry plots.
pub struct UsageBudgetSection;

impl UsageBudgetSection {
    pub fn draw(ui: &mut egui::Ui, state: &DesktopState, scene: &Scene, now_ms: u64) {
        let pal = ThemePalette::from_ctx(ui.ctx());
        card_frame(ui, Some("Credits & Quota"), |ui| {
            let live_sum: f64 = scene.agents.values().filter_map(|a| a.cost_usd).sum();
            let spend = if scene.credits.today_cost_usd > 0.0 {
                scene.credits.today_cost_usd
            } else {
                live_sum
            };
            let budget = if scene.credits.daily_budget_usd > 0.0 {
                scene.credits.daily_budget_usd
            } else {
                20.0
            };
            let frac = if spend.is_finite() && budget.is_finite() && budget > 0.0 {
                (spend / budget).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            ui.add(egui::ProgressBar::new(frac).text(format!("${spend:.2} / ${budget:.2}")));
            ui.add_space(theme::SPACE_XS);
            let q_col = if scene.credits.quota_exhausted {
                pal.status_error
            } else {
                pal.status_working
            };
            let q_txt = if scene.credits.quota_exhausted {
                "agy quota: EXHAUSTED"
            } else {
                "agy quota: OK"
            };
            status_pill(ui, q_txt, q_col);
            if let Some(note) = scene.credits.quota_note.as_deref() {
                ui.label(RichText::new(note).size(11.0).color(pal.text_secondary));
            }
            if let Some(hint) = scene.credits.reset_hint.as_deref() {
                ui.label(RichText::new(format!("Reset: {hint}")).size(11.0).color(pal.text_muted));
            }
            ui.add_space(theme::SPACE_XS);

            let mut by_model: std::collections::BTreeMap<&str, (usize, f64, bool, bool)> =
                std::collections::BTreeMap::new();
            for a in scene.agents.values() {
                let m = a.model.as_deref().filter(|s| !s.is_empty()).unwrap_or("unknown");
                let e = by_model.entry(m).or_insert((0, 0.0, false, false));
                e.0 += 1;
                if let Some(cost) = a.cost_usd {
                    e.1 += cost;
                    e.3 = true;
                } else {
                    e.2 = true;
                }
            }
            if by_model.is_empty() {
                ui.label(RichText::new("No active model sessions.").italics().size(11.0).color(pal.text_muted));
            } else {
                for (m, (cnt, cost, has_unknown, has_known)) in by_model {
                    let cost_str = if has_unknown && !has_known {
                        "unknown".to_string()
                    } else if has_unknown {
                        format!("${cost:.2} + unknown")
                    } else {
                        format!("${cost:.2}")
                    };
                    ui.label(RichText::new(format!("{m} ({cnt}x): {cost_str}")).monospace().size(11.0));
                }
            }
        });

        ui.add_space(theme::SPACE_SM);
        TelemetryPanel::draw(ui, state, scene, now_ms);
    }
}

/// Consolidated Section 4: Merged Whiteboard + Teams/Waves.
pub struct BoardTeamsSection;

impl BoardTeamsSection {
    pub fn draw(
        ui: &mut egui::Ui,
        state: &mut DesktopState,
        scene: &Scene,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        WhiteboardPanel::draw(ui, state, scene, now_ms, actions);
        ui.add_space(theme::SPACE_SM);
        ui.separator();
        TeamsPanel::draw(ui, scene, now_ms);
    }
}

/// Consolidated Section 5: Settings, UI Theme, Reduced Motion, Demo Overlay, CEO Outfit & Import.
pub struct SettingsCustomizeSection;

impl SettingsCustomizeSection {
    pub fn draw(
        ui: &mut egui::Ui,
        state: &mut DesktopState,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        card_frame(ui, Some("Workspace & Motion"), |ui| {
            ui.label(RichText::new("UI Theme").size(11.5).color(theme::TEXT_MUTED));
            ui.horizontal_wrapped(|ui| {
                for variant in UiTheme::ALL {
                    if ui
                        .selectable_label(state.ui_theme == variant, variant.label())
                        .clicked()
                    {
                        state.ui_theme = variant;
                        theme::apply_ui_theme(ui.ctx(), variant);
                        state.persist_now(now_ms);
                    }
                }
            });
            ui.add_space(theme::SPACE_XS);
            let mut rm = state.reduced_motion;
            if ui.checkbox(&mut rm, "Reduced motion (slower repaint)").changed() {
                actions.push(UiAction::ToggleReducedMotion(rm));
            }
            let demo_lbl = if state.demo { "Disable Demo Overlay" } else { "Enable Demo Overlay" };
            if action_button(ui, demo_lbl, theme::ACCENT_PRIMARY).clicked() {
                actions.push(UiAction::ToggleDemo);
            }
        });

        ui.add_space(theme::SPACE_SM);
        CeoOutfitPanel::draw(ui, state, now_ms, actions);
        ui.add_space(theme::SPACE_SM);

        card_frame(ui, Some("Import Assets"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Theme Pack…").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().set_title("Import Theme Pack Folder").pick_folder() {
                        if let Err(e) = state.open_import_modal(dir, Some(ImportKind::ThemePack)) {
                            state.push_banner(AlertLevel::Warn, e);
                        }
                    }
                }
                if ui.button("CEO Outfit PNG…").clicked() {
                    if let Some(file) = rfd::FileDialog::new()
                        .set_title("Import CEO Outfit PNG")
                        .add_filter("PNG Image", &["png"])
                        .pick_file()
                    {
                        if let Err(e) = state.open_import_modal(file, Some(ImportKind::CeoOutfit)) {
                            state.push_banner(AlertLevel::Warn, e);
                        }
                    }
                }
                if ui.button("Sound WAV…").clicked() {
                    if let Some(file) = rfd::FileDialog::new()
                        .set_title("Import Custom Sound WAV")
                        .add_filter("WAV Audio", &["wav"])
                        .pick_file()
                    {
                        if let Err(e) = state.open_import_modal(file, Some(ImportKind::SoundWav)) {
                            state.push_banner(AlertLevel::Warn, e);
                        }
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, epaint::Shape, Pos2, Rect, Vec2};
    use office_core::config::Config;
    use office_core::model::{AgentKind, Report, ReportKind, SwarmMember};
    use office_core::whiteboard::Whiteboard;

    fn test_state() -> DesktopState {
        DesktopState::new(
            &Config::default(),
            true,
            vec!["procedural".into()],
            vec![],
            Whiteboard::default(),
            None,
            None,
        )
    }

    fn test_agent(id: &str, label: &str, state: AgentState, pid: Option<u32>) -> Agent {
        Agent {
            id: id.into(),
            kind: AgentKind::Claude,
            label: label.into(),
            parent: None,
            cwd: None,
            role: None,
            model: None,
            slot: None,
            pid,
            state,
            activity: String::new(),
            started_ms: 1_000,
            last_event_ms: 5_000,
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

    fn collect_text_shapes(shape: &Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            Shape::Vec(shapes) => {
                for s in shapes {
                    collect_text_shapes(s, out);
                }
            }
            _ => {}
        }
    }

    fn rendered_texts(output: &egui::FullOutput) -> Vec<(String, Rect)> {
        let mut out = Vec::new();
        for cs in &output.shapes {
            collect_text_shapes(&cs.shape, &mut out);
        }
        out
    }

    fn run_panel(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
        let screen = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 900.0)));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: screen,
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| draw(ui));
            },
        );
        ctx.run(
            egui::RawInput {
                screen_rect: screen,
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| draw(ui));
            },
        )
    }

    fn click_panel_text(
        ctx: &egui::Context,
        pos: Pos2,
        mut draw: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let screen = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 900.0)));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: screen,
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| draw(ui));
            },
        );
        ctx.run(
            egui::RawInput {
                screen_rect: screen,
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| draw(ui));
            },
        )
    }

    #[test]
    fn agents_panel_selected_actions_hidden_unhide_and_filters() {
        let mut scene = Scene::default();
        let idle_pid = test_agent("cc:idle-pid", "IdleWithPid", AgentState::Idle, Some(4242));
        let active_pid = test_agent("cc:active-pid", "ActiveWithPid", AgentState::Typing, Some(4343));
        let idle_nopid = test_agent("cc:idle-nopid", "IdleNoPid", AgentState::Done, None);
        let needs_you = test_agent("cc:needs", "NeedsAgent", AgentState::NeedsYou, Some(4444));
        scene.agents.insert(idle_pid.id.clone(), idle_pid);
        scene.agents.insert(active_pid.id.clone(), active_pid);
        scene.agents.insert(idle_nopid.id.clone(), idle_nopid);
        scene.agents.insert(needs_you.id.clone(), needs_you);

        let mut state = test_state();
        let ctx = egui::Context::default();
        let mut actions = Vec::new();

        // 1. Selected idle agent with pid > 1 shows "Kill Switch" and emits CancelAgent.
        state.selected_agent = Some("cc:idle-pid".into());
        let out = run_panel(&ctx, |ui| AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions));
        let texts = rendered_texts(&out);
        let ks_pos = texts.iter().find(|(t, _)| t == "Kill Switch").unwrap().1.center();
        assert!(!texts.iter().any(|(t, _)| t == "Dismiss"));
        actions.clear();
        let _ = click_panel_text(&ctx, ks_pos, |ui| {
            AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions);
        });
        assert_eq!(
            actions,
            vec![UiAction::CancelAgent {
                id: "cc:idle-pid".into(),
                pid: 4242,
            }]
        );

        // 2. Selected active agent with pid > 1 shows "Cancel" and emits CancelAgent.
        state.selected_agent = Some("cc:active-pid".into());
        let out = run_panel(&ctx, |ui| AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions));
        let texts = rendered_texts(&out);
        let cancel_pos = texts.iter().find(|(t, _)| t == "Cancel").unwrap().1.center();
        actions.clear();
        let _ = click_panel_text(&ctx, cancel_pos, |ui| {
            AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions);
        });
        assert_eq!(
            actions,
            vec![UiAction::CancelAgent {
                id: "cc:active-pid".into(),
                pid: 4343,
            }]
        );

        // 3. Selected idle agent with no pid shows "Dismiss" and emits DismissAgent.
        state.selected_agent = Some("cc:idle-nopid".into());
        let out = run_panel(&ctx, |ui| AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions));
        let texts = rendered_texts(&out);
        let dismiss_pos = texts.iter().find(|(t, _)| t == "Dismiss").unwrap().1.center();
        actions.clear();
        let _ = click_panel_text(&ctx, dismiss_pos, |ui| {
            AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions);
        });
        assert_eq!(
            actions,
            vec![UiAction::DismissAgent {
                id: "cc:idle-nopid".into(),
            }]
        );

        // 4. Status filter NeedsYou + search filter.
        state.selected_agent = None;
        state.agent_status_filter = AgentStatusFilter::NeedsYou;
        let out = run_panel(&ctx, |ui| AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "NeedsAgent"));
        assert!(!texts.iter().any(|(t, _)| t == "ActiveWithPid"));

        // 5. Hidden (N) with no visible matching rows still shows empty state, and Unhide All restores.
        state.agent_status_filter = AgentStatusFilter::All;
        state.hidden_agents = vec!["cc:idle-pid".into()];
        state.agent_search = "no-match-xyz".into();
        let out = run_panel(&ctx, |ui| AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "No matching agents"));
        assert!(texts.iter().any(|(t, _)| t == "Hidden (1)"));

        actions.clear();
        let unhide_pos = texts.iter().find(|(t, _)| t == "Unhide All").unwrap().1.center();
        let _ = click_panel_text(&ctx, unhide_pos, |ui| {
            AgentsPanel::draw(ui, &mut state, &scene, 10_000, &mut actions);
        });
        assert!(state.hidden_agents.is_empty());
        assert_eq!(actions, vec![UiAction::ApplyHiddenAgents]);
    }

    #[test]
    fn teams_panel_renders_empty_and_populated_with_killed_badges() {
        let mut scene = Scene::default();
        let ctx = egui::Context::default();

        let out = run_panel(&ctx, |ui| TeamsPanel::draw(ui, &scene, 50_000));
        assert!(rendered_texts(&out).iter().any(|(t, _)| t == "No active teams"));

        scene.teams.push(SwarmTeam {
            id: "t-1".into(),
            title: "Core Swarm".into(),
            backend: "antigravity".into(),
            goal_title: Some("Fix UI".into()),
            goal_line: Some("Regression pass".into()),
            members: vec![
                SwarmMember {
                    name: "builder".into(),
                    role: "Worker".into(),
                    model: "gemini".into(),
                    state: "working".into(),
                    killed: false,
                    conversation_id: "c1".into(),
                    last_post: Some("Running tests".into()),
                },
                SwarmMember {
                    name: "old-helper".into(),
                    role: "Reviewer".into(),
                    model: "gemini".into(),
                    state: "stopped".into(),
                    killed: true,
                    conversation_id: "c2".into(),
                    last_post: None,
                },
            ],
            tasks_total: 4,
            tasks_done: 2,
            recent_messages: vec!["@coordinator [done] ready".into()],
            updated_ms: 49_000,
        });

        let out = run_panel(&ctx, |ui| TeamsPanel::draw(ui, &scene, 50_000));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "Core Swarm"));
        assert!(texts.iter().any(|(t, _)| t == "KILLED"));
        assert!(texts.iter().any(|(t, _)| t == "working"));
        assert!(texts.iter().any(|(t, _)| t == "stopped"));
        assert!(texts.iter().any(|(t, _)| t == "Tasks 2/4"));
        assert!(texts.iter().any(|(t, _)| t.contains("@coordinator [done] ready")));
    }

    #[test]
    fn reports_panel_view_modes_filters_and_boss_only() {
        let mut scene = Scene::default();
        scene.reports.push(Report {
            id: 10,
            at_ms: 10_000,
            kind: ReportKind::Result,
            from: "team:alpha".into(),
            from_label: "Alpha Team".into(),
            to: None,
            to_label: "Boss".into(),
            title: "Swarm Summary".into(),
            body: "MODEL: gemini\nRESPONSE:\n## Summary\nAll green.".into(),
            brief: "Verify desktop panels".into(),
        });
        scene.reports.push(Report {
            id: 11,
            at_ms: 9_000,
            kind: ReportKind::Report,
            from: "cc:sub".into(),
            from_label: "Sub".into(),
            to: Some("cc:main".into()),
            to_label: "Main".into(),
            title: "Internal Note".into(),
            body: "Subagent detail.".into(),
            brief: String::new(),
        });

        assert_eq!(report_source(&scene, &scene.reports[0]), ReportSourceFilter::Teams);
        assert_eq!(filter_reports(&scene, true, ReportSourceFilter::All, "").len(), 1);
        assert_eq!(filter_reports(&scene, false, ReportSourceFilter::All, "desktop panels").len(), 1);
        assert_eq!(filter_reports(&scene, true, ReportSourceFilter::Teams, "").len(), 1);
        assert_eq!(filter_reports(&scene, true, ReportSourceFilter::Agy, "").len(), 0);

        let mut state = test_state();
        state.selected_report_id = Some(10);
        let ctx = egui::Context::default();

        // Brief mode renders the task brief rather than the body.
        state.report_view_mode = ReportViewMode::Brief;
        let out = run_panel(&ctx, |ui| ReportsPanel::draw(ui, &mut state, &scene, 12_000));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "Verify desktop panels"));
        assert!(!texts.iter().any(|(t, _)| t == "All green."));

        // Full mode renders parsed metadata fields and content.
        state.report_view_mode = ReportViewMode::Full;
        let out = run_panel(&ctx, |ui| ReportsPanel::draw(ui, &mut state, &scene, 12_000));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "MODEL: gemini"));
        assert!(texts.iter().any(|(t, _)| t == "All green."));

        // Raw mode renders unparsed body including RESPONSE: header.
        state.report_view_mode = ReportViewMode::Raw;
        let out = run_panel(&ctx, |ui| ReportsPanel::draw(ui, &mut state, &scene, 12_000));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t.contains("RESPONSE:")));

        // Empty brief on non-Task report shows fallback label.
        state.inbox_only_boss = false;
        state.selected_report_id = Some(11);
        state.report_view_mode = ReportViewMode::Brief;
        let out = run_panel(&ctx, |ui| ReportsPanel::draw(ui, &mut state, &scene, 12_000));
        assert!(rendered_texts(&out).iter().any(|(t, _)| t == "(no task brief attached)"));
    }

    #[test]
    fn agents_table_view_mode_and_telemetry_panel_render() {
        let mut scene = office::render::demo::demo_scene(60_000);
        let mut state = test_state();
        assert_eq!(state.agents_view_mode, AgentsViewMode::Cards);
        state.agents_view_mode = AgentsViewMode::Table;
        state.record_telemetry(&scene, 55_000);
        scene.total_cost_usd += 0.25;
        state.record_telemetry(&scene, 60_000);

        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(720.0, 900.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    AgentsPanel::draw(ui, &mut state, &scene, 60_000, &mut actions);
                });
            },
        );
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "Agent"));
        assert!(texts.iter().any(|(t, _)| t == "Tokens"));
        assert!(texts.iter().any(|(t, _)| t == "Actions"));

        let tel_out = run_panel(&ctx, |ui| {
            TelemetryPanel::draw(ui, &state, &scene, 60_000);
        });
        let tel_texts = rendered_texts(&tel_out);
        assert!(tel_texts.iter().any(|(t, _)| t == "Live Telemetry (30-min Window)"));
        assert!(tel_texts.iter().any(|(t, _)| t == "30-min Cost ($) & Active Agents"));
        assert!(tel_texts.iter().any(|(t, _)| t == "Router RAM & Slot Usage"));
    }

    #[test]
    fn report_source_classifies_rosso_auto_under_rosso() {
        let mut scene = Scene::default();
        let r = Report {
            id: 99,
            at_ms: 1_000,
            kind: ReportKind::Result,
            from: "rosso-auto:release-job".into(),
            from_label: "rosso-auto".into(),
            to: None,
            to_label: "Boss".into(),
            title: "Auto job complete".into(),
            body: "Done".into(),
            brief: String::new(),
        };
        assert_eq!(report_source(&scene, &r), ReportSourceFilter::Rosso);
        scene.reports.push(r);
        assert_eq!(filter_reports(&scene, true, ReportSourceFilter::Rosso, "").len(), 1);
    }

    #[test]
    fn usage_budget_and_activity_logs_sections_render_credits_and_security() {
        let mut scene = Scene::default();
        let mut a1 = test_agent("cc:1", "A1", AgentState::Typing, Some(10));
        a1.model = Some("model-unknown-only".into());
        a1.cost_usd = None;
        let mut a2 = test_agent("cc:2", "A2", AgentState::Queued, Some(11));
        a2.model = Some("model-known".into());
        a2.cost_usd = Some(1.25);
        scene.agents.insert(a1.id.clone(), a1);
        scene.agents.insert(a2.id.clone(), a2);
        scene.credits.today_cost_usd = f64::NAN;
        scene.credits.quota_exhausted = true;
        scene.guard_allows = 3;
        scene.guard_denials = 1;
        scene.guard_events.push(office_core::model::GuardEvent {
            at_ms: 1_000,
            agent: "agy:1".into(),
            tool: "rm".into(),
            decision: "deny".into(),
            reason: "blocked".into(),
        });

        let mut state = test_state();
        let ctx = egui::Context::default();
        let mut actions = Vec::new();

        let aq_out = run_panel(&ctx, |ui| AgentsQueueSection::draw(ui, &mut state, &scene, 10_000, &mut actions));
        let aq_texts = rendered_texts(&aq_out);
        assert!(aq_texts.iter().any(|(t, _)| t == "#1"));

        let usage_out = run_panel(&ctx, |ui| UsageBudgetSection::draw(ui, &state, &scene, 10_000));
        let usage_texts = rendered_texts(&usage_out);
        assert!(usage_texts.iter().any(|(t, _)| t.contains("model-unknown-only (1x): unknown")));
        assert!(usage_texts.iter().any(|(t, _)| t.contains("model-known (1x): $1.25")));
        assert!(usage_texts.iter().any(|(t, _)| t == "agy quota: EXHAUSTED"));

        let act_out = run_panel(&ctx, |ui| ActivityLogsSection::draw(ui, &mut state, &scene, 10_000));
        let act_texts = rendered_texts(&act_out);
        assert!(act_texts.iter().any(|(t, _)| t == "DENY"));
        assert!(act_texts.iter().any(|(t, _)| t.contains("agy:1 · rm — blocked")));
    }
}
