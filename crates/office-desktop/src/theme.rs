//! Centralized design tokens, dynamic `ThemePalette`, and `egui` visual configuration for Office 2.0.

use eframe::egui::{self, Color32, Rounding, Stroke};
use office_core::model::{AgentKind, AgentState, AlertLevel};

// Legacy fallback palette constants kept for compile compatibility; prefer `ThemePalette::from_ctx`.
#[allow(dead_code)]
pub const BG_CANVAS: Color32 = Color32::from_rgb(1, 1, 2);
#[allow(dead_code)]
pub const BG_PANEL: Color32 = Color32::from_rgb(15, 16, 17);
#[allow(dead_code)]
pub const BG_CARD: Color32 = Color32::from_rgb(20, 21, 22);
#[allow(dead_code)]
pub const BG_ELEVATED: Color32 = Color32::from_rgb(24, 25, 26);
#[allow(dead_code)]
pub const BG_SELECTED: Color32 = Color32::from_rgb(29, 33, 56);

#[allow(dead_code)]
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(35, 37, 42);
#[allow(dead_code)]
pub const BORDER_SELECTED: Color32 = Color32::from_rgb(94, 106, 210);

#[allow(dead_code)]
pub const ACCENT_PRIMARY: Color32 = Color32::from_rgb(94, 106, 210);
#[allow(dead_code)]
pub const STATUS_WORKING: Color32 = Color32::from_rgb(39, 166, 68);
#[allow(dead_code)]
pub const STATUS_WAITING: Color32 = Color32::from_rgb(240, 196, 76);
#[allow(dead_code)]
pub const STATUS_DONE: Color32 = Color32::from_rgb(88, 208, 128);
#[allow(dead_code)]
pub const STATUS_ERROR: Color32 = Color32::from_rgb(240, 96, 96);
#[allow(dead_code)]
pub const STATUS_THINKING: Color32 = Color32::from_rgb(186, 120, 240);
#[allow(dead_code)]
pub const STATUS_READING: Color32 = Color32::from_rgb(82, 198, 224);
#[allow(dead_code)]
pub const STATUS_MUTED: Color32 = Color32::from_rgb(138, 143, 152);

#[allow(dead_code)]
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(247, 248, 248);
#[allow(dead_code)]
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(208, 214, 224);
#[allow(dead_code)]
pub const TEXT_MUTED: Color32 = Color32::from_rgb(138, 143, 152);

// Spacing & rounding tokens
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 6.0;
pub const SPACE_MD: f32 = 8.0;
pub const SPACE_LG: f32 = 12.0;

pub const ROUNDING_SM: f32 = 4.0;
pub const ROUNDING_MD: f32 = 6.0;
pub const ROUNDING_LG: f32 = 8.0;
pub const ROUNDING_PILL: f32 = 10.0;

const CTX_THEME_KEY: &str = "office_ui_theme";

/// Active Desktop UI theme variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiTheme {
    #[default]
    Office,
    Linear,
    Mocha,
    Macchiato,
    Frappe,
    Latte,
}

impl UiTheme {
    pub const ALL: [UiTheme; 6] = [
        UiTheme::Office,
        UiTheme::Linear,
        UiTheme::Mocha,
        UiTheme::Macchiato,
        UiTheme::Frappe,
        UiTheme::Latte,
    ];

