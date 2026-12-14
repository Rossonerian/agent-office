//! Reusable `egui` UI primitives built on dynamic `crate::theme::ThemePalette` tokens.

use crate::theme::{self, ThemePalette};
use eframe::egui::{self, Color32, RichText, Rounding, Stroke};
use std::collections::BTreeMap;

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
    let pal = ThemePalette::from_ctx(ui.ctx());
    card_frame_styled(
        ui,
        title_or_none,
        pal.card,
        Stroke::new(1.0_f32, pal.border_subtle),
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
    let pal = ThemePalette::from_ctx(ui.ctx());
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
                        .color(pal.text_primary),
                );
                ui.add_space(theme::SPACE_XS);
            }
            add_contents(ui)
        })
}

/// Framed collapsible sidebar section synced with `collapsed_map`.
/// Returns `true` if the collapse state changed.
pub fn collapsible_section(
    ui: &mut egui::Ui,
    section_key: &str,
    title: &str,
    badge_text: Option<&str>,
    default_collapsed: bool,
    collapsed_map: &mut BTreeMap<String, bool>,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let pal = ThemePalette::from_ctx(ui.ctx());
    let mut is_collapsed = collapsed_map
        .get(section_key)
        .copied()
        .unwrap_or(default_collapsed);
    let prev_collapsed = is_collapsed;

    let id = ui.make_persistent_id(format!("sidebar_sec_{section_key}"));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        !is_collapsed,
    );
    state.set_open(!is_collapsed);

    egui::Frame::none()
        .fill(pal.card)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .rounding(Rounding::same(theme::ROUNDING_MD))
        .inner_margin(egui::Margin::symmetric(theme::SPACE_MD, theme::SPACE_SM))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            state.show_header(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(title)
                            .strong()
                            .size(12.5)
                            .color(pal.text_primary),
                    );
                    if let Some(b) = badge_text {
                        badge(ui, b, pal.elevated, pal.text_secondary);
                    }
                });
            })
            .body(|ui| {
                ui.add_space(theme::SPACE_XS);
                add_contents(ui);
            });
        });

    let now_open = egui::collapsing_header::CollapsingState::load(ui.ctx(), id)
        .map(|s| s.is_open())
        .unwrap_or(!is_collapsed);
    is_collapsed = !now_open;
    if is_collapsed != prev_collapsed {
        collapsed_map.insert(section_key.to_string(), is_collapsed);
        true
    } else {
        false
    }
}

/// Section title with optional muted subtitle underneath.
pub fn section_header(ui: &mut egui::Ui, title: &str, subtitle_or_none: Option<&str>) {
    let pal = ThemePalette::from_ctx(ui.ctx());
    ui.label(
        RichText::new(title)
            .strong()
            .size(13.0)
            .color(pal.text_primary),
    );
    if let Some(sub) = subtitle_or_none {
        ui.label(RichText::new(sub).size(11.0).color(pal.text_muted));
    }
}

/// Compact KPI / metric tile with an accent-colored value and muted label.
pub fn metric_tile(ui: &mut egui::Ui, label: &str, value: &str, accent: Color32) {
    let pal = ThemePalette::from_ctx(ui.ctx());
    egui::Frame::none()
        .fill(pal.elevated)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .rounding(Rounding::same(theme::ROUNDING_MD))
        .inner_margin(egui::Margin::symmetric(8.0, 5.0))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(value).strong().monospace().size(13.0).color(accent));
                ui.label(RichText::new(label).size(10.5).color(pal.text_muted));
            });
        });
}

/// Horizontal wrapping tab strip; returns `true` if the selected tab changed.
pub fn tab_strip<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    selected: &mut T,
    items: &[(T, String)],
) -> bool {
    let pal = ThemePalette::from_ctx(ui.ctx());
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().item_spacing.y = 4.0;
        for (val, label) in items {
            let active = *selected == *val;
            let fill = if active { pal.selected } else { pal.elevated };
            let stroke = if active {
                Stroke::new(1.0_f32, pal.border_selected)
            } else {
                Stroke::new(1.0_f32, pal.border_subtle)
            };
            let text_col = if active {
                pal.text_primary
            } else {
                pal.text_secondary
            };
            let btn = egui::Button::new(RichText::new(label).size(11.5).color(text_col))
                .fill(fill)
                .stroke(stroke)
                .rounding(Rounding::same(theme::ROUNDING_SM));
            let resp = ui.add(btn);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() && !active {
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
    let pal = ThemePalette::from_ctx(ui.ctx());
    card_frame(ui, None, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(theme::SPACE_XS);
            ui.label(
                RichText::new(title)
                    .strong()
                    .size(12.5)
                    .color(pal.text_secondary),
            );
            if !hint.is_empty() {
                ui.add_space(2.0);
                ui.label(RichText::new(hint).italics().size(11.0).color(pal.text_muted));
            }
            ui.add_space(theme::SPACE_XS);
        });
    });
}

