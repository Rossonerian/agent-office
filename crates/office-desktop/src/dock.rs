//! Primary full-bleed Office canvas and persisted collapsible right sidebar.

use crate::components::{action_button, collapsible_section, primary_button};
use crate::panels::{
    ActivityLogsSection, AgentsQueueSection, BoardTeamsSection, SettingsCustomizeSection,
    UsageBudgetSection,
};
use crate::theme::{self, ThemePalette};
use crate::ui::{
    aspect_fit_rect, pointer_to_logical, DesktopState, UiAction, ViewportFrame, ViewportOutput,
};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Rounding, Stroke, Vec2};
use egui_phosphor::regular as icons;
use office::render::{CAT_ID, CEO_ID, CREDITS_ID, SECURITY_ID, WHITEBOARD_ID};
use office_core::model::{AlertLevel, Scene};

/// The 5 collapsible sections in the right sidebar, persisted under `[desktop_layout].collapsed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarSection {
    AgentsQueue,
    ActivityLogs,
    UsageBudget,
    BoardTeams,
    SettingsCustomize,
}

impl SidebarSection {
    pub const ALL: [SidebarSection; 5] = [
        SidebarSection::AgentsQueue,
        SidebarSection::ActivityLogs,
        SidebarSection::UsageBudget,
        SidebarSection::BoardTeams,
        SidebarSection::SettingsCustomize,
    ];

    pub fn key(self) -> &'static str {
        match self {
            SidebarSection::AgentsQueue => "agents_queue",
            SidebarSection::ActivityLogs => "activity_logs",
            SidebarSection::UsageBudget => "usage_budget",
            SidebarSection::BoardTeams => "board_teams",
            SidebarSection::SettingsCustomize => "settings_customize",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SidebarSection::AgentsQueue => "Agents & Queue",
            SidebarSection::ActivityLogs => "Activity & Logs",
            SidebarSection::UsageBudget => "Usage & Budget",
            SidebarSection::BoardTeams => "Board & Teams",
            SidebarSection::SettingsCustomize => "Settings & Customize",
        }
    }

    pub fn default_collapsed(self) -> bool {
        !matches!(self, SidebarSection::AgentsQueue)
    }
}

fn hover_caption(state: &DesktopState, scene: &Scene, hit_id: &str) -> String {
    if hit_id == WHITEBOARD_ID {
        let (done, total) = state.whiteboard.counts();
        return format!("Whiteboard ({done}/{total} done) · click to edit");
    }
    if hit_id == SECURITY_ID {
        return format!(
            "Security Desk ({} allow / {} deny) · click for log",
            scene.guard_allows, scene.guard_denials
        );
    }
    if hit_id == CREDITS_ID {
        return "Credits Vault · click for usage & budget".into();
    }
    if hit_id == CEO_ID {
        return "CEO Desk · click to customize outfit".into();
    }
    if hit_id == CAT_ID {
        return "Office Cat · roaming".into();
    }
    if let Some(agent) = scene.agents.get(hit_id) {
        return format!(
            "{} · {} · click to inspect",
            agent.label,
            office::app::fmt::state_name(agent.state)
        );
    }
    hit_id.to_string()
}