    pub fn key(self) -> &'static str {
        match self {
            UiTheme::Office => "office",
            UiTheme::Linear => "linear",
            UiTheme::Mocha => "mocha",
            UiTheme::Macchiato => "macchiato",
            UiTheme::Frappe => "frappe",
            UiTheme::Latte => "latte",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "office" => UiTheme::Office,
            "linear" => UiTheme::Linear,
            "mocha" => UiTheme::Mocha,
            "macchiato" => UiTheme::Macchiato,
            "frappe" => UiTheme::Frappe,
            "latte" => UiTheme::Latte,
            _ => UiTheme::Office,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            UiTheme::Office => "Office (TUI Default)",
            UiTheme::Linear => "Linear Obsidian",
            UiTheme::Mocha => "Catppuccin Mocha",
            UiTheme::Macchiato => "Catppuccin Macchiato",
            UiTheme::Frappe => "Catppuccin Frappe",
            UiTheme::Latte => "Catppuccin Latte",
        }
    }

    pub fn catppuccin_theme(self) -> Option<catppuccin_egui::Theme> {
        match self {
            UiTheme::Office | UiTheme::Linear => None,
            UiTheme::Mocha => Some(catppuccin_egui::MOCHA),
            UiTheme::Macchiato => Some(catppuccin_egui::MACCHIATO),
            UiTheme::Frappe => Some(catppuccin_egui::FRAPPE),
            UiTheme::Latte => Some(catppuccin_egui::LATTE),
        }
    }
}

/// Resolved semantic color palette for both dark and light UI themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub canvas: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub elevated: Color32,
    pub selected: Color32,
    pub border_subtle: Color32,
    pub border_selected: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub status_working: Color32,
    pub status_waiting: Color32,
    pub status_done: Color32,
    pub status_error: Color32,
    pub status_thinking: Color32,
    pub status_reading: Color32,
    pub status_muted: Color32,
    pub is_dark: bool,
}

