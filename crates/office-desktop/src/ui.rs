//! Desktop UI state, pure coordinate & drag-and-drop helpers, and top-level `egui` layout orchestrator.

use crate::components::{fmt_plural, keycap, primary_button, truncate_end};
use crate::dock::{dock_state_for_preset, focus_pane, DockPane, LayoutPreset, OfficeDockViewer};
use crate::modals::{
    CreditsModal, DispatchModal, FreeRamModal, ImportModal, QuestionModal, SecurityModal,
};
use crate::palette::CommandPaletteModal;
use crate::stress::DemoFixtureMode;
use crate::theme::{self, ThemePalette, UiTheme};
use eframe::egui::{self, Color32, RichText, Rounding, Stroke, TextureOptions, Vec2};
use egui_commonmark::CommonMarkCache;
use egui_dock::{DockArea, DockState};
use egui_phosphor::regular as icons;
use office::app::chime::Chime;
use office::app::fmt;
use office::app::panels as app_panels;
use office::app::state::{persist_config, serde_json, PRESET_ORDER};
use office::render::{CAT_ID, CEO_ID, CREDITS_ID, SECURITY_ID, WHITEBOARD_ID};
use office_core::assets::{sanitize_pack_name, SOUND_SLOTS, SPRITE_NAMES};
use office_core::config::{CeoConfig, Config, DesktopConfig, ShowConfig, SoundsConfig, ThemeMix};
use office_core::model::{AgentId, AgentState, AlertLevel, Scene};
use office_core::paths;
use office_core::whiteboard::Whiteboard;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use crate::theme::configure_visuals;

/// Toast auto-expiration duration in milliseconds.
pub const TOAST_DURATION_MS: u64 = 4_500;

/// Active tab in the right docked panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockTab {
    Agents,
    Teams,
    Whiteboard,
    CeoOutfit,
    Inbox,
}

/// Filter for the Agents inspector list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatusFilter {
    All,
    Working,
    NeedsYou,
    Done,
}

/// View mode for `AgentsPanel` (Cards vs dense Table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentsViewMode {
    #[default]
    Cards,
    Table,
}

/// Filter for the Live Activity Timeline (`DockPane::Activity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivityFilter {
    #[default]
    All,
    Reports,
    Security,
    Alerts,
}

/// Rolling telemetry snapshot for the 30-minute Telemetry plots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TelemetrySample {
    pub at_ms: u64,
    pub total_cost_usd: f64,
    pub active_agents: usize,
    pub busy_slots: u32,
    pub free_mb: Option<u32>,
}

/// Source filter for the Reports / Inbox panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportSourceFilter {
    All,
    Claude,
    Agy,
    Rosso,
    Teams,
}

impl ReportSourceFilter {
    pub fn label(self) -> &'static str {
        match self {
            ReportSourceFilter::All => "All",
            ReportSourceFilter::Claude => "Claude",
            ReportSourceFilter::Agy => "Agy",
            ReportSourceFilter::Rosso => "Rosso",
            ReportSourceFilter::Teams => "Teams",
        }
    }
}

/// View mode for report inspection in `ReportsPanel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportViewMode {
    Structured,
    Summary,
    Brief,
    Full,
    Raw,
}

/// Asset import kind supported by toolbar file pickers and drag-and-drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKind {
    ThemePack,
    CeoOutfit,
    SpriteOverride,
    SoundWav,
}

impl ImportKind {
    pub fn label(self) -> &'static str {
        match self {
            ImportKind::ThemePack => "Theme Pack (folder)",
            ImportKind::CeoOutfit => "CEO Outfit",
            ImportKind::SpriteOverride => "Sprite Override (PNG)",
            ImportKind::SoundWav => "Sound WAV",
        }
    }
}

/// Result of classifying a dropped file or directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropClassification {
    pub default_kind: ImportKind,
    pub allowed_kinds: Vec<ImportKind>,
    pub suggested_name: String,
    pub is_dir: bool,
}

/// State of the interactive asset import confirmation modal (SEC-7).
#[derive(Debug, Clone)]
pub struct ImportModalState {
    pub source_path: PathBuf,
    pub kind: ImportKind,
    pub allowed_kinds: Vec<ImportKind>,
    pub pack_name: String,
    pub outfit_mode_full: bool,
    pub sprite_name: String,
    pub sound_slot: String,
    pub confirm_overwrite: bool,
    pub error: Option<String>,
}

/// Non-fatal dismissible banner displayed above the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub id: u64,
    pub level: AlertLevel,
    pub message: String,
}

/// Auto-expiring status toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub level: AlertLevel,
    pub message: String,
    pub until_ms: u64,
}

/// Pending side-effecting action triggered from the UI, handled by `DesktopApp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiAction {
    ApprovePermission { id: AgentId, request_id: String },
    ApproveAllPermissions,
    DenyPermission { id: AgentId, request_id: String },
    ResolveQuestion { id: AgentId, request_id: String, answers: serde_json::Value },
    CancelAgent { id: AgentId, pid: u32 },
    DismissAgent { id: AgentId },
    ResumeAgent { id: AgentId },
    KillIdleAgents,
    KillSelectedIdle(Vec<(AgentId, u32, u32)>),
    ReapOrphans,
    PruneAgyBrain,
    DispatchTask { target: String, cwd: String, prompt: String },
    ApplyHiddenAgents,
    ResumeAuto(String),
    AbortAuto(String),
    ApplyThemeMix,
    ReloadThemes,
    ApplyCeo,
    ApplyShow,
    SyncWhiteboardToRenderer,
    ToggleSound(bool),
    ToggleNotifications(bool),
    SoundSlotUpdated(SoundsConfig),
    RefreshOutfits,
}

/// Pure, unit-testable coordinate mapping from `egui` logical pointer coordinates inside the
/// drawn image rectangle `(min_x, min_y, width, height)` into 1× logical pixel coordinates
/// `(0..logical_w, 0..logical_h)` for the pixel-art office canvas.
pub fn pointer_to_logical(
    pointer_pos: (f32, f32),
    img_rect: (f32, f32, f32, f32),
    logical_size: (u32, u32),
) -> Option<(u32, u32)> {
    let (px, py) = pointer_pos;
    let (rx, ry, rw, rh) = img_rect;
    let (lw, lh) = logical_size;
    if rw <= 0.0 || rh <= 0.0 || lw == 0 || lh == 0 {
        return None;
    }
    if px < rx || py < ry || px >= rx + rw || py >= ry + rh {
        return None;
    }
    let nx = (px - rx) / rw;
    let ny = (py - ry) / rh;
    let lx = ((nx * lw as f32).floor() as u32).min(lw - 1);
    let ly = ((ny * lh as f32).floor() as u32).min(lh - 1);
    Some((lx, ly))
}

/// Compute a centered, aspect-ratio-preserving rectangle `(x, y, w, h)` for `logical_size`
/// inside an available viewport rectangle `(ax, ay, aw, ah)`.
pub fn aspect_fit_rect(avail: (f32, f32, f32, f32), logical_size: (u32, u32)) -> (f32, f32, f32, f32) {
    let (ax, ay, aw, ah) = avail;
    let (lw, lh) = logical_size;
    if aw <= 0.0 || ah <= 0.0 || lw == 0 || lh == 0 {
        return (ax, ay, 0.0, 0.0);
    }
    let scale = (aw / lw as f32).min(ah / lh as f32);
    let dw = (lw as f32 * scale).max(1.0);
    let dh = (lh as f32 * scale).max(1.0);
    let dx = ax + (aw - dw) * 0.5;
    let dy = ay + (ah - dh) * 0.5;
    (dx, dy, dw, dh)
}

/// Convert logical pixel coordinates `(lx, ly)` into output-frame coordinates `(fx, fy)`
/// matching `office::render::Renderer::hit_test(fx, fy)` given the `LogicalFrame` view `(ox, oy, scale)`.
pub fn logical_to_hit_coords(logical: (u32, u32), ox: u32, oy: u32, scale: f32) -> (u32, u32) {
    let s = scale.max(0.001);
    let fx = ((logical.0 as f32 + 0.5) * s + ox as f32).floor().max(0.0) as u32;
    let fy = ((logical.1 as f32 + 0.5) * s + oy as f32).floor().max(0.0) as u32;
    (fx, fy)
}

