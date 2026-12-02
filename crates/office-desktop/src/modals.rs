//! Modal dialog components (`ImportModal`, `QuestionModal`, `DispatchModal`,
//! `SecurityModal`, `CreditsModal`, `FreeRamModal`).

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

        if state.question_agent.as_deref() != Some(agent.id.as_str()) {
            state.question_agent = Some(agent.id.clone());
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

/// Security Desk (`agy-guard`) modal.
pub struct SecurityModal;

impl SecurityModal {
    pub fn draw(ctx: &egui::Context, state: &mut DesktopState, scene: &Scene) {
        if !state.show_security_modal {
            return;
        }
        let mut open = state.show_security_modal;
        egui::Window::new("Security Desk — agy-guard")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    metric_tile(ui, "Allows", &scene.guard_allows.to_string(), theme::STATUS_WORKING);
                    metric_tile(ui, "Denials", &scene.guard_denials.to_string(), theme::STATUS_ERROR);
                });
                ui.separator();
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    if scene.guard_events.is_empty() {
                        empty_state(ui, "No guard events", "Decisions from agy-guard appear here.");
                    } else {
                        for ev in scene.guard_events.iter().rev() {
                            let is_deny = ev.decision.eq_ignore_ascii_case("deny");
                            let col = if is_deny { theme::STATUS_ERROR } else { theme::STATUS_WORKING };
                            let tag = if is_deny { "DENY" } else { "ALLOW" };
                            ui.horizontal_wrapped(|ui| {
                                badge(ui, tag, theme::BG_ELEVATED, col);
                                ui.label(
                                    RichText::new(format!("{} · {} — {}", ev.agent, ev.tool, ev.reason))
                                        .size(11.5),
                                );
                            });
                        }
                    }
                });
            });
        state.show_security_modal = open;
    }
}

/// Credits & Quota breakdown modal.
pub struct CreditsModal;

impl CreditsModal {
    pub fn draw(ctx: &egui::Context, state: &mut DesktopState, scene: &Scene) {
        if !state.show_credits_modal {
            return;
        }
        let mut open = state.show_credits_modal;
        egui::Window::new("Credits & Quota")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .show(ctx, |ui| {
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
                let frac = (spend / budget).clamp(0.0, 1.0) as f32;
                ui.add(egui::ProgressBar::new(frac).text(format!("${spend:.2} / ${budget:.2}")));
                ui.add_space(theme::SPACE_XS);
                let q_col = if scene.credits.quota_exhausted {
                    theme::STATUS_ERROR
                } else {
                    theme::STATUS_WORKING
                };
                let q_txt = if scene.credits.quota_exhausted {
                    "agy quota: EXHAUSTED"
                } else {
                    "agy quota: OK"
                };
                status_pill(ui, q_txt, q_col);
                if let Some(note) = scene.credits.quota_note.as_deref() {
                    ui.label(note);
                }
                if let Some(hint) = scene.credits.reset_hint.as_deref() {
                    ui.label(RichText::new(format!("Reset: {hint}")).size(11.5).color(theme::TEXT_MUTED));
                }
                ui.separator();
                card_frame(ui, Some("Per-model breakdown"), |ui| {
                    let mut by_model: std::collections::BTreeMap<&str, (usize, f64, bool)> =
                        std::collections::BTreeMap::new();
                    for a in scene.agents.values() {
                        let m = a.model.as_deref().filter(|s| !s.is_empty()).unwrap_or("unknown");
                        let e = by_model.entry(m).or_insert((0, 0.0, false));
                        e.0 += 1;
                        if let Some(cost) = a.cost_usd {
                            e.1 += cost;
                        } else {
                            e.2 = true;
                        }
                    }
                    if by_model.is_empty() {
                        ui.label(RichText::new("No active model sessions.").italics().color(theme::TEXT_MUTED));
                    } else {
                        for (m, (cnt, cost, has_unknown)) in by_model {
                            let cost = if has_unknown && cost == 0.0 {
                                "unknown".to_string()
                            } else if has_unknown {
                                format!("${cost:.2} + unknown")
                            } else {
                                format!("${cost:.2}")
                            };
                            ui.label(format!("  {m} ({cnt}x): {cost}"));
                        }
                    }
                });
            });
        state.show_credits_modal = open;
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
                ui.horizontal_wrapped(|ui| {
                    if let Some(free) = scene.router.free_mb {
                        metric_tile(ui, "Free RAM", &format!("{free} MB"), theme::ACCENT_PRIMARY);
                    }
                    metric_tile(ui, "Idle Targets", &format!("{} (~{idle_mb} MB)", cands.len()), theme::STATUS_WAITING);
                    metric_tile(ui, "Orphans", &orphans.to_string(), theme::STATUS_ERROR);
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
                                                .color(theme::TEXT_MUTED),
                                        );
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if action_button(ui, "Kill Switch", theme::STATUS_ERROR).clicked() {
                                                actions.push(UiAction::KillSelectedIdle(vec![(
                                                    c.id.clone(),
                                                    c.pid,
                                                    c.rss_mb,
                                                )]));
                                            }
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