impl ThemePalette {
    pub fn for_theme(theme: UiTheme) -> Self {
        match theme {
            UiTheme::Office => Self {
                canvas: Color32::from_rgb(0x14, 0x16, 0x1a),
                panel: Color32::from_rgb(0x19, 0x1c, 0x22),
                card: Color32::from_rgb(0x1e, 0x22, 0x29),
                elevated: Color32::from_rgb(0x25, 0x2a, 0x33),
                selected: Color32::from_rgb(0x2e, 0x1c, 0x22),
                border_subtle: Color32::from_rgb(0x2d, 0x32, 0x3d),
                border_selected: Color32::from_rgb(0xc8, 0x10, 0x2e),
                accent: Color32::from_rgb(0xc8, 0x10, 0x2e),
                accent_hover: Color32::from_rgb(0xe0, 0x28, 0x45),
                on_accent: Color32::from_rgb(0xf4, 0xf1, 0xe8),
                text_primary: Color32::from_rgb(0xf4, 0xf1, 0xe8),
                text_secondary: Color32::from_rgb(0xc9, 0xc5, 0xbc),
                text_muted: Color32::from_rgb(0x88, 0x8d, 0x99),
                status_working: Color32::from_rgb(0x3f, 0xb9, 0x50),
                status_waiting: Color32::from_rgb(0xe3, 0xb3, 0x41),
                status_done: Color32::from_rgb(0x56, 0xd3, 0x64),
                status_error: Color32::from_rgb(0xf8, 0x51, 0x49),
                status_thinking: Color32::from_rgb(0xbc, 0x8c, 0xff),
                status_reading: Color32::from_rgb(0x58, 0xa6, 0xff),
                status_muted: Color32::from_rgb(0x88, 0x8d, 0x99),
                is_dark: true,
            },
            UiTheme::Linear => Self {
                canvas: Color32::from_rgb(0x01, 0x01, 0x02),
                panel: Color32::from_rgb(0x0f, 0x10, 0x11),
                card: Color32::from_rgb(0x14, 0x15, 0x16),
                elevated: Color32::from_rgb(0x18, 0x19, 0x1a),
                selected: Color32::from_rgb(0x1d, 0x21, 0x38),
                border_subtle: Color32::from_rgb(0x23, 0x25, 0x2a),
                border_selected: Color32::from_rgb(0x5e, 0x6a, 0xd2),
                accent: Color32::from_rgb(0x5e, 0x6a, 0xd2),
                accent_hover: Color32::from_rgb(0x82, 0x8f, 0xff),
                on_accent: Color32::WHITE,
                text_primary: Color32::from_rgb(0xf7, 0xf8, 0xf8),
                text_secondary: Color32::from_rgb(0xd0, 0xd6, 0xe0),
                text_muted: Color32::from_rgb(0x8a, 0x8f, 0x98),
                status_working: Color32::from_rgb(0x27, 0xa6, 0x44),
                status_waiting: Color32::from_rgb(0xf0, 0xc4, 0x4c),
                status_done: Color32::from_rgb(0x58, 0xd0, 0x80),
                status_error: Color32::from_rgb(0xf0, 0x60, 0x60),
                status_thinking: Color32::from_rgb(0xba, 0x78, 0xf0),
                status_reading: Color32::from_rgb(0x52, 0xc6, 0xe0),
                status_muted: Color32::from_rgb(0x8a, 0x8f, 0x98),
                is_dark: true,
            },
            UiTheme::Mocha => Self {
                canvas: Color32::from_rgb(0x11, 0x11, 0x1b),
                panel: Color32::from_rgb(0x18, 0x18, 0x25),
                card: Color32::from_rgb(0x1e, 0x1e, 0x2e),
                elevated: Color32::from_rgb(0x31, 0x32, 0x44),
                selected: Color32::from_rgb(0x36, 0x3a, 0x56),
                border_subtle: Color32::from_rgb(0x45, 0x47, 0x5a),
                border_selected: Color32::from_rgb(0x89, 0xb4, 0xfa),
                accent: Color32::from_rgb(0x89, 0xb4, 0xfa),
                accent_hover: Color32::from_rgb(0xb4, 0xbe, 0xfe),
                on_accent: Color32::from_rgb(0x11, 0x11, 0x1b),
                text_primary: Color32::from_rgb(0xcd, 0xd6, 0xf4),
                text_secondary: Color32::from_rgb(0xba, 0xc2, 0xde),
                text_muted: Color32::from_rgb(0xa6, 0xad, 0xc8),
                status_working: Color32::from_rgb(0xa6, 0xe3, 0xa1),
                status_waiting: Color32::from_rgb(0xf9, 0xe2, 0xaf),
                status_done: Color32::from_rgb(0x94, 0xe2, 0xd5),
                status_error: Color32::from_rgb(0xf3, 0x8b, 0xa8),
                status_thinking: Color32::from_rgb(0xcb, 0xa6, 0xf7),
                status_reading: Color32::from_rgb(0x89, 0xdc, 0xeb),
                status_muted: Color32::from_rgb(0x93, 0x99, 0xb2),
                is_dark: true,
            },
            UiTheme::Macchiato => Self {
                canvas: Color32::from_rgb(0x18, 0x19, 0x26),
                panel: Color32::from_rgb(0x1e, 0x20, 0x30),
                card: Color32::from_rgb(0x24, 0x27, 0x3a),
                elevated: Color32::from_rgb(0x36, 0x3a, 0x4f),
                selected: Color32::from_rgb(0x3d, 0x43, 0x62),
                border_subtle: Color32::from_rgb(0x49, 0x4d, 0x64),
                border_selected: Color32::from_rgb(0x8a, 0xad, 0xf4),
                accent: Color32::from_rgb(0x8a, 0xad, 0xf4),
                accent_hover: Color32::from_rgb(0xb7, 0xbd, 0xf8),
                on_accent: Color32::from_rgb(0x18, 0x19, 0x26),
                text_primary: Color32::from_rgb(0xca, 0xd3, 0xf5),
                text_secondary: Color32::from_rgb(0xb8, 0xc0, 0xe0),
                text_muted: Color32::from_rgb(0xa5, 0xad, 0xcb),
                status_working: Color32::from_rgb(0xa6, 0xda, 0x95),
                status_waiting: Color32::from_rgb(0xee, 0xd4, 0x9f),
                status_done: Color32::from_rgb(0x8b, 0xd5, 0xca),
                status_error: Color32::from_rgb(0xed, 0x87, 0x96),
                status_thinking: Color32::from_rgb(0xc6, 0xa0, 0xf6),
                status_reading: Color32::from_rgb(0x91, 0xd7, 0xe3),
                status_muted: Color32::from_rgb(0x93, 0x9a, 0xb7),
                is_dark: true,
            },
            UiTheme::Frappe => Self {
                canvas: Color32::from_rgb(0x23, 0x26, 0x34),
                panel: Color32::from_rgb(0x29, 0x2c, 0x3c),
                card: Color32::from_rgb(0x30, 0x34, 0x46),
                elevated: Color32::from_rgb(0x41, 0x45, 0x59),
                selected: Color32::from_rgb(0x48, 0x4f, 0x6b),
                border_subtle: Color32::from_rgb(0x51, 0x57, 0x6d),
                border_selected: Color32::from_rgb(0x8c, 0xaa, 0xee),
                accent: Color32::from_rgb(0x8c, 0xaa, 0xee),
                accent_hover: Color32::from_rgb(0xba, 0xbb, 0xf1),
                on_accent: Color32::from_rgb(0x23, 0x26, 0x34),
                text_primary: Color32::from_rgb(0xc6, 0xd0, 0xf5),
                text_secondary: Color32::from_rgb(0xb5, 0xbf, 0xe2),
                text_muted: Color32::from_rgb(0xa5, 0xad, 0xce),
                status_working: Color32::from_rgb(0xa6, 0xd1, 0x89),
                status_waiting: Color32::from_rgb(0xe5, 0xc8, 0x90),
                status_done: Color32::from_rgb(0x81, 0xc8, 0xbe),
                status_error: Color32::from_rgb(0xe7, 0x82, 0x84),
                status_thinking: Color32::from_rgb(0xca, 0x9e, 0xe6),
                status_reading: Color32::from_rgb(0x99, 0xd1, 0xdb),
                status_muted: Color32::from_rgb(0x94, 0x9c, 0xbb),
                is_dark: true,
            },
            UiTheme::Latte => Self {
                canvas: Color32::from_rgb(0xef, 0xf1, 0xf5),
                panel: Color32::from_rgb(0xe6, 0xe9, 0xef),
                card: Color32::WHITE,
                elevated: Color32::from_rgb(0xdc, 0xe0, 0xe8),
                selected: Color32::from_rgb(0xd6, 0xe0, 0xff),
                border_subtle: Color32::from_rgb(0xbc, 0xc0, 0xcc),
                border_selected: Color32::from_rgb(0x1e, 0x66, 0xf5),
                accent: Color32::from_rgb(0x1e, 0x66, 0xf5),
                accent_hover: Color32::from_rgb(0x3b, 0x7b, 0xf7),
                on_accent: Color32::WHITE,
                text_primary: Color32::from_rgb(0x4c, 0x4f, 0x69),
                text_secondary: Color32::from_rgb(0x5c, 0x5f, 0x77),
                text_muted: Color32::from_rgb(0x6c, 0x6f, 0x85),
                status_working: Color32::from_rgb(0x28, 0x7d, 0x26),
                status_waiting: Color32::from_rgb(0xb8, 0x6a, 0x0b),
                status_done: Color32::from_rgb(0x13, 0x79, 0x6f),
                status_error: Color32::from_rgb(0xc5, 0x0f, 0x37),
                status_thinking: Color32::from_rgb(0x7c, 0x33, 0xc9),
                status_reading: Color32::from_rgb(0x04, 0x78, 0x99),
                status_muted: Color32::from_rgb(0x7c, 0x7f, 0x93),
                is_dark: false,
            },
        }
    }