/// Suggest a sanitized pack name (`^[a-z0-9][a-z0-9_-]{0,47}$`) from a file or folder path.
pub fn suggest_pack_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .or_else(|| path.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("custom");
    let mut out = String::new();
    for ch in stem.chars() {
        let low = ch.to_ascii_lowercase();
        if low.is_ascii_lowercase() || low.is_ascii_digit() {
            out.push(low);
        } else if (low == '-' || low == '_' || low == ' ' || low == '.') && !out.is_empty() {
            let mapped = if low == '_' { '_' } else { '-' };
            if !out.ends_with(mapped) {
                out.push(mapped);
            }
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '_');
    if trimmed.is_empty() {
        "custom".into()
    } else {
        trimmed.to_string()
    }
}

/// Classify a dropped path into allowed import targets. Returns `None` for unsupported files.
pub fn classify_dropped_path(path: &Path) -> Option<DropClassification> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    let suggested_name = suggest_pack_name(path);
    if meta.is_dir() {
        let has_outfit = path.join("outfit.toml").is_file();
        let has_theme = path.join("theme.toml").is_file();
        let default_kind = if has_outfit && !has_theme {
            ImportKind::CeoOutfit
        } else {
            ImportKind::ThemePack
        };
        return Some(DropClassification {
            default_kind,
            allowed_kinds: vec![ImportKind::ThemePack, ImportKind::CeoOutfit],
            suggested_name,
            is_dir: true,
        });
    }
    if meta.is_file() {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        return match ext.as_deref() {
            Some("png") => Some(DropClassification {
                default_kind: ImportKind::CeoOutfit,
                allowed_kinds: vec![ImportKind::CeoOutfit, ImportKind::SpriteOverride],
                suggested_name,
                is_dir: false,
            }),
            Some("wav") => Some(DropClassification {
                default_kind: ImportKind::SoundWav,
                allowed_kinds: vec![ImportKind::SoundWav],
                suggested_name,
                is_dir: false,
            }),
            _ => None,
        };
    }
    None
}

/// Check whether importing with the chosen kind and target name would overwrite an existing
/// pack or file inside `themes_dir` / `outfits_dir` / `sounds_dir`.
pub fn check_import_overwrite(
    kind: ImportKind,
    pack_name: &str,
    sprite_name: &str,
    sound_slot: &str,
    themes_dir: &Path,
    outfits_dir: &Path,
    sounds_dir: &Path,
) -> Option<PathBuf> {
    match kind {
        ImportKind::ThemePack => {
            let clean = sanitize_pack_name(pack_name).ok()?;
            let dest = themes_dir.join(clean);
            dest.exists().then_some(dest)
        }
        ImportKind::CeoOutfit => {
            let clean = sanitize_pack_name(pack_name).ok()?;
            let dest = outfits_dir.join(clean);
            dest.exists().then_some(dest)
        }
        ImportKind::SpriteOverride => {
            let clean = sanitize_pack_name(pack_name).ok()?;
            if !SPRITE_NAMES.contains(&sprite_name) {
                return None;
            }
            let dest = themes_dir
                .join(clean)
                .join("sprites")
                .join(format!("{sprite_name}.png"));
            dest.exists().then_some(dest)
        }
        ImportKind::SoundWav => {
            if !SOUND_SLOTS.contains(&sound_slot) {
                return None;
            }
            let dest = sounds_dir.join(format!("{sound_slot}.wav"));
            dest.exists().then_some(dest)
        }
    }
}

/// Validate an optional `#rrggbb` hex string (empty -> `Ok(None)`).
pub fn validate_optional_hex(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid hex color {trimmed:?} (expected #rrggbb)"));
    }
    Ok(Some(format!("#{}", hex.to_ascii_lowercase())))
}

