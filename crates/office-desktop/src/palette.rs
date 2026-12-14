//! Zero-animation `⌘K` / `Ctrl+K` Command Palette for instant actions, agents, teams, and reports.

use crate::components::{badge, keycap, truncate_end};
use crate::dock::SidebarSection;
use crate::theme::{self, ThemePalette, UiTheme};
use crate::ui::{ActivityFilter, DesktopState, UiAction};
use eframe::egui::{self, RichText, Rounding, Stroke, Vec2};
use egui_phosphor::regular as icons;
use office::app::fmt;
use office_core::model::{AlertLevel, Scene};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteTarget {
    Dispatch,
    KillSwitch,
    ClearStale,
    ApproveAll,
    ReapOrphans,
    PruneBrain,
    ToggleSidebar,
    ToggleStatusBar,
    ToggleDemo,
    ToggleReducedMotion,
    ResetLayout,
    ToggleSound,
    ToggleNotify,
    ToggleLabels,
    ToggleZones,
    CycleOfficeTheme,
    SetUiTheme(UiTheme),
    SelectAgent(String),
    ExpandSection(SidebarSection),
    SelectReport(u64),
}

#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub category: &'static str,
    pub title: String,
    pub subtitle: String,
    pub shortcut: Option<&'static str>,
    pub target: PaletteTarget,
}