    pub fn from_ctx(ctx: &egui::Context) -> Self {
        let ui_theme = ctx
            .data(|d| d.get_temp::<UiTheme>(egui::Id::new(CTX_THEME_KEY)))
            .unwrap_or_default();
        Self::for_theme(ui_theme)
    }

    pub fn state_color(self, state: AgentState) -> Color32 {
        match state {
            AgentState::Arriving | AgentState::Leaving => self.status_muted,
            AgentState::Idle => self.status_muted,
            AgentState::Thinking => self.status_thinking,
            AgentState::Typing => self.status_working,
            AgentState::Reading => self.status_reading,
            AgentState::Running => self.accent,
            AgentState::Delegating => self.status_thinking,
            AgentState::NeedsYou => self.status_error,
            AgentState::Queued => self.status_waiting,
            AgentState::Done => self.status_done,
            AgentState::Error => self.status_error,
        }
    }

    pub fn alert_color(self, level: AlertLevel) -> Color32 {
        match level {
            AlertLevel::Info => self.accent,
            AlertLevel::Warn => self.status_waiting,
            AlertLevel::Critical => self.status_error,
        }
    }

    pub fn banner_bg(self, level: AlertLevel) -> Color32 {
        if self.is_dark {
            match level {
                AlertLevel::Critical => Color32::from_rgb(64, 22, 26),
                AlertLevel::Warn => Color32::from_rgb(62, 48, 18),
                AlertLevel::Info => Color32::from_rgb(24, 38, 66),
            }
        } else {
            match level {
                AlertLevel::Critical => Color32::from_rgb(252, 228, 232),
                AlertLevel::Warn => Color32::from_rgb(254, 243, 214),
                AlertLevel::Info => Color32::from_rgb(225, 236, 255),
            }
        }
    }
}