/// Actionable empty-state card with a recovery CTA button; returns `true` if clicked.
pub fn empty_state_with_action(
    ui: &mut egui::Ui,
    title: &str,
    hint: &str,
    action_label: &str,
) -> bool {
    let pal = ThemePalette::from_ctx(ui.ctx());
    let mut clicked = false;
    card_frame(ui, None, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(theme::SPACE_XS);
            ui.label(
                RichText::new(title)
                    .strong()
                    .size(12.5)
                    .color(pal.text_secondary),
            );
            if !hint.is_empty() {
                ui.add_space(2.0);
                ui.label(RichText::new(hint).italics().size(11.0).color(pal.text_muted));
            }
            ui.add_space(theme::SPACE_SM);
            if action_button(ui, action_label, pal.accent).clicked() {
                clicked = true;
            }
            ui.add_space(theme::SPACE_XS);
        });
    });
    clicked
}

/// Tinted secondary action button with consistent border and rounding.
pub fn action_button(ui: &mut egui::Ui, label: &str, tint: Color32) -> egui::Response {
    let fill = Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 28);
    let stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 150));
    let resp = ui.add(
        egui::Button::new(RichText::new(label).strong().size(11.5).color(tint))
            .fill(fill)
            .stroke(stroke)
            .rounding(Rounding::same(theme::ROUNDING_SM)),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Solid primary CTA button using the active theme's accent color.
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let pal = ThemePalette::from_ctx(ui.ctx());
    let resp = ui.add(
        egui::Button::new(RichText::new(label).strong().size(11.5).color(pal.on_accent))
            .fill(pal.accent)
            .stroke(Stroke::new(1.0_f32, pal.accent_hover))
            .rounding(Rounding::same(theme::ROUNDING_SM)),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Destructive action button (kill, abort, deny) clearly separated from constructive actions.
pub fn danger_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let pal = ThemePalette::from_ctx(ui.ctx());
    action_button(ui, label, pal.status_error)
}

/// Compact monospace keyboard shortcut hint chip (`⌘K`, `Tab`, `D`).
pub fn keycap(ui: &mut egui::Ui, text: &str) {
    let pal = ThemePalette::from_ctx(ui.ctx());
    egui::Frame::none()
        .fill(pal.elevated)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .rounding(Rounding::same(theme::ROUNDING_SM))
        .inner_margin(egui::Margin::symmetric(5.0, 1.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).monospace().size(10.0).color(pal.text_muted));
        });
}

/// Format a count with proper singular/plural noun (`1 agent` vs `2 agents`).
pub fn fmt_plural(n: usize, singular: &str, plural: &str) -> String {
    if n == 1 {
        format!("1 {singular}")
    } else {
        format!("{n} {plural}")
    }
}

/// End-truncate a string to at most `max_chars`, appending `…` when cut.
pub fn truncate_end(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Middle-truncate paths/identifiers that differ at the end (`northwind…worker`).
#[allow(dead_code)]
pub fn truncate_middle(s: &str, max_chars: usize) -> String {
    if max_chars < 5 {
        return truncate_end(s, max_chars);
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        return s.to_string();
    }
    let head = (max_chars - 1) / 2;
    let tail = max_chars - 1 - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(chars[chars.len() - tail..].iter());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_and_truncation_helpers_handle_boundaries() {
        assert_eq!(fmt_plural(0, "agent", "agents"), "0 agents");
        assert_eq!(fmt_plural(1, "agent", "agents"), "1 agent");
        assert_eq!(fmt_plural(2, "agent", "agents"), "2 agents");

        assert_eq!(truncate_end("Jo", 10), "Jo");
        assert_eq!(truncate_end("northwind-billing", 10), "northwind…");
        assert_eq!(truncate_middle("northwind-billing-worker", 12), "north…worker");
    }

    #[test]
    fn collapsible_section_renders_when_open_and_collapsed() {
        let ctx = egui::Context::default();
        let mut collapsed = BTreeMap::new();
        collapsed.insert("agents_queue".into(), false);
        collapsed.insert("usage_budget".into(), true);

        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(360.0, 500.0),
                )),
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    collapsible_section(ui, "agents_queue", "Agents & Queue", Some("2"), false, &mut collapsed, |ui| {
                        ui.label("Visible body");
                    });
                    collapsible_section(ui, "usage_budget", "Usage & Budget", None, true, &mut collapsed, |ui| {
                        ui.label("Hidden body");
                    });
                });
            },
        );
        assert!(!out.shapes.is_empty());
    }
}
