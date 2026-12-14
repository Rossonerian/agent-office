//! Modal dialog components (`ImportModal`, `QuestionModal`, `DispatchModal`, `FreeRamModal`).

use crate::components::{action_button, badge, card_frame, empty_state, metric_tile, search_bar, status_pill};
use crate::theme;
use crate::ui::{check_import_overwrite, persist_sounds_config, DesktopState, ImportKind, UiAction};
use eframe::egui::{self, Color32, RichText, Rounding, Stroke, Vec2};
use office::app::state::{idle_kill_candidates, serde_json};
use office_core::assets::{
    import_ceo_outfit, import_sound, import_sprite_override, import_theme_pack, list_outfits,
    sanitize_pack_name, SOUND_SLOTS, SPRITE_NAMES,
};
use office_core::model::{AgentState, AlertLevel, Scene};
use office_core::paths;

/// Drag-and-drop / File picker Import Confirmation Modal (SEC-7).
pub struct ImportModal;

impl ImportModal {
    pub fn draw(
        ctx: &egui::Context,
        state: &mut DesktopState,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        let Some(mut modal) = state.import_modal.take() else {
            return;
        };
        let mut keep_open = true;
        let mut commit_import = false;

        egui::Window::new("Import Asset")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(430.0)
            .max_width(430.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!("Source: {}", modal.source_path.display()))
                        .monospace()
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(theme::SPACE_SM);

                if modal.allowed_kinds.len() > 1 {
                    ui.horizontal(|ui| {
                        ui.label("Import as:");
                        for &k in &modal.allowed_kinds {
                            if ui.radio(modal.kind == k, k.label()).clicked() && modal.kind != k {
                                modal.kind = k;
                                modal.confirm_overwrite = false;
                                modal.error = None;
                            }
                        }
                    });
                } else {
                    ui.label(RichText::new(format!("Target: {}", modal.kind.label())).strong());
                }

                ui.add_space(theme::SPACE_SM);

                let mut name_valid = true;
                match modal.kind {
                    ImportKind::ThemePack | ImportKind::CeoOutfit | ImportKind::SpriteOverride => {
                        let lbl = match modal.kind {
                            ImportKind::ThemePack => "Theme pack name:",
                            ImportKind::CeoOutfit => "Outfit pack name:",
                            ImportKind::SpriteOverride => "Target theme name:",
                            ImportKind::SoundWav => unreachable!(),
                        };
                        ui.horizontal(|ui| {
                            ui.label(lbl);
                            if ui.text_edit_singleline(&mut modal.pack_name).changed() {
                                modal.confirm_overwrite = false;
                                modal.error = None;
                            }
                        });
                        if let Err(err) = sanitize_pack_name(&modal.pack_name) {
                            name_valid = false;
                            ui.label(RichText::new(err).size(11.0).color(theme::STATUS_ERROR));
                        }
                    }
                    ImportKind::SoundWav => {}
                }

                if modal.kind == ImportKind::CeoOutfit {
                    ui.horizontal(|ui| {
                        ui.label("Mode:");
                        ui.radio_value(&mut modal.outfit_mode_full, false, "Torso");
                        ui.radio_value(&mut modal.outfit_mode_full, true, "Full");
                    });
                }

                if modal.kind == ImportKind::SpriteOverride {
                    ui.horizontal(|ui| {
                        ui.label("Sprite slot:");
                        egui::ComboBox::from_id_salt("import_sprite_slot")
                            .selected_text(&modal.sprite_name)
                            .show_ui(ui, |ui| {
                                for &sp in &SPRITE_NAMES {
                                    if ui.selectable_label(modal.sprite_name == sp, sp).clicked() {
                                        modal.sprite_name = sp.to_string();
                                        modal.confirm_overwrite = false;
                                    }
                                }
                            });
                    });
                }

                if modal.kind == ImportKind::SoundWav {
                    ui.horizontal(|ui| {
                        ui.label("Sound slot:");
                        egui::ComboBox::from_id_salt("import_sound_slot")
                            .selected_text(&modal.sound_slot)
                            .show_ui(ui, |ui| {
                                for &slot in &SOUND_SLOTS {
                                    if ui.selectable_label(modal.sound_slot == slot, slot).clicked() {
                                        modal.sound_slot = slot.to_string();
                                        modal.confirm_overwrite = false;
                                    }
                                }
                            });
                    });
                }

                // SEC-7: explicit overwrite warning + mandatory confirmation checkbox.
                let overwrite_path = check_import_overwrite(
                    modal.kind,
                    &modal.pack_name,
                    &modal.sprite_name,
                    &modal.sound_slot,
                    &paths::user_themes_dir(),
                    &paths::outfits_dir(),
                    &paths::sounds_dir(),
                );
                if let Some(ref existing) = overwrite_path {
                    ui.add_space(theme::SPACE_SM);
                    egui::Frame::none()
                        .fill(Color32::from_rgb(76, 54, 20))
                        .stroke(Stroke::new(1.0_f32, theme::STATUS_WAITING))
                        .rounding(Rounding::same(theme::ROUNDING_SM))
                        .inner_margin(egui::Margin::same(theme::SPACE_MD))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Warning: {} already exists and will be overwritten.",
                                    existing.display()
                                ))
                                .color(Color32::from_rgb(252, 224, 132))
                                .size(11.5),
                            );
                            ui.checkbox(
                                &mut modal.confirm_overwrite,
                                "I confirm overwriting the existing asset",
                            );
                        });
                }

                if let Some(ref err) = modal.error {
                    ui.add_space(theme::SPACE_SM);
                    ui.label(RichText::new(err).color(theme::STATUS_ERROR).size(11.5));
                }

                ui.add_space(theme::SPACE_MD);
                ui.horizontal(|ui| {
                    let can_import = name_valid && (overwrite_path.is_none() || modal.confirm_overwrite);
                    if ui.add_enabled(can_import, egui::Button::new("Import")).clicked() {
                        commit_import = true;
                    }
                    if ui.button("Cancel").clicked() {
                        keep_open = false;
                    }
                });
            });

        if commit_import {
            let res: Result<String, String> = match modal.kind {
                ImportKind::ThemePack => import_theme_pack(&modal.source_path, &modal.pack_name).map(|p| {
                    actions.push(UiAction::ReloadThemes);
                    format!("Imported theme '{}' -> {}", modal.pack_name, p.display())
                }),
                ImportKind::CeoOutfit => {
                    let mode = if modal.outfit_mode_full { "full" } else { "torso" };
                    import_ceo_outfit(&modal.source_path, &modal.pack_name, Some(mode)).map(|p| {
                        state.available_outfits = list_outfits();
                        state.outfit_draft_name = Some(modal.pack_name.clone());
                        state.outfit_draft_full = modal.outfit_mode_full;
                        actions.push(UiAction::RefreshOutfits);
                        format!("Imported CEO outfit '{}' -> {}", modal.pack_name, p.display())
                    })
                }
                ImportKind::SpriteOverride => {
                    import_sprite_override(&modal.pack_name, &modal.sprite_name, &modal.source_path).map(|p| {
                        actions.push(UiAction::ReloadThemes);
                        format!(
                            "Imported sprite {}/{} -> {}",
                            modal.pack_name,
                            modal.sprite_name,
                            p.display()
                        )
                    })
                }
                ImportKind::SoundWav => import_sound(&modal.sound_slot, &modal.source_path).map(|p| {
                    let file_name = format!("{}.wav", modal.sound_slot);
                    match modal.sound_slot.as_str() {
                        "test" => state.sounds.test = Some(file_name),
                        "needs-you" => state.sounds.needs_you = Some(file_name),
                        "inbox" => state.sounds.inbox = Some(file_name),
                        "error" => state.sounds.error = Some(file_name),
                        _ => {}
                    }
                    if let Some(ref cfg_path) = state.config_path {
                        if let Err(e) = persist_sounds_config(cfg_path, &state.sounds) {
                            state.push_banner(
                                AlertLevel::Warn,
                                format!("Imported WAV, but failed to persist config: {e}"),
                            );
                        }
                    }
                    actions.push(UiAction::SoundSlotUpdated(state.sounds.clone()));
                    format!("Imported sound '{}' -> {}", modal.sound_slot, p.display())
                }),
            };

            match res {
                Ok(msg) => {
                    state.push_toast(AlertLevel::Info, msg, now_ms);
                    keep_open = false;
                }
                Err(err) => {
                    modal.error = Some(err);
                    keep_open = true;
                }
            }
        }

        if keep_open {
            state.import_modal = Some(modal);
        }
    }
}