/// Draw the full-bleed primary pixel-art Office canvas (`CentralPanel`).
pub fn draw_office_canvas(
    ctx: &egui::Context,
    state: &mut DesktopState,
    scene: &Scene,
    frame: Option<ViewportFrame<'_>>,
    now_ms: u64,
    actions: &mut Vec<UiAction>,
    vp_out: &mut ViewportOutput,
) {
    let pal = ThemePalette::from_ctx(ctx);
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(pal.canvas))
        .show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            vp_out.avail_points = (avail.width().max(1.0), avail.height().max(1.0));

            if let Some(vf) = frame.as_ref() {
                let bg = Color32::from_rgba_unmultiplied(
                    vf.backdrop[0],
                    vf.backdrop[1],
                    vf.backdrop[2],
                    255,
                );
                ui.painter().rect_filled(avail, 0.0, bg);

                let (dx, dy, dw, dh) = aspect_fit_rect(
                    (avail.min.x, avail.min.y, avail.width(), avail.height()),
                    vf.logical_size,
                );
                let zoom = state.canvas_zoom.unwrap_or(1.0);
                let zw = dw * zoom;
                let zh = dh * zoom;
                let pan = if state.canvas_zoom.is_some() {
                    state.canvas_pan
                } else {
                    Vec2::ZERO
                };
                let cx = dx + dw * 0.5 + pan.x;
                let cy = dy + dh * 0.5 + pan.y;
                let img_rect = Rect::from_center_size(Pos2::new(cx, cy), Vec2::new(zw, zh));

                ui.painter().image(
                    vf.texture.id(),
                    img_rect,
                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );

                let resp = ui.allocate_rect(avail, egui::Sense::click_and_drag());
                if resp.dragged() && state.canvas_zoom.is_some() {
                    state.canvas_pan += resp.drag_delta();
                }
                if resp.hovered() {
                    let scroll = ui.ctx().input(|i| i.smooth_scroll_delta.y);
                    if scroll.abs() > 0.5 {
                        let cur = state.canvas_zoom.unwrap_or(1.0);
                        let next = (cur + scroll * 0.002).clamp(0.75, 3.0);
                        if (next - 1.0).abs() < 0.04 {
                            state.canvas_zoom = None;
                            state.canvas_pan = Vec2::ZERO;
                        } else {
                            state.canvas_zoom = Some(next);
                        }
                    }
                }

                let raw_rect = (
                    img_rect.min.x,
                    img_rect.min.y,
                    img_rect.width(),
                    img_rect.height(),
                );
                if let Some(pos) = resp.hover_pos() {
                    vp_out.hover_logical =
                        pointer_to_logical((pos.x, pos.y), raw_rect, vf.logical_size);
                }
                if resp.clicked() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        vp_out.click_logical =
                            pointer_to_logical((pos.x, pos.y), raw_rect, vf.logical_size);
                    }
                }

                if let (Some(hit_id), Some(pointer)) =
                    (state.hovered_id.as_deref(), resp.hover_pos())
                {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    let caption = hover_caption(state, scene, hit_id);
                    let tip_pos = Pos2::new(
                        (pointer.x + 14.0).min(avail.max.x - 240.0).max(avail.min.x + 8.0),
                        (pointer.y - 28.0).max(avail.min.y + 8.0),
                    );
                    egui::Area::new(egui::Id::new("floorplan_hover_tip"))
                        .order(egui::Order::Tooltip)
                        .fixed_pos(tip_pos)
                        .interactable(false)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::none()
                                .fill(pal.panel)
                                .stroke(Stroke::new(1.0_f32, pal.border_selected))
                                .rounding(Rounding::same(theme::ROUNDING_SM))
                                .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(caption).size(11.0).color(pal.text_primary),
                                    );
                                });
                        });
                }

                // Bottom-right translucent Floorplan HUD pill (Fit, -, +, Labels, Zones).
                let hud_pos = Pos2::new(
                    (avail.max.x - 270.0).max(avail.min.x + 8.0),
                    (avail.max.y - 38.0).max(avail.min.y + 8.0),
                );
                egui::Area::new(egui::Id::new("floorplan_hud"))
                    .fixed_pos(hud_pos)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(
                                pal.panel.r(),
                                pal.panel.g(),
                                pal.panel.b(),
                                225,
                            ))
                            .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                            .rounding(Rounding::same(theme::ROUNDING_MD))
                            .inner_margin(egui::Margin::symmetric(6.0, 4.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let fit_lbl = match state.canvas_zoom {
                                        None => "Fit".to_string(),
                                        Some(z) => format!("{z:.1}×"),
                                    };
                                    if ui
                                        .small_button(fit_lbl)
                                        .on_hover_text("Reset zoom to fit")
                                        .clicked()
                                    {
                                        state.canvas_zoom = None;
                                        state.canvas_pan = Vec2::ZERO;
                                    }
                                    if ui.small_button("−").on_hover_text("Zoom out").clicked() {
                                        let cur = state.canvas_zoom.unwrap_or(1.0);
                                        state.canvas_zoom = Some((cur - 0.25).clamp(0.75, 3.0));
                                    }
                                    if ui.small_button("+").on_hover_text("Zoom in").clicked() {
                                        let cur = state.canvas_zoom.unwrap_or(1.0);
                                        state.canvas_zoom = Some((cur + 0.25).clamp(0.75, 3.0));
                                    }
                                    let lbl_col = if state.show.names {
                                        pal.accent
                                    } else {
                                        pal.text_muted
                                    };
                                    if action_button(ui, "Labels", lbl_col).clicked() {
                                        state.show.names = !state.show.names;
                                        state.show.bubbles = state.show.names;
                                        state.persist_now(now_ms);
                                        actions.push(UiAction::ApplyShow);
                                    }
                                    let zone_col = if state.show.zones {
                                        pal.accent
                                    } else {
                                        pal.text_muted
                                    };
                                    if action_button(ui, "Zones", zone_col).clicked() {
                                        state.show.zones = !state.show.zones;
                                        state.persist_now(now_ms);
                                        actions.push(UiAction::ApplyShow);
                                    }
                                });
                            });
                    });
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new("Initializing pixel-art office…").color(pal.text_muted),
                    );
                });
            }

            // Empty-office onboarding overlay when no agents are active.
            if scene.agents.is_empty() {
                let card_w = 340.0_f32.min((avail.width() - 32.0).max(220.0));
                let center_pos = Pos2::new(
                    avail.center().x - card_w * 0.5,
                    (avail.center().y - 70.0).max(avail.min.y + 16.0),
                );
                egui::Area::new(egui::Id::new("empty_office_onboarding"))
                    .fixed_pos(center_pos)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(
                                pal.panel.r(),
                                pal.panel.g(),
                                pal.panel.b(),
                                236,
                            ))
                            .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                            .rounding(Rounding::same(theme::ROUNDING_MD))
                            .inner_margin(egui::Margin::same(theme::SPACE_LG))
                            .show(ui, |ui| {
                                ui.set_width(card_w);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("Office is quiet")
                                            .strong()
                                            .size(14.0)
                                            .color(pal.text_primary),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(
                                            "Start a Claude Code, Codex, or Antigravity session, or preview with demo agents.",
                                        )
                                        .size(11.5)
                                        .color(pal.text_secondary),
                                    );
                                    ui.add_space(theme::SPACE_MD);
                                    ui.horizontal(|ui| {
                                        if primary_button(
                                            ui,
                                            &format!("{} Start Demo", icons::PLAY),
                                        )
                                        .clicked()
                                        {
                                            actions.push(UiAction::ToggleDemo);
                                        }
                                        if action_button(
                                            ui,
                                            &format!("{} office setup", icons::COPY),
                                            pal.text_secondary,
                                        )
                                        .on_hover_text("Copy `office setup` command")
                                        .clicked()
                                        {
                                            ui.ctx().copy_text("office setup".to_string());
                                            state.push_toast(
                                                AlertLevel::Info,
                                                "Copied `office setup`",
                                                now_ms,
                                            );
                                        }
                                    });
                                });
                            });
                    });
            }

            if ui.ctx().input(|i| !i.raw.hovered_files.is_empty()) {
                ui.painter().rect_filled(
                    avail,
                    0.0,
                    Color32::from_rgba_unmultiplied(18, 28, 48, 185),
                );
                ui.painter().rect_stroke(
                    avail.shrink(theme::SPACE_LG),
                    Rounding::same(10.0),
                    Stroke::new(2.0_f32, pal.border_selected),
                );
                ui.painter().text(
                    avail.center(),
                    egui::Align2::CENTER_CENTER,
                    "Drop Theme Pack folder, CEO Outfit PNG/folder, or Sound WAV to import",
                    egui::FontId::proportional(16.0),
                    Color32::WHITE,
                );
            }
        });
}

