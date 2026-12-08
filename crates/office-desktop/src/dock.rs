//! Dockable multi-pane workspace layout powered by `egui_dock`, with v2.0 Presets & Floorplan HUD.

use crate::components::action_button;
use crate::panels::{
    ActivityPanel, AgentsPanel, CeoOutfitPanel, ReportsPanel, TeamsPanel, TelemetryPanel,
    WhiteboardPanel,
};
use crate::theme::{self, ThemePalette};
use crate::ui::{
    aspect_fit_rect, pointer_to_logical, DesktopState, DockTab, UiAction, ViewportFrame,
    ViewportOutput,
};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Rounding, Stroke, Vec2};
use egui_dock::{DockState, NodeIndex, TabViewer};
use egui_phosphor::regular as icons;
use office::render::{CAT_ID, CEO_ID, CREDITS_ID, SECURITY_ID, WHITEBOARD_ID};
use office_core::model::Scene;

/// Dockable workspace panes in `office-desktop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DockPane {
    Floorplan,
    Agents,
    Teams,
    Reports,
    Activity,
    Telemetry,
    Whiteboard,
    Customize,
}

impl DockPane {
    pub fn label(self) -> &'static str {
        match self {
            DockPane::Floorplan => "Floorplan",
            DockPane::Agents => "Agents",
            DockPane::Teams => "Teams",
            DockPane::Reports => "Reports",
            DockPane::Activity => "Activity",
            DockPane::Telemetry => "Telemetry",
            DockPane::Whiteboard => "Board",
            DockPane::Customize => "Customize",
        }
    }

    pub fn from_dock_tab(tab: DockTab) -> Self {
        match tab {
            DockTab::Agents => DockPane::Agents,
            DockTab::Teams => DockPane::Teams,
            DockTab::Whiteboard => DockPane::Whiteboard,
            DockTab::CeoOutfit => DockPane::Customize,
            DockTab::Inbox => DockPane::Reports,
        }
    }

    pub fn to_dock_tab(self) -> Option<DockTab> {
        match self {
            DockPane::Floorplan | DockPane::Telemetry | DockPane::Activity => None,
            DockPane::Agents => Some(DockTab::Agents),
            DockPane::Teams => Some(DockTab::Teams),
            DockPane::Reports => Some(DockTab::Inbox),
            DockPane::Whiteboard => Some(DockTab::Whiteboard),
            DockPane::Customize => Some(DockTab::CeoOutfit),
        }
    }
}

/// Workspace arrangement presets selectable in Settings and `⌘K`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutPreset {
    #[default]
    CommandCenter,
    FocusMode,
    OpsDashboard,
}

impl LayoutPreset {
    pub const ALL: [LayoutPreset; 3] = [
        LayoutPreset::CommandCenter,
        LayoutPreset::FocusMode,
        LayoutPreset::OpsDashboard,
    ];

    pub fn key(self) -> &'static str {
        match self {
            LayoutPreset::CommandCenter => "command",
            LayoutPreset::FocusMode => "focus",
            LayoutPreset::OpsDashboard => "ops",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "focus" => LayoutPreset::FocusMode,
            "ops" => LayoutPreset::OpsDashboard,
            _ => LayoutPreset::CommandCenter,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LayoutPreset::CommandCenter => "Command Center",
            LayoutPreset::FocusMode => "Focus Mode",
            LayoutPreset::OpsDashboard => "Ops Dashboard",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            LayoutPreset::CommandCenter => "62% Floorplan + tabbed inspector",
            LayoutPreset::FocusMode => "Full-bleed Floorplan with tucked tabs",
            LayoutPreset::OpsDashboard => "3-way split: Floorplan, Agents, Reports",
        }
    }
}

/// Build a `DockState<DockPane>` for the requested `LayoutPreset`.
pub fn dock_state_for_preset(preset: LayoutPreset) -> DockState<DockPane> {
    match preset {
        LayoutPreset::CommandCenter => {
            let mut dock = DockState::new(vec![DockPane::Floorplan]);
            dock.main_surface_mut().split_right(
                NodeIndex::root(),
                0.62,
                vec![
                    DockPane::Agents,
                    DockPane::Teams,
                    DockPane::Reports,
                    DockPane::Activity,
                    DockPane::Telemetry,
                    DockPane::Whiteboard,
                    DockPane::Customize,
                ],
            );
            dock
        }
        LayoutPreset::FocusMode => DockState::new(vec![
            DockPane::Floorplan,
            DockPane::Agents,
            DockPane::Teams,
            DockPane::Reports,
            DockPane::Activity,
            DockPane::Telemetry,
            DockPane::Whiteboard,
            DockPane::Customize,
        ]),
        LayoutPreset::OpsDashboard => {
            let mut dock = DockState::new(vec![DockPane::Floorplan]);
            let [_, right] = dock.main_surface_mut().split_right(
                NodeIndex::root(),
                0.48,
                vec![DockPane::Agents, DockPane::Teams],
            );
            dock.main_surface_mut().split_below(
                right,
                0.50,
                vec![
                    DockPane::Reports,
                    DockPane::Activity,
                    DockPane::Telemetry,
                    DockPane::Whiteboard,
                    DockPane::Customize,
                ],
            );
            dock
        }
    }
}