/// Interactive `AskUserQuestion` prompt modal for agents in `NeedsYou` state.
pub struct QuestionModal;

impl QuestionModal {
    pub fn draw(
        ctx: &egui::Context,
        state: &mut DesktopState,
        scene: &Scene,
        actions: &mut Vec<UiAction>,
    ) {
        if !state.question_modal_open {
            return;
        }
        let Some(ref sel_id) = state.selected_agent.clone() else {
            state.question_modal_open = false;
            return;
        };
        let Some(agent) = scene.agents.get(sel_id) else {
            state.question_modal_open = false;
            return;
        };
        let Some(ref pq) = agent.pending_question else {
            state.question_modal_open = false;
            return;
        };
        if agent.state != AgentState::NeedsYou || pq.questions.is_empty() {
            state.question_modal_open = false;
            return;
        }

        if state.question_agent.as_deref() != Some(agent.id.as_str())
            || state.question_request_id.as_deref() != Some(pq.request_id.as_str())
        {
            state.question_agent = Some(agent.id.clone());
            state.question_request_id = Some(pq.request_id.clone());
            state.question_q_idx = 0;
            state.question_answers.clear();
            state.question_reply_draft.clear();
            state.question_multi = vec![false; pq.questions[0].options.len()];
        }

        let mut open = state.question_modal_open;
        let mut close_now = false;
        let q_idx = state.question_q_idx.min(pq.questions.len() - 1);
        let q = &pq.questions[q_idx];
        if state.question_multi.len() != q.options.len() {
            state.question_multi.resize(q.options.len(), false);
        }

        egui::Window::new(format!("Question — {}", agent.label))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(460.0)
            .show(ctx, |ui| {
                let hdr = if pq.questions.len() > 1 {
                    format!("Question ({}/{}): {}", q_idx + 1, pq.questions.len(), q.question)
                } else {
                    q.question.clone()
                };
                ui.label(RichText::new(hdr).strong().size(13.0).color(theme::STATUS_WAITING));
                ui.add_space(theme::SPACE_SM);

                let mut chosen_answer: Option<String> = None;
                if q.multi_select {
                    for (i, opt) in q.options.iter().enumerate() {
                        let mut chk = state.question_multi[i];
                        if ui.checkbox(&mut chk, &opt.label).changed() {
                            state.question_multi[i] = chk;
                        }
                    }
                    ui.add_space(theme::SPACE_XS);
                    if action_button(ui, "Submit Selected", theme::STATUS_WORKING).clicked() {
                        let picked: Vec<String> = q
                            .options
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| state.question_multi.get(*i).copied().unwrap_or(false))
                            .map(|(_, o)| o.label.clone())
                            .collect();
                        if !picked.is_empty() {
                            chosen_answer = Some(picked.join(", "));
                        }
                    }
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for opt in &q.options {
                            let btn = ui.button(&opt.label);
                            let resp = if opt.description.is_empty() {
                                btn
                            } else {
                                btn.on_hover_text(&opt.description)
                            };
                            if resp.clicked() {
                                chosen_answer = Some(opt.label.clone());
                            }
                        }
                    });
                }

