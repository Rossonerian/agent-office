//! Workstream A. `office install-hooks [--claude] [--antigravity] [--uninstall] [--permission]`,
//! `office import ...`, `office desktop [--demo]`, `office doctor`.
//!
//! Paths are overridable for testing: `OFFICE_CLAUDE_SETTINGS`, `OFFICE_GEMINI_PLUGINS`, and
//! `OFFICE_OPENCODE_PLUGINS` (default ~/.config/opencode/plugins).
use office_core::{
    assets,
    config::Config,
    paths,
    term::{TermCaps, TermEnv},
    whiteboard,
};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Claude Code events we hook (PermissionRequest is added separately, only when enabled).
pub const CLAUDE_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Notification",
    "Stop",
    "SubagentStart",
    "SubagentStop",
    "SessionEnd",
    "StopFailure",
];
const AG_EVENTS: &[&str] = &["SessionStart", "PreInvocation", "PostInvocation", "PreToolUse", "PostToolUse", "Stop"];
const AG_PLUGIN: &str = "agent-office";
/// Every command we install contains this marker; uninstall removes exactly those.
const MARKER: &str = "OFFICE_SOURCE=";

pub fn claude_settings_path() -> PathBuf {
    std::env::var("OFFICE_CLAUDE_SETTINGS")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::claude_dir().join("settings.json"))
}

pub fn gemini_plugins_dir() -> PathBuf {
    std::env::var("OFFICE_GEMINI_PLUGINS")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".gemini/config/plugins"))
}

pub fn opencode_plugins_dir() -> PathBuf {
    std::env::var("OFFICE_OPENCODE_PLUGINS")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".config/opencode/plugins"))
}

/// office-hook binary name for the current platform.
fn hook_bin_name() -> &'static str {
    if cfg!(windows) {
        "office-hook.exe"
    } else {
        "office-hook"
    }
}

fn find_sibling_binary(exe: &Path, bin_name: &str) -> Option<PathBuf> {
    let cand = std::fs::canonicalize(exe).ok()?.parent()?.join(bin_name);
    let meta = std::fs::symlink_metadata(&cand).ok()?;
    if paths::is_regular_non_link(&meta) {
        Some(cand)
    } else {
        None
    }
}

/// Resolve `office-hook` strictly beside the canonical running `office` executable.
/// Never falls back to `~/.cargo/bin`, `PATH`, or CWD, and refuses symlinks / non-regular files.
/// The path is saved in hook configs, so a Homebrew keg path becomes its stable `bin` link.
fn find_office_hook_next_to(exe: &Path) -> Option<PathBuf> {
    let hook = find_sibling_binary(exe, hook_bin_name())?;
    Some(stable_homebrew_link(&hook).unwrap_or(hook))
}

/// `<prefix>/Cellar/<formula>/<version>/bin/<name>` is deleted on upgrade; return
/// `<prefix>/bin/<name>` instead, but only when it resolves to that same file.
fn stable_homebrew_link(keg_bin: &Path) -> Option<PathBuf> {
    let cellar = keg_bin.ancestors().nth(4)?;
    if cellar.file_name()? != "Cellar" {
        return None;
    }
    let link = cellar.parent()?.join("bin").join(keg_bin.file_name()?);
    (std::fs::canonicalize(&link).ok()? == keg_bin).then_some(link)
}

/// Resolve `office-hook` strictly beside the canonical running `office` executable.
pub fn find_office_hook() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    find_office_hook_next_to(&exe)
}

/// office-desktop binary name for the current platform.
fn desktop_bin_name() -> &'static str {
    if cfg!(windows) {
        "office-desktop.exe"
    } else {
        "office-desktop"
    }
}

/// SEC-7: resolve `office-desktop` exclusively from the canonical parent directory of `exe`.
/// Never falls back to `PATH` or CWD, and refuses symlinks / non-regular files.
fn find_office_desktop_next_to(exe: &Path) -> Option<PathBuf> {
    find_sibling_binary(exe, desktop_bin_name())
}

/// Resolve `office-desktop` strictly beside the canonical running `office` executable (SEC-7).
pub fn find_office_desktop() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    find_office_desktop_next_to(&exe)
}

pub fn launch_desktop(demo: bool, reduced_motion: bool) -> anyhow::Result<()> {
    let bin = find_office_desktop().ok_or_else(|| {
        anyhow::anyhow!(
            "office-desktop not installed next to office (install `office-desktop` alongside `office`)"
        )
    })?;
    let mut cmd = std::process::Command::new(&bin);
    if demo {
        cmd.arg("--demo");
    }
    if reduced_motion {
        cmd.arg("--reduced-motion");
    }
    let status = cmd
        .status()
        .map_err(|e| anyhow::anyhow!("failed to launch {}: {e}", bin.display()))?;
    if !status.success() {
        match status.code() {
            Some(code) => anyhow::bail!("office-desktop exited with status {code}"),
            None => anyhow::bail!("office-desktop terminated by signal"),
        }
    }
    Ok(())
}

const IMPORT_USAGE: &str = "\
usage:
  office import theme <dir> <name>
  office import sprite <theme> <sprite> <png>
  office import ceo-outfit <png-or-dir> <name> [--mode torso|full]
  office import sound <test|needs-you|inbox|error> <wav>";

#[derive(Debug, PartialEq, Eq)]
enum ImportCmd<'a> {
    Theme { dir: &'a str, name: &'a str },
    Sprite { theme: &'a str, sprite: &'a str, png: &'a str },
    CeoOutfit { src: &'a str, name: &'a str, mode: Option<&'a str> },
    Sound { slot: &'a str, wav: &'a str },
}

fn parse_import_args(args: &[String]) -> anyhow::Result<ImportCmd<'_>> {
    let Some((sub, rest)) = args.split_first() else {
        anyhow::bail!("missing import subcommand\n{IMPORT_USAGE}");
    };
    match sub.as_str() {
        "theme" => {
            if rest.len() != 2 {
                anyhow::bail!("usage: office import theme <dir> <name>");
            }
            Ok(ImportCmd::Theme { dir: &rest[0], name: &rest[1] })
        }
        "sprite" => {
            if rest.len() != 3 {
                anyhow::bail!("usage: office import sprite <theme> <sprite> <png>");
            }
            Ok(ImportCmd::Sprite { theme: &rest[0], sprite: &rest[1], png: &rest[2] })
        }
        "ceo-outfit" => {
            let mut positional: Vec<&str> = Vec::new();
            let mut mode: Option<&str> = None;
            let mut i = 0;
            while i < rest.len() {
                let arg = rest[i].as_str();
                if arg == "--mode" {
                    let Some(val) = rest.get(i + 1) else {
                        anyhow::bail!(
                            "--mode requires a value (torso or full)\nusage: office import ceo-outfit <png-or-dir> <name> [--mode torso|full]"
                        );
                    };
                    if mode.is_some() {
                        anyhow::bail!("--mode specified more than once");
                    }
                    mode = Some(val.as_str());
                    i += 2;
                } else if let Some(val) = arg.strip_prefix("--mode=") {
                    if mode.is_some() {
                        anyhow::bail!("--mode specified more than once");
                    }
                    mode = Some(val);
                    i += 1;
                } else if arg.starts_with('-') {
                    anyhow::bail!(
                        "unknown option {arg:?}\nusage: office import ceo-outfit <png-or-dir> <name> [--mode torso|full]"
                    );
                } else {
                    positional.push(arg);
                    i += 1;
                }
            }
            if positional.len() != 2 {
                anyhow::bail!("usage: office import ceo-outfit <png-or-dir> <name> [--mode torso|full]");
            }
            if let Some(m) = mode {
                if m != "torso" && m != "full" {
                    anyhow::bail!("invalid outfit mode {m:?}: expected \"torso\" or \"full\"");
                }
            }
            Ok(ImportCmd::CeoOutfit { src: positional[0], name: positional[1], mode })
        }
        "sound" => {
            if rest.len() != 2 {
                anyhow::bail!("usage: office import sound <test|needs-you|inbox|error> <wav>");
            }
            Ok(ImportCmd::Sound { slot: &rest[0], wav: &rest[1] })
        }
        other => anyhow::bail!("unknown import subcommand {other:?}\n{IMPORT_USAGE}"),
    }
}

pub fn import_asset(args: &[String]) -> anyhow::Result<()> {
    match parse_import_args(args)? {
        ImportCmd::Theme { dir, name } => {
            let dest = assets::import_theme_pack(Path::new(dir), name).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("imported theme {name} -> {}", dest.display());
        }
        ImportCmd::Sprite { theme, sprite, png } => {
            let dest = assets::import_sprite_override(theme, sprite, Path::new(png)).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("imported sprite {theme}/{sprite} -> {}", dest.display());
        }
        ImportCmd::CeoOutfit { src, name, mode } => {
            let dest = assets::import_ceo_outfit(Path::new(src), name, mode).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("imported ceo-outfit {name} -> {}", dest.display());
        }
        ImportCmd::Sound { slot, wav } => {
            let dest = assets::import_sound(slot, Path::new(wav)).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("imported sound {slot} -> {}", dest.display());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn strip_windows_verbatim_str(s: &str) -> std::borrow::Cow<'_, str> {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\").or_else(|| s.strip_prefix(r"\\?\unc\")) {
        if !rest.is_empty() {
            return std::borrow::Cow::Owned(format!(r"\\{rest}"));
        }
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        let b = rest.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
            return std::borrow::Cow::Borrowed(rest);
        }
    }
    std::borrow::Cow::Borrowed(s)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn format_windows_hook_command(source: &str, hook: &str, extra: &str) -> anyhow::Result<String> {
    if source.is_empty()
        || !source
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        anyhow::bail!("invalid hook source {source:?}");
    }
    let stripped = strip_windows_verbatim_str(hook);
    if stripped.is_empty() {
        anyhow::bail!("empty hook path");
    }
    if stripped.starts_with(r"\\") {
        anyhow::bail!(
            "refusing UNC hook path {stripped:?}: office-hook must be installed on a local drive"
        );
    }
    let has_unsafe = |s: &str| {
        s.chars()
            .any(|c| matches!(c, '"' | '%' | '!' | '$' | '`') || c.is_control())
    };
    if has_unsafe(&stripped) || has_unsafe(extra) {
        anyhow::bail!("refusing unsafe characters in Windows hook command");
    }
    Ok(format!("\"{stripped}\" --source {source}{extra}"))
}

fn hook_command(source: &str, hook: &Path, extra: &str) -> anyhow::Result<String> {
    #[cfg(unix)]
    {
        Ok(format!("OFFICE_SOURCE={source} {}{extra}", sh_quote(&hook.to_string_lossy())))
    }
    #[cfg(windows)]
    {
        format_windows_hook_command(source, &hook.to_string_lossy(), extra)
    }
}

fn is_ours(cmd: &str) -> bool {
    (cmd.contains(MARKER) || cmd.contains("--source ")) && cmd.contains("office-hook")
}

fn persist_permission_timeout(timeout_s: u64) -> anyhow::Result<()> {
    let cf = paths::config_file();
    let mut cfg = Config::load();
    if cfg.permission_timeout_s == 0 {
        cfg.permission_timeout_s = timeout_s;
        let text = toml::to_string_pretty(&cfg)?;
        paths::atomic_write(&cf, text.as_bytes())?;
    }
    Ok(())
}

pub fn install_hooks(
    claude: bool,
    antigravity: bool,
    opencode: bool,
    uninstall: bool,
    permission: bool,
) -> anyhow::Result<()> {
    let mut cfg = Config::load();
    if permission && !uninstall && cfg.permission_timeout_s == 0 {
        cfg.permission_timeout_s = 60;
        let _ = persist_permission_timeout(60);
    }
    let enable_perm = permission || cfg.permission_timeout_s > 0;
    let hook = if uninstall {
        None
    } else {
        Some(find_office_hook().ok_or_else(|| {
            anyhow::anyhow!("office-hook not found next to this binary (install `office-hook` alongside `office`)")
        })?)
    };
    if claude {
        let path = claude_settings_path();
        let perm = enable_perm && cfg.permission_timeout_s > 0;
        let changed = update_claude_settings(&path, hook.as_deref(), perm, cfg.permission_timeout_s, cfg.question_timeout_s)?;
        println!("claude: {} {}", if changed { "updated" } else { "unchanged" }, path.display());
    }
    if antigravity {
        let dir = gemini_plugins_dir().join(AG_PLUGIN);
        match &hook {
            None => {
                if remove_antigravity_plugin(&dir)? {
                    println!("antigravity: removed {}", dir.display());
                } else {
                    println!("antigravity: nothing to remove");
                }
            }
            Some(h) => {
                write_antigravity_plugin(&dir, h)?;
                println!("antigravity: wrote {}", dir.display());
            }
        }
    }
    if opencode {
        let dir = opencode_plugins_dir();
        let changed = match &hook {
            Some(h) => write_opencode_plugin(&dir, h)?,
            None => remove_opencode_plugin(&dir)?,
        };
        println!("opencode: {} {}", if changed { if uninstall { "removed" } else { "installed" } } else { "unchanged" }, dir.display());
    }
    Ok(())
}