/// Parse `#rrggbb` into `Color32` for preview swatches.
pub(crate) fn parse_hex_color32(raw: &str) -> Option<Color32> {
    let hex = raw.trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

/// Order discovered themes with built-in `PRESET_ORDER` first, then custom packs sorted alphabetically.
pub fn ordered_themes(discovered: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for preset in PRESET_ORDER {
        if preset == "procedural" || discovered.iter().any(|t| t == preset) {
            out.push(preset.to_string());
        }
    }
    let mut extras: Vec<String> = discovered
        .iter()
        .filter(|t| !out.iter().any(|existing| existing == *t))
        .cloned()
        .collect();
    extras.sort();
    extras.dedup();
    out.extend(extras);
    out
}

/// Persist the `[sounds]` section into `config.toml` atomically without clobbering other keys.
pub fn persist_sounds_config(path: &Path, sounds: &SoundsConfig) -> anyhow::Result<()> {
    let mut table: toml::Table = match std::fs::read_to_string(path) {
        Ok(s) => s.parse::<toml::Table>()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(e) => return Err(e.into()),
    };
    table.insert("sounds".into(), toml::Value::try_from(sounds)?);
    let serialized = toml::to_string_pretty(&table)?;
    paths::atomic_write(path, serialized.as_bytes())?;
    Ok(())
}

/// Complete desktop UI state (kept independent of OS window handles so all transitions are
/// headlessly unit-testable with `DISPLAY="" WAYLAND_DISPLAY=""`).
pub struct DesktopState {
    pub demo: bool,
    pub mix: ThemeMix,
    pub show: ShowConfig,
    pub sidebar_pref: bool,
    pub sound: bool,
    pub notifications: bool,
    pub sounds: SoundsConfig,
    pub ceo: CeoConfig,
    pub available_themes: Vec<String>,
    pub available_outfits: Vec<String>,
    pub selected_agent: Option<AgentId>,
    pub hovered_id: Option<AgentId>,
    pub active_tab: DockTab,
    pub last_synced_tab: DockTab,
    pub ui_theme: UiTheme,
    pub layout_preset: LayoutPreset,
    pub dock_state: DockState<DockPane>,

    // Command Palette, Floorplan HUD & Demo Stress Switcher
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_sel: usize,
    pub canvas_zoom: Option<f32>,
    pub canvas_pan: Vec2,
    pub demo_fixture: DemoFixtureMode,
    pub activity_filter: ActivityFilter,

    // Agents filter/search & view mode
    pub agent_search: String,
    pub agent_status_filter: AgentStatusFilter,
    pub agents_view_mode: AgentsViewMode,

    // Whiteboard state
    pub whiteboard: Whiteboard,
    pub whiteboard_path: Option<PathBuf>,
    pub wb_new_title: String,
    pub wb_edit_idx: Option<usize>,
    pub wb_edit_title: String,

    // Hidden desks & Question prompt state
    pub hidden_agents: Vec<String>,
    pub question_agent: Option<AgentId>,
    pub question_request_id: Option<String>,
    pub question_q_idx: usize,
    pub question_multi: Vec<bool>,
    pub question_reply_draft: String,
    pub question_answers: serde_json::Map<String, serde_json::Value>,
    pub question_modal_open: bool,

    // Modals
    pub show_security_modal: bool,
    pub show_credits_modal: bool,
    pub show_dispatch_modal: bool,
    pub show_free_ram_modal: bool,
    pub free_ram_search: String,
    pub free_ram_deselected: std::collections::HashSet<AgentId>,
    pub dispatch_target: String,
    pub dispatch_cwd: String,
    pub dispatch_prompt: String,

    // CEO Outfit editor draft fields
    pub outfit_draft_name: Option<String>,
    pub outfit_draft_full: bool,
    pub outfit_draft_primary: String,
    pub outfit_draft_secondary: String,
    pub outfit_error: Option<String>,

    // Inbox / Reports & Alerts
    pub inbox_only_boss: bool,
    pub report_search: String,
    pub report_source_filter: ReportSourceFilter,
    pub report_view_mode: ReportViewMode,
    pub selected_report_id: Option<u64>,
    pub alerts_cleared_at: Option<u64>,

    // Drag-and-drop / File picker confirmation modal
    pub import_modal: Option<ImportModalState>,

    // Config persistence path (None in unit tests that do not want disk writes)
    pub config_path: Option<PathBuf>,

    // Dismissible banners & auto-expiring toasts
    pub banners: Vec<Banner>,
    next_banner_id: u64,
    pub toasts: Vec<Toast>,
    pub notify_toasts: egui_notify::Toasts,

    // Markdown cache for CommonMarkViewer & rolling 30-min telemetry history
    pub markdown_cache: CommonMarkCache,
    pub telemetry_history: VecDeque<TelemetrySample>,
}

impl DesktopState {
    pub fn new(
        cfg: &Config,
        demo: bool,
        discovered_themes: Vec<String>,
        discovered_outfits: Vec<String>,
        whiteboard: Whiteboard,
        whiteboard_path: Option<PathBuf>,
        config_path: Option<PathBuf>,
    ) -> Self {
        let outfit_draft_name = cfg.ceo.outfit.clone();
        let outfit_draft_full = cfg.ceo.outfit_mode.eq_ignore_ascii_case("full");
        let outfit_draft_primary = cfg.ceo.primary_color.clone().unwrap_or_default();
        let outfit_draft_secondary = cfg.ceo.secondary_color.clone().unwrap_or_default();

        Self {
            demo,
            mix: cfg.theme.clone(),
            show: cfg.show.clone(),
            sidebar_pref: cfg.sidebar,
            sound: cfg.sound,
            notifications: cfg.notifications,
            sounds: cfg.sounds.clone(),
            ceo: cfg.ceo.clone(),
            available_themes: ordered_themes(&discovered_themes),
            available_outfits: discovered_outfits,
            selected_agent: None,
            hovered_id: None,
            active_tab: DockTab::Agents,
            last_synced_tab: DockTab::Agents,
            ui_theme: UiTheme::from_key(&cfg.desktop.ui_theme),
            layout_preset: LayoutPreset::from_key(&cfg.desktop.layout_preset),
            dock_state: dock_state_for_preset(LayoutPreset::from_key(&cfg.desktop.layout_preset)),
            palette_open: false,
            palette_query: String::new(),
            palette_sel: 0,
            canvas_zoom: None,
            canvas_pan: Vec2::ZERO,
            demo_fixture: DemoFixtureMode::Normal,
            activity_filter: ActivityFilter::All,
            agent_search: String::new(),
            agent_status_filter: AgentStatusFilter::All,
            agents_view_mode: if cfg.desktop.agents_view.eq_ignore_ascii_case("table") {
                AgentsViewMode::Table
            } else {
                AgentsViewMode::Cards
            },
            whiteboard,
            whiteboard_path,
            wb_new_title: String::new(),
            wb_edit_idx: None,
            wb_edit_title: String::new(),
            hidden_agents: cfg.hidden_agents.clone(),
            question_agent: None,
            question_request_id: None,
            question_q_idx: 0,
            question_multi: Vec::new(),
            question_reply_draft: String::new(),
            question_answers: serde_json::Map::new(),
            question_modal_open: false,
            show_security_modal: false,
            show_credits_modal: false,
            show_dispatch_modal: false,
            show_free_ram_modal: false,
            free_ram_search: String::new(),
            free_ram_deselected: std::collections::HashSet::new(),
            dispatch_target: "claude".into(),
            dispatch_cwd: String::new(),
            dispatch_prompt: String::new(),
            outfit_draft_name,
            outfit_draft_full,
            outfit_draft_primary,
            outfit_draft_secondary,
            outfit_error: None,
            inbox_only_boss: true,
            report_search: String::new(),
            report_source_filter: ReportSourceFilter::All,
            report_view_mode: ReportViewMode::Structured,
            selected_report_id: None,
            alerts_cleared_at: None,
            import_modal: None,
            config_path,
            banners: Vec::new(),
            next_banner_id: 1,
            toasts: Vec::new(),
            notify_toasts: egui_notify::Toasts::default(),
            markdown_cache: CommonMarkCache::default(),
            telemetry_history: VecDeque::with_capacity(360),
        }
    }

    pub fn push_banner(&mut self, level: AlertLevel, message: impl Into<String>) {
        let msg = message.into();
        if self.banners.iter().any(|b| b.message == msg) {
            return;
        }
        let id = self.next_banner_id;
        self.next_banner_id += 1;
        self.banners.push(Banner { id, level, message: msg });
        if self.banners.len() > 4 {
            self.banners.remove(0);
        }
    }

    pub fn dismiss_banner(&mut self, id: u64) {
        self.banners.retain(|b| b.id != id);
    }

    pub fn push_toast(&mut self, level: AlertLevel, message: impl Into<String>, now_ms: u64) {
        let msg = message.into();
        let dur = Some(Duration::from_millis(TOAST_DURATION_MS));
        match level {
            AlertLevel::Info => {
                self.notify_toasts.info(&msg).duration(dur);
            }
            AlertLevel::Warn => {
                self.notify_toasts.warning(&msg).duration(dur);
            }
            AlertLevel::Critical => {
                self.notify_toasts.error(&msg).duration(dur);
            }
        }
        self.toasts.push(Toast {
            level,
            message: msg,
            until_ms: now_ms.saturating_add(TOAST_DURATION_MS),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn expire_toasts(&mut self, now_ms: u64) {
        self.toasts.retain(|t| t.until_ms > now_ms);
    }

    /// Sample scene cost/activity/router metrics at most once every 5s into a 30-min rolling window.
    pub fn record_telemetry(&mut self, scene: &Scene, now_ms: u64) {
        let should_push = self
            .telemetry_history
            .back()
            .is_none_or(|last| now_ms.saturating_sub(last.at_ms) >= 5_000);
        if should_push {
            let active_agents = scene
                .agents
                .values()
                .filter(|a| app_panels::is_active(a.state))
                .count();
            self.telemetry_history.push_back(TelemetrySample {
                at_ms: now_ms,
                total_cost_usd: scene.total_cost_usd,
                active_agents,
                busy_slots: scene.router.busy_slots,
                free_mb: scene.router.free_mb,
            });
            let cutoff = now_ms.saturating_sub(1_800_000);
            while self
                .telemetry_history
                .front()
                .is_some_and(|s| s.at_ms < cutoff)
            {
                self.telemetry_history.pop_front();
            }
        }
    }

    /// Current uniform theme preset name (or `"custom"` when layers differ).
    pub fn active_theme_label(&self) -> &str {
        let f = &self.mix.floor;
        if self.mix.walls == *f
            && self.mix.furniture == *f
            && self.mix.decor == *f
            && self.mix.characters == *f
        {
            f.as_str()
        } else {
            "custom"
        }
    }

    /// Apply a single theme preset across all layers and persist config.
    pub fn select_theme_preset(&mut self, name: &str, now_ms: u64) -> Vec<UiAction> {
        self.mix = ThemeMix {
            floor: name.to_string(),
            walls: name.to_string(),
            furniture: name.to_string(),
            decor: name.to_string(),
            characters: name.to_string(),
        };
        self.persist_now(now_ms);
        self.push_toast(AlertLevel::Info, format!("Theme: {name}"), now_ms);
        vec![UiAction::ApplyThemeMix]
    }

    /// Cycle to the next available theme preset.
    pub fn cycle_theme_preset(&mut self, now_ms: u64) -> Vec<UiAction> {
        if self.available_themes.is_empty() {
            return Vec::new();
        }
        let cur = self.active_theme_label();
        let next_idx = self
            .available_themes
            .iter()
            .position(|t| t == cur)
            .map(|i| (i + 1) % self.available_themes.len())
            .unwrap_or(0);
        let next = self.available_themes[next_idx].clone();
        self.select_theme_preset(&next, now_ms)
    }

    /// Handle a click hit-test result on the pixel-art office viewport.
    pub fn handle_viewport_hit(&mut self, hit: Option<AgentId>) {
        match hit {
            Some(id) if id == WHITEBOARD_ID => {
                self.active_tab = DockTab::Whiteboard;
                self.last_synced_tab = DockTab::Whiteboard;
                focus_pane(&mut self.dock_state, DockPane::Whiteboard);
            }
            Some(id) if id == CEO_ID => {
                self.active_tab = DockTab::CeoOutfit;
                self.last_synced_tab = DockTab::CeoOutfit;
                focus_pane(&mut self.dock_state, DockPane::Customize);
            }
            Some(id) if id == SECURITY_ID => {
                self.show_security_modal = true;
            }
            Some(id) if id == CREDITS_ID => {
                self.show_credits_modal = true;
            }
            Some(id) if id == CAT_ID => {
                self.selected_agent = None;
            }
            Some(id) => {
                self.selected_agent = Some(id);
                self.active_tab = DockTab::Agents;
                self.last_synced_tab = DockTab::Agents;
                focus_pane(&mut self.dock_state, DockPane::Agents);
            }
            None => {
                self.selected_agent = None;
            }
        }
    }

    /// Add a task from `wb_new_title` to the whiteboard, saving atomically.
    pub fn wb_add(&mut self, now_ms: u64) -> bool {
        let title = std::mem::take(&mut self.wb_new_title);
        if self.whiteboard.add(&title) {
            self.save_whiteboard(now_ms);
            true
        } else {
            false
        }
    }

    /// Toggle whiteboard item completion at `idx` and persist.
    pub fn wb_toggle(&mut self, idx: usize, now_ms: u64) -> bool {
        if self.whiteboard.toggle(idx) {
            self.save_whiteboard(now_ms);
            true
        } else {
            false
        }
    }

    /// Remove whiteboard item at `idx` and persist.
    pub fn wb_remove(&mut self, idx: usize, now_ms: u64) -> bool {
        if self.whiteboard.remove(idx) {
            self.save_whiteboard(now_ms);
            true
        } else {
            false
        }
    }

    /// Clear completed manual whiteboard items and persist.
    pub fn wb_clear_done(&mut self, now_ms: u64) -> usize {
        let n = self.whiteboard.clear_done();
        if n > 0 {
            self.save_whiteboard(now_ms);
        }
        n
    }

    /// Set wave-sync flag and persist.
    pub fn wb_set_sync_waves(&mut self, enabled: bool, scene: &Scene, now_ms: u64) -> bool {
        if self.whiteboard.sync_waves == enabled {
            return false;
        }
        self.whiteboard.sync_waves = enabled;
        if enabled {
            let _ = self.whiteboard.sync_from_scene(scene);
        }
        self.save_whiteboard(now_ms);
        true
    }

    pub(crate) fn save_whiteboard(&mut self, now_ms: u64) {
        if let Some(ref path) = self.whiteboard_path {
            if let Err(e) = self.whiteboard.save_to(path) {
                self.push_banner(AlertLevel::Warn, format!("Failed to save whiteboard: {e}"));
                self.push_toast(AlertLevel::Warn, "Whiteboard save failed", now_ms);
            }
        }
    }

    /// Validate and apply the CEO outfit draft to `self.ceo`, persisting config atomically.
    pub fn apply_outfit_draft(&mut self, now_ms: u64) -> Result<UiAction, String> {
        let primary = validate_optional_hex(&self.outfit_draft_primary)?;
        let secondary = validate_optional_hex(&self.outfit_draft_secondary)?;
        self.outfit_error = None;
        self.ceo.outfit = self.outfit_draft_name.clone();
        self.ceo.outfit_mode = if self.outfit_draft_full {
            "full".into()
        } else {
            "torso".into()
        };
        self.ceo.primary_color = primary;
        self.ceo.secondary_color = secondary;
        self.persist_now(now_ms);
        let label = self.ceo.outfit.as_deref().unwrap_or("procedural");
        self.push_toast(
            AlertLevel::Info,
            format!("CEO outfit applied: {label} ({})", self.ceo.outfit_mode),
            now_ms,
        );
        Ok(UiAction::ApplyCeo)
    }

    /// Open the import confirmation modal for a path picked via `rfd` or drag-and-drop.
    pub fn open_import_modal(&mut self, path: PathBuf, forced_kind: Option<ImportKind>) -> Result<(), String> {
        let suggested = suggest_pack_name(&path);
        let (kind, allowed) = match forced_kind {
            Some(k) => (k, vec![k]),
            None => match classify_dropped_path(&path) {
                Some(cls) => (cls.default_kind, cls.allowed_kinds),
                None => {
                    return Err(format!(
                        "Unsupported file or symlink: {} (drop a .png, .wav, or theme/outfit folder)",
                        path.display()
                    ));
                }
            },
        };
        let default_theme = self
            .available_themes
            .iter()
            .find(|t| *t != "procedural")
            .cloned()
            .unwrap_or_else(|| "custom".into());
        let pack_name = if kind == ImportKind::SpriteOverride {
            default_theme
        } else {
            suggested
        };
        self.import_modal = Some(ImportModalState {
            source_path: path,
            kind,
            allowed_kinds: allowed,
            pack_name,
            outfit_mode_full: false,
            sprite_name: SPRITE_NAMES[0].to_string(),
            sound_slot: SOUND_SLOTS[0].to_string(),
            confirm_overwrite: false,
            error: None,
        });
        Ok(())
    }

    /// Restore the active `layout_preset` dock layout.
    pub fn reset_dock_layout(&mut self) {
        self.dock_state = dock_state_for_preset(self.layout_preset);
        self.active_tab = DockTab::Agents;
        self.last_synced_tab = DockTab::Agents;
    }

    /// Switch workspace layout preset, rebuild dock, and persist.
    pub fn apply_layout_preset(&mut self, preset: LayoutPreset, now_ms: u64) {
        self.layout_preset = preset;
        self.dock_state = dock_state_for_preset(preset);
        self.persist_now(now_ms);
        self.push_toast(AlertLevel::Info, format!("Layout: {}", preset.label()), now_ms);
    }

    /// Hide idle/done/error agents without live PIDs, returning count cleared.
    pub fn clear_stale_desks(&mut self, scene: &Scene, now_ms: u64) -> usize {
        let stale_ids: Vec<String> = scene
            .agents
            .values()
            .filter(|a| {
                a.pid.is_none_or(|p| p <= 1)
                    && matches!(a.state, AgentState::Idle | AgentState::Done | AgentState::Error)
                    && !self.hidden_agents.contains(&a.id)
            })
            .map(|a| a.id.clone())
            .collect();
        let n = stale_ids.len();
        for id in stale_ids {
            if !self.hidden_agents.contains(&id) {
                self.hidden_agents.push(id);
            }
        }
        if self
            .selected_agent
            .as_ref()
            .is_some_and(|s| self.hidden_agents.contains(s))
        {
            self.selected_agent = None;
        }
        if n > 0 {
            self.persist_now(now_ms);
            self.push_toast(
                AlertLevel::Info,
                format!("Cleared {}", fmt_plural(n, "stale desk", "stale desks")),
                now_ms,
            );
        } else {
            self.push_toast(AlertLevel::Info, "No stale desks without live PIDs", now_ms);
        }
        n
    }

    pub fn persist_now(&mut self, now_ms: u64) {
        if let Some(ref path) = self.config_path {
            if let Err(e) = persist_config(
                path,
                &self.mix,
                &self.show,
                self.sidebar_pref,
                self.notifications,
                self.sound,
                &self.ceo,
                &self.hidden_agents,
            ) {
                self.push_banner(AlertLevel::Warn, format!("Failed to save config: {e}"));
                self.push_toast(AlertLevel::Warn, "Config save failed", now_ms);
                return;
            }
            let _ = persist_desktop_config(
                path,
                &DesktopConfig {
                    ui_theme: self.ui_theme.key().into(),
                    agents_view: match self.agents_view_mode {
                        AgentsViewMode::Cards => "cards".into(),
                        AgentsViewMode::Table => "table".into(),
                    },
                    layout_preset: self.layout_preset.key().into(),
                },
            );
        }
    }

    pub fn visible_alerts<'a>(&self, scene: &'a Scene) -> Vec<&'a office_core::model::Alert> {
        let cutoff = self.alerts_cleared_at.unwrap_or(0);
        scene.alerts.iter().rev().filter(|a| a.at_ms > cutoff).collect()
    }

    pub fn clear_alerts(&mut self, now_ms: u64) {
        self.alerts_cleared_at = Some(now_ms);
    }
}

/// Information passed from the renderer to the central viewport draw call.
pub struct ViewportFrame<'a> {
    pub texture: &'a egui::TextureHandle,
    pub logical_size: (u32, u32),
    pub backdrop: [u8; 4],
}

/// Output from drawing the viewport: the available size for next frame's layout, plus pointer events.
#[derive(Debug, Default)]
pub struct ViewportOutput {
    pub avail_points: (f32, f32),
    pub hover_logical: Option<(u32, u32)>,
    pub click_logical: Option<(u32, u32)>,
}

/// Draw the full desktop UI and return any requested `UiAction`s + viewport pointer telemetry.
pub fn draw_desktop_ui(
    ctx: &egui::Context,
    state: &mut DesktopState,
    scene: &Scene,
    frame: Option<ViewportFrame<'_>>,
    now_ms: u64,
) -> (Vec<UiAction>, ViewportOutput) {
    let mut actions = Vec::new();
    let mut vp_out = ViewportOutput::default();

    // 0. Global keyboard shortcuts (Cmd/Ctrl+K Palette, Tab, 1-7, K, D, H, U, Esc).
    handle_global_shortcuts(ctx, state, scene, now_ms, &mut actions);

    // 1. Record rolling telemetry & sync external `active_tab` changes into `dock_state`.
    state.record_telemetry(scene, now_ms);
    if state.active_tab != state.last_synced_tab {
        focus_pane(&mut state.dock_state, DockPane::from_dock_tab(state.active_tab));
        state.last_synced_tab = state.active_tab;
    }

    // 2. Handle OS drag-and-drop files (SEC-7: opens confirmation modal; never silently overwrites).
    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
    for file in dropped {
        if let Some(path) = file.path {
            if let Err(err) = state.open_import_modal(path, None) {
                state.push_banner(AlertLevel::Warn, err);
            }
            break;
        }
    }

    // 3. Slim 3-zone Top Command Bar + Pinned Action-Required Triage Bar.
    draw_top_toolbar(ctx, state, scene, now_ms, &mut actions);
    draw_triage_bar(ctx, state, scene, &mut actions);

    // 4. Dismissible non-fatal error/warning banners.
    if !state.banners.is_empty() {
        let pal = ThemePalette::from_ctx(ctx);
        let mut to_dismiss = Vec::new();
        egui::TopBottomPanel::top("office_banners").show(ctx, |ui| {
            for b in &state.banners {
                let col = pal.alert_color(b.level);
                egui::Frame::none()
                    .fill(pal.banner_bg(b.level))
                    .stroke(Stroke::new(1.0_f32, col))
                    .rounding(Rounding::same(theme::ROUNDING_SM))
                    .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{} {}", icons::WARNING, fmt::level_tag(b.level)))
                                    .strong()
                                    .color(col),
                            );
                            ui.label(RichText::new(&b.message).color(pal.text_primary));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button(format!("{} Dismiss", icons::X)).clicked() {
                                    to_dismiss.push(b.id);
                                }
                            });
                        });
                    });
            }
        });
        for id in to_dismiss {
            state.dismiss_banner(id);
        }
    }

    // 4b. Quiet 24px Bottom Status Bar (must be added before CentralPanel / DockArea).
    draw_status_bar(ctx, state, scene);

    // 5. Dockable multi-pane workspace (Floorplan + tabbed inspector).
    {
        let mut dock_state = std::mem::replace(&mut state.dock_state, DockState::new(vec![]));
        let mut viewer = OfficeDockViewer {
            state,
            scene,
            frame,
            now_ms,
            actions: &mut actions,
            vp_out: &mut vp_out,
        };
        DockArea::new(&mut dock_state)
            .style(theme::dock_style(ctx))
            .show(ctx, &mut viewer);
        state.dock_state = dock_state;
        state.last_synced_tab = state.active_tab;
    }

    // 6. Floating toasts (`egui_notify`).
    state.notify_toasts.show(ctx);

    // 7. Modals & Command Palette (`⌘K`).
    CommandPaletteModal::draw(ctx, state, scene, now_ms, &mut actions);
    ImportModal::draw(ctx, state, now_ms, &mut actions);
    QuestionModal::draw(ctx, state, scene, &mut actions);
    DispatchModal::draw(ctx, state, &mut actions);
    SecurityModal::draw(ctx, state, scene);
    CreditsModal::draw(ctx, state, scene);
    FreeRamModal::draw(ctx, state, scene, now_ms, &mut actions);

    (actions, vp_out)
}