                ui.add_space(theme::SPACE_SM);
                ui.horizontal(|ui| {
                    let te = ui.add(
                        egui::TextEdit::singleline(&mut state.question_reply_draft)
                            .hint_text("Custom reply…")
                            .desired_width(ui.available_width() - 60.0),
                    );
                    let send = (te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        || ui.button("Send").clicked();
                    if send && !state.question_reply_draft.trim().is_empty() {
                        chosen_answer = Some(state.question_reply_draft.trim().to_string());
                    }
                });

                if let Some(ans) = chosen_answer {
                    state
                        .question_answers
                        .insert(q.question.clone(), serde_json::Value::String(ans));
                    state.question_reply_draft.clear();
                    if q_idx + 1 < pq.questions.len() {
                        state.question_q_idx = q_idx + 1;
                        state.question_multi = vec![false; pq.questions[q_idx + 1].options.len()];
                    } else {
                        let answers = serde_json::Value::Object(std::mem::take(&mut state.question_answers));
                        state.question_agent = None;
                        state.question_request_id = None;
                        state.question_q_idx = 0;
                        close_now = true;
                        actions.push(UiAction::ResolveQuestion {
                            id: agent.id.clone(),
                            request_id: pq.request_id.clone(),
                            answers,
                        });
                    }
                }
            });

        state.question_modal_open = open && !close_now;
    }
}