/// Apply Phosphor icon fonts and the default Linear Obsidian theme once at startup.
pub fn configure_visuals(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);
    apply_ui_theme(ctx, UiTheme::default());
}

/// Apply the selected `UiTheme` to `ctx` with refined rounding and hairline strokes.
pub fn apply_ui_theme(ctx: &egui::Context, ui_theme: UiTheme) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(CTX_THEME_KEY), ui_theme));
    let pal = ThemePalette::for_theme(ui_theme);

    if let Some(cat) = ui_theme.catppuccin_theme() {
        catppuccin_egui::set_theme(ctx, cat);
        ctx.style_mut(|style| {
            style.visuals.window_rounding = Rounding::same(ROUNDING_LG);
            style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border_subtle);
        });
        return;
    }

    // Office / Linear Obsidian visual configuration with subtle shadows and ROUNDING_MD.
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(6.0, 6.0);
        let mut v = egui::Visuals::dark();
        v.dark_mode = true;
        v.override_text_color = Some(pal.text_primary);
        v.window_fill = pal.panel;
        v.panel_fill = pal.panel;
        v.faint_bg_color = pal.canvas;
        v.extreme_bg_color = pal.canvas;
        v.window_rounding = Rounding::same(ROUNDING_MD);
        v.window_stroke = Stroke::new(1.0_f32, pal.border_subtle);
        v.window_shadow = egui::epaint::Shadow {
            offset: egui::vec2(0.0, 4.0),
            blur: 12.0,
            spread: 0.0,
            color: Color32::from_black_alpha(90),
        };
        v.popup_shadow = egui::epaint::Shadow {
            offset: egui::vec2(0.0, 2.0),
            blur: 8.0,
            spread: 0.0,
            color: Color32::from_black_alpha(75),
        };
        v.selection.bg_fill = pal.selected;
        v.selection.stroke = Stroke::new(1.0_f32, pal.accent);

        v.widgets.noninteractive.bg_fill = pal.panel;
        v.widgets.noninteractive.weak_bg_fill = pal.card;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border_subtle);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_secondary);
        v.widgets.noninteractive.rounding = Rounding::same(ROUNDING_MD);

        v.widgets.inactive.bg_fill = pal.card;
        v.widgets.inactive.weak_bg_fill = pal.elevated;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border_subtle);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        v.widgets.inactive.rounding = Rounding::same(ROUNDING_MD);

        v.widgets.hovered.bg_fill = pal.elevated;
        v.widgets.hovered.weak_bg_fill = pal.elevated;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.border_selected);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        v.widgets.hovered.rounding = Rounding::same(ROUNDING_MD);

        v.widgets.active.bg_fill = pal.selected;
        v.widgets.active.weak_bg_fill = pal.selected;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.accent);
        v.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        v.widgets.active.rounding = Rounding::same(ROUNDING_MD);

        style.visuals = v;
    });
}