fn persist_desktop_config(path: &Path, desktop: &DesktopConfig) -> anyhow::Result<()> {
    let raw = std::fs::read_to_string(path).unwrap_or_default();
    let mut doc: toml::Table = toml::from_str(&raw).unwrap_or_default();
    let mut tbl = toml::Table::new();
    tbl.insert("ui_theme".into(), toml::Value::String(desktop.ui_theme.clone()));
    tbl.insert("agents_view".into(), toml::Value::String(desktop.agents_view.clone()));
    tbl.insert("layout_preset".into(), toml::Value::String(desktop.layout_preset.clone()));
    doc.insert("desktop".into(), toml::Value::Table(tbl));
    let out = toml::to_string_pretty(&doc)?;
    paths::atomic_write(path, out.as_bytes())?;
    Ok(())
}

fn handle_global_shortcuts(
    ctx: &egui::Context,
    state: &mut DesktopState,
    scene: &Scene,
    now_ms: u64,
    actions: &mut Vec<UiAction>,
) {
    let cmd_k = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K));
    if cmd_k {
        state.palette_open = !state.palette_open;
        if !state.palette_open {
            state.palette_query.clear();
            state.palette_sel = 0;
        }
        return;
    }

    if state.palette_open || ctx.wants_keyboard_input() {
        return;
    }

    ctx.input(|i| {
        if i.key_pressed(egui::Key::Escape) {
            state.show_dispatch_modal = false;
            state.show_free_ram_modal = false;
            state.show_security_modal = false;
            state.show_credits_modal = false;
            state.question_modal_open = false;
        } else if i.key_pressed(egui::Key::Tab) {
            let rows = fmt::agent_rows(scene);
            let visible: Vec<String> = rows
                .into_iter()
                .map(|(id, _)| id)
                .filter(|id| !state.hidden_agents.contains(id))
                .collect();
            if let Some(urgent) = visible.iter().find(|id| {
                scene
                    .agents
                    .get(*id)
                    .is_some_and(|a| matches!(a.state, AgentState::NeedsYou | AgentState::Error))
                    && state.selected_agent.as_ref() != Some(*id)
            }) {
                state.selected_agent = Some(urgent.clone());
                focus_pane(&mut state.dock_state, DockPane::Agents);
            } else if !visible.is_empty() {
                let next_idx = state
                    .selected_agent
                    .as_ref()
                    .and_then(|cur| visible.iter().position(|id| id == cur))
                    .map(|idx| (idx + 1) % visible.len())
                    .unwrap_or(0);
                state.selected_agent = Some(visible[next_idx].clone());
                focus_pane(&mut state.dock_state, DockPane::Agents);
            }
        } else if i.key_pressed(egui::Key::Num1) {
            focus_pane(&mut state.dock_state, DockPane::Floorplan);
        } else if i.key_pressed(egui::Key::Num2) {
            focus_pane(&mut state.dock_state, DockPane::Agents);
        } else if i.key_pressed(egui::Key::Num3) {
            focus_pane(&mut state.dock_state, DockPane::Teams);
        } else if i.key_pressed(egui::Key::Num4) {
            focus_pane(&mut state.dock_state, DockPane::Reports);
        } else if i.key_pressed(egui::Key::Num5) {
            focus_pane(&mut state.dock_state, DockPane::Activity);
        } else if i.key_pressed(egui::Key::Num6) {
            focus_pane(&mut state.dock_state, DockPane::Telemetry);
        } else if i.key_pressed(egui::Key::Num7) {
            focus_pane(&mut state.dock_state, DockPane::Whiteboard);
        } else if i.key_pressed(egui::Key::K) {
            state.show_free_ram_modal = !state.show_free_ram_modal;
        } else if i.key_pressed(egui::Key::D) {
            let n = state.clear_stale_desks(scene, now_ms);
            if n > 0 {
                actions.push(UiAction::ApplyHiddenAgents);
            }
        } else if i.key_pressed(egui::Key::H) {
            if let Some(id) = state.selected_agent.take() {
                if !state.hidden_agents.contains(&id) {
                    state.hidden_agents.push(id);
                    state.persist_now(now_ms);
                    actions.push(UiAction::ApplyHiddenAgents);
                }
            }
        } else if i.key_pressed(egui::Key::U) && !state.hidden_agents.is_empty() {
            state.hidden_agents.clear();
            state.persist_now(now_ms);
            actions.push(UiAction::ApplyHiddenAgents);
            state.push_toast(AlertLevel::Info, "Unhid all desks", now_ms);
        }
    });
}