/// Dispatch a new task to Claude, Agy, or ROSSO from the desktop UI.
pub struct DispatchModal;

impl DispatchModal {
    pub fn draw(
        ctx: &egui::Context,
        state: &mut DesktopState,
        actions: &mut Vec<UiAction>,
    ) {
        if !state.show_dispatch_modal {
            return;
        }
        let mut open = state.show_dispatch_modal;
        let mut close_now = false;
        egui::Window::new("Dispatch Task")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Target:");
                    for target in ["claude", "agy", "rosso"] {
                        ui.selectable_value(&mut state.dispatch_target, target.to_string(), target);
                    }
                });
                ui.add_space(theme::SPACE_XS);
                ui.horizontal(|ui| {
                    ui.label("Working dir:");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.dispatch_cwd)
                            .hint_text("/path/to/repo (optional)")
                            .desired_width(ui.available_width() - 10.0),
                    );
                });
                ui.add_space(theme::SPACE_XS);
                ui.label("Prompt / Task:");
                ui.add(
                    egui::TextEdit::multiline(&mut state.dispatch_prompt)
                        .hint_text("Describe the task to dispatch…")
                        .desired_rows(4)
                        .desired_width(ui.available_width()),
                );
                ui.add_space(theme::SPACE_SM);
                ui.horizontal(|ui| {
                    let can_send = !state.dispatch_prompt.trim().is_empty();
                    if ui
                        .add_enabled(can_send, egui::Button::new("Dispatch"))
                        .clicked()
                    {
                        actions.push(UiAction::DispatchTask {
                            target: state.dispatch_target.clone(),
                            cwd: state.dispatch_cwd.trim().to_string(),
                            prompt: state.dispatch_prompt.trim().to_string(),
                        });
                        state.dispatch_prompt.clear();
                        close_now = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close_now = true;
                    }
                });
            });
        state.show_dispatch_modal = open && !close_now;
    }
}

/// Free RAM / Cleanup modal (idle agents, orphan agy processes, brain pruning).
pub struct FreeRamModal;