#[derive(Debug)]
struct SetupOutcome {
    claude: Result<String, String>,
    antigravity: Result<String, String>,
    opencode: Result<String, String>,
}

impl SetupOutcome {
    fn has_err(&self) -> bool {
        self.claude.is_err() || self.antigravity.is_err() || self.opencode.is_err()
    }
}

fn apply_setup_hooks(hook: &Path, permission: bool, cfg: &mut Config) -> SetupOutcome {
    if permission && cfg.permission_timeout_s == 0 {
        cfg.permission_timeout_s = 60;
        if let Err(e) = persist_permission_timeout(60) {
            eprintln!("office setup: warning: could not persist permission_timeout_s: {e}");
        }
    }
    apply_setup_hooks_in(
        hook,
        permission,
        cfg,
        &claude_settings_path(),
        &gemini_plugins_dir(),
        &opencode_plugins_dir(),
    )
}

fn apply_setup_hooks_in(
    hook: &Path,
    permission: bool,
    cfg: &Config,
    claude_path: &Path,
    gemini_dir: &Path,
    op_dir: &Path,
) -> SetupOutcome {
    let perm = (permission || cfg.permission_timeout_s > 0) && cfg.permission_timeout_s > 0;

    let claude = match update_claude_settings(
        claude_path,
        Some(hook),
        perm,
        cfg.permission_timeout_s,
        cfg.question_timeout_s,
    ) {
        Ok(changed) => Ok(format!(
            "{} {}",
            if changed { "updated" } else { "unchanged" },
            claude_path.display()
        )),
        Err(e) => Err(format!("{}: {e}", claude_path.display())),
    };

    let ag_dir = gemini_dir.join(AG_PLUGIN);
    let antigravity = match write_antigravity_plugin(&ag_dir, hook) {
        Ok(()) => Ok(format!("wrote {}", ag_dir.display())),
        Err(e) => Err(format!("{}: {e}", ag_dir.display())),
    };

    let opencode = match write_opencode_plugin(op_dir, hook) {
        Ok(changed) => Ok(format!(
            "{} {}",
            if changed { "installed" } else { "unchanged" },
            op_dir.display()
        )),
        Err(e) => Err(format!("{}: {e}", op_dir.display())),
    };

    SetupOutcome {
        claude,
        antigravity,
        opencode,
    }
}

fn prompt_yes_no(prompt: &str) -> bool {
    use std::io::Write;
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn resolve_codex_dir(cfg: &Config, env_override: Option<&std::ffi::OsStr>, home: Option<&Path>) -> PathBuf {
    env_override
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| cfg.codex.sessions_dir.as_deref().filter(|s| !s.is_empty()).map(PathBuf::from))
        .unwrap_or_else(|| home.map(Path::to_path_buf).unwrap_or_default().join(".codex/sessions"))
}

fn resolve_ollama_endpoint(cfg: &Config, env_override: Option<&str>) -> (String, u16) {
    let env_url = env_override.map(str::trim).filter(|s| !s.is_empty());
    let cfg_url = Some(cfg.ollama.url.trim()).filter(|s| !s.is_empty());
    parse_ollama_endpoint(env_url.or(cfg_url))
}

fn report_readiness(cfg: &Config) {
    let codex_dir = resolve_codex_dir(
        cfg,
        std::env::var_os("OFFICE_CODEX_SESSIONS").as_deref(),
        dirs::home_dir().as_deref(),
    );
    println!(
        "   codex        {} [{}]",
        codex_dir.display(),
        if codex_dir.is_dir() { "present" } else { "absent" }
    );
    let (oh, op) = resolve_ollama_endpoint(cfg, std::env::var("OLLAMA_HOST").ok().as_deref());
    println!(
        "   ollama       {oh}:{op} [{}]",
        if ollama_reachable(&oh, op) { "reachable" } else { "not running" }
    );
    let rdir = crate::sources::rosso::rosso_dir();
    println!(
        "   rosso        {} [{}]",
        rdir.display(),
        if rdir.is_dir() { "present" } else { "absent" }
    );
    let route = Path::new(&cfg.agy_route);
    println!(
        "   agy-route    {} [{}]",
        route.display(),
        if route.exists() { "present" } else { "not found" }
    );
}

pub fn setup(yes: bool, permission: bool) -> anyhow::Result<()> {
    use std::io::IsTerminal;

    let hook = find_office_hook().ok_or_else(|| {
        anyhow::anyhow!("office-hook not found next to this binary (install `office-hook` alongside `office`)")
    })?;
    let mut cfg = Config::load();
    let is_tty = std::io::stdin().is_terminal();

    println!("ROSSO office setup");
    println!("   office-hook  {}", hook.display());
    println!("   config       {}", paths::config_file().display());
    println!("   claude       {}", claude_settings_path().display());
    println!("   antigravity  {}", gemini_plugins_dir().join(AG_PLUGIN).display());
    println!("   opencode     {}", opencode_plugins_dir().display());
    if permission {
        println!("WARNING: --permission enables remote tool-permission approval (permission_timeout_s = 60).");
    }

    if !yes && !is_tty {
        println!("non-interactive stdin (dry-run): no changes written. Re-run with `office setup --yes` to apply.");
        report_readiness(&cfg);
        return Ok(());
    }

    let mut enable_permission = permission;
    if !yes {
        if !prompt_yes_no("Proceed with hook setup? [y/N]: ") {
            println!("setup cancelled.");
            return Ok(());
        }
        if enable_permission && !prompt_yes_no("Confirm enabling remote tool-permission approval? [y/N]: ") {
            enable_permission = false;
            println!("skipping --permission (PermissionRequest hook not enabled).");
        }
    }

    let outcome = apply_setup_hooks(&hook, enable_permission, &mut cfg);
    for (name, res) in [
        ("claude", &outcome.claude),
        ("antigravity", &outcome.antigravity),
        ("opencode", &outcome.opencode),
    ] {
        match res {
            Ok(msg) => println!("ok {name:<12} {msg}"),
            Err(err) => eprintln!("-- {name:<12} ERROR: {err}"),
        }
    }
    report_readiness(&cfg);

    if outcome.has_err() {
        anyhow::bail!("one or more integrations failed during setup");
    }
    Ok(())
}

const OPENCODE_PLUGIN_MARKER: &str = "AGENT_OFFICE_MANAGED_PLUGIN v1";
const OPENCODE_PROTOCOL_MARKER: &str = "AGENT_OFFICE_MANAGED_PROTOCOL v1";

fn managed_file(path: &Path, marker: &str) -> anyhow::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        Ok(meta) if !paths::is_regular_non_link(&meta) => {
            anyhow::bail!("refusing non-regular OpenCode plugin path {}", path.display())
        }
        Ok(_) => {
            let content = std::fs::read_to_string(path)?;
            if !content.contains(marker) {
                anyhow::bail!("refusing to replace unowned OpenCode plugin file {}", path.display());
            }
            Ok(true)
        }
    }
}

fn write_private_atomic(path: &Path, contents: &str) -> anyhow::Result<()> {
    paths::atomic_write(path, contents.as_bytes()).map_err(Into::into)
}

/// Install a global, metadata-only OpenCode plugin. Existing unowned files are never overwritten.
pub fn write_opencode_plugin(dir: &Path, hook: &Path) -> anyhow::Result<bool> {
    let directory_exists = match std::fs::symlink_metadata(dir) {
        Ok(meta) if paths::is_reparse_or_symlink(&meta) || !meta.file_type().is_dir() => {
            anyhow::bail!("refusing non-directory or symlink OpenCode plugin directory {}", dir.display())
        }
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.into()),
    };
    let main = dir.join("agent-office.ts");
    let protocol = dir.join("agent-office-protocol.mjs");
    let main_owned = managed_file(&main, OPENCODE_PLUGIN_MARKER)?;
    let protocol_owned = managed_file(&protocol, OPENCODE_PROTOCOL_MARKER)?;
    let (main_source, protocol_source) = render_opencode_plugin(hook)?;
    if !directory_exists {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    let main_changed = !main_owned || std::fs::read_to_string(&main)? != main_source;
    let protocol_changed = !protocol_owned || std::fs::read_to_string(&protocol)? != protocol_source;
    if main_changed { write_private_atomic(&main, &main_source)?; }
    if protocol_changed { write_private_atomic(&protocol, protocol_source)?; }
    Ok(main_changed || protocol_changed)
}

/// Remove only the two regular files carrying our ownership markers.
pub fn remove_opencode_plugin(dir: &Path) -> anyhow::Result<bool> {
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
        Ok(meta) if paths::is_reparse_or_symlink(&meta) || !meta.file_type().is_dir() => {
            anyhow::bail!("refusing non-directory or symlink OpenCode plugin directory {}", dir.display())
        }
        Ok(_) => {}
    }
    let main = dir.join("agent-office.ts");
    let protocol = dir.join("agent-office-protocol.mjs");
    let main_owned = managed_file(&main, OPENCODE_PLUGIN_MARKER)?;
    let protocol_owned = managed_file(&protocol, OPENCODE_PROTOCOL_MARKER)?;
    if main_owned { std::fs::remove_file(main)?; }
    if protocol_owned { std::fs::remove_file(protocol)?; }
    Ok(main_owned || protocol_owned)
}

fn hook_entry(cmd: String, timeout: u64) -> Value {
    json!({ "hooks": [ { "type": "command", "command": cmd, "timeout": timeout } ] })
}

/// Merge (or with `hook == None`, remove) our entries in a Claude settings.json. Returns true if written.
/// Idempotent: our old entries are removed first, then re-added; other hooks are untouched.
pub fn update_claude_settings(
    path: &Path,
    hook: Option<&Path>,
    permission: bool,
    permission_timeout_s: u64,
    question_timeout_s: u64,
) -> anyhow::Result<bool> {
    let original = match std::fs::read_to_string(path) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => anyhow::bail!("cannot read {}: {e}", path.display()),
    };
    let mut root: Value = match &original {
        Some(s) if !s.trim().is_empty() => serde_json::from_str(s).map_err(|e| anyhow::anyhow!("{}: invalid JSON: {e}", path.display()))?,
        _ => json!({}),
    };
    let obj = root.as_object_mut().ok_or_else(|| anyhow::anyhow!("{}: not a JSON object", path.display()))?;
    let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().ok_or_else(|| anyhow::anyhow!("settings.hooks is not an object"))?;

    strip_ours(hooks);
    if let Some(h) = hook {
        let base = hook_command("claude", h, "")?;
        for ev in CLAUDE_EVENTS {
            // PreToolUse may block on an AskUserQuestion answer for up to question_timeout_s.
            let timeout = if *ev == "PreToolUse" && question_timeout_s > 0 { question_timeout_s + 5 } else { 5 };
            push_group(hooks, ev, hook_entry(base.clone(), timeout));
        }
        if permission {
            push_group(
                hooks,
                "PermissionRequest",
                hook_entry(hook_command("claude", h, " --permission")?, permission_timeout_s + 5),
            );
        }
    }
    if hooks.is_empty() {
        obj.remove("hooks");
    }
    let text = serde_json::to_string_pretty(&root)? + "\n";
    if original.as_deref() == Some(text.as_str()) {
        return Ok(false);
    }
    if std::fs::symlink_metadata(path).is_ok_and(|m| paths::is_reparse_or_symlink(&m)) {
        anyhow::bail!("refusing to write through symlink: {}", path.display());
    }
    let orig_perms = std::fs::metadata(path).ok().map(|m| m.permissions());
    if let Some(orig) = &original {
        let prefix = format!("{}.bak-office-", path.file_name().and_then(|s| s.to_str()).unwrap_or("settings.json"));
        let bak = path.with_file_name(format!("{prefix}{}", paths::now_ms() / 1000));
        write_backup(&bak, orig, orig_perms.as_ref())?;
        prune_backups(path, &prefix);
    }
    paths::atomic_write(path, text.as_bytes())?;
    if let Some(perms) = orig_perms {
        let _ = std::fs::set_permissions(path, perms);
    }
    Ok(true)
}

/// Write the backup copy, carrying over the original file's permissions (Unix).
fn write_backup(bak: &Path, contents: &str, perms: Option<&std::fs::Permissions>) -> anyhow::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        opts.mode(perms.map_or(0o600, |p| p.mode() & 0o777));
    }
    let mut f = opts.open(bak)?;
    f.write_all(contents.as_bytes())?;
    drop(f);
    if let Some(p) = perms {
        let _ = std::fs::set_permissions(bak, p.clone());
    }
    Ok(())
}