fn draw_top_toolbar(
    ctx: &egui::Context,
    state: &mut DesktopState,
    scene: &Scene,
    now_ms: u64,
    actions: &mut Vec<UiAction>,
) {
    let pal = ThemePalette::from_ctx(ctx);
    let working_n = scene
        .agents
        .values()
        .filter(|a| app_panels::is_active(a.state))
        .count();
    let needs_you_id = scene
        .agents
        .values()
        .find(|a| a.state == AgentState::NeedsYou)
        .map(|a| a.id.clone());
    let needs_you_n = scene
        .agents
        .values()
        .filter(|a| a.state == AgentState::NeedsYou)
        .count();

    egui::TopBottomPanel::top("office_toolbar")
        .exact_height(42.0)
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                // Zone 1: Brand + Live Health Pill
                ui.label(
                    RichText::new(format!("{} AGENT OFFICE", icons::BUILDINGS))
                        .strong()
                        .size(13.5)
                        .color(pal.text_primary),
                );
                if state.demo {
                    crate::components::badge(ui, "DEMO", pal.elevated, pal.status_waiting);
                }
                if needs_you_n > 0 {
                    let lbl = format!("{} {} Needs You", icons::WARNING_CIRCLE, needs_you_n);
                    if crate::components::action_button(ui, &lbl, pal.status_error).clicked() {
                        if let Some(id) = needs_you_id {
                            state.selected_agent = Some(id);
                            focus_pane(&mut state.dock_state, DockPane::Agents);
                        }
                    }
                } else {
                    crate::components::status_pill(
                        ui,
                        &format!("{working_n} active"),
                        if working_n > 0 { pal.status_working } else { pal.status_muted },
                    );
                }

                ui.add_space(theme::SPACE_SM);

                // Zone 2: Center Command Palette trigger (`⌘K`)
                let palette_btn = egui::Button::new(
                    RichText::new(format!("{} Search agents, commands…", icons::MAGNIFYING_GLASS))
                        .size(11.5)
                        .color(pal.text_muted),
                )
                .fill(pal.card)
                .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                .rounding(Rounding::same(theme::ROUNDING_SM));
                if ui.add(palette_btn).clicked() {
                    state.palette_open = true;
                }
                keycap(ui, "⌘K");

                // Zone 3: Primary CTA + Compact Security/Credits + Settings Popover
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button(format!("{} Settings", icons::GEAR_SIX), |ui| {
                        ui.label(RichText::new("UI Theme").strong().size(11.5).color(pal.text_muted));
                        for variant in UiTheme::ALL {
                            if ui.selectable_label(state.ui_theme == variant, variant.label()).clicked() {
                                state.ui_theme = variant;
                                theme::apply_ui_theme(ctx, variant);
                                state.persist_now(now_ms);
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        ui.label(RichText::new("Workspace Layout").strong().size(11.5).color(pal.text_muted));
                        for preset in LayoutPreset::ALL {
                            if ui.selectable_label(state.layout_preset == preset, preset.label()).clicked() {
                                state.apply_layout_preset(preset, now_ms);
                                ui.close_menu();
                            }
                        }
                        if ui.button(format!("{} Reset Layout", icons::LAYOUT)).clicked() {
                            state.reset_dock_layout();
                            state.push_toast(AlertLevel::Info, "Dock layout reset", now_ms);
                            ui.close_menu();
                        }
                        ui.separator();
                        ui.menu_button(format!("{} Office Pixel Theme ({})", icons::MAP_TRIFOLD, state.active_theme_label()), |ui| {
                            for name in state.available_themes.clone() {
                                if ui.selectable_label(state.active_theme_label() == name, &name).clicked() {
                                    actions.extend(state.select_theme_preset(&name, now_ms));
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui.button(format!("{} Reload from Disk", icons::ARROWS_CLOCKWISE)).clicked() {
                                actions.push(UiAction::ReloadThemes);
                                ui.close_menu();
                            }
                        });
                        if ui.checkbox(&mut state.sound, "Sound Chimes").changed() {
                            state.persist_now(now_ms);
                            actions.push(UiAction::ToggleSound(state.sound));
                        }
                        if ui.checkbox(&mut state.notifications, "Desktop Notifications").changed() {
                            state.persist_now(now_ms);
                            actions.push(UiAction::ToggleNotifications(state.notifications));
                        }
                        ui.separator();
                        ui.menu_button(format!("{} Import Asset…", icons::DOWNLOAD_SIMPLE), |ui| {
                            if ui.button("Theme Pack (folder)…").clicked() {
                                ui.close_menu();
                                if let Some(dir) = rfd::FileDialog::new().set_title("Import Theme Pack Folder").pick_folder() {
                                    if let Err(e) = state.open_import_modal(dir, Some(ImportKind::ThemePack)) {
                                        state.push_banner(AlertLevel::Warn, e);
                                    }
                                }
                            }
                            if ui.button("CEO Outfit (PNG)…").clicked() {
                                ui.close_menu();
                                if let Some(file) = rfd::FileDialog::new()
                                    .set_title("Import CEO Outfit PNG")
                                    .add_filter("PNG Image", &["png"])
                                    .pick_file()
                                {
                                    if let Err(e) = state.open_import_modal(file, Some(ImportKind::CeoOutfit)) {
                                        state.push_banner(AlertLevel::Warn, e);
                                    }
                                }
                            }
                            if ui.button("CEO Outfit (folder)…").clicked() {
                                ui.close_menu();
                                if let Some(dir) = rfd::FileDialog::new().set_title("Import CEO Outfit Folder").pick_folder() {
                                    if let Err(e) = state.open_import_modal(dir, Some(ImportKind::CeoOutfit)) {
                                        state.push_banner(AlertLevel::Warn, e);
                                    }
                                }
                            }
                            if ui.button("Sprite Override (PNG)…").clicked() {
                                ui.close_menu();
                                if let Some(file) = rfd::FileDialog::new()
                                    .set_title("Import Sprite Override PNG")
                                    .add_filter("PNG Image", &["png"])
                                    .pick_file()
                                {
                                    if let Err(e) = state.open_import_modal(file, Some(ImportKind::SpriteOverride)) {
                                        state.push_banner(AlertLevel::Warn, e);
                                    }
                                }
                            }
                            if ui.button("Sound WAV…").clicked() {
                                ui.close_menu();
                                if let Some(file) = rfd::FileDialog::new()
                                    .set_title("Import Custom Sound WAV")
                                    .add_filter("WAV Audio", &["wav"])
                                    .pick_file()
                                {
                                    if let Err(e) = state.open_import_modal(file, Some(ImportKind::SoundWav)) {
                                        state.push_banner(AlertLevel::Warn, e);
                                    }
                                }
                            }
                        });
                    });

                    if primary_button(ui, &format!("{} Dispatch", icons::PLUS)).clicked() {
                        state.show_dispatch_modal = true;
                    }

                    let spend = if scene.credits.today_cost_usd > 0.0 {
                        scene.credits.today_cost_usd
                    } else {
                        scene.agents.values().filter_map(|a| a.cost_usd).sum()
                    };
                    let quota_col = if scene.credits.quota_exhausted {
                        pal.status_error
                    } else {
                        pal.status_done
                    };
                    if ui
                        .small_button(RichText::new(format!("{} ${spend:.2}", icons::COINS)).color(quota_col))
                        .on_hover_text("Credits & Quota breakdown")
                        .clicked()
                    {
                        state.show_credits_modal = !state.show_credits_modal;
                    }
                    if ui
                        .small_button(format!("{} {}/{}", icons::SHIELD_CHECK, scene.guard_allows, scene.guard_denials))
                        .on_hover_text("Security Desk (guard allows/denials)")
                        .clicked()
                    {
                        state.show_security_modal = !state.show_security_modal;
                    }
                });
            });
        });
}