/// Build matching palette entries for `query` across actions, live agents, teams, and reports.
pub fn collect_entries(state: &DesktopState, scene: &Scene, query: &str) -> Vec<PaletteEntry> {
    let mut all = Vec::new();

    all.push(PaletteEntry {
        category: "Action",
        title: "Dispatch New Task…".into(),
        subtitle: "Send a prompt to Claude, agy, or rosso-auto".into(),
        shortcut: None,
        target: PaletteTarget::Dispatch,
    });
    all.push(PaletteEntry {
        category: "Action",
        title: "Open Idle Agent Kill Switch…".into(),
        subtitle: "Find & stop idle sessions or reap orphans".into(),
        shortcut: Some("K"),
        target: PaletteTarget::KillSwitch,
    });
    all.push(PaletteEntry {
        category: "Action",
        title: "Clear Stale Desks".into(),
        subtitle: "Hide idle/done desks without live PIDs".into(),
        shortcut: Some("D"),
        target: PaletteTarget::ClearStale,
    });

    let pending_perms = scene
        .agents
        .values()
        .filter(|a| a.pending_permission.is_some())
        .count();
    if pending_perms > 0 {
        all.push(PaletteEntry {
            category: "Action",
            title: format!("Approve All Pending Permissions ({pending_perms})"),
            subtitle: "Approve every waiting tool permission".into(),
            shortcut: None,
            target: PaletteTarget::ApproveAll,
        });
    }

    if scene.router_extra.orphans > 0 {
        all.push(PaletteEntry {
            category: "Action",
            title: format!("Reap Orphan agy Processes ({})", scene.router_extra.orphans),
            subtitle: "Clean up detached router processes".into(),
            shortcut: None,
            target: PaletteTarget::ReapOrphans,
        });
    }

    all.push(PaletteEntry {
        category: "Action",
        title: "Prune Old agy Brain Directories".into(),
        subtitle: "Remove stale ~/.gemini/antigravity/brain folders".into(),
        shortcut: None,
        target: PaletteTarget::PruneBrain,
    });
    all.push(PaletteEntry {
        category: "View",
        title: if state.sidebar_open {
            "Collapse Right Sidebar".into()
        } else {
            "Expand Right Sidebar".into()
        },
        subtitle: "Toggle the collapsible inspector sidebar".into(),
        shortcut: None,
        target: PaletteTarget::ToggleSidebar,
    });
    all.push(PaletteEntry {
        category: "View",
        title: if state.status_bar_open {
            "Collapse Status Strip".into()
        } else {
            "Expand Status Strip".into()
        },
        subtitle: "Toggle the bottom status bar".into(),
        shortcut: None,
        target: PaletteTarget::ToggleStatusBar,
    });
    all.push(PaletteEntry {
        category: "View",
        title: if state.demo {
            "Disable Demo Overlay".into()
        } else {
            "Enable Demo Overlay".into()
        },
        subtitle: "Toggle synthetic demo agents without affecting live sources".into(),
        shortcut: None,
        target: PaletteTarget::ToggleDemo,
    });
    all.push(PaletteEntry {
        category: "Prefs",
        title: if state.reduced_motion {
            "Disable Reduced Motion".into()
        } else {
            "Enable Reduced Motion".into()
        },
        subtitle: "Slower repaint cadence when reduced motion is active".into(),
        shortcut: None,
        target: PaletteTarget::ToggleReducedMotion,
    });
    all.push(PaletteEntry {
        category: "View",
        title: "Toggle Floorplan Name Tags".into(),
        subtitle: if state.show.names { "Currently ON" } else { "Currently OFF" }.into(),
        shortcut: None,
        target: PaletteTarget::ToggleLabels,
    });
    all.push(PaletteEntry {
        category: "View",
        title: "Toggle Floorplan Zones".into(),
        subtitle: if state.show.zones { "Currently ON" } else { "Currently OFF" }.into(),
        shortcut: None,
        target: PaletteTarget::ToggleZones,
    });
    all.push(PaletteEntry {
        category: "Prefs",
        title: "Cycle Office Pixel Theme".into(),
        subtitle: format!("Active: {}", state.active_theme_label()),
        shortcut: None,
        target: PaletteTarget::CycleOfficeTheme,
    });
    all.push(PaletteEntry {
        category: "Prefs",
        title: if state.sound { "Mute Sound Chimes" } else { "Enable Sound Chimes" }.into(),
        subtitle: "Toggle audio alerts".into(),
        shortcut: None,
        target: PaletteTarget::ToggleSound,
    });
    all.push(PaletteEntry {
        category: "Prefs",
        title: if state.notifications {
            "Disable Desktop Notifications"
        } else {
            "Enable Desktop Notifications"
        }
        .into(),
        subtitle: "Toggle OS notification popups".into(),
        shortcut: None,
        target: PaletteTarget::ToggleNotify,
    });
    all.push(PaletteEntry {
        category: "Layout",
        title: "Reset Sidebar & Sections".into(),
        subtitle: "Restore default sidebar and section collapse state".into(),
        shortcut: None,
        target: PaletteTarget::ResetLayout,
    });

    for ui_theme in UiTheme::ALL {
        all.push(PaletteEntry {
            category: "Theme",
            title: format!("UI Theme: {}", ui_theme.label()),
            subtitle: if ui_theme == state.ui_theme { "Active".into() } else { "Switch desktop theme".into() },
            shortcut: None,
            target: PaletteTarget::SetUiTheme(ui_theme),
        });
    }

    for (idx, sec) in SidebarSection::ALL.iter().copied().enumerate() {
        let sc = match idx {
            0 => Some("1"),
            1 => Some("2"),
            2 => Some("3"),
            3 => Some("4"),
            _ => Some("5"),
        };
        all.push(PaletteEntry {
            category: "Section",
            title: format!("Open Section: {}", sec.label()),
            subtitle: "Expand collapsible sidebar section".into(),
            shortcut: sc,
            target: PaletteTarget::ExpandSection(sec),
        });
    }

    // Live agents (excluding hidden).
    for (id, _) in fmt::agent_rows(scene) {
        if state.hidden_agents.contains(&id) {
            continue;
        }
        let Some(a) = scene.agents.get(&id) else {
            continue;
        };
        all.push(PaletteEntry {
            category: "Agent",
            title: truncate_end(&a.label, 48),
            subtitle: format!(
                "{} · {} · {}",
                fmt::state_name(a.state),
                fmt::role_or_model(a),
                fmt::fmt_cost_short_optional(a.cost_usd)
            ),
            shortcut: None,
            target: PaletteTarget::SelectAgent(a.id.clone()),
        });
    }

    // Swarm teams.
    for team in &scene.teams {
        all.push(PaletteEntry {
            category: "Team",
            title: truncate_end(&team.title, 48),
            subtitle: format!("{} · {} members", team.backend, team.members.len()),
            shortcut: None,
            target: PaletteTarget::ExpandSection(SidebarSection::BoardTeams),
        });
    }

    // Recent reports (newest 12).
    for r in scene.reports.iter().rev().take(12) {
        all.push(PaletteEntry {
            category: "Report",
            title: truncate_end(&r.title, 48),
            subtitle: format!("From {}", r.from_label),
            shortcut: None,
            target: PaletteTarget::SelectReport(r.id),
        });
    }

    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect();
    if tokens.is_empty() {
        return all;
    }
    all.into_iter()
        .filter(|e| {
            let hay = format!("{} {} {}", e.category, e.title, e.subtitle).to_ascii_lowercase();
            tokens.iter().all(|t| hay.contains(t))
        })
        .collect()
}