/// Keep at most two `<prefix><unix-seconds>` backups: the oldest (pristine) and the newest.
fn prune_backups(path: &Path, prefix: &str) {
    let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()).or(Some(Path::new("."))) else { return };
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut baks: Vec<(u64, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let ts = name.strip_prefix(prefix)?.parse::<u64>().ok()?;
            Some((ts, e.path()))
        })
        .collect();
    baks.sort();
    if baks.len() > 2 {
        for (_, p) in &baks[1..baks.len() - 1] {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn push_group(hooks: &mut Map<String, Value>, ev: &str, group: Value) {
    let arr = hooks.entry(ev.to_string()).or_insert_with(|| json!([]));
    if !arr.is_array() {
        *arr = json!([]);
    }
    arr.as_array_mut().expect("array").push(group);
}

/// Remove every hook command of ours; drop groups/events that become empty.
fn strip_ours(hooks: &mut Map<String, Value>) {
    let mut empty_events = Vec::new();
    for (ev, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else { continue };
        groups.retain_mut(|g| {
            let Some(inner) = g.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
            let before = inner.len();
            inner.retain(|h| !h.get("command").and_then(Value::as_str).map(is_ours).unwrap_or(false));
            !(inner.is_empty() && before > 0)
        });
        if groups.is_empty() {
            empty_events.push(ev.clone());
        }
    }
    for ev in empty_events {
        hooks.remove(&ev);
    }
}

/// ~/.gemini/config/plugins/agent-office/{plugin.json,hooks.json}, same shape as other plugins (e.g. pixtuoid).
pub fn write_antigravity_plugin(dir: &Path, hook: &Path) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if paths::is_reparse_or_symlink(&meta) || !meta.file_type().is_dir() => {
            anyhow::bail!("refusing non-directory or symlink Antigravity plugin directory {}", dir.display())
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    std::fs::create_dir_all(dir)?;
    let plugin = json!({ "name": AG_PLUGIN, "description": "Sends Antigravity CLI's session events to agent-office" });
    let mut events = Map::new();
    for ev in AG_EVENTS {
        let cmd = json!({
            "type": "command",
            "command": hook_command("antigravity", hook, &format!(" --hook-event {ev}"))?
        });
        let v = if ev.ends_with("ToolUse") { json!([{ "matcher": "*", "hooks": [cmd] }]) } else { json!([cmd]) };
        events.insert(ev.to_string(), v);
    }
    let hooks = json!({ AG_PLUGIN: Value::Object(events) });
    // atomic_write is private (0600), temp+rename, and refuses a symlinked destination.
    paths::atomic_write(&dir.join("plugin.json"), (serde_json::to_string_pretty(&plugin)? + "\n").as_bytes())?;
    paths::atomic_write(&dir.join("hooks.json"), (serde_json::to_string_pretty(&hooks)? + "\n").as_bytes())?;
    Ok(())
}

/// Remove only the two regular files we write, then the directory if that leaves it empty.
/// A symlinked or non-directory plugin path is refused; symlinked files are left alone.
pub fn remove_antigravity_plugin(dir: &Path) -> anyhow::Result<bool> {
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
        Ok(meta) if paths::is_reparse_or_symlink(&meta) || !meta.file_type().is_dir() => {
            anyhow::bail!("refusing non-directory or symlink Antigravity plugin directory {}", dir.display())
        }
        Ok(_) => {}
    }
    let mut removed = false;
    for name in ["plugin.json", "hooks.json"] {
        let f = dir.join(name);
        if std::fs::symlink_metadata(&f).is_ok_and(|m| paths::is_regular_non_link(&m)) {
            std::fs::remove_file(&f)?;
            removed = true;
        }
    }
    // Fails (and is ignored) when the user keeps other files in the directory.
    let _ = std::fs::remove_dir(dir);
    Ok(removed)
}

/// Executable token of one of our hook commands, shell-unquoted (`'..'`, `"..."`, `'\''` joins),
/// skipping leading `VAR=value` assignments. Handles `OFFICE_SOURCE=x '/p/office-hook' --flag`
/// and Windows `"C:\\p\\office-hook.exe" --source x`.
fn extract_hook_bin(cmd: &str) -> Option<String> {
    let mut rest = cmd.trim_start();
    loop {
        let (tok, after, raw_assign) = next_shell_token(rest)?;
        if raw_assign {
            rest = after.trim_start();
            continue;
        }
        return if tok.is_empty() { None } else { Some(tok) };
    }
}

/// (unquoted token, remainder, token starts with an unquoted `IDENT=`).
fn next_shell_token(s: &str) -> Option<(String, &str, bool)> {
    let s = s.trim_start();
    if s.is_empty() {
        return None;
    }
    let ident_len = s.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').count();
    let assign = ident_len > 0
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s[ident_len..].starts_with('=');
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut end = s.len();
    let mut it = s.char_indices();
    while let Some((i, c)) = it.next() {
        match quote {
            None if c == '\\' && !cfg!(windows) => {
                if let Some((_, n)) = it.next() {
                    out.push(n);
                }
            }
            Some(q) if c == q => quote = None,
            Some(_) => out.push(c),
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c.is_whitespace() => {
                end = i;
                break;
            }
            None => out.push(c),
        }
    }
    Some((out, &s[end..], assign))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

#[derive(Default)]
struct OursReport {
    n: usize,
    events: Vec<String>,
    missing_bins: Vec<String>,
    /// Hook binaries that exist but are not `expected` (another install).
    other_bins: Vec<String>,
    bins: Vec<String>,
}

fn count_ours(settings: &Value, expected: Option<&Path>) -> OursReport {
    let mut r = OursReport::default();
    if let Some(h) = settings.get("hooks").and_then(Value::as_object) {
        for (ev, groups) in h {
            let mut c = 0;
            for cmd in groups
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g.get("hooks").and_then(Value::as_array).into_iter().flatten())
                .filter_map(|x| x.get("command").and_then(Value::as_str))
                .filter(|cmd| is_ours(cmd))
            {
                c += 1;
                if let Some(bin) = extract_hook_bin(cmd) {
                    if !r.bins.contains(&bin) {
                        r.bins.push(bin.clone());
                        if !Path::new(&bin).is_file() {
                            r.missing_bins.push(bin);
                        } else if expected.is_some_and(|e| !same_path(Path::new(&bin), e)) {
                            r.other_bins.push(bin);
                        }
                    }
                }
            }
            if c > 0 {
                r.n += c;
                r.events.push(ev.clone());
            }
        }
    }
    r
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

/// Every `bin` found on PATH, in PATH order (duplicates of the same file kept).
fn find_all_in_path(bin: &str) -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).map(|d| d.join(bin)).filter(|c| c.is_file()).collect())
        .unwrap_or_default()
}

fn distinct_installs(list: &[PathBuf]) -> usize {
    let mut seen: Vec<PathBuf> = Vec::new();
    for p in list {
        let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        if !seen.contains(&c) {
            seen.push(c);
        }
    }
    seen.len()
}

/// Run `<hook> --version` with stdin closed, killed after 1 s. Old hooks lack the flag and would
/// read stdin, so stdin is null and the IPC endpoint points nowhere (no stray event reaches the office).
fn probe_hook_version(hook: &Path) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;

    let nowhere = std::env::temp_dir().join(format!("office-doctor-probe-{}", std::process::id()));
    let mut cmd = Command::new(hook);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("OFFICE_SOCKET", nowhere.join("s"))
        .env("OFFICE_RUNTIME_DIR", &nowhere);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.spawn().ok()?;

    let mut stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let reader_spawned = std::thread::Builder::new()
        .name("probe-hook-version".into())
        .spawn(move || {
            let mut retained = Vec::new();
            let mut buf = [0u8; 256];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let avail = 256usize.saturating_sub(retained.len());
                        if avail > 0 {
                            retained.extend_from_slice(&buf[..n.min(avail)]);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = tx.send(retained);
        });
    if reader_spawned.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }

    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    let Ok(bytes) = rx.recv_timeout(remaining) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let out = String::from_utf8_lossy(&bytes);
    out.trim().strip_prefix("office-hook ").map(|v| v.trim().to_string())
}

/// Print one audit line for a hook path embedded in an integration config.
fn audit_embedded_hook(label: &str, bin: &str, active: Option<&Path>) {
    let mut notes: Vec<String> = Vec::new();
    let p = Path::new(bin);
    if !p.is_file() {
        notes.push("missing".into());
    } else {
        if let Some(a) = active {
            if !same_path(p, a) {
                notes.push(format!("differs from active hook {}", a.display()));
            }
        }
        match probe_hook_version(p) {
            Some(v) if v == env!("CARGO_PKG_VERSION") => {}
            Some(v) => notes.push(format!("version {v} != office {}", env!("CARGO_PKG_VERSION"))),
            None => notes.push("no --version answer (old install?)".into()),
        }
    }
    let flag = if notes.is_empty() { "ok " } else { "-- " };
    println!("{flag}hook in {label:<12} {bin}{}", if notes.is_empty() { String::new() } else { format!(" [{}]", notes.join("; ")) });
}

/// `OFFICE_HOOK` path from the rendered OpenCode plugin on disk.
fn opencode_embedded_hook(main_src: &str) -> Option<String> {
    let rest = main_src.lines().find_map(|l| l.strip_prefix("const OFFICE_HOOK = "))?;
    serde_json::from_str::<String>(rest.trim()).ok()
}

#[derive(Default, Debug, PartialEq, Eq)]
struct AgHooksReport {
    present: usize,
    missing: Vec<&'static str>,
    bins: Vec<String>,
    missing_bins: Vec<String>,
    other_bins: Vec<String>,
}

/// Audit an Antigravity `hooks.json` against `AG_EVENTS`, verifying our commands and binaries.
fn audit_antigravity_hooks(v: &Value, expected: Option<&Path>) -> AgHooksReport {
    fn collect_our_commands<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::Object(m) => {
                if let Some(c) = m.get("command").and_then(Value::as_str) {
                    if is_ours(c) {
                        out.push(c);
                    }
                }
                for val in m.values() {
                    collect_our_commands(val, out);
                }
            }
            Value::Array(a) => {
                for val in a {
                    collect_our_commands(val, out);
                }
            }
            _ => {}
        }
    }

    let mut report = AgHooksReport::default();
    let events = v.get(AG_PLUGIN).and_then(Value::as_object);
    for &ev in AG_EVENTS {
        let mut cmds = Vec::new();
        if let Some(ev_val) = events.and_then(|m| m.get(ev)) {
            collect_our_commands(ev_val, &mut cmds);
        }
        if cmds.is_empty() {
            report.missing.push(ev);
        } else {
            report.present += 1;
            for cmd in cmds {
                if let Some(bin) = extract_hook_bin(cmd) {
                    if !report.bins.contains(&bin) {
                        report.bins.push(bin.clone());
                        if !Path::new(&bin).is_file() {
                            report.missing_bins.push(bin);
                        } else if expected.is_some_and(|e| !same_path(Path::new(&bin), e)) {
                            report.other_bins.push(bin);
                        }
                    }
                }
            }
        }
    }
    report
}

/// Host:port from OLLAMA_HOST-style input (`host`, `host:port`, `http://host:port/..`).
fn parse_ollama_endpoint(raw: Option<&str>) -> (String, u16) {
    let raw = raw.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("http://127.0.0.1:11434");
    let no_scheme = raw.split_once("://").map_or(raw, |(_, r)| r);
    let hostport = no_scheme.split(['/', '?']).next().unwrap_or("");
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(':') || h.starts_with('[') => (h, p.parse::<u16>().unwrap_or(11434)),
        _ => (hostport, 11434),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = if host.is_empty() || host == "0.0.0.0" || host == "::" { "127.0.0.1" } else { host };
    (host.to_string(), port)
}