pub fn state_badge_color(state: AgentState) -> Color32 {
    ThemePalette::for_theme(UiTheme::Office).state_color(state)
}

pub fn kind_badge_color(kind: AgentKind) -> Color32 {
    match kind {
        AgentKind::Claude => Color32::from_rgb(0xE8, 0x77, 0x3A),
        AgentKind::ClaudeSub => Color32::from_rgb(0xF2, 0xB1, 0x34),
        AgentKind::OpenCode => Color32::from_rgb(0x63, 0x8B, 0xFF),
        AgentKind::OpenCodeSub => Color32::from_rgb(0xA8, 0x75, 0xE8),
        AgentKind::Codex => Color32::from_rgb(0x10, 0xA3, 0x7F),
        AgentKind::CodexSub => Color32::from_rgb(0x6F, 0xD9, 0xB8),
        AgentKind::Ollama => Color32::from_rgb(0xF0, 0xE6, 0xD2),
        AgentKind::Agy => Color32::from_rgb(0x2E, 0xC4, 0xB6),
        AgentKind::Other => Color32::from_rgb(0x9A, 0xA0, 0xA6),
    }
}

pub fn alert_color(level: AlertLevel) -> Color32 {
    ThemePalette::for_theme(UiTheme::Linear).alert_color(level)
}

#[allow(dead_code)]
pub fn banner_bg(level: AlertLevel) -> Color32 {
    ThemePalette::for_theme(UiTheme::Linear).banner_bg(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(c: Color32) -> f32 {
        0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32
    }

    #[test]
    fn ui_theme_defaults_to_office_and_applies_all_variants() {
        assert_eq!(UiTheme::default(), UiTheme::Office);
        assert_eq!(UiTheme::ALL.len(), 6);
        assert_eq!(UiTheme::from_key("latte"), UiTheme::Latte);
        assert_eq!(UiTheme::from_key("linear"), UiTheme::Linear);
        assert_eq!(UiTheme::from_key("unknown"), UiTheme::Office);

        let ctx = egui::Context::default();
        configure_visuals(&ctx);

        for variant in UiTheme::ALL {
            apply_ui_theme(&ctx, variant);
            let pal = ThemePalette::from_ctx(&ctx);
            let expected_light = matches!(variant, UiTheme::Latte);
            assert_eq!(ctx.style().visuals.dark_mode, !expected_light);
            assert_eq!(pal.is_dark, !expected_light);
        }
    }

    #[test]
    fn office_and_latte_palettes_maintain_text_contrast() {
        let dark = ThemePalette::for_theme(UiTheme::Office);
        assert!(dark.is_dark);
        assert_eq!(dark.canvas, Color32::from_rgb(0x14, 0x16, 0x1a));
        assert_eq!(dark.text_primary, Color32::from_rgb(0xf4, 0xf1, 0xe8));
        assert_eq!(dark.accent, Color32::from_rgb(0xc8, 0x10, 0x2e));
        assert!(luma(dark.text_primary) - luma(dark.card) > 160.0);

        let light = ThemePalette::for_theme(UiTheme::Latte);
        assert!(!light.is_dark);
        assert!(luma(light.card) - luma(light.text_primary) > 130.0);
    }
}