fn draw_triage_bar(
    ctx: &egui::Context,
    state: &mut DesktopState,
    scene: &Scene,
    actions: &mut Vec<UiAction>,
) {
    let pal = ThemePalette::from_ctx(ctx);
    let perm_agents: Vec<_> = scene
        .agents
        .values()
        .filter(|a| a.pending_permission.is_some())
        .collect();
    let q_agent = scene.agents.values().find(|a| a.pending_question.is_some());

    if perm_agents.is_empty() && q_agent.is_none() {
        return;
    }

    egui::TopBottomPanel::top("office_triage_bar").show(ctx, |ui| {
        egui::Frame::none()
            .fill(pal.banner_bg(AlertLevel::Warn))
            .stroke(Stroke::new(1.0_f32, pal.status_waiting))
            .rounding(Rounding::same(theme::ROUNDING_SM))
            .inner_margin(egui::Margin::symmetric(8.0, 4.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("{} ACTION REQUIRED", icons::WARNING))
                            .strong()
                            .size(11.5)
                            .color(pal.status_waiting),
                    );
                    if let Some(a) = perm_agents.first() {
                        if let Some(req_id) = a.pending_permission.as_deref() {
                            ui.label(
                                RichText::new(format!(
                                    "{}: {}",
                                    truncate_end(&a.label, 28),
                                    truncate_end(&a.activity, 64)
                                ))
                                .size(11.5)
                                .color(pal.text_primary),
                            );
                            if crate::components::action_button(ui, "Approve", pal.status_working).clicked() {
                                actions.push(UiAction::ApprovePermission {
                                    id: a.id.clone(),
                                    request_id: req_id.to_string(),
                                });
                            }
                            if crate::components::danger_button(ui, "Deny").clicked() {
                                actions.push(UiAction::DenyPermission {
                                    id: a.id.clone(),
                                    request_id: req_id.to_string(),
                                });
                            }
                            if perm_agents.len() > 1
                                && crate::components::action_button(
                                    ui,
                                    &format!("Approve All ({})", perm_agents.len()),
                                    pal.accent,
                                )
                                .clicked()
                            {
                                actions.push(UiAction::ApproveAllPermissions);
                            }
                        }
                    } else if let Some(a) = q_agent {
                        ui.label(
                            RichText::new(format!(
                                "{} is waiting on a question",
                                truncate_end(&a.label, 32)
                            ))
                            .size(11.5)
                            .color(pal.text_primary),
                        );
                        if primary_button(ui, "Answer Question…").clicked() {
                            state.selected_agent = Some(a.id.clone());
                            state.question_agent = Some(a.id.clone());
                            state.question_modal_open = true;
                        }
                    }
                });
            });
    });
}

fn draw_status_bar(ctx: &egui::Context, state: &mut DesktopState, scene: &Scene) {
    let pal = ThemePalette::from_ctx(ctx);
    egui::TopBottomPanel::bottom("office_status_bar")
        .exact_height(24.0)
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                let agents_txt = fmt_plural(scene.agents.len(), "agent", "agents");
                let tokens = fmt::fmt_tokens(scene.total_tokens);
                let cost = fmt::fmt_cost(scene.total_cost_usd);
                let ram = scene
                    .router
                    .free_mb
                    .map(|m| format!(" · {m} MB free"))
                    .unwrap_or_default();
                ui.label(
                    RichText::new(format!("{agents_txt} · {tokens} tok · known {cost}{ram}"))
                        .monospace()
                        .size(11.0)
                        .color(pal.text_muted),
                );

                if state.demo {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        for mode in DemoFixtureMode::ALL.iter().rev() {
                            ui.selectable_value(&mut state.demo_fixture, *mode, mode.label());
                        }
                        ui.label(RichText::new("Fixture:").size(10.5).color(pal.text_muted));
                    });
                }
            });
        });
}

/// Lightweight, clean Markdown preview renderer for Boss Inbox reports.
pub(crate) fn render_markdown_preview(ui: &mut egui::Ui, body: &str) {
    let pal = ThemePalette::from_ctx(ui.ctx());
    if body.trim().is_empty() {
        ui.label(RichText::new("(empty report body)").italics().color(pal.text_muted));
        return;
    }
    let mut in_code_block = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_block = !in_code_block;
            continue;
        }
        if in_code_block {
            ui.label(
                RichText::new(line)
                    .monospace()
                    .size(11.5)
                    .color(pal.status_done),
            );
        } else if let Some(h) = trimmed.strip_prefix("### ") {
            ui.label(RichText::new(h).strong().size(12.5).color(pal.text_primary));
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            ui.label(RichText::new(h).strong().size(13.5).color(pal.text_primary));
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            ui.label(RichText::new(h).strong().size(14.5).color(pal.text_primary));
        } else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("•").color(pal.accent));
                ui.label(RichText::new(item).size(12.0).color(pal.text_primary));
            });
        } else if trimmed.is_empty() {
            ui.add_space(4.0);
        } else {
            ui.label(RichText::new(line).size(12.0).color(pal.text_secondary));
        }
    }
}

/// Convert `Chime` variant name for concise error reporting.
pub fn chime_label(chime: Chime) -> &'static str {
    match chime {
        Chime::Test => "test",
        Chime::NeedsYou => "needs-you",
        Chime::Inbox => "inbox",
        Chime::Error => "error",
    }
}