fn ollama_reachable(host: &str, port: u16) -> bool {
    use std::net::ToSocketAddrs;
    (host, port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut it| it.next())
        .is_some_and(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
}

/// Render the OpenCode plugin pair for `hook`: (main plugin source, protocol source).
pub fn render_opencode_plugin(hook: &Path) -> anyhow::Result<(String, &'static str)> {
    let main_template = include_str!("integrations/opencode.ts");
    let protocol_source = include_str!("integrations/opencode-protocol.mjs");
    let hook_lossy = hook.to_string_lossy();
    let hook_clean = strip_windows_verbatim_str(&hook_lossy);
    let main_source = main_template.replace("__OFFICE_HOOK_JSON__", &serde_json::to_string(hook_clean.as_ref())?);
    if main_source.contains("__OFFICE_HOOK_JSON__") {
        anyhow::bail!("OpenCode plugin template was not fully rendered");
    }
    Ok((main_source, protocol_source))
}

pub fn doctor() -> anyhow::Result<()> {
    doctor_with(&Config::load())
}

pub fn doctor_with(cfg: &Config) -> anyhow::Result<()> {
    let ok = |b: bool| if b { "ok " } else { "-- " };
    println!("ROSSO office doctor");
    let cur_ver = env!("CARGO_PKG_VERSION");
    let exe = std::env::current_exe().ok();
    match &exe {
        Some(e) => println!("ok running      office {cur_ver} ({})", e.display()),
        None => println!("-- running      office {cur_ver} (current_exe unavailable)"),
    }
    let caps = TermCaps::detect(&TermEnv::from_process(), &cfg.terminal);
    println!(
        "   terminal     color={:?}, glyphs={:?}, mux={:?}, protocol={:?}, reduced_motion={}, dumb={}",
        caps.color, caps.glyphs, caps.multiplexer, caps.protocol, caps.reduced_motion, caps.is_dumb
    );
    match std::env::var("OFFICE_CONFIG_DIR") {
        Ok(raw) if !raw.is_empty() => {
            let effective = paths::config_dir();
            match paths::validate_config_dir(Path::new(&raw)) {
                Ok(()) => println!("ok config-dir   {} [OFFICE_CONFIG_DIR accepted]", raw),
                Err(msg) => println!(
                    "-- config-dir   {} [{msg}; fallback {}]",
                    raw,
                    effective.display()
                ),
            }
        }
        _ => println!("   config-dir   {} [default]", paths::config_dir().display()),
    }
    let office_on_path = find_all_in_path(&exe_name("office"));
    let hooks_on_path = find_all_in_path(hook_bin_name());
    for (label, list) in [("office", &office_on_path), ("office-hook", &hooks_on_path)] {
        if list.is_empty() {
            println!("-- PATH         no {label} found on PATH");
            continue;
        }
        println!("   PATH         {label}: {}", list.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" > "));
    }
    if let (Some(first), Some(e)) = (office_on_path.first(), &exe) {
        if !same_path(first, e) {
            println!("-- PATH         first `office` on PATH ({}) is not the running binary ({}): stale or shadowed install", first.display(), e.display());
        }
    }
    for (label, list) in [("office", &office_on_path), ("office-hook", &hooks_on_path)] {
        let n = distinct_installs(list);
        if n > 1 {
            println!("-- PATH         {n} distinct `{label}` installs on PATH: remove the old ones");
        }
    }

    let cf = paths::config_file();
    match std::fs::read_to_string(&cf) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("-- config       {} (defaults)", cf.display()),
        Err(e) => println!("-- config       {} unreadable: {e}", cf.display()),
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(_) => println!("ok config       {}", cf.display()),
            Err(e) => println!("-- config       {} INVALID (defaults are used): {}", cf.display(), e.to_string().replace('\n', " | ")),
        },
    }

    let sock = paths::hook_socket();
    let state = {
        #[cfg(unix)]
        {
            if std::fs::symlink_metadata(&sock).is_err() {
                "absent (office not running)"
            } else if std::os::unix::net::UnixStream::connect(&sock).is_ok() {
                "listening"
            } else {
                "stale (no listener)"
            }
        }
        #[cfg(windows)]
        {
            use std::io::Read;
            match std::fs::symlink_metadata(&sock) {
                Err(_) => "absent (office not running)",
                Ok(meta) if !paths::is_regular_non_link(&meta) => "stale (no listener)",
                Ok(_) => {
                    let mut raw = String::new();
                    let read_ok = std::fs::File::open(&sock)
                        .and_then(|f| f.take(128).read_to_string(&mut raw))
                        .is_ok();
                    if !read_ok {
                        "stale (no listener)"
                    } else {
                        match raw.trim().parse::<std::net::SocketAddr>() {
                            Ok(addr)
                                if addr.ip().is_loopback()
                                    && std::net::TcpStream::connect_timeout(
                                        &addr,
                                        std::time::Duration::from_millis(200),
                                    )
                                    .is_ok() =>
                            {
                                "listening"
                            }
                            _ => "stale (no listener)",
                        }
                    }
                }
            }
        }
    };
    println!("{}socket       {} [{state}]", ok(state == "listening"), sock.display());

    let tdirs = crate::render::theme::search_dirs();
    let themes = crate::render::theme::list(&tdirs);
    let bundled = themes.len().saturating_sub(1);
    println!("{}themes       {bundled} packs ({})", ok(bundled > 0), themes.join(", "));

    let active_hook = find_office_hook();
    match &active_hook {
        Some(h) => println!("ok office-hook  {}", h.display()),
        None => println!("-- office-hook  not found (cargo install --path crates/office-hook)"),
    }
    let mut embedded: Vec<(&str, String)> = Vec::new();

    let op_dir = opencode_plugins_dir();
    let plugin = op_dir.join("agent-office.ts");
    let protocol = op_dir.join("agent-office-protocol.mjs");
    let plugin_ok = managed_file(&plugin, OPENCODE_PLUGIN_MARKER).unwrap_or(false)
        && managed_file(&protocol, OPENCODE_PROTOCOL_MARKER).unwrap_or(false);
    let mut op_outdated = false;
    if plugin_ok {
        let main_disk = std::fs::read_to_string(&plugin).unwrap_or_default();
        let proto_disk = std::fs::read_to_string(&protocol).unwrap_or_default();
        if let Some(b) = opencode_embedded_hook(&main_disk) {
            embedded.push(("opencode", b));
        }
        if let Some(h) = &active_hook {
            if let Ok((main_new, proto_new)) = render_opencode_plugin(h) {
                op_outdated = main_disk != main_new || proto_disk != proto_new;
            }
        }
    }
    println!(
        "{}opencode     metadata plugin {}",
        ok(plugin_ok && !op_outdated),
        if !plugin_ok {
            "not installed or invalid"
        } else if op_outdated {
            "outdated \u{2014} run `office install-hooks --opencode`"
        } else {
            "installed"
        }
    );

    match find_office_desktop() {
        Some(p) => println!("ok office-desktop {}", p.display()),
        None => println!("-- office-desktop not installed next to office"),
    }

    let (audio_ok, audio_backend) = detect_audio_backend();
    let custom_wavs = count_custom_wavs(&paths::sounds_dir());
    println!(
        "{}audio        {audio_backend} [mode {}, {custom_wavs} custom WAV(s), sound {}]",
        ok(audio_ok),
        cfg.sounds.mode,
        if cfg.sound { "on" } else { "off" }
    );

    let outfits = assets::list_outfits();
    let active_outfit = cfg.ceo.outfit.as_deref().unwrap_or("none");
    let outfit_ok = match cfg.ceo.outfit.as_deref() {
        Some(name) => outfits.iter().any(|o| o == name),
        None => true,
    };
    let outfit_list = if outfits.is_empty() {
        String::new()
    } else {
        format!(" ({})", outfits.join(", "))
    };
    println!(
        "{}outfits      {} installed{outfit_list} [active: {active_outfit}, mode: {}]",
        ok(outfit_ok),
        outfits.len(),
        cfg.ceo.outfit_mode
    );

    let wb_path = paths::whiteboard_file();
    match std::fs::symlink_metadata(&wb_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("-- whiteboard   {} [empty/absent]", wb_path.display());
        }
        Err(e) => {
            println!("-- whiteboard   {} [unreadable: {e}]", wb_path.display());
        }
        Ok(meta) if meta.file_type().is_symlink() => {
            println!("-- whiteboard   {} [refusing symlink]", wb_path.display());
        }
        Ok(meta) if meta.len() > whiteboard::MAX_WHITEBOARD_BYTES as u64 => {
            println!("-- whiteboard   {} [exceeds size limit]", wb_path.display());
        }
        Ok(_) => match std::fs::read(&wb_path) {
            Err(e) => println!("-- whiteboard   {} [unreadable: {e}]", wb_path.display()),
            Ok(bytes) => match serde_json::from_slice::<whiteboard::Whiteboard>(&bytes) {
                Err(e) => println!("-- whiteboard   {} [invalid JSON: {e}]", wb_path.display()),
                Ok(wb) => {
                    let (done, total) = wb.counts();
                    if total == 0 {
                        println!("ok whiteboard   {} [empty/absent]", wb_path.display());
                    } else {
                        println!(
                            "ok whiteboard   {} [{done}/{total} items, {}%]",
                            wb_path.display(),
                            wb.completion_pct()
                        );
                    }
                }
            },
        },
    }

    let sp = claude_settings_path();
    match std::fs::read_to_string(&sp) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("-- claude hooks {} missing", sp.display()),
        Err(e) => println!("-- claude hooks {} unreadable: {e}", sp.display()),
        Ok(s) => match serde_json::from_str::<Value>(&s) {
            Err(e) => println!("-- claude hooks {} invalid JSON: {e}", sp.display()),
            Ok(v) => {
                let rep = count_ours(&v, active_hook.as_deref());
                let (n, evs, missing_bins) = (rep.n, rep.events, rep.missing_bins);
                for b in &rep.bins {
                    embedded.push(("claude", b.clone()));
                }
                let missing: Vec<&str> = CLAUDE_EVENTS.iter().copied().filter(|e| !evs.iter().any(|x| x == e)).collect();
                let mut bin_note = String::new();
                if !missing_bins.is_empty() {
                    bin_note.push_str(&format!(", missing hook binary: {}", missing_bins.join(", ")));
                }
                if !rep.other_bins.is_empty() {
                    bin_note.push_str(&format!(", points to other install: {}", rep.other_bins.join(", ")));
                }
                println!(
                    "{}claude hooks {} [{n} entries{}{}{}]",
                    ok(missing.is_empty() && missing_bins.is_empty() && rep.other_bins.is_empty()),
                    sp.display(),
                    if missing.is_empty() { String::new() } else { format!(", missing: {}", missing.join(",")) },
                    if evs.iter().any(|e| e == "PermissionRequest") { ", PermissionRequest on" } else { "" },
                    bin_note
                );
            }
        },
    }
    let ag = gemini_plugins_dir().join(AG_PLUGIN).join("hooks.json");
    match std::fs::read_to_string(&ag) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("-- antigravity  {} missing", ag.display()),
        Err(e) => println!("-- antigravity  {} unreadable: {e}", ag.display()),
        Ok(s) => match serde_json::from_str::<Value>(&s) {
            Err(e) => println!("-- antigravity  {} invalid JSON: {e}", ag.display()),
            Ok(v) => {
                let rep = audit_antigravity_hooks(&v, active_hook.as_deref());
                for b in &rep.bins {
                    embedded.push(("antigravity", b.clone()));
                }
                let mut bin_note = String::new();
                if !rep.missing_bins.is_empty() {
                    bin_note.push_str(&format!(", missing hook binary: {}", rep.missing_bins.join(", ")));
                }
                if !rep.other_bins.is_empty() {
                    bin_note.push_str(&format!(", points to other install: {}", rep.other_bins.join(", ")));
                }
                println!(
                    "{}antigravity  {} [{}/{} events{}{}]",
                    ok(rep.missing.is_empty() && rep.missing_bins.is_empty() && rep.other_bins.is_empty()),
                    ag.display(),
                    rep.present,
                    AG_EVENTS.len(),
                    if rep.missing.is_empty() { String::new() } else { format!(", missing: {}", rep.missing.join(",")) },
                    bin_note
                );
            }
        },
    }

    for (label, bin) in &embedded {
        audit_embedded_hook(label, bin, active_hook.as_deref());
    }

    let codex_dir = resolve_codex_dir(
        cfg,
        std::env::var_os("OFFICE_CODEX_SESSIONS").as_deref(),
        dirs::home_dir().as_deref(),
    );
    println!("   codex        sessions dir {} [{}]", codex_dir.display(), if codex_dir.is_dir() { "present" } else { "absent" });
    let (oh, op) = resolve_ollama_endpoint(cfg, std::env::var("OLLAMA_HOST").ok().as_deref());
    println!("   ollama       {oh}:{op} [{}]", if ollama_reachable(&oh, op) { "reachable" } else { "not running" });

    let route = Path::new(&cfg.agy_route);
    if route.exists() {
        match crate::sources::agy_router::run_dry(&cfg.agy_route) {
            Some(text) => {
                let st = crate::sources::agy_router::parse_dry_run(&text);
                let v = |o: Option<u32>| o.map_or_else(|| "?".to_string(), |n| n.to_string());
                let pressure = match st.pressure {
                    Some(1) => "normal".to_string(),
                    Some(2) => "warn".to_string(),
                    Some(4) => "critical".to_string(),
                    other => v(other.map(u32::from)),
                };
                println!(
                    "{}agy-route    {} [capacity {}, slots {}/{}, free {} MB, pressure {}]",
                    ok(st.capacity.is_some()),
                    route.display(),
                    v(st.capacity),
                    st.busy_slots,
                    v(st.max_concurrent),
                    v(st.free_mb),
                    pressure
                );
            }
            None => println!("-- agy-route    {} status check timed out or failed", route.display()),
        }
    } else {
        println!("-- agy-route    {} not found", route.display());
    }

    let rdir = crate::sources::rosso::rosso_dir();
    println!(
        "{}rosso        {} [{}]",
        ok(rdir.is_dir()),
        rdir.display(),
        if rdir.is_dir() { "present" } else { "absent" }
    );
    let tdir = paths::claude_dir().join("projects");
    let recent = count_recent_jsonl(&tdir, 0);
    println!("{}transcripts  {} [{recent} modified in the last 2h]", ok(tdir.exists()), tdir.display());
    println!("   permission   timeout {} s ({})", cfg.permission_timeout_s, if cfg.permission_timeout_s > 0 { "approve/deny on" } else { "off" });
    Ok(())
}

