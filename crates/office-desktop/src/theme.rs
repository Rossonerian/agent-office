//! Centralized design tokens and `egui` visual configuration for Office 1.3.0.

use eframe::egui::{self, Color32, Rounding, Stroke};
use office_core::model::{AgentKind, AgentState, AlertLevel};

// Surface palette (dark studio)
pub const BG_CANVAS: Color32 = Color32::from_rgb(14, 16, 22);
pub const BG_PANEL: Color32 = Color32::from_rgb(18, 20, 26);
pub const BG_CARD: Color32 = Color32::from_rgb(24, 27, 35);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(30, 34, 46);
pub const BG_SELECTED: Color32 = Color32::from_rgb(36, 46, 68);

// Borders
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(44, 48, 60);
pub const BORDER_SELECTED: Color32 = Color32::from_rgb(112, 168, 255);

// Accents & status
pub const ACCENT_PRIMARY: Color32 = Color32::from_rgb(98, 162, 250);
pub const STATUS_WORKING: Color32 = Color32::from_rgb(80, 210, 130);
pub const STATUS_WAITING: Color32 = Color32::from_rgb(240, 196, 76);
pub const STATUS_DONE: Color32 = Color32::from_rgb(120, 228, 150);
pub const STATUS_ERROR: Color32 = Color32::from_rgb(240, 96, 96);
pub const STATUS_THINKING: Color32 = Color32::from_rgb(186, 120, 240);
pub const STATUS_READING: Color32 = Color32::from_rgb(82, 198, 224);
pub const STATUS_MUTED: Color32 = Color32::from_rgb(142, 148, 162);

// Text hierarchy
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 240, 248);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(190, 198, 214);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(142, 148, 162);

// Spacing & rounding tokens
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 6.0;
pub const SPACE_MD: f32 = 8.0;
pub const SPACE_LG: f32 = 12.0;

pub const ROUNDING_SM: f32 = 4.0;
pub const ROUNDING_MD: f32 = 6.0;
pub const ROUNDING_LG: f32 = 8.0;
pub const ROUNDING_PILL: f32 = 10.0;

/// Apply our dark-studio `egui` visual theme once at startup.
pub fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_PANEL;
    visuals.panel_fill = BG_PANEL;
    visuals.faint_bg_color = BG_CARD;
    visuals.extreme_bg_color = BG_CANVAS;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(44, 50, 64);
    visuals.widgets.active.bg_fill = Color32::from_rgb(56, 64, 84);
    visuals.selection.bg_fill = Color32::from_rgb(56, 98, 168);
    visuals.selection.stroke = Stroke::new(1.0_f32, BORDER_SELECTED);
    visuals.window_rounding = Rounding::same(ROUNDING_LG);
    ctx.set_visuals(visuals);
}

pub fn state_badge_color(state: AgentState) -> Color32 {
    match state {
        AgentState::Arriving | AgentState::Leaving => Color32::from_rgb(120, 126, 138),
        AgentState::Idle => STATUS_MUTED,
        AgentState::Thinking => STATUS_THINKING,
        AgentState::Typing => STATUS_WORKING,
        AgentState::Reading => STATUS_READING,
        AgentState::Running => ACCENT_PRIMARY,
        AgentState::Delegating => Color32::from_rgb(218, 136, 245),
        AgentState::NeedsYou => Color32::from_rgb(245, 110, 96),
        AgentState::Queued => STATUS_WAITING,
        AgentState::Done => STATUS_DONE,
        AgentState::Error => STATUS_ERROR,
    }
}

pub fn kind_badge_color(kind: AgentKind) -> Color32 {
    match kind {
        AgentKind::Claude => Color32::from_rgb(0xE8, 0x77, 0x3A),
        AgentKind::ClaudeSub => Color32::from_rgb(0xF2, 0xB1, 0x34),
        AgentKind::Agy => Color32::from_rgb(0x2E, 0xC4, 0xB6),
        AgentKind::Other => Color32::from_rgb(0x9A, 0xA0, 0xA6),
    }
}

pub fn alert_color(level: AlertLevel) -> Color32 {
    match level {
        AlertLevel::Info => ACCENT_PRIMARY,
        AlertLevel::Warn => STATUS_WAITING,
        AlertLevel::Critical => STATUS_ERROR,
    }
}

pub fn banner_bg(level: AlertLevel) -> Color32 {
    match level {
        AlertLevel::Critical => Color32::from_rgb(78, 26, 28),
        AlertLevel::Warn => Color32::from_rgb(74, 58, 22),
        AlertLevel::Info => Color32::from_rgb(28, 48, 76),
    }
}