/// Execute a chosen `PaletteTarget`, mutating `state` and pushing `UiAction`s.
pub fn execute_target(
    ctx: &egui::Context,
    state: &mut DesktopState,
    scene: &Scene,
    now_ms: u64,
    target: PaletteTarget,
    actions: &mut Vec<UiAction>,
) {
    state.palette_open = false;
    state.palette_query.clear();
    state.palette_sel = 0;

    match target {
        PaletteTarget::Dispatch => state.show_dispatch_modal = true,
        PaletteTarget::KillSwitch => state.show_free_ram_modal = true,
        PaletteTarget::ClearStale => {
            let n = state.clear_stale_desks(scene, now_ms);
            if n > 0 {
                actions.push(UiAction::ApplyHiddenAgents);
            }
        }
        PaletteTarget::ApproveAll => actions.push(UiAction::ApproveAllPermissions),
        PaletteTarget::ReapOrphans => actions.push(UiAction::ReapOrphans),
        PaletteTarget::PruneBrain => actions.push(UiAction::PruneAgyBrain),
        PaletteTarget::ToggleSidebar => {
            state.sidebar_open = !state.sidebar_open;
            state.persist_now(now_ms);
        }
        PaletteTarget::ToggleStatusBar => {
            state.status_bar_open = !state.status_bar_open;
            state.persist_now(now_ms);
        }
        PaletteTarget::ToggleDemo => {
            actions.push(UiAction::ToggleDemo);
        }
        PaletteTarget::ToggleReducedMotion => {
            actions.push(UiAction::ToggleReducedMotion(!state.reduced_motion));
        }
        PaletteTarget::ResetLayout => {
            state.reset_layout(now_ms);
            state.push_toast(AlertLevel::Info, "Sidebar layout reset", now_ms);
        }
        PaletteTarget::ToggleSound => {
            state.sound = !state.sound;
            state.persist_now(now_ms);
            actions.push(UiAction::ToggleSound(state.sound));
        }
        PaletteTarget::ToggleNotify => {
            state.notifications = !state.notifications;
            state.persist_now(now_ms);
            actions.push(UiAction::ToggleNotifications(state.notifications));
        }
        PaletteTarget::ToggleLabels => {
            state.show.names = !state.show.names;
            state.show.bubbles = state.show.names;
            state.persist_now(now_ms);
            actions.push(UiAction::ApplyShow);
        }
        PaletteTarget::ToggleZones => {
            state.show.zones = !state.show.zones;
            state.persist_now(now_ms);
            actions.push(UiAction::ApplyShow);
        }
        PaletteTarget::CycleOfficeTheme => {
            actions.extend(state.cycle_theme_preset(now_ms));
        }
        PaletteTarget::SetUiTheme(ui_theme) => {
            state.ui_theme = ui_theme;
            theme::apply_ui_theme(ctx, ui_theme);
            state.persist_now(now_ms);
            state.push_toast(AlertLevel::Info, format!("UI Theme: {}", ui_theme.label()), now_ms);
        }
        PaletteTarget::SelectAgent(id) => {
            state.selected_agent = Some(id);
            state.open_section(SidebarSection::AgentsQueue);
        }
        PaletteTarget::ExpandSection(sec) => {
            state.open_section(sec);
        }
        PaletteTarget::SelectReport(id) => {
            state.selected_report_id = Some(id);
            state.inbox_only_boss = false;
            state.activity_filter = ActivityFilter::Reports;
            state.open_section(SidebarSection::ActivityLogs);
        }
    }
}

/// Instant `⌘K` / `Ctrl+K` Command Palette modal.
pub struct CommandPaletteModal;