const OWNED_LEGACY_BINS: &[&str] = &[
    "office",
    "office.exe",
    "office-hook",
    "office-hook.exe",
    "office-desktop",
    "office-desktop.exe",
];

fn is_owned_office_binary(name: &str) -> bool {
    if name.to_ascii_lowercase().starts_with("pixtuoid") {
        return false;
    }
    OWNED_LEGACY_BINS.contains(&name)
}

const HOMEBREW_CELLAR_PREFIXES: &[&str] = &[
    "/opt/homebrew/Cellar/office_mode/",
    "/usr/local/Cellar/office_mode/",
    "/home/linuxbrew/.linuxbrew/Cellar/office_mode/",
];

fn is_homebrew_cellar_under(path: &Path, prefixes: &[&str]) -> bool {
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return false;
    }
    let matches_prefix = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        prefixes.iter().any(|prefix| {
            let norm = prefix.replace('\\', "/");
            if s.starts_with(&norm) {
                return true;
            }
            if let Ok(cp) = std::fs::canonicalize(prefix) {
                let mut cp_s = cp.to_string_lossy().replace('\\', "/");
                if !cp_s.ends_with('/') {
                    cp_s.push('/');
                }
                return s.starts_with(&cp_s);
            }
            false
        })
    };
    if matches_prefix(path) {
        return true;
    }
    std::fs::canonicalize(path).is_ok_and(|c| matches_prefix(&c))
}

fn allowlisted_legacy_bin_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(h) = home {
        dirs.push(h.join(".cargo").join("bin"));
        dirs.push(h.join(".local").join("bin"));
        dirs.push(h.join("Library/Application Support/OpenCodeTeam/bin"));
    }
    #[cfg(unix)]
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs
}

fn collect_referenced_hook_bins() -> Vec<(&'static str, String)> {
    let mut refs = Vec::new();
    if let Ok(s) = std::fs::read_to_string(claude_settings_path()) {
        if let Ok(v) = serde_json::from_str::<Value>(&s) {
            for b in count_ours(&v, None).bins {
                refs.push(("claude", b));
            }
        }
    }
    let ag = gemini_plugins_dir().join(AG_PLUGIN).join("hooks.json");
    if let Ok(s) = std::fs::read_to_string(&ag) {
        if let Ok(v) = serde_json::from_str::<Value>(&s) {
            for b in audit_antigravity_hooks(&v, None).bins {
                refs.push(("antigravity", b));
            }
        }
    }
    let op = opencode_plugins_dir().join("agent-office.ts");
    if let Ok(s) = std::fs::read_to_string(&op) {
        if let Some(b) = opencode_embedded_hook(&s) {
            refs.push(("opencode", b));
        }
    }
    refs
}