/// Helper to build a nearest-neighbor `ColorImage` from an `image::RgbaImage` buffer.
pub fn rgba_to_color_image(img: &image::RgbaImage) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

/// Texture options ensuring crisp nearest-neighbor pixel-art rendering.
pub fn pixel_texture_options() -> TextureOptions {
    TextureOptions::NEAREST
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{
        action_button, badge, card_frame, empty_state, metric_tile, search_bar, section_header,
        status_pill, tab_strip,
    };
    use crate::panels::{filter_reports, parse_structured_sections, report_source};
    use eframe::egui::{Pos2, Rect, Vec2};
    use office_core::model::{Report, ReportKind, SwarmMember, SwarmTeam};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "office-desktop-ui-test-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pointer_to_logical_maps_center_edges_outside_and_hidpi_aspect_fit() {
        let rect = (100.0, 50.0, 400.0, 200.0);
        let logical = (200, 100);

        assert_eq!(pointer_to_logical((300.0, 150.0), rect, logical), Some((100, 50)));
        assert_eq!(pointer_to_logical((100.0, 50.0), rect, logical), Some((0, 0)));
        assert_eq!(pointer_to_logical((499.9, 249.9), rect, logical), Some((199, 99)));
        assert_eq!(pointer_to_logical((500.0, 150.0), rect, logical), None);
        assert_eq!(pointer_to_logical((300.0, 250.0), rect, logical), None);
        assert_eq!(pointer_to_logical((99.9, 100.0), rect, logical), None);
        assert_eq!(pointer_to_logical((200.0, 49.9), rect, logical), None);
        assert_eq!(pointer_to_logical((0.0, 0.0), (0.0, 0.0, 0.0, 100.0), logical), None);
        assert_eq!(pointer_to_logical((10.0, 10.0), rect, (0, 100)), None);

        let fitted = aspect_fit_rect((20.0, 40.0, 900.0, 400.0), (320, 200));
        assert!((fitted.0 - 150.0).abs() < 0.01);
        assert!((fitted.1 - 40.0).abs() < 0.01);
        assert!((fitted.2 - 640.0).abs() < 0.01);
        assert!((fitted.3 - 400.0).abs() < 0.01);
        assert_eq!(pointer_to_logical((149.0, 200.0), fitted, (320, 200)), None);
        assert_eq!(pointer_to_logical((791.0, 200.0), fitted, (320, 200)), None);
        assert_eq!(pointer_to_logical((470.0, 240.0), fitted, (320, 200)), Some((160, 100)));

        for scale in [1.0f32, 2.0, 3.0, 4.0] {
            let (ox, oy) = (17u32, 9u32);
            let (fx, fy) = logical_to_hit_coords((160, 100), ox, oy, scale);
            let back_x = ((fx as f32 - ox as f32) / scale).floor() as u32;
            let back_y = ((fy as f32 - oy as f32) / scale).floor() as u32;
            assert_eq!((back_x, back_y), (160, 100));
        }
    }

    #[test]
    fn drag_and_drop_classification_and_overwrite_detection() {
        let dir = tmp_dir("dnd");
        let png = dir.join("My Cool Outfit.PNG");
        std::fs::write(&png, b"fake").unwrap();
        let wav = dir.join("Alert Chime.wav");
        std::fs::write(&wav, b"fake").unwrap();
        let txt = dir.join("readme.txt");
        std::fs::write(&txt, b"hello").unwrap();

        let theme_dir = dir.join("Neon Theme");
        std::fs::create_dir_all(&theme_dir).unwrap();
        std::fs::write(theme_dir.join("theme.toml"), "[colors]\n").unwrap();

        let outfit_dir = dir.join("Boss Tuxedo");
        std::fs::create_dir_all(&outfit_dir).unwrap();
        std::fs::write(outfit_dir.join("outfit.toml"), "sprite = \"outfit.png\"\n").unwrap();

        let cls_png = classify_dropped_path(&png).unwrap();
        assert_eq!(cls_png.default_kind, ImportKind::CeoOutfit);
        assert_eq!(cls_png.allowed_kinds, vec![ImportKind::CeoOutfit, ImportKind::SpriteOverride]);
        assert_eq!(cls_png.suggested_name, "my-cool-outfit");

        let cls_wav = classify_dropped_path(&wav).unwrap();
        assert_eq!(cls_wav.default_kind, ImportKind::SoundWav);
        assert_eq!(cls_wav.allowed_kinds, vec![ImportKind::SoundWav]);

        assert!(classify_dropped_path(&txt).is_none());

        let cls_theme = classify_dropped_path(&theme_dir).unwrap();
        assert_eq!(cls_theme.default_kind, ImportKind::ThemePack);
        assert_eq!(cls_theme.suggested_name, "neon-theme");

        let cls_outfit = classify_dropped_path(&outfit_dir).unwrap();
        assert_eq!(cls_outfit.default_kind, ImportKind::CeoOutfit);
        assert_eq!(cls_outfit.suggested_name, "boss-tuxedo");

        let themes_root = dir.join("installed_themes");
        let outfits_root = dir.join("installed_outfits");
        let sounds_root = dir.join("installed_sounds");
        std::fs::create_dir_all(themes_root.join("neon/sprites")).unwrap();
        std::fs::write(themes_root.join("neon/sprites/desk.png"), b"x").unwrap();
        std::fs::create_dir_all(outfits_root.join("tux")).unwrap();
        std::fs::create_dir_all(&sounds_root).unwrap();
        std::fs::write(sounds_root.join("inbox.wav"), b"x").unwrap();

        assert!(check_import_overwrite(
            ImportKind::ThemePack, "neon", "desk", "inbox", &themes_root, &outfits_root, &sounds_root
        ).is_some());
        assert!(check_import_overwrite(
            ImportKind::ThemePack, "fresh", "desk", "inbox", &themes_root, &outfits_root, &sounds_root
        ).is_none());
        assert!(check_import_overwrite(
            ImportKind::CeoOutfit, "tux", "desk", "inbox", &themes_root, &outfits_root, &sounds_root
        ).is_some());
        assert!(check_import_overwrite(
            ImportKind::SpriteOverride, "neon", "desk", "inbox", &themes_root, &outfits_root, &sounds_root
        ).is_some());
        assert!(check_import_overwrite(
            ImportKind::SpriteOverride, "neon", "chair", "inbox", &themes_root, &outfits_root, &sounds_root
        ).is_none());
        assert!(check_import_overwrite(
            ImportKind::SoundWav, "unused", "desk", "inbox", &themes_root, &outfits_root, &sounds_root
        ).is_some());
        assert!(check_import_overwrite(
            ImportKind::SoundWav, "unused", "desk", "error", &themes_root, &outfits_root, &sounds_root
        ).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_state_whiteboard_tabs_and_outfit_transitions() {
        let dir = tmp_dir("state");
        let wb_path = dir.join("whiteboard.json");
        let cfg_path = dir.join("config.toml");
        let cfg = Config::default();

        let mut st = DesktopState::new(
            &cfg,
            true,
            vec!["procedural".into(), "cozy".into(), "zebra".into()],
            vec!["tuxedo".into()],
            Whiteboard::default(),
            Some(wb_path.clone()),
            Some(cfg_path.clone()),
        );

        assert_eq!(st.available_themes, vec!["procedural", "cozy", "zebra"]);

        assert_eq!(st.active_tab, DockTab::Agents);
        st.handle_viewport_hit(Some(WHITEBOARD_ID.into()));
        assert_eq!(st.active_tab, DockTab::Whiteboard);
        st.handle_viewport_hit(Some("cc:alpha".into()));
        assert_eq!(st.active_tab, DockTab::Agents);
        assert_eq!(st.selected_agent.as_deref(), Some("cc:alpha"));
        st.handle_viewport_hit(Some(CEO_ID.into()));
        assert_eq!(st.active_tab, DockTab::CeoOutfit);
        st.handle_viewport_hit(Some(SECURITY_ID.into()));
        assert!(st.show_security_modal);
        st.handle_viewport_hit(Some(CREDITS_ID.into()));
        assert!(st.show_credits_modal);
        st.handle_viewport_hit(None);
        assert_eq!(st.selected_agent, None);

        st.wb_new_title = "Ship desktop app".into();
        assert!(st.wb_add(1_000));
        st.wb_new_title = "Write headless tests".into();
        assert!(st.wb_add(1_001));
        assert_eq!(st.whiteboard.counts(), (0, 2));
        assert!(st.wb_toggle(0, 1_002));
        assert_eq!(st.whiteboard.completion_pct(), 50);

        let (reloaded, warn) = Whiteboard::load_from(&wb_path);
        assert!(warn.is_none());
        assert_eq!(reloaded.counts(), (1, 2));

        assert_eq!(st.wb_clear_done(1_003), 1);
        assert_eq!(st.whiteboard.counts(), (0, 1));

        st.outfit_draft_name = Some("tuxedo".into());
        st.outfit_draft_full = true;
        st.outfit_draft_primary = "not-a-hex".into();
        assert!(st.apply_outfit_draft(2_000).is_err());

        st.outfit_draft_primary = "#112233".into();
        st.outfit_draft_secondary = "#AABBCC".into();
        assert_eq!(st.apply_outfit_draft(2_001).unwrap(), UiAction::ApplyCeo);
        assert_eq!(st.ceo.outfit.as_deref(), Some("tuxedo"));
        assert_eq!(st.ceo.outfit_mode, "full");
        assert_eq!(st.ceo.primary_color.as_deref(), Some("#112233"));
        assert_eq!(st.ceo.secondary_color.as_deref(), Some("#aabbcc"));

        let saved_cfg = Config::load_from(&cfg_path);
        assert_eq!(saved_cfg.ceo.outfit.as_deref(), Some("tuxedo"));
        assert_eq!(saved_cfg.ceo.outfit_mode, "full");
        assert_eq!(saved_cfg.ceo.primary_color.as_deref(), Some("#112233"));

        st.push_banner(AlertLevel::Warn, "test banner");
        assert_eq!(st.banners.len(), 1);
        let bid = st.banners[0].id;
        st.dismiss_banner(bid);
        assert!(st.banners.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_filtering_and_structured_sections() {
        let mut scene = Scene::default();
        scene.reports.push(Report {
            id: 1,
            at_ms: 1_000,
            kind: ReportKind::Result,
            from: "cc:main".into(),
            from_label: "Claude Main".into(),
            to: None,
            to_label: "Boss".into(),
            title: "Refactor UI".into(),
            body: "## Overview\nDone.\n## Files Changed\n- ui.rs\n## Verification\nAll tests pass.\n## Risks\nNone.\n## Next Steps\nShip it.".into(),
            brief: String::new(),
        });
        scene.reports.push(Report {
            id: 2,
            at_ms: 2_000,
            kind: ReportKind::Report,
            from: "agy:worker".into(),
            from_label: "Agy Worker".into(),
            to: None,
            to_label: "Boss".into(),
            title: "Audit API".into(),
            body: "Checked endpoints.".into(),
            brief: String::new(),
        });
        scene.reports.push(Report {
            id: 3,
            at_ms: 3_000,
            kind: ReportKind::Report,
            from: "cc:sub".into(),
            from_label: "Chief Architect".into(),
            to: Some("cc:main".into()),
            to_label: "Claude Main".into(),
            title: "Council Ruling".into(),
            body: "Approved.".into(),
            brief: String::new(),
        });
        scene.report_jobs.insert(3, "job-42".into());

        assert_eq!(report_source(&scene, &scene.reports[0]), ReportSourceFilter::Claude);
        assert_eq!(report_source(&scene, &scene.reports[1]), ReportSourceFilter::Agy);
        assert_eq!(report_source(&scene, &scene.reports[2]), ReportSourceFilter::Rosso);

        assert_eq!(filter_reports(&scene, true, ReportSourceFilter::All, "").len(), 2);
        assert_eq!(filter_reports(&scene, false, ReportSourceFilter::Rosso, "").len(), 1);
        assert_eq!(filter_reports(&scene, false, ReportSourceFilter::All, "audit").len(), 1);

        let secs = parse_structured_sections(&scene.reports[0].body);
        let headings: Vec<&str> = secs.iter().map(|s| s.heading.as_str()).collect();
        assert_eq!(headings, vec!["Summary", "Changes", "Checks", "Risks", "Next Steps"]);
    }

    #[test]
    fn headless_egui_renders_all_tabs_teams_components_and_modals() {
        let dir = tmp_dir("egui-headless");
        let sample_png = dir.join("outfit.png");
        std::fs::write(&sample_png, b"fake").unwrap();

        let cfg = Config::default();
        let mut scene = office::render::demo::demo_scene(50_000);
        scene.teams.push(SwarmTeam {
            id: "team-alpha".into(),
            title: "Alpha Swarm".into(),
            backend: "antigravity".into(),
            goal_title: Some("Ship 1.3.0".into()),
            goal_line: Some("Componentize desktop UI".into()),
            members: vec![
                SwarmMember {
                    name: "architect".into(),
                    role: "Design Engineer".into(),
                    model: "gemini-4-neon-high".into(),
                    state: "working".into(),
                    killed: false,
                    conversation_id: "conv-1".into(),
                    last_post: Some("Drafted theme tokens".into()),
                },
                SwarmMember {
                    name: "worker-2".into(),
                    role: "Technician".into(),
                    model: "gemini-4-hydrogen-low".into(),
                    state: "stopped".into(),
                    killed: true,
                    conversation_id: "conv-2".into(),
                    last_post: None,
                },
            ],
            tasks_total: 4,
            tasks_done: 3,
            recent_messages: vec!["architect: theme.rs ready".into()],
            updated_ms: 49_500,
        });

        let mut renderer = office::render::Renderer::new(&cfg);
        let mut wb = Whiteboard::default();
        wb.add("Inspect pixel-art canvas");
        wb.add("Verify docked tabs");
        wb.toggle(0);
        renderer.set_whiteboard(&wb);

        let mut st = DesktopState::new(
            &cfg,
            true,
            renderer.themes(),
            vec!["tuxedo".into()],
            wb,
            None,
            None,
        );
        st.push_banner(AlertLevel::Warn, "Non-fatal banner test");
        st.push_toast(AlertLevel::Info, "Toast test", 50_000);
        st.open_import_modal(sample_png, None).unwrap();
        st.show_security_modal = true;
        st.show_credits_modal = true;
        st.show_dispatch_modal = true;
        st.show_free_ram_modal = true;

        let ctx = egui::Context::default();
        configure_visuals(&ctx);

        let lf = renderer.compose_logical(&scene, None, 800, 500, 50_000);
        let color_img = rgba_to_color_image(lf.img);
        let logical_size = (lf.img.width(), lf.img.height());
        let backdrop = lf.backdrop;
        let tex = ctx.load_texture("test_office", color_img, pixel_texture_options());

        for tab in [
            DockTab::Agents,
            DockTab::Teams,
            DockTab::Whiteboard,
            DockTab::CeoOutfit,
            DockTab::Inbox,
        ] {
            st.active_tab = tab;
            let raw_input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 760.0))),
                ..Default::default()
            };
            let output = ctx.run(raw_input, |ctx| {
                let vf = ViewportFrame {
                    texture: &tex,
                    logical_size,
                    backdrop,
                };
                let (_actions, vp) = draw_desktop_ui(ctx, &mut st, &scene, Some(vf), 50_000);
                assert!(vp.avail_points.0 > 100.0 && vp.avail_points.1 > 100.0);
            });
            assert!(!output.shapes.is_empty());
        }

        // Exercise standalone components directly in headless egui.
        let mut comp_query = String::from("hello");
        let mut comp_tab = 0usize;
        let comp_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 400.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    section_header(ui, "Section", Some("Subtitle"));
                    status_pill(ui, "WORKING", theme::STATUS_WORKING);
                    badge(ui, "TAG", theme::BG_ELEVATED, theme::ACCENT_PRIMARY);
                    metric_tile(ui, "Agents", "3", theme::ACCENT_PRIMARY);
                    tab_strip(ui, &mut comp_tab, &[(0, "One".into()), (1, "Two".into())]);
                    search_bar(ui, &mut comp_query, "Search…");
                    card_frame(ui, Some("Card"), |ui| {
                        empty_state(ui, "Empty", "Nothing here");
                        let _ = action_button(ui, "Go", theme::STATUS_WORKING);
                    });
                });
            },
        );
        assert!(!comp_out.shapes.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn draw_desktop_ui_renders_stress_fixtures_and_light_mode_without_panics() {
        let ctx = egui::Context::default();
        configure_visuals(&ctx);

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

        for ui_theme in [UiTheme::Linear, UiTheme::Latte] {
            theme::apply_ui_theme(&ctx, ui_theme);
            for mode in [
                DemoFixtureMode::Empty,
                DemoFixtureMode::Single,
                DemoFixtureMode::WorstCase,
            ] {
                let scene = crate::stress::build_fixture_scene(mode, 1_000_000);
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 720.0))),
                        ..Default::default()
                    },
                    |c| {
                        let _ = draw_desktop_ui(c, &mut state, &scene, None, 1_000_000);
                    },
                );
                assert!(!out.shapes.is_empty(), "empty render for {ui_theme:?}/{mode:?}");
            }
        }
    }

    #[test]
    fn activity_panel_renders_reports_security_and_alerts_across_filters() {
        let ctx = egui::Context::default();
        configure_visuals(&ctx);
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
        let scene = crate::stress::build_fixture_scene(DemoFixtureMode::WorstCase, 1_000_000);
        for filter in [
            ActivityFilter::All,
            ActivityFilter::Reports,
            ActivityFilter::Security,
            ActivityFilter::Alerts,
        ] {
            state.activity_filter = filter;
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 800.0))),
                    ..Default::default()
                },
                |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        crate::panels::ActivityPanel::draw(ui, &mut state, &scene, 1_000_000);
                    });
                },
            );
            assert!(!out.shapes.is_empty());
        }
    }
}