impl CommandPaletteModal {
    pub fn draw(
        ctx: &egui::Context,
        state: &mut DesktopState,
        scene: &Scene,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        if !state.palette_open {
            return;
        }
        let pal = ThemePalette::from_ctx(ctx);
        let entries = collect_entries(state, scene, &state.palette_query);
        if entries.is_empty() {
            state.palette_sel = 0;
        } else {
            state.palette_sel = state.palette_sel.min(entries.len() - 1);
        }

        let mut chosen: Option<PaletteTarget> = None;
        let mut close = false;

        ctx.input(|i| {
            if i.key_pressed(egui::Key::Escape) {
                close = true;
            } else if i.key_pressed(egui::Key::ArrowDown) && !entries.is_empty() {
                state.palette_sel = (state.palette_sel + 1) % entries.len();
            } else if i.key_pressed(egui::Key::ArrowUp) && !entries.is_empty() {
                state.palette_sel = if state.palette_sel == 0 {
                    entries.len() - 1
                } else {
                    state.palette_sel - 1
                };
            } else if i.key_pressed(egui::Key::Enter) {
                if let Some(e) = entries.get(state.palette_sel) {
                    chosen = Some(e.target.clone());
                }
            }
        });

        egui::Window::new("command_palette_window")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 64.0))
            .default_width(540.0)
            .max_width(540.0)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(pal.panel)
                    .stroke(Stroke::new(1.0_f32, pal.border_selected))
                    .rounding(Rounding::same(theme::ROUNDING_LG))
                    .inner_margin(egui::Margin::same(theme::SPACE_MD)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icons::MAGNIFYING_GLASS).size(15.0).color(pal.accent));
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut state.palette_query)
                            .id_source("cmd_palette_input")
                            .hint_text("Type a command, agent, team, or report…")
                            .desired_width(ui.available_width() - 48.0),
                    );
                    resp.request_focus();
                    if resp.changed() {
                        state.palette_sel = 0;
                    }
                    keycap(ui, "Esc");
                });
                ui.add_space(theme::SPACE_SM);
                ui.separator();
                ui.add_space(theme::SPACE_XS);

                if entries.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(theme::SPACE_MD);
                        ui.label(RichText::new("No matching commands or items").color(pal.text_muted));
                        ui.add_space(theme::SPACE_MD);
                    });
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("palette_results_scroll")
                        .max_height(340.0)
                        .show(ui, |ui| {
                            for (idx, entry) in entries.iter().enumerate() {
                                let is_sel = idx == state.palette_sel;
                                let row_fill = if is_sel { pal.selected } else { pal.panel };
                                let row_stroke = if is_sel {
                                    Stroke::new(1.0_f32, pal.border_selected)
                                } else {
                                    Stroke::NONE
                                };
                                let resp = egui::Frame::none()
                                    .fill(row_fill)
                                    .stroke(row_stroke)
                                    .rounding(Rounding::same(theme::ROUNDING_SM))
                                    .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            badge(ui, entry.category, pal.elevated, pal.accent);
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = 1.0;
                                                ui.label(
                                                    RichText::new(&entry.title)
                                                        .strong()
                                                        .size(12.5)
                                                        .color(pal.text_primary),
                                                );
                                                ui.label(
                                                    RichText::new(&entry.subtitle)
                                                        .size(11.0)
                                                        .color(pal.text_muted),
                                                );
                                            });
                                            if let Some(sc) = entry.shortcut {
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        keycap(ui, sc);
                                                    },
                                                );
                                            }
                                        });
                                    })
                                    .response;
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    state.palette_sel = idx;
                                }
                                if resp.clicked() {
                                    chosen = Some(entry.target.clone());
                                }
                            }
                        });
                }
            });

        if close {
            state.palette_open = false;
            state.palette_query.clear();
            state.palette_sel = 0;
        } else if let Some(target) = chosen {
            execute_target(ctx, state, scene, now_ms, target, actions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::config::Config;
    use office_core::whiteboard::Whiteboard;

    #[test]
    fn palette_filters_and_executes_targets() {
        let cfg = Config::default();
        let mut state = DesktopState::new(
            &cfg,
            true,
            vec!["procedural".into()],
            vec![],
            Whiteboard::default(),
            None,
            None,
        );
        let scene = Scene::default();
        let all = collect_entries(&state, &scene, "");
        assert!(all.len() > 10);

        let filtered = collect_entries(&state, &scene, "latte");
        assert!(filtered.iter().any(|e| matches!(e.target, PaletteTarget::SetUiTheme(UiTheme::Latte))));

        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        execute_target(&ctx, &mut state, &scene, 100, PaletteTarget::Dispatch, &mut actions);
        assert!(state.show_dispatch_modal);
        assert!(!state.palette_open);

        execute_target(&ctx, &mut state, &scene, 100, PaletteTarget::ToggleDemo, &mut actions);
        assert!(actions.contains(&UiAction::ToggleDemo));

        execute_target(&ctx, &mut state, &scene, 100, PaletteTarget::ToggleReducedMotion, &mut actions);
        assert!(actions.contains(&UiAction::ToggleReducedMotion(true)));

        execute_target(&ctx, &mut state, &scene, 100, PaletteTarget::ExpandSection(SidebarSection::UsageBudget), &mut actions);
        assert!(state.sidebar_open);
        assert!(!state.is_section_collapsed(SidebarSection::UsageBudget));
    }
}