/// Draw the collapsible, resizable right sidebar with 5 persisted collapsible sections.
pub fn draw_sidebar(
    ctx: &egui::Context,
    state: &mut DesktopState,
    scene: &Scene,
    now_ms: u64,
    actions: &mut Vec<UiAction>,
) {
    if !state.sidebar_open {
        return;
    }
    let pal = ThemePalette::from_ctx(ctx);
    egui::SidePanel::right("office_sidebar")
        .resizable(true)
        .default_width(360.0)
        .min_width(280.0)
        .max_width(560.0)
        .frame(
            egui::Frame::none()
                .fill(pal.panel)
                .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                .inner_margin(egui::Margin::same(theme::SPACE_SM)),
        )
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("office_sidebar_scroll")
                .show(ui, |ui| {
                    let mut changed = false;
                    // Move the map out so section closures can borrow `state` freely.
                    let mut collapsed_map = std::mem::take(&mut state.section_collapsed);

                    let agents_badge = format!("{}", scene.agents.len());
                    changed |= collapsible_section(
                        ui,
                        SidebarSection::AgentsQueue.key(),
                        SidebarSection::AgentsQueue.label(),
                        Some(&agents_badge),
                        SidebarSection::AgentsQueue.default_collapsed(),
                        &mut collapsed_map,
                        |ui| AgentsQueueSection::draw(ui, state, scene, now_ms, actions),
                    );
                    ui.add_space(theme::SPACE_XS);

                    let activity_count =
                        scene.reports.len() + scene.guard_events.len() + state.visible_alerts(scene).len();
                    let activity_badge = (activity_count > 0).then(|| activity_count.to_string());
                    changed |= collapsible_section(
                        ui,
                        SidebarSection::ActivityLogs.key(),
                        SidebarSection::ActivityLogs.label(),
                        activity_badge.as_deref(),
                        SidebarSection::ActivityLogs.default_collapsed(),
                        &mut collapsed_map,
                        |ui| ActivityLogsSection::draw(ui, state, scene, now_ms),
                    );
                    ui.add_space(theme::SPACE_XS);

                    let spend = if scene.credits.today_cost_usd > 0.0 {
                        scene.credits.today_cost_usd
                    } else {
                        scene.total_cost_usd
                    };
                    let usage_badge = format!("${spend:.2}");
                    changed |= collapsible_section(
                        ui,
                        SidebarSection::UsageBudget.key(),
                        SidebarSection::UsageBudget.label(),
                        Some(&usage_badge),
                        SidebarSection::UsageBudget.default_collapsed(),
                        &mut collapsed_map,
                        |ui| UsageBudgetSection::draw(ui, state, scene, now_ms),
                    );
                    ui.add_space(theme::SPACE_XS);

                    let (wb_done, wb_total) = state.whiteboard.counts();
                    let board_badge = format!("{wb_done}/{wb_total} · {}T", scene.teams.len());
                    changed |= collapsible_section(
                        ui,
                        SidebarSection::BoardTeams.key(),
                        SidebarSection::BoardTeams.label(),
                        Some(&board_badge),
                        SidebarSection::BoardTeams.default_collapsed(),
                        &mut collapsed_map,
                        |ui| BoardTeamsSection::draw(ui, state, scene, now_ms, actions),
                    );
                    ui.add_space(theme::SPACE_XS);

                    changed |= collapsible_section(
                        ui,
                        SidebarSection::SettingsCustomize.key(),
                        SidebarSection::SettingsCustomize.label(),
                        None,
                        SidebarSection::SettingsCustomize.default_collapsed(),
                        &mut collapsed_map,
                        |ui| SettingsCustomizeSection::draw(ui, state, now_ms, actions),
                    );

                    state.section_collapsed = collapsed_map;
                    if changed {
                        state.persist_now(now_ms);
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_sections_have_expected_keys_and_defaults() {
        let keys: Vec<&str> = SidebarSection::ALL.iter().map(|s| s.key()).collect();
        assert_eq!(
            keys,
            vec![
                "agents_queue",
                "activity_logs",
                "usage_budget",
                "board_teams",
                "settings_customize",
            ]
        );
        assert!(!SidebarSection::AgentsQueue.default_collapsed());
        assert!(SidebarSection::ActivityLogs.default_collapsed());
    }
}
