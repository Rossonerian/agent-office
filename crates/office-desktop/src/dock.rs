//! Dockable multi-pane workspace layout powered by `egui_dock`.

use crate::panels::{
    AgentsPanel, CeoOutfitPanel, ReportsPanel, TeamsPanel, TelemetryPanel, WhiteboardPanel,
};
use crate::theme;
use crate::ui::{
    aspect_fit_rect, pointer_to_logical, DesktopState, DockTab, UiAction, ViewportFrame,
    ViewportOutput,
};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Rounding, Stroke, Vec2};
use egui_dock::{DockState, NodeIndex, TabViewer};
use egui_phosphor::regular as icons;
use office_core::model::Scene;

/// Dockable workspace panes in `office-desktop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DockPane {
    Floorplan,
    Agents,
    Teams,
    Reports,
    Telemetry,
    Whiteboard,
    Customize,
}

impl DockPane {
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
            DockPane::Floorplan | DockPane::Telemetry => None,
            DockPane::Agents => Some(DockTab::Agents),
            DockPane::Teams => Some(DockTab::Teams),
            DockPane::Reports => Some(DockTab::Inbox),
            DockPane::Whiteboard => Some(DockTab::Whiteboard),
            DockPane::Customize => Some(DockTab::CeoOutfit),
        }
    }
}

/// Build the default 2-column dock layout: `Floorplan` (~62% left) and tabbed inspector (right).
pub fn default_dock_state() -> DockState<DockPane> {
    let mut dock = DockState::new(vec![DockPane::Floorplan]);
    dock.main_surface_mut().split_right(
        NodeIndex::root(),
        0.62,
        vec![
            DockPane::Agents,
            DockPane::Teams,
            DockPane::Reports,
            DockPane::Telemetry,
            DockPane::Whiteboard,
            DockPane::Customize,
        ],
    );
    dock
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
    fn draw_floorplan(&mut self, ui: &mut egui::Ui) {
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
            let img_rect = Rect::from_min_size(Pos2::new(dx, dy), Vec2::new(dw, dh));
            ui.painter().image(
                vf.texture.id(),
                img_rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );

            let resp = ui.allocate_rect(avail, egui::Sense::click());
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
        } else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("Initializing pixel-art office…").color(theme::TEXT_MUTED),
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
                Stroke::new(2.0_f32, theme::BORDER_SELECTED),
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
    fn default_dock_state_has_floorplan_and_all_inspector_panes() {
        let mut dock = default_dock_state();
        for pane in [
            DockPane::Floorplan,
            DockPane::Agents,
            DockPane::Teams,
            DockPane::Reports,
            DockPane::Telemetry,
            DockPane::Whiteboard,
            DockPane::Customize,
        ] {
            assert!(dock.find_tab(&pane).is_some(), "missing pane {pane:?}");
        }

        focus_pane(&mut dock, DockPane::Telemetry);
        let active = dock.find_active_focused().map(|(_, tab)| *tab);
        assert_eq!(active, Some(DockPane::Telemetry));

        focus_pane(&mut dock, DockPane::Whiteboard);
        let active = dock.find_active_focused().map(|(_, tab)| *tab);
        assert_eq!(active, Some(DockPane::Whiteboard));
    }
}