/// Build the default 2-column dock layout (`CommandCenter`).
#[allow(dead_code)]
pub fn default_dock_state() -> DockState<DockPane> {
    dock_state_for_preset(LayoutPreset::CommandCenter)
}

/// Focus a specific `DockPane` if it exists in `dock`.
pub fn focus_pane(dock: &mut DockState<DockPane>, pane: DockPane) {
    if let Some((surface, node, tab)) = dock.find_tab(&pane) {
        dock.set_active_tab((surface, node, tab));
        dock.set_focused_node_and_surface((surface, node));
    }
}

/// `egui_dock::TabViewer` rendering the live pixel office floorplan and inspector panels.
pub struct OfficeDockViewer<'a> {
    pub state: &'a mut DesktopState,
    pub scene: &'a Scene,
    pub frame: Option<ViewportFrame<'a>>,
    pub now_ms: u64,
    pub actions: &'a mut Vec<UiAction>,
    pub vp_out: &'a mut ViewportOutput,
}

impl<'a> TabViewer for OfficeDockViewer<'a> {
    type Tab = DockPane;

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        match tab {
            DockPane::Floorplan => format!("{} Floorplan", icons::MAP_TRIFOLD).into(),
            DockPane::Agents => {
                format!("{} Agents ({})", icons::USERS, self.scene.agents.len()).into()
            }
            DockPane::Teams => {
                format!("{} Teams ({})", icons::USERS_THREE, self.scene.teams.len()).into()
            }
            DockPane::Reports => {
                let boss_count = self.scene.reports.iter().filter(|r| r.to.is_none()).count();
                let alert_count = self.state.visible_alerts(self.scene).len();
                if alert_count > 0 {
                    format!(
                        "{} Reports ({boss_count}) · !{alert_count}",
                        icons::ENVELOPE_SIMPLE
                    )
                    .into()
                } else {
                    format!("{} Reports ({boss_count})", icons::ENVELOPE_SIMPLE).into()
                }
            }
            DockPane::Activity => format!("{} Activity", icons::PULSE).into(),
            DockPane::Telemetry => format!("{} Telemetry", icons::CHART_LINE).into(),
            DockPane::Whiteboard => {
                let (done, total) = self.state.whiteboard.counts();
                if total > 0 {
                    format!("{} Board ({done}/{total})", icons::CLIPBOARD_TEXT).into()
                } else {
                    format!("{} Board", icons::CLIPBOARD_TEXT).into()
                }
            }
            DockPane::Customize => format!("{} Customize", icons::PALETTE).into(),
        }
    }

    fn closeable(&mut self, _tab: &mut Self::Tab) -> bool {
        false
    }

    fn scroll_bars(&self, _tab: &Self::Tab) -> [bool; 2] {
        [false, false]
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        if let Some(dock_tab) = tab.to_dock_tab() {
            self.state.active_tab = dock_tab;
        }
        match tab {
            DockPane::Floorplan => self.draw_floorplan(ui),
            DockPane::Agents => {
                AgentsPanel::draw(ui, self.state, self.scene, self.now_ms, self.actions);
            }
            DockPane::Teams => {
                TeamsPanel::draw(ui, self.scene, self.now_ms);
            }
            DockPane::Reports => {
                ReportsPanel::draw(ui, self.state, self.scene, self.now_ms);
            }
            DockPane::Activity => {
                ActivityPanel::draw(ui, self.state, self.scene, self.now_ms);
            }
            DockPane::Telemetry => {
                TelemetryPanel::draw(ui, self.state, self.scene, self.now_ms);
            }
            DockPane::Whiteboard => {
                WhiteboardPanel::draw(ui, self.state, self.scene, self.now_ms, self.actions);
            }
            DockPane::Customize => {
                CeoOutfitPanel::draw(ui, self.state, self.now_ms, self.actions);
            }
        }
    }
}