impl FreeRamModal {
    pub fn draw(
        ctx: &egui::Context,
        state: &mut DesktopState,
        scene: &Scene,
        now_ms: u64,
        actions: &mut Vec<UiAction>,
    ) {
        if !state.show_free_ram_modal {
            return;
        }
        let mut open = state.show_free_ram_modal;
        let cands = idle_kill_candidates(scene, now_ms);
        let idle_mb: u32 = cands.iter().map(|c| c.rss_mb).sum();
        let orphans = scene.router_extra.orphans;

        egui::Window::new("Free RAM & Cleanup")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(430.0)
            .show(ctx, |ui| {
                let pal = theme::ThemePalette::from_ctx(ctx);
                ui.horizontal_wrapped(|ui| {
                    if let Some(free) = scene.router.free_mb {
                        metric_tile(ui, "Free RAM", &format!("{free} MB"), pal.accent);
                    }
                    metric_tile(ui, "Idle Targets", &format!("{} (~{idle_mb} MB)", cands.len()), pal.status_waiting);
                    metric_tile(ui, "Orphans", &orphans.to_string(), pal.status_error);
                });
                ui.add_space(theme::SPACE_SM);

                search_bar(ui, &mut state.free_ram_search, "Find idle agent by name, id, or pid…");
                ui.add_space(theme::SPACE_XS);

                let q = state.free_ram_search.trim().to_ascii_lowercase();
                let filtered: Vec<_> = cands
                    .iter()
                    .filter(|c| {
                        if q.is_empty() {
                            return true;
                        }
                        let label_match = scene
                            .agents
                            .get(&c.id)
                            .is_some_and(|a| a.label.to_ascii_lowercase().contains(&q));
                        label_match
                            || c.id.to_ascii_lowercase().contains(&q)
                            || c.pid.to_string().contains(&q)
                    })
                    .collect();

                if cands.is_empty() {
                    empty_state(ui, "No idle kill candidates", "Active or recent agents are kept running.");
                } else if filtered.is_empty() {
                    empty_state(ui, "No matching idle agents", "Clear the search filter to see all candidates.");
                } else {
                    card_frame(ui, Some("Idle Agent Kill Switch"), |ui| {
                        ui.horizontal(|ui| {
                            if ui.small_button("Select All").clicked() {
                                for c in &filtered {
                                    state.free_ram_deselected.remove(&c.id);
                                }
                            }
                            if ui.small_button("Select None").clicked() {
                                for c in &filtered {
                                    state.free_ram_deselected.insert(c.id.clone());
                                }
                            }
                        });
                        ui.add_space(theme::SPACE_XS);
                        egui::ScrollArea::vertical()
                            .id_salt("free_ram_idle_scroll")
                            .max_height(220.0)
                            .show(ui, |ui| {
                                for c in &filtered {
                                    let mut checked = !state.free_ram_deselected.contains(&c.id);
                                    let display_name = scene
                                        .agents
                                        .get(&c.id)
                                        .map(|a| a.label.as_str())
                                        .unwrap_or(c.id.as_str());
                                    ui.push_id(&c.id, |ui| {
                                        ui.horizontal(|ui| {
                                            if ui.checkbox(&mut checked, "").changed() {
                                                if checked {
                                                    state.free_ram_deselected.remove(&c.id);
                                                } else {
                                                    state.free_ram_deselected.insert(c.id.clone());
                                                }
                                            }
                                            ui.label(RichText::new(display_name).strong().size(12.0));
                                            ui.label(
                                                RichText::new(format!("pid {} · ~{} MB", c.pid, c.rss_mb))
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(pal.text_muted),
                                            );
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if action_button(ui, "Kill Switch", pal.status_error).clicked() {
                                                    actions.push(UiAction::KillSelectedIdle(vec![(
                                                        c.id.clone(),
                                                        c.pid,
                                                        c.rss_mb,
                                                    )]));
                                                }
                                            });
                                        });
                                    });
                                }
                            });
                    });
                }

                let selected_targets: Vec<(String, u32, u32)> = filtered
                    .iter()
                    .filter(|c| !state.free_ram_deselected.contains(&c.id))
                    .map(|c| (c.id.clone(), c.pid, c.rss_mb))
                    .collect();

                ui.add_space(theme::SPACE_SM);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !selected_targets.is_empty(),
                            egui::Button::new(format!("Kill Selected ({})", selected_targets.len())),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::KillSelectedIdle(selected_targets));
                    }
                    if ui
                        .add_enabled(orphans > 0, egui::Button::new(format!("Reap Orphans ({orphans})")))
                        .clicked()
                    {
                        actions.push(UiAction::ReapOrphans);
                    }
                    if action_button(ui, "Prune agy brain", theme::STATUS_READING).clicked() {
                        actions.push(UiAction::PruneAgyBrain);
                    }
                });
            });

        state.show_free_ram_modal = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::DesktopState;
    use eframe::egui::{self, epaint::Shape, Pos2, Rect, Vec2};
    use office_core::config::Config;
    use office_core::model::{Agent, AgentKind, PendingQuestion, QuestionOption, QuestionPrompt};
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
            Shape::Text(t) => {
                out.push((t.galley.text().to_string(), t.visual_bounding_rect()));
            }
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

    fn click_text(
        ctx: &egui::Context,
        pos: Pos2,
        mut draw: impl FnMut(&egui::Context),
    ) -> egui::FullOutput {
        let screen = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 768.0)));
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
            |c| draw(c),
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
            |c| draw(c),
        )
    }

    fn run_frame(ctx: &egui::Context, mut draw: impl FnMut(&egui::Context)) -> egui::FullOutput {
        let screen = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 768.0)));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: screen,
                ..Default::default()
            },
            |c| draw(c),
        );
        ctx.run(
            egui::RawInput {
                screen_rect: screen,
                ..Default::default()
            },
            |c| draw(c),
        )
    }

    #[test]
    fn free_ram_modal_search_deselect_select_all_none_and_kill_actions() {
        let mut scene = Scene::default();
        let mut a1 = test_agent("cc:1", "Alpha", AgentState::Idle, Some(1001));
        a1.rss_mb = Some(120);
        let mut a2 = test_agent("cc:2", "Beta", AgentState::Done, Some(1002));
        a2.rss_mb = Some(80);
        let mut a3 = test_agent("cc:3", "Gamma", AgentState::Idle, Some(1003));
        a3.rss_mb = Some(50);
        let a4 = test_agent("cc:4", "Active", AgentState::Typing, Some(1004));
        scene.agents.insert(a1.id.clone(), a1);
        scene.agents.insert(a2.id.clone(), a2);
        scene.agents.insert(a3.id.clone(), a3);
        scene.agents.insert(a4.id.clone(), a4);

        let mut state = test_state();
        state.show_free_ram_modal = true;
        let ctx = egui::Context::default();

        // Initial render: all 3 idle candidates selected.
        let mut actions = Vec::new();
        let out = run_frame(&ctx, |c| FreeRamModal::draw(c, &mut state, &scene, 20_000, &mut actions));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "Kill Selected (3)"));
        assert!(texts.iter().any(|(t, _)| t == "Alpha"));
        assert!(!texts.iter().any(|(t, _)| t == "Active"));

        // Click "Select None" -> all 3 deselected -> Kill Selected (0).
        let none_pos = texts.iter().find(|(t, _)| t == "Select None").unwrap().1.center();
        let out = click_text(&ctx, none_pos, |c| {
            FreeRamModal::draw(c, &mut state, &scene, 20_000, &mut actions);
        });
        assert_eq!(state.free_ram_deselected.len(), 3);
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "Kill Selected (0)"));

        // Click "Select All" -> all 3 re-selected.
        let all_pos = texts.iter().find(|(t, _)| t == "Select All").unwrap().1.center();
        let out = click_text(&ctx, all_pos, |c| {
            FreeRamModal::draw(c, &mut state, &scene, 20_000, &mut actions);
        });
        assert!(state.free_ram_deselected.is_empty());
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "Kill Selected (3)"));

        // Filter by PID "1002" -> only Beta matches; Kill Selected (1).
        state.free_ram_search = "1002".into();
        let out = run_frame(&ctx, |c| FreeRamModal::draw(c, &mut state, &scene, 20_000, &mut actions));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "Beta"));
        assert!(!texts.iter().any(|(t, _)| t == "Alpha"));
        assert!(texts.iter().any(|(t, _)| t == "Kill Selected (1)"));

        // Click per-row "Kill Switch" -> emits KillSelectedIdle for Beta only.
        actions.clear();
        let ks_pos = texts.iter().find(|(t, _)| t == "Kill Switch").unwrap().1.center();
        let _ = click_text(&ctx, ks_pos, |c| {
            FreeRamModal::draw(c, &mut state, &scene, 20_000, &mut actions);
        });
        assert_eq!(
            actions,
            vec![UiAction::KillSelectedIdle(vec![("cc:2".into(), 1002, 80)])]
        );

        // Search with no matches -> empty state.
        state.free_ram_search = "no-such-agent".into();
        let out = run_frame(&ctx, |c| FreeRamModal::draw(c, &mut state, &scene, 20_000, &mut actions));
        let texts = rendered_texts(&out);
        assert!(texts.iter().any(|(t, _)| t == "No matching idle agents"));
    }

    #[test]
    fn question_modal_resets_on_new_request_id_and_resolves() {
        let mut scene = Scene::default();
        let mut agent = test_agent("cc:q", "Asker", AgentState::NeedsYou, Some(200));
        agent.pending_question = Some(PendingQuestion {
            request_id: "req-1".into(),
            questions: vec![
                QuestionPrompt {
                    question: "Pick modes".into(),
                    header: String::new(),
                    options: vec![
                        QuestionOption { label: "Fast".into(), description: String::new() },
                        QuestionOption { label: "Safe".into(), description: String::new() },
                    ],
                    multi_select: true,
                },
                QuestionPrompt {
                    question: "Confirm?".into(),
                    header: String::new(),
                    options: vec![QuestionOption { label: "Yes".into(), description: String::new() }],
                    multi_select: false,
                },
            ],
        });
        scene.agents.insert(agent.id.clone(), agent);

        let mut state = test_state();
        state.selected_agent = Some("cc:q".into());
        state.question_modal_open = true;
        let ctx = egui::Context::default();
        let mut actions = Vec::new();

        let out = run_frame(&ctx, |c| QuestionModal::draw(c, &mut state, &scene, &mut actions));
        assert_eq!(state.question_request_id.as_deref(), Some("req-1"));
        state.question_multi = vec![true, false];
        let submit_pos = rendered_texts(&out)
            .into_iter()
            .find(|(t, _)| t == "Submit Selected")
            .unwrap()
            .1
            .center();
        let _ = click_text(&ctx, submit_pos, |c| {
            QuestionModal::draw(c, &mut state, &scene, &mut actions);
        });
        assert_eq!(state.question_q_idx, 1);
        assert_eq!(state.question_answers.len(), 1);

        // New request_id on the same agent must reset progress.
        scene.agents.get_mut("cc:q").unwrap().pending_question.as_mut().unwrap().request_id = "req-2".into();
        let _ = run_frame(&ctx, |c| QuestionModal::draw(c, &mut state, &scene, &mut actions));
        assert_eq!(state.question_request_id.as_deref(), Some("req-2"));
        assert_eq!(state.question_q_idx, 0);
        assert!(state.question_answers.is_empty());

        // Complete both questions for req-2.
        state.question_multi = vec![false, true];
        let out = run_frame(&ctx, |c| QuestionModal::draw(c, &mut state, &scene, &mut actions));
        let submit_pos = rendered_texts(&out)
            .into_iter()
            .find(|(t, _)| t == "Submit Selected")
            .unwrap()
            .1
            .center();
        let _ = click_text(&ctx, submit_pos, |c| {
            QuestionModal::draw(c, &mut state, &scene, &mut actions);
        });
        let out = run_frame(&ctx, |c| {
            QuestionModal::draw(c, &mut state, &scene, &mut actions);
        });
        let yes_pos = rendered_texts(&out)
            .into_iter()
            .find(|(t, _)| t == "Yes")
            .unwrap()
            .1
            .center();
        let _ = click_text(&ctx, yes_pos, |c| {
            QuestionModal::draw(c, &mut state, &scene, &mut actions);
        });
        assert!(!state.question_modal_open);
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UiAction::ResolveQuestion { id, request_id, answers } => {
                assert_eq!(id, "cc:q");
                assert_eq!(request_id, "req-2");
                assert_eq!(answers["Pick modes"], "Safe");
                assert_eq!(answers["Confirm?"], "Yes");
            }
            other => panic!("unexpected action: {other:?}"),
        }
    }

    #[test]
    fn import_modal_renders_and_cancels_cleanly() {
        let dir = std::env::temp_dir().join(format!("office-desktop-import-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("outfit.png");
        std::fs::write(&png, b"fake").unwrap();

        let mut state = test_state();
        state.open_import_modal(png, None).unwrap();
        assert!(state.import_modal.is_some());

        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        let out = run_frame(&ctx, |c| ImportModal::draw(c, &mut state, 1_000, &mut actions));
        let cancel_pos = rendered_texts(&out)
            .into_iter()
            .find(|(t, _)| t == "Cancel")
            .unwrap()
            .1
            .center();
        let _ = click_text(&ctx, cancel_pos, |c| {
            ImportModal::draw(c, &mut state, 1_000, &mut actions);
        });
        assert!(state.import_modal.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