fn collect_advisory_legacy_bundles(home: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(h) = home {
        candidates.push(h.join("Applications/Agent Office.app"));
        candidates.push(h.join(".local/share/applications/office-desktop.desktop"));
        candidates.push(h.join(".local/share/applications/agent-office.desktop"));
        candidates.push(h.join(".local/share/office_mode"));
        candidates.push(h.join("Desktop/Launch Agent Office.cmd"));
        candidates.push(h.join("Launch Agent Office.cmd"));
    }
    candidates.push(PathBuf::from("/Applications/Agent Office.app"));
    candidates.push(PathBuf::from("/usr/local/share/office_mode"));
    candidates.push(PathBuf::from("/opt/homebrew/share/office_mode"));
    candidates.into_iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CleanupAction {
    ExemptActiveDir,
    HomebrewCellar,
    SymlinkToActive,
    SymlinkRefused,
    DirectoryRefused,
    NonOwnedRefused,
    OutsideAllowlist,
    ReferencedHook(&'static str),
    WouldDelete,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CleanupEntry {
    path: PathBuf,
    action: CleanupAction,
}

fn evaluate_legacy_candidate(
    cand: &Path,
    active_dir: Option<&Path>,
    referenced_hooks: &[(&'static str, String)],
    allowlisted_dir: bool,
    cellar_prefixes: &[&str],
) -> Option<CleanupAction> {
    let meta = std::fs::symlink_metadata(cand).ok()?;
    let name = cand.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !is_owned_office_binary(name) {
        return Some(CleanupAction::NonOwnedRefused);
    }
    if meta.file_type().is_dir() {
        return Some(CleanupAction::DirectoryRefused);
    }
    if let Some(adir) = active_dir {
        if let Some(parent) = cand.parent() {
            if same_path(parent, adir) {
                return Some(CleanupAction::ExemptActiveDir);
            }
        }
        if meta.file_type().is_symlink() {
            if let Ok(canon) = std::fs::canonicalize(cand) {
                if canon.parent().is_some_and(|p| same_path(p, adir)) || canon == adir {
                    return Some(CleanupAction::SymlinkToActive);
                }
            }
        }
    }
    if is_homebrew_cellar_under(cand, cellar_prefixes) {
        return Some(CleanupAction::HomebrewCellar);
    }
    if meta.file_type().is_symlink() {
        return Some(CleanupAction::SymlinkRefused);
    }
    for (tool, bin) in referenced_hooks {
        if same_path(cand, Path::new(bin)) {
            return Some(CleanupAction::ReferencedHook(tool));
        }
    }
    if !allowlisted_dir {
        return Some(CleanupAction::OutsideAllowlist);
    }
    Some(CleanupAction::WouldDelete)
}

fn cleanup_legacy_in(
    apply: bool,
    active_exe: Option<&Path>,
    legacy_dirs: &[PathBuf],
    extra_scan_paths: &[PathBuf],
    referenced_hooks: &[(&'static str, String)],
    advisory_bundles: &[PathBuf],
) -> anyhow::Result<Vec<CleanupEntry>> {
    cleanup_legacy_in_with_prefixes(
        apply,
        active_exe,
        legacy_dirs,
        extra_scan_paths,
        referenced_hooks,
        advisory_bundles,
        HOMEBREW_CELLAR_PREFIXES,
    )
}

fn cleanup_legacy_in_with_prefixes(
    apply: bool,
    active_exe: Option<&Path>,
    legacy_dirs: &[PathBuf],
    extra_scan_paths: &[PathBuf],
    referenced_hooks: &[(&'static str, String)],
    advisory_bundles: &[PathBuf],
    cellar_prefixes: &[&str],
) -> anyhow::Result<Vec<CleanupEntry>> {
    let active_dir = active_exe
        .and_then(|e| std::fs::canonicalize(e).ok())
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut entries: Vec<CleanupEntry> = Vec::new();

    for dir in legacy_dirs {
        for bin in OWNED_LEGACY_BINS {
            let cand = dir.join(bin);
            if seen.contains(&cand) {
                continue;
            }
            let Some(mut action) = evaluate_legacy_candidate(
                &cand,
                active_dir.as_deref(),
                referenced_hooks,
                true,
                cellar_prefixes,
            ) else {
                continue;
            };
            seen.push(cand.clone());
            if apply && action == CleanupAction::WouldDelete {
                std::fs::remove_file(&cand)?;
                action = CleanupAction::Deleted;
            }
            entries.push(CleanupEntry { path: cand, action });
        }
    }

    for cand in extra_scan_paths {
        if seen.contains(cand) {
            continue;
        }
        let Some(action) = evaluate_legacy_candidate(
            cand,
            active_dir.as_deref(),
            referenced_hooks,
            false,
            cellar_prefixes,
        ) else {
            continue;
        };
        seen.push(cand.clone());
        entries.push(CleanupEntry { path: cand.clone(), action });
    }

    println!(
        "office cleanup-legacy ({})",
        if apply { "apply" } else { "dry-run" }
    );
    if entries.is_empty() && advisory_bundles.is_empty() {
        println!("   no legacy office binaries or bundles found");
        return Ok(entries);
    }
    for e in &entries {
        match &e.action {
            CleanupAction::ExemptActiveDir => {
                println!("exempt  {} [in active binary directory]", e.path.display());
            }
            CleanupAction::HomebrewCellar => {
                println!("brew    {} [Homebrew Cellar install; run `brew uninstall office_mode`]", e.path.display());
            }
            CleanupAction::SymlinkToActive => {
                println!("skip    {} [symlink to active install]", e.path.display());
            }
            CleanupAction::SymlinkRefused => {
                println!("skip    {} [refusing symlink]", e.path.display());
            }
            CleanupAction::DirectoryRefused => {
                println!("skip    {} [refusing directory]", e.path.display());
            }
            CleanupAction::NonOwnedRefused => {
                println!("skip    {} [non-owned binary]", e.path.display());
            }
            CleanupAction::OutsideAllowlist => {
                println!("advisory {} [outside allowlisted legacy dirs; not deleted]", e.path.display());
            }
            CleanupAction::ReferencedHook(tool) => {
                println!(
                    "warn    {} [still referenced by {tool} hook config; run `office setup` first]",
                    e.path.display()
                );
            }
            CleanupAction::WouldDelete => {
                println!("would-remove {} [run with --apply to delete]", e.path.display());
            }
            CleanupAction::Deleted => {
                println!("removed {}", e.path.display());
            }
        }
    }
    for bundle in advisory_bundles {
        println!("advisory {} [non-binary legacy bundle; remove manually if unused]", bundle.display());
    }
    Ok(entries)
}

pub fn cleanup_legacy(apply: bool) -> anyhow::Result<()> {
    let exe = std::env::current_exe().ok();
    let home = dirs::home_dir();
    let legacy_dirs = allowlisted_legacy_bin_dirs(home.as_deref());
    let mut extra_scan: Vec<PathBuf> = Vec::new();
    for bin in OWNED_LEGACY_BINS {
        extra_scan.extend(find_all_in_path(bin));
        #[cfg(unix)]
        extra_scan.push(PathBuf::from("/opt/homebrew/bin").join(bin));
    }
    let refs = collect_referenced_hook_bins();
    let bundles = collect_advisory_legacy_bundles(home.as_deref());
    cleanup_legacy_in(
        apply,
        exe.as_deref(),
        &legacy_dirs,
        &extra_scan,
        &refs,
        &bundles,
    )?;
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(bin);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn detect_audio_backend() -> (bool, String) {
    #[cfg(target_os = "macos")]
    {
        if Path::new("/usr/bin/afplay").is_file() || find_in_path("afplay").is_some() {
            (true, "afplay".into())
        } else {
            (false, "afplay not found".into())
        }
    }
    #[cfg(target_os = "linux")]
    {
        const PLAYERS: [&str; 4] = ["paplay", "pw-play", "aplay", "canberra-gtk-play"];
        if let Some(found) = PLAYERS.iter().copied().find(|p| find_in_path(p).is_some()) {
            (true, found.into())
        } else {
            (false, format!("none (tried {})", PLAYERS.join(", ")))
        }
    }
    #[cfg(windows)]
    {
        (true, "Win32 PlaySoundW".into())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        (false, "unsupported platform".into())
    }
}

fn count_custom_wavs(dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            continue;
        }
        let is_wav = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
        if is_wav {
            n += 1;
        }
    }
    n
}

fn count_recent_jsonl(dir: &Path, depth: u32) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() && depth < 3 {
            n += count_recent_jsonl(&p, depth + 1);
        } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            let fresh = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| m.elapsed().ok())
                .map(|d| d.as_secs() < 7200)
                .unwrap_or(false);
            n += fresh as usize;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("office-cli-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn install_is_idempotent_preserves_others_and_uninstalls() {
        let d = tmpdir("claude");
        let p = d.join("settings.json");
        let orig = json!({
            "model": "opus",
            "hooks": {
                "Stop": [ { "matcher": "", "hooks": [ { "type": "command", "command": "pixtuoid-hook Stop" } ] } ],
                "PreToolUse": [ { "hooks": [ { "type": "command", "command": "node agent-viz.js hook --source=claude" } ] } ]
            }
        });
        std::fs::write(&p, serde_json::to_string_pretty(&orig).unwrap()).unwrap();
        let hook = Path::new("/opt/x/office-hook");
        assert!(update_claude_settings(&p, Some(hook), false, 0, 0).unwrap());
        let backups = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".bak-office-")).count();
        assert_eq!(backups, 1);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(count_ours(&v, None).n, CLAUDE_EVENTS.len());
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["command"], "pixtuoid-hook Stop");
        assert_eq!(v["hooks"]["PreToolUse"][1]["hooks"][0]["command"], hook_command("claude", hook, "").unwrap());
        assert!(v["hooks"].get("PermissionRequest").is_none());
        // idempotent
        assert!(!update_claude_settings(&p, Some(hook), false, 0, 0).unwrap());
        // permission entry
        assert!(update_claude_settings(&p, Some(hook), true, 30, 0).unwrap());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"], 35);
        assert_eq!(count_ours(&v, None).n, CLAUDE_EVENTS.len() + 1);
        // uninstall restores the original hooks
        assert!(update_claude_settings(&p, None, false, 0, 0).unwrap());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v, orig);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn question_timeout_extends_pretooluse_hook_timeout() {
        let d = tmpdir("qtimeout");
        let p = d.join("settings.json");
        let hook = Path::new("/opt/x/office-hook");
        assert!(update_claude_settings(&p, Some(hook), true, 30, 120).unwrap());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["hooks"]["PreToolUse"][0]["hooks"][0]["timeout"], 125);
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["timeout"], 5);
        assert_eq!(v["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"], 35);
        assert!(!update_claude_settings(&p, Some(hook), true, 30, 120).unwrap());
        assert!(update_claude_settings(&p, Some(hook), true, 30, 0).unwrap());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["hooks"]["PreToolUse"][0]["hooks"][0]["timeout"], 5);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn backups_keep_oldest_and_newest_only() {
        let d = tmpdir("bakprune");
        let p = d.join("settings.json");
        std::fs::write(&p, "{}").unwrap();
        for ts in [100u64, 200, 300, 400] {
            std::fs::write(d.join(format!("settings.json.bak-office-{ts}")), "x").unwrap();
        }
        prune_backups(&p, "settings.json.bak-office-");
        let mut left: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".bak-office-"))
            .collect();
        left.sort();
        assert_eq!(left, vec!["settings.json.bak-office-100", "settings.json.bak-office-400"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn backup_copies_original_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmpdir("bakperm");
        let p = d.join("settings.json");
        std::fs::write(&p, "{}").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(update_claude_settings(&p, Some(Path::new("/opt/x/office-hook")), false, 0, 0).unwrap());
        let bak = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().contains(".bak-office-"))
            .unwrap();
        assert_eq!(bak.metadata().unwrap().permissions().mode() & 0o777, 0o640);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn homebrew_hook_path_survives_upgrades() {
        use std::os::unix::fs::symlink;
        let d = std::fs::canonicalize(tmpdir("brewhook")).unwrap();
        let keg = d.join("Cellar/office_mode/2.1.0/bin");
        let bin = d.join("bin");
        std::fs::create_dir_all(&keg).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(keg.join("office"), "").unwrap();
        std::fs::write(keg.join("office-hook"), "").unwrap();
        symlink(keg.join("office"), bin.join("office")).unwrap();

        // Not linked: the keg path is all there is.
        assert_eq!(find_office_hook_next_to(&bin.join("office")), Some(keg.join("office-hook")));

        // Linked: use the stable path, however `office` was started.
        symlink(keg.join("office-hook"), bin.join("office-hook")).unwrap();
        assert_eq!(find_office_hook_next_to(&bin.join("office")), Some(bin.join("office-hook")));
        assert_eq!(find_office_hook_next_to(&keg.join("office")), Some(bin.join("office-hook")));

        // A link to some other binary is never trusted.
        std::fs::remove_file(bin.join("office-hook")).unwrap();
        std::fs::write(d.join("evil"), "").unwrap();
        symlink(d.join("evil"), bin.join("office-hook")).unwrap();
        assert_eq!(find_office_hook_next_to(&bin.join("office")), Some(keg.join("office-hook")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn extract_hook_bin_parses_quoted_executable() {
        assert_eq!(
            extract_hook_bin("OFFICE_SOURCE=claude '/home/u/office-hook-src/target/release/office-hook' --permission").as_deref(),
            Some("/home/u/office-hook-src/target/release/office-hook")
        );
        // POSIX `'\''` joins: on Windows a bare backslash is a path separator, not an escape.
        #[cfg(not(windows))]
        assert_eq!(
            extract_hook_bin("OFFICE_SOURCE=claude '/a b/it'\\''s/office-hook'").as_deref(),
            Some("/a b/it's/office-hook")
        );
        assert_eq!(
            extract_hook_bin("\"C:\\Program Files\\office-hook.exe\" --source claude").as_deref(),
            Some("C:\\Program Files\\office-hook.exe")
        );
        let cmd = hook_command("claude", Path::new("/home/u/office-hook-src/bin/office-hook"), " --permission").unwrap();
        assert_eq!(extract_hook_bin(&cmd).as_deref(), Some("/home/u/office-hook-src/bin/office-hook"));
    }

    #[test]
    fn count_ours_flags_other_install() {
        let d = tmpdir("otherinstall");
        let mine = d.join("office-hook");
        let other = d.join("other-office-hook");
        std::fs::write(&mine, "").unwrap();
        std::fs::write(&other, "").unwrap();
        let v = json!({ "hooks": { "Stop": [
            { "hooks": [ { "type": "command", "command": hook_command("claude", &other, "").unwrap() } ] }
        ] } });
        let r = count_ours(&v, Some(&mine));
        assert_eq!(r.n, 1);
        assert_eq!(r.other_bins.len(), 1);
        assert!(r.missing_bins.is_empty());
        assert!(count_ours(&v, Some(&other)).other_bins.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn opencode_render_matches_installed_files_and_detects_drift() {
        let d = tmpdir("opencode-render");
        let hook = Path::new("/opt/x/office-hook");
        write_opencode_plugin(&d, hook).unwrap();
        let (main, proto) = render_opencode_plugin(hook).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("agent-office.ts")).unwrap(), main);
        assert_eq!(std::fs::read_to_string(d.join("agent-office-protocol.mjs")).unwrap(), proto);
        assert_eq!(opencode_embedded_hook(&main).as_deref(), Some("/opt/x/office-hook"));
        let (other, _) = render_opencode_plugin(Path::new("/elsewhere/office-hook")).unwrap();
        assert_ne!(main, other);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ollama_endpoint_parsing() {
        assert_eq!(parse_ollama_endpoint(None), ("127.0.0.1".into(), 11434));
        assert_eq!(parse_ollama_endpoint(Some("http://example.com:9999/x")), ("example.com".into(), 9999));
        assert_eq!(parse_ollama_endpoint(Some("0.0.0.0:11500")), ("127.0.0.1".into(), 11500));
        assert_eq!(parse_ollama_endpoint(Some("myhost")), ("myhost".into(), 11434));
        assert_eq!(parse_ollama_endpoint(Some("[::1]:1234")), ("::1".into(), 1234));
    }

    #[cfg(unix)]
    #[test]
    fn antigravity_install_refuses_symlink_dir_and_uninstall_is_scoped() {
        use std::os::unix::fs::symlink;
        let d = tmpdir("ag-safe");
        let real = d.join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("hooks.json"), "keep").unwrap();
        let link = d.join("link");
        symlink(&real, &link).unwrap();
        assert!(write_antigravity_plugin(&link, Path::new("/x/office-hook")).is_err());
        assert!(remove_antigravity_plugin(&link).is_err());
        assert_eq!(std::fs::read_to_string(real.join("hooks.json")).unwrap(), "keep");

        let dir = d.join("plugin");
        write_antigravity_plugin(&dir, Path::new("/x/office-hook")).unwrap();
        std::fs::write(dir.join("user.txt"), "mine").unwrap();
        assert!(remove_antigravity_plugin(&dir).unwrap());
        assert!(!dir.join("hooks.json").exists());
        assert!(dir.join("user.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn antigravity_plugin_shape() {
        let d = tmpdir("ag");
        let hook = Path::new("/x/office-hook");
        write_antigravity_plugin(&d.join(AG_PLUGIN), hook).unwrap();
        let h: Value = serde_json::from_str(&std::fs::read_to_string(d.join(AG_PLUGIN).join("hooks.json")).unwrap()).unwrap();
        let events = h[AG_PLUGIN].as_object().unwrap();
        assert_eq!(events.len(), AG_EVENTS.len());
        for ev in ["SessionStart", "PreInvocation", "PostInvocation", "Stop"] {
            assert_eq!(
                h[AG_PLUGIN][ev][0]["command"],
                hook_command("antigravity", hook, &format!(" --hook-event {ev}")).unwrap()
            );
        }
        for ev in ["PreToolUse", "PostToolUse"] {
            assert_eq!(h[AG_PLUGIN][ev][0]["matcher"], "*");
            assert_eq!(
                h[AG_PLUGIN][ev][0]["hooks"][0]["command"],
                hook_command("antigravity", hook, &format!(" --hook-event {ev}")).unwrap()
            );
        }
        let p: Value = serde_json::from_str(&std::fs::read_to_string(d.join(AG_PLUGIN).join("plugin.json")).unwrap()).unwrap();
        assert_eq!(p["name"], AG_PLUGIN);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn opencode_plugin_install_is_idempotent_and_uninstall_is_scoped() {
        let d = tmpdir("opencode");
        let hook = Path::new("/opt/office tools/office-hook");
        assert!(write_opencode_plugin(&d, hook).unwrap());
        let main = std::fs::read_to_string(d.join("agent-office.ts")).unwrap();
        let protocol = std::fs::read_to_string(d.join("agent-office-protocol.mjs")).unwrap();
        assert!(main.contains("AGENT_OFFICE_MANAGED_PLUGIN"));
        assert!(main.contains(&serde_json::to_string(&hook.to_string_lossy().to_string()).unwrap()));
        assert!(protocol.contains("AGENT_OFFICE_MANAGED_PROTOCOL"));
        assert!(!write_opencode_plugin(&d, hook).unwrap());
        assert!(remove_opencode_plugin(&d).unwrap());
        assert!(!d.join("agent-office.ts").exists());
        assert!(!remove_opencode_plugin(&d).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn opencode_plugin_install_refuses_to_replace_symlinks() {
        use std::os::unix::fs::symlink;
        let d = tmpdir("opencode-symlink");
        let target = d.join("keep.ts");
        std::fs::write(&target, "user data").unwrap();
        symlink(&target, d.join("agent-office.ts")).unwrap();
        assert!(write_opencode_plugin(&d, Path::new("/opt/office-hook")).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "user data");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn opencode_plugin_install_refuses_to_replace_unowned_files() {
        let d = tmpdir("opencode-owned");
        std::fs::write(d.join("agent-office.ts"), "user plugin").unwrap();
        assert!(write_opencode_plugin(&d, Path::new("/opt/office-hook")).is_err());
        assert_eq!(std::fs::read_to_string(d.join("agent-office.ts")).unwrap(), "user plugin");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn opencode_plugin_uninstall_refuses_symlinked_directory() {
        use std::os::unix::fs::symlink;
        let d = tmpdir("opencode-dir-link");
        let target = d.join("target");
        let link = d.join("plugins");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("agent-office.ts"), "// AGENT_OFFICE_MANAGED_PLUGIN v1\n").unwrap();
        std::fs::write(target.join("agent-office-protocol.mjs"), "// AGENT_OFFICE_MANAGED_PROTOCOL v1\n").unwrap();
        symlink(&target, &link).unwrap();
        assert!(remove_opencode_plugin(&link).is_err());
        assert!(target.join("agent-office.ts").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_string()).collect()
    }

    fn minimal_png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(33);
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&w.to_be_bytes());
        out.extend_from_slice(&h.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out
    }

    fn minimal_wav() -> Vec<u8> {
        let mut out = Vec::with_capacity(44);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&36u32.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(&[0u8; 32]);
        out
    }

    fn import_asset_in(
        args: &[String],
        themes_root: &Path,
        outfits_root: &Path,
        sounds_root: &Path,
    ) -> anyhow::Result<PathBuf> {
        match parse_import_args(args)? {
            ImportCmd::Theme { dir, name } => {
                assets::import_theme_pack_to(Path::new(dir), name, themes_root).map_err(|e| anyhow::anyhow!("{e}"))
            }
            ImportCmd::Sprite { theme, sprite, png } => {
                assets::import_sprite_override_to(theme, sprite, Path::new(png), themes_root).map_err(|e| anyhow::anyhow!("{e}"))
            }
            ImportCmd::CeoOutfit { src, name, mode } => {
                assets::import_ceo_outfit_to(Path::new(src), name, mode, outfits_root).map_err(|e| anyhow::anyhow!("{e}"))
            }
            ImportCmd::Sound { slot, wav } => {
                assets::import_sound_to(slot, Path::new(wav), sounds_root).map_err(|e| anyhow::anyhow!("{e}"))
            }
        }
    }

    #[test]
    fn import_asset_rejects_bad_arguments_and_unknown_subcommands() {
        assert!(import_asset(&[]).is_err());
        assert!(import_asset(&s(&["bogus"])).is_err());
        assert!(import_asset(&s(&["theme"])).is_err());
        assert!(import_asset(&s(&["theme", "/only-one"])).is_err());
        assert!(import_asset(&s(&["theme", "a", "b", "extra"])).is_err());
        assert!(import_asset(&s(&["sprite", "cozy", "desk"])).is_err());
        assert!(import_asset(&s(&["ceo-outfit", "shirt.png"])).is_err());
        assert!(import_asset(&s(&["ceo-outfit", "shirt.png", "suit", "--mode"])).is_err());
        assert!(import_asset(&s(&["ceo-outfit", "shirt.png", "suit", "--mode", "cape"])).is_err());
        assert!(import_asset(&s(&["ceo-outfit", "shirt.png", "suit", "--mode=cape"])).is_err());
        assert!(import_asset(&s(&["ceo-outfit", "shirt.png", "suit", "--mode", "torso", "--mode", "full"])).is_err());
        assert!(import_asset(&s(&["ceo-outfit", "shirt.png", "suit", "--unknown"])).is_err());
        assert!(import_asset(&s(&["sound", "test"])).is_err());
        assert!(import_asset(&s(&["sound", "bad-slot", "/nonexistent.wav"])).is_err());
        // Pack name traversal fails validation before touching user config.
        assert!(import_asset(&s(&["theme", "/nonexistent", "../evil"])).is_err());
        assert!(import_asset(&s(&["sprite", "../evil", "desk", "/nonexistent.png"])).is_err());
        assert!(import_asset(&s(&["ceo-outfit", "/nonexistent.png", "../evil"])).is_err());
    }

    #[test]
    fn import_asset_parses_and_imports_all_four_targets_end_to_end() {
        let d = tmpdir("import-e2e");
        let themes_root = d.join("themes");
        let outfits_root = d.join("outfits");
        let sounds_root = d.join("sounds");

        // 1. theme
        let src_theme = d.join("src_theme");
        std::fs::create_dir_all(&src_theme).unwrap();
        std::fs::write(src_theme.join("sheet.png"), minimal_png(32, 32)).unwrap();
        std::fs::write(
            src_theme.join("theme.toml"),
            "[sheets]\ns = { file = \"sheet.png\", tile = 16 }\n[sprites]\nfloor = { sheet = \"s\", col = 0, row = 0 }\n",
        )
        .unwrap();
        let theme_dest = import_asset_in(
            &s(&["theme", src_theme.to_str().unwrap(), "my-theme"]),
            &themes_root,
            &outfits_root,
            &sounds_root,
        )
        .unwrap();
        assert_eq!(theme_dest, themes_root.join("my-theme"));
        assert!(theme_dest.join("theme.toml").is_file());

        // 2. sprite
        let src_sprite = d.join("desk.png");
        std::fs::write(&src_sprite, minimal_png(16, 16)).unwrap();
        let sprite_dest = import_asset_in(
            &s(&["sprite", "my-theme", "desk", src_sprite.to_str().unwrap()]),
            &themes_root,
            &outfits_root,
            &sounds_root,
        )
        .unwrap();
        assert_eq!(sprite_dest, themes_root.join("my-theme/sprites/desk.png"));
        assert!(sprite_dest.is_file());

        // 3. ceo-outfit (with --mode full and --mode=torso)
        let src_outfit = d.join("tux.png");
        std::fs::write(&src_outfit, minimal_png(16, 24)).unwrap();
        let outfit_dest = import_asset_in(
            &s(&["ceo-outfit", src_outfit.to_str().unwrap(), "tuxedo", "--mode", "full"]),
            &themes_root,
            &outfits_root,
            &sounds_root,
        )
        .unwrap();
        assert_eq!(outfit_dest, outfits_root.join("tuxedo"));
        let manifest = std::fs::read_to_string(outfit_dest.join("outfit.toml")).unwrap();
        assert!(manifest.contains("mode = \"full\""));

        let outfit_dest2 = import_asset_in(
            &s(&["ceo-outfit", "--mode=torso", src_outfit.to_str().unwrap(), "jersey"]),
            &themes_root,
            &outfits_root,
            &sounds_root,
        )
        .unwrap();
        assert_eq!(outfit_dest2, outfits_root.join("jersey"));
        let manifest2 = std::fs::read_to_string(outfit_dest2.join("outfit.toml")).unwrap();
        assert!(manifest2.contains("mode = \"torso\""));

        // 4. sound
        let src_wav = d.join("ping.wav");
        std::fs::write(&src_wav, minimal_wav()).unwrap();
        let sound_dest = import_asset_in(
            &s(&["sound", "needs-you", src_wav.to_str().unwrap()]),
            &themes_root,
            &outfits_root,
            &sounds_root,
        )
        .unwrap();
        assert_eq!(sound_dest, sounds_root.join("needs-you.wav"));
        assert!(sound_dest.is_file());
        assert_eq!(count_custom_wavs(&sounds_root), 1);

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn find_office_desktop_enforces_sec7_sibling_and_rejects_symlinks_and_dirs() {
        let d = tmpdir("desktop-sec7");
        let exe = d.join("office");
        std::fs::write(&exe, b"fake-office").unwrap();

        // Absent -> None
        assert_eq!(find_office_desktop_next_to(&exe), None);

        // Directory with binary name -> rejected
        let cand = d.join(desktop_bin_name());
        std::fs::create_dir(&cand).unwrap();
        assert_eq!(find_office_desktop_next_to(&exe), None);
        std::fs::remove_dir(&cand).unwrap();

        // Regular file next to exe -> accepted (canonical path)
        std::fs::write(&cand, b"fake-desktop").unwrap();
        let expected = std::fs::canonicalize(&exe).unwrap().parent().unwrap().join(desktop_bin_name());
        assert_eq!(find_office_desktop_next_to(&exe), Some(expected.clone()));

        // Unix symlink checks:
        // 1. Symlinked office binary resolves to real parent dir (finds real sibling)
        // 2. Symlinked office-desktop candidate is rejected
        #[cfg(unix)]
        {
            let link_dir = tmpdir("desktop-sec7-link");
            let exe_link = link_dir.join("office");
            std::os::unix::fs::symlink(&exe, &exe_link).unwrap();
            assert_eq!(find_office_desktop_next_to(&exe_link), Some(expected));

            let real_target = link_dir.join("real-desktop");
            std::fs::write(&real_target, b"real").unwrap();
            std::fs::remove_file(&cand).unwrap();
            std::os::unix::fs::symlink(&real_target, &cand).unwrap();
            assert_eq!(find_office_desktop_next_to(&exe), None);

            let _ = std::fs::remove_dir_all(&link_dir);
        }

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn find_office_hook_enforces_sibling_only_and_rejects_symlinks_and_dirs() {
        let d = tmpdir("hook-sibling");
        let exe = d.join("office");
        std::fs::write(&exe, b"fake-office").unwrap();

        assert_eq!(find_office_hook_next_to(&exe), None);

        let cand = d.join(hook_bin_name());
        std::fs::create_dir(&cand).unwrap();
        assert_eq!(find_office_hook_next_to(&exe), None);
        std::fs::remove_dir(&cand).unwrap();

        std::fs::write(&cand, b"fake-hook").unwrap();
        let expected = std::fs::canonicalize(&exe).unwrap().parent().unwrap().join(hook_bin_name());
        assert_eq!(find_office_hook_next_to(&exe), Some(expected.clone()));

        #[cfg(unix)]
        {
            let link_dir = tmpdir("hook-sibling-link");
            let exe_link = link_dir.join("office");
            std::os::unix::fs::symlink(&exe, &exe_link).unwrap();
            assert_eq!(find_office_hook_next_to(&exe_link), Some(expected));

            let real_target = link_dir.join("real-hook");
            std::fs::write(&real_target, b"real").unwrap();
            std::fs::remove_file(&cand).unwrap();
            std::os::unix::fs::symlink(&real_target, &cand).unwrap();
            assert_eq!(find_office_hook_next_to(&exe), None);

            let _ = std::fs::remove_dir_all(&link_dir);
        }

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cleanup_legacy_exempts_active_dir_and_symlinks_to_active() {
        let d = tmpdir("cleanup-active");
        let active_dir = d.join("active");
        let legacy_dir = d.join("legacy");
        std::fs::create_dir_all(&active_dir).unwrap();
        std::fs::create_dir_all(&legacy_dir).unwrap();

        let active_exe = active_dir.join("office");
        let active_hook = active_dir.join("office-hook");
        std::fs::write(&active_exe, b"exe").unwrap();
        std::fs::write(&active_hook, b"hook").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&active_hook, legacy_dir.join("office-hook")).unwrap();
        }

        let entries = cleanup_legacy_in(
            true,
            Some(&active_exe),
            &[active_dir.clone(), legacy_dir.clone()],
            &[],
            &[],
            &[],
        )
        .unwrap();

        assert!(active_exe.is_file());
        assert!(active_hook.is_file());
        assert!(entries.iter().any(|e| e.path == active_dir.join("office") && e.action == CleanupAction::ExemptActiveDir));
        assert!(entries.iter().any(|e| e.path == active_dir.join("office-hook") && e.action == CleanupAction::ExemptActiveDir));
        #[cfg(unix)]
        {
            assert!(std::fs::symlink_metadata(legacy_dir.join("office-hook")).is_ok());
            assert!(entries.iter().any(|e| e.path == legacy_dir.join("office-hook") && e.action == CleanupAction::SymlinkToActive));
        }

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cleanup_legacy_detects_homebrew_cellar_and_advises_only() {
        let d = tmpdir("cleanup-cellar");
        let cellar_bin = d.join("Cellar/office_mode/2.1.0/bin");
        let brew_bin = d.join("homebrew/bin");
        std::fs::create_dir_all(&cellar_bin).unwrap();
        std::fs::create_dir_all(&brew_bin).unwrap();

        let cellar_office = cellar_bin.join("office");
        std::fs::write(&cellar_office, b"brew-office").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&cellar_office, brew_bin.join("office")).unwrap();

        let prefix = format!("{}/", d.join("Cellar/office_mode").to_string_lossy().replace('\\', "/"));
        assert!(is_homebrew_cellar_under(&cellar_office, &[prefix.as_str()]));
        assert!(!is_homebrew_cellar_under(&cellar_office, HOMEBREW_CELLAR_PREFIXES));
        assert!(!is_homebrew_cellar_under(
            &d.join("Cellar/office_mode/2.1.0/../2.1.0/bin/office"),
            &[prefix.as_str()],
        ));

        let scan = if cfg!(unix) {
            vec![brew_bin.join("office"), cellar_office.clone()]
        } else {
            vec![cellar_office.clone()]
        };

        let entries = cleanup_legacy_in_with_prefixes(
            true,
            None,
            &[],
            &scan,
            &[],
            &[],
            &[prefix.as_str()],
        )
        .unwrap();
        assert!(cellar_office.is_file());
        assert!(entries.iter().all(|e| e.action == CleanupAction::HomebrewCellar));

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cleanup_legacy_active_cellar_and_symlink_edges() {
        let d = tmpdir("cleanup-cellar-edges");
        let active_bin = d.join("Cellar/office_mode/2.1.2/bin");
        let old_bin = d.join("Cellar/office_mode/2.1.1/bin");
        let brew_bin = d.join("homebrew/bin");
        std::fs::create_dir_all(&active_bin).unwrap();
        std::fs::create_dir_all(&old_bin).unwrap();
        std::fs::create_dir_all(&brew_bin).unwrap();

        let active_office = active_bin.join("office");
        let old_office = old_bin.join("office");
        std::fs::write(&active_office, b"active-office").unwrap();
        std::fs::write(&old_office, b"old-office").unwrap();

        #[cfg(unix)]
        {
            let prefix = format!("{}/", d.join("Cellar/office_mode").to_string_lossy().replace('\\', "/"));
            let link_active = brew_bin.join("office");
            std::os::unix::fs::symlink(&active_office, &link_active).unwrap();

            let link_old_dir = d.join("link-old");
            std::fs::create_dir_all(&link_old_dir).unwrap();
            let link_old = link_old_dir.join("office");
            std::os::unix::fs::symlink(&old_office, &link_old).unwrap();

            let link_dangling_dir = d.join("link-dangling");
            std::fs::create_dir_all(&link_dangling_dir).unwrap();
            let link_dangling = link_dangling_dir.join("office");
            std::os::unix::fs::symlink(d.join("nonexistent/office"), &link_dangling).unwrap();

            let scan = vec![
                active_office.clone(),
                link_active.clone(),
                link_old.clone(),
                link_dangling.clone(),
            ];
            let entries = cleanup_legacy_in_with_prefixes(
                false,
                Some(&active_office),
                &[],
                &scan,
                &[],
                &[],
                &[prefix.as_str()],
            )
            .unwrap();
            assert!(entries.iter().any(|e| e.path == active_office && e.action == CleanupAction::ExemptActiveDir));
            assert!(entries.iter().any(|e| e.path == link_active && e.action == CleanupAction::SymlinkToActive));
            assert!(entries.iter().any(|e| e.path == link_old && e.action == CleanupAction::HomebrewCellar));
            assert!(entries.iter().any(|e| e.path == link_dangling && e.action == CleanupAction::SymlinkRefused));

            // Spoofed <tmp>/Cellar/office_mode/2.1.1/bin/office under default prefixes -> SymlinkRefused
            let default_entries = cleanup_legacy_in(
                false,
                Some(&active_office),
                &[],
                std::slice::from_ref(&link_old),
                &[],
                &[],
            )
            .unwrap();
            assert!(default_entries
                .iter()
                .any(|e| e.path == link_old && e.action == CleanupAction::SymlinkRefused));
        }

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn resolve_codex_dir_and_ollama_endpoint_honor_empty_env_and_config_fallbacks() {
        let mut cfg = Config::default();
        cfg.codex.sessions_dir = Some("/cfg/codex".into());
        cfg.ollama.url = "http://10.0.0.5:11435".into();
        let home = Path::new("/home/tester");

        assert_eq!(
            resolve_codex_dir(&cfg, Some(std::ffi::OsStr::new("")), Some(home)),
            PathBuf::from("/cfg/codex")
        );
        assert_eq!(
            resolve_codex_dir(&cfg, Some(std::ffi::OsStr::new("/env/codex")), Some(home)),
            PathBuf::from("/env/codex")
        );
        cfg.codex.sessions_dir = Some("".into());
        assert_eq!(
            resolve_codex_dir(&cfg, None, Some(home)),
            PathBuf::from("/home/tester/.codex/sessions")
        );

        assert_eq!(
            resolve_ollama_endpoint(&cfg, Some("   ")),
            ("10.0.0.5".to_string(), 11435)
        );
        assert_eq!(
            resolve_ollama_endpoint(&cfg, Some("http://127.0.0.2:12345")),
            ("127.0.0.2".to_string(), 12345)
        );
    }

    #[test]
    fn audit_antigravity_hooks_handles_bogus_keys_empty_arrays_and_bins() {
        let d = tmpdir("ag-audit");
        let active_hook = d.join("active/office-hook");
        let other_hook = d.join("other/office-hook");
        let missing_hook = d.join("missing/office-hook");
        std::fs::create_dir_all(active_hook.parent().unwrap()).unwrap();
        std::fs::create_dir_all(other_hook.parent().unwrap()).unwrap();
        std::fs::write(&active_hook, b"active").unwrap();
        std::fs::write(&other_hook, b"other").unwrap();

        let hooks = json!({
            AG_PLUGIN: {
                "BogusEvent": [{ "type": "command", "command": format!("OFFICE_SOURCE=antigravity {}", active_hook.display()) }],
                "SessionStart": [],
                "PreInvocation": [{ "type": "command", "command": format!("OFFICE_SOURCE=antigravity {}", active_hook.display()) }],
                "PostInvocation": [{ "type": "command", "command": format!("OFFICE_SOURCE=antigravity {}", other_hook.display()) }],
                "PreToolUse": [{ "matcher": "*", "hooks": [{ "type": "command", "command": format!("OFFICE_SOURCE=antigravity {}", missing_hook.display()) }] }],
                "PostToolUse": [{ "matcher": "*", "hooks": [{ "type": "command", "command": "echo not-ours" }] }],
            }
        });

        let rep = audit_antigravity_hooks(&hooks, Some(&active_hook));
        assert_eq!(rep.present, 3);
        assert_eq!(rep.missing, vec!["SessionStart", "PostToolUse", "Stop"]);
        assert_eq!(rep.missing_bins, vec![missing_hook.to_string_lossy().into_owned()]);
        assert_eq!(rep.other_bins, vec![other_hook.to_string_lossy().into_owned()]);

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cleanup_legacy_protects_referenced_hooks_and_respects_dry_run() {
        let d = tmpdir("cleanup-refs");
        let legacy_dir = d.join("legacy_bin");
        std::fs::create_dir_all(&legacy_dir).unwrap();

        let ref_hook = legacy_dir.join("office-hook");
        let stale_office = legacy_dir.join("office");
        std::fs::write(&ref_hook, b"referenced-hook").unwrap();
        std::fs::write(&stale_office, b"stale-office").unwrap();

        let refs = vec![("claude", ref_hook.to_string_lossy().into_owned())];

        // Dry run deletes nothing
        let dry = cleanup_legacy_in(false, None, std::slice::from_ref(&legacy_dir), &[], &refs, &[]).unwrap();
        assert!(ref_hook.is_file());
        assert!(stale_office.is_file());
        assert!(dry.iter().any(|e| e.path == ref_hook && e.action == CleanupAction::ReferencedHook("claude")));
        assert!(dry.iter().any(|e| e.path == stale_office && e.action == CleanupAction::WouldDelete));

        // Apply deletes unreferenced legacy binary, keeps referenced hook
        let applied = cleanup_legacy_in(true, None, std::slice::from_ref(&legacy_dir), &[], &refs, &[]).unwrap();
        assert!(ref_hook.is_file());
        assert!(!stale_office.exists());
        assert!(applied.iter().any(|e| e.path == ref_hook && e.action == CleanupAction::ReferencedHook("claude")));
        assert!(applied.iter().any(|e| e.path == stale_office && e.action == CleanupAction::Deleted));

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cleanup_legacy_refuses_pixtuoid_and_non_owned_binaries() {
        assert!(!is_owned_office_binary("pixtuoid"));
        assert!(!is_owned_office_binary("pixtuoid-hook"));
        assert!(!is_owned_office_binary("PixtuoidOffice"));
        assert!(!is_owned_office_binary("custom-tool"));
        assert!(is_owned_office_binary("office"));
        assert!(is_owned_office_binary("office-hook"));

        let d = tmpdir("cleanup-pixtuoid");
        let legacy_dir = d.join("bin");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        let pix = legacy_dir.join("pixtuoid-hook");
        std::fs::write(&pix, b"keep-me").unwrap();

        let entries = cleanup_legacy_in(
            true,
            None,
            std::slice::from_ref(&legacy_dir),
            std::slice::from_ref(&pix),
            &[],
            &[],
        )
        .unwrap();
        assert!(pix.is_file());
        assert!(entries.iter().any(|e| e.path == pix && e.action == CleanupAction::NonOwnedRefused));

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn setup_isolates_per_tool_errors() {
        let d = tmpdir("setup-isolate");
        let hook = d.join("office-hook");
        std::fs::write(&hook, b"fake-hook").unwrap();

        let claude_path = d.join("claude/settings.json");
        std::fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
        std::fs::write(&claude_path, "{ not valid json").unwrap();

        let gemini_dir = d.join("gemini/plugins");
        let opencode_dir = d.join("opencode/plugins");
        let cfg = Config::default();

        let outcome = apply_setup_hooks_in(&hook, false, &cfg, &claude_path, &gemini_dir, &opencode_dir);
        assert!(outcome.claude.is_err());
        assert!(outcome.antigravity.is_ok());
        assert!(outcome.opencode.is_ok());
        assert!(gemini_dir.join(AG_PLUGIN).join("hooks.json").is_file());
        assert!(opencode_dir.join("agent-office.ts").is_file());

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn strip_windows_verbatim_str_handles_drives_and_unc() {
        assert_eq!(strip_windows_verbatim_str(r"\\?\C:\Program Files\office-hook.exe"), r"C:\Program Files\office-hook.exe");
        assert_eq!(strip_windows_verbatim_str(r"\\?\c:\Users\a\office-hook.exe"), r"c:\Users\a\office-hook.exe");
        assert_eq!(strip_windows_verbatim_str(r"\\?\UNC\server\share\office-hook.exe"), r"\\server\share\office-hook.exe");
        assert_eq!(strip_windows_verbatim_str(r"\\?\unc\server\share\office-hook.exe"), r"\\server\share\office-hook.exe");
        assert_eq!(strip_windows_verbatim_str(r"\\?\UNC\"), r"\\?\UNC\");
        assert_eq!(strip_windows_verbatim_str(r"\\?\1:\bad"), r"\\?\1:\bad");
        assert_eq!(strip_windows_verbatim_str("/usr/local/bin/office-hook"), "/usr/local/bin/office-hook");
    }

    #[test]
    fn format_windows_hook_command_validates_and_strips_verbatim() {
        assert_eq!(
            format_windows_hook_command("claude", r"\\?\C:\Program Files\office-hook.exe", " --permission").unwrap(),
            r#""C:\Program Files\office-hook.exe" --source claude --permission"#
        );
        // UNC paths are rejected (Git Bash collapses \\server and UNC hooks are unsafe)
        for unc in [r"\\?\unc\nas\bin\office-hook.exe", r"\\nas\bin\office-hook.exe"] {
            let err = format_windows_hook_command("antigravity", unc, " --hook-event Stop").unwrap_err();
            assert!(
                err.to_string().contains("local drive"),
                "expected local drive message for {unc:?}, got: {err}"
            );
        }
        // Metacharacters (including Git Bash $ and `) and control characters fail closed
        for bad_hook in [
            r#"C:\a"b\hook.exe"#,
            r"C:\a%PATH%\hook.exe",
            r"C:\a!VAR!\hook.exe",
            r"C:\a$VAR\hook.exe",
            r"C:\a`id`\hook.exe",
            "C:\\a\nb\\hook.exe",
            "",
        ] {
            assert!(format_windows_hook_command("claude", bad_hook, "").is_err(), "expected err for hook {bad_hook:?}");
        }
        for bad_extra in [r#" --arg "x""#, " --arg %OS%", " --arg !OS!", " --arg $HOME", " --arg `id`", " --arg\n"] {
            assert!(format_windows_hook_command("claude", r"C:\hook.exe", bad_extra).is_err(), "expected err for extra {bad_extra:?}");
        }
        for bad_source in ["", "claude!", "claude hook", "a/b", "a\"b"] {
            assert!(format_windows_hook_command(bad_source, r"C:\hook.exe", "").is_err(), "expected err for source {bad_source:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn probe_hook_version_bounds_output_and_timeout() {
        use std::os::unix::fs::PermissionsExt;

        let d = tmpdir("probe-hook-version");

        // 1. Prints >64 KiB then exits: returns within timeout with truncated version
        let flood = d.join("flood-hook");
        std::fs::write(
            &flood,
            "#!/bin/sh\nprintf 'office-hook '\ndd if=/dev/zero bs=1024 count=80 2>/dev/null | tr '\\0' 'a'\n",
        )
        .unwrap();
        std::fs::set_permissions(&flood, std::fs::Permissions::from_mode(0o700)).unwrap();

        let start = std::time::Instant::now();
        let res = probe_hook_version(&flood);
        assert!(start.elapsed() < Duration::from_secs(2), "flood hook took too long");
        let ver = res.expect("flood hook should return truncated version");
        assert!(ver.len() <= 256, "version should be bounded, got len {}", ver.len());
        assert!(!ver.is_empty());

        // 2. Sleeps longer than the 1 s timeout: killed and returns None within ~2 s
        let slow = d.join("slow-hook");
        std::fs::write(&slow, "#!/bin/sh\nexec sleep 5\n").unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o700)).unwrap();

        let start = std::time::Instant::now();
        let slow_res = probe_hook_version(&slow);
        let elapsed = start.elapsed();
        assert_eq!(slow_res, None);
        assert!(elapsed < Duration::from_secs(2), "slow hook took too long: {elapsed:?}");

        let _ = std::fs::remove_dir_all(&d);
    }
}