impl<'a> OfficeDockViewer<'a> {
    fn hover_caption(&self, hit_id: &str) -> String {
        if hit_id == WHITEBOARD_ID {
            let (done, total) = self.state.whiteboard.counts();
            return format!("Whiteboard ({done}/{total} done) · click to edit");
        }
        if hit_id == SECURITY_ID {
            return format!(
                "Security Desk ({} allow / {} deny) · click for log",
                self.scene.guard_allows, self.scene.guard_denials
            );
        }
        if hit_id == CREDITS_ID {
            return "Credits Vault · click for spend & quota".into();
        }
        if hit_id == CEO_ID {
            return "CEO Desk · click to customize outfit".into();
        }
        if hit_id == CAT_ID {
            return "Office Cat · roaming".into();
        }
        if let Some(agent) = self.scene.agents.get(hit_id) {
            return format!(
                "{} · {} · click to inspect",
                agent.label,
                office::app::fmt::state_name(agent.state)
            );
        }
        hit_id.to_string()
    }

    fn draw_floorplan(&mut self, ui: &mut egui::Ui) {
        let pal = ThemePalette::from_ctx(ui.ctx());
        let avail = ui.available_rect_before_wrap();
        self.vp_out.avail_points = (avail.width().max(1.0), avail.height().max(1.0));

        if let Some(vf) = self.frame.as_ref() {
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
            let zoom = self.state.canvas_zoom.unwrap_or(1.0);
            let zw = dw * zoom;
            let zh = dh * zoom;
            let pan = if self.state.canvas_zoom.is_some() {
                self.state.canvas_pan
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
            if resp.dragged() && self.state.canvas_zoom.is_some() {
                self.state.canvas_pan += resp.drag_delta();
            }
            if resp.hovered() {
                let scroll = ui.ctx().input(|i| i.smooth_scroll_delta.y);
                if scroll.abs() > 0.5 {
                    let cur = self.state.canvas_zoom.unwrap_or(1.0);
                    let next = (cur + scroll * 0.002).clamp(0.75, 3.0);
                    if (next - 1.0).abs() < 0.04 {
                        self.state.canvas_zoom = None;
                        self.state.canvas_pan = Vec2::ZERO;
                    } else {
                        self.state.canvas_zoom = Some(next);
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
                self.vp_out.hover_logical =
                    pointer_to_logical((pos.x, pos.y), raw_rect, vf.logical_size);
            }
            if resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    self.vp_out.click_logical =
                        pointer_to_logical((pos.x, pos.y), raw_rect, vf.logical_size);
                }
            }

            // Floating hover affordance chip when cursor is over an interactive desk/object.
            if let (Some(hit_id), Some(pointer)) = (self.state.hovered_id.as_deref(), resp.hover_pos()) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                let caption = self.hover_caption(hit_id);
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
                                ui.label(RichText::new(caption).size(11.0).color(pal.text_primary));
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
                                let fit_lbl = match self.state.canvas_zoom {
                                    None => "Fit".to_string(),
                                    Some(z) => format!("{z:.1}×"),
                                };
                                if ui.small_button(fit_lbl).on_hover_text("Reset zoom to fit").clicked() {
                                    self.state.canvas_zoom = None;
                                    self.state.canvas_pan = Vec2::ZERO;
                                }
                                if ui.small_button("−").on_hover_text("Zoom out").clicked() {
                                    let cur = self.state.canvas_zoom.unwrap_or(1.0);
                                    self.state.canvas_zoom = Some((cur - 0.25).clamp(0.75, 3.0));
                                }
                                if ui.small_button("+").on_hover_text("Zoom in").clicked() {
                                    let cur = self.state.canvas_zoom.unwrap_or(1.0);
                                    self.state.canvas_zoom = Some((cur + 0.25).clamp(0.75, 3.0));
                                }
                                let lbl_col = if self.state.show.names { pal.accent } else { pal.text_muted };
                                if action_button(ui, "Labels", lbl_col).clicked() {
                                    self.state.show.names = !self.state.show.names;
                                    self.state.show.bubbles = self.state.show.names;
                                    self.state.persist_now(self.now_ms);
                                    self.actions.push(UiAction::ApplyShow);
                                }
                                let zone_col = if self.state.show.zones { pal.accent } else { pal.text_muted };
                                if action_button(ui, "Zones", zone_col).clicked() {
                                    self.state.show.zones = !self.state.show.zones;
                                    self.state.persist_now(self.now_ms);
                                    self.actions.push(UiAction::ApplyShow);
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_layout_presets_include_activity_and_core_panes() {
        for preset in LayoutPreset::ALL {
            let mut dock = dock_state_for_preset(preset);
            for pane in [
                DockPane::Floorplan,
                DockPane::Agents,
                DockPane::Teams,
                DockPane::Reports,
                DockPane::Activity,
                DockPane::Telemetry,
                DockPane::Whiteboard,
                DockPane::Customize,
            ] {
                assert!(dock.find_tab(&pane).is_some(), "preset {preset:?} missing {pane:?}");
            }
            focus_pane(&mut dock, DockPane::Activity);
            assert_eq!(dock.find_active_focused().map(|(_, t)| *t), Some(DockPane::Activity));
        }
    }
}
