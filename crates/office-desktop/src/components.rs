//! Reusable `egui` UI primitives built on `crate::theme` design tokens.

use crate::theme;
use eframe::egui::{self, Color32, RichText, Rounding, Stroke};

/// Compact pill showing a colored status dot and label.
pub fn status_pill(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 30);
    let border = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120);
    egui::Frame::none()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(theme::ROUNDING_PILL))
        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(RichText::new("●").size(9.0).color(color));
                ui.label(RichText::new(text).strong().size(10.5).color(color));
            });
        })
        .response
}

/// Small rectangular tag/badge with explicit background and foreground colors.
pub fn badge(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) -> egui::Response {
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(theme::ROUNDING_SM))
        .inner_margin(egui::Margin::symmetric(5.0, 1.5))
        .show(ui, |ui| {
            ui.label(RichText::new(text).strong().size(10.5).color(fg));
        })
        .response
}

/// Framed card container with an optional bold title header.
pub fn card_frame<R>(
    ui: &mut egui::Ui,
    title_or_none: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    card_frame_styled(
        ui,
        title_or_none,
        theme::BG_CARD,
        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
        add_contents,
    )
}

/// Framed card container with custom fill and border stroke.
pub fn card_frame_styled<R>(
    ui: &mut egui::Ui,
    title_or_none: Option<&str>,
    fill: Color32,
    stroke: Stroke,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::none()
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(theme::ROUNDING_MD))
        .inner_margin(egui::Margin::same(theme::SPACE_MD))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(title) = title_or_none {
                ui.label(
                    RichText::new(title)
                        .strong()
                        .size(12.5)
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(theme::SPACE_XS);
            }
            add_contents(ui)
        })
}

/// Section title with optional muted subtitle underneath.
pub fn section_header(ui: &mut egui::Ui, title: &str, subtitle_or_none: Option<&str>) {
    ui.label(
        RichText::new(title)
            .strong()
            .size(13.0)
            .color(theme::TEXT_PRIMARY),
    );
    if let Some(sub) = subtitle_or_none {
        ui.label(RichText::new(sub).size(11.0).color(theme::TEXT_MUTED));
    }
}

/// Compact KPI / metric tile with an accent-colored value and muted label.
pub fn metric_tile(ui: &mut egui::Ui, label: &str, value: &str, accent: Color32) {
    egui::Frame::none()
        .fill(theme::BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .rounding(Rounding::same(theme::ROUNDING_MD))
        .inner_margin(egui::Margin::symmetric(8.0, 5.0))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(value).strong().monospace().size(13.0).color(accent));
                ui.label(RichText::new(label).size(10.5).color(theme::TEXT_MUTED));
            });
        });
}

/// Horizontal wrapping tab strip; returns `true` if the selected tab changed.
pub fn tab_strip<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    selected: &mut T,
    items: &[(T, String)],
) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().item_spacing.y = 4.0;
        for (val, label) in items {
            let active = *selected == *val;
            let fill = if active {
                theme::BG_SELECTED
            } else {
                theme::BG_ELEVATED
            };
            let stroke = if active {
                Stroke::new(1.0_f32, theme::BORDER_SELECTED)
            } else {
                Stroke::new(1.0_f32, theme::BORDER_SUBTLE)
            };
            let text_col = if active {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_SECONDARY
            };
            let btn = egui::Button::new(RichText::new(label).size(11.5).color(text_col))
                .fill(fill)
                .stroke(stroke)
                .rounding(Rounding::same(theme::ROUNDING_SM));
            if ui.add(btn).clicked() && !active {
                *selected = *val;
                changed = true;
            }
        }
    });
    changed
}

/// Single-line search input with placeholder and clear (`×`) button. Returns `true` if changed.
pub fn search_bar(ui: &mut egui::Ui, query: &mut String, placeholder: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let clear_w = if query.is_empty() { 0.0 } else { 26.0 };
        let input_w = (ui.available_width() - clear_w).max(80.0);
        let te = ui.add(
            egui::TextEdit::singleline(query)
                .hint_text(placeholder)
                .desired_width(input_w),
        );
        if te.changed() {
            changed = true;
        }
        if !query.is_empty() && ui.small_button("×").on_hover_text("Clear search").clicked() {
            query.clear();
            changed = true;
        }
    });
    changed
}

/// Centered / framed empty-state message with title and actionable hint.
pub fn empty_state(ui: &mut egui::Ui, title: &str, hint: &str) {
    card_frame(ui, None, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(theme::SPACE_XS);
            ui.label(
                RichText::new(title)
                    .strong()
                    .size(12.5)
                    .color(theme::TEXT_SECONDARY),
            );
            if !hint.is_empty() {
                ui.add_space(2.0);
                ui.label(RichText::new(hint).italics().size(11.0).color(theme::TEXT_MUTED));
            }
            ui.add_space(theme::SPACE_XS);
        });
    });
}

/// Tinted action button with consistent border and rounding.
pub fn action_button(ui: &mut egui::Ui, label: &str, tint: Color32) -> egui::Response {
    let fill = Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 28);
    let stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 150));
    ui.add(
        egui::Button::new(RichText::new(label).strong().size(11.5).color(tint))
            .fill(fill)
            .stroke(stroke)
            .rounding(Rounding::same(theme::ROUNDING_SM)),
    )
}
