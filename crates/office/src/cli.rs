//! Workstream A. `office install-hooks [--claude] [--antigravity] [--uninstall] [--permission]`,
//! `office import ...`, `office desktop [--demo]`, `office doctor`.
//!
//! Paths are overridable for testing: `OFFICE_CLAUDE_SETTINGS`, `OFFICE_GEMINI_PLUGINS`, and
//! `OFFICE_OPENCODE_PLUGINS` (default ~/.config/opencode/plugins).
use office_core::{assets, config::Config, paths, whiteboard};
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

/// office-hook next to the running `office`, then ~/.cargo/bin, then PATH.
pub fn find_office_hook() -> Option<PathBuf> {
    let bin = hook_bin_name();
    let next = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(bin)));
    let cargo = dirs::home_dir().map(|h| h.join(".cargo").join("bin").join(bin));
    if let Some(p) = [next, cargo].into_iter().flatten().find(|p| p.is_file()) {
        return Some(p);
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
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
    let cand = std::fs::canonicalize(exe).ok()?.parent()?.join(desktop_bin_name());
    let meta = std::fs::symlink_metadata(&cand).ok()?;
    if !meta.file_type().is_symlink() && meta.file_type().is_file() {
        Some(cand)
    } else {
        None
    }
}

/// Resolve `office-desktop` strictly beside the canonical running `office` executable (SEC-7).
pub fn find_office_desktop() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    find_office_desktop_next_to(&exe)
}

pub fn launch_desktop(demo: bool) -> anyhow::Result<()> {
    let bin = find_office_desktop().ok_or_else(|| {
        anyhow::anyhow!(
            "office-desktop not installed next to office (install `office-desktop` alongside `office`)"
        )
    })?;
    let mut cmd = std::process::Command::new(&bin);
    if demo {
        cmd.arg("--demo");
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

fn hook_command(source: &str, hook: &Path, extra: &str) -> String {
    #[cfg(unix)]
    {
        format!("OFFICE_SOURCE={source} {}{extra}", sh_quote(&hook.to_string_lossy()))
    }
    #[cfg(windows)]
    {
        format!("\"{}\" --source {source}{extra}", hook.to_string_lossy())
    }
}

fn is_ours(cmd: &str) -> bool {
    (cmd.contains(MARKER) || cmd.contains("--source ")) && cmd.contains("office-hook")
}

pub fn install_hooks(claude: bool, antigravity: bool, opencode: bool, uninstall: bool) -> anyhow::Result<()> {
    let cfg = Config::load();
    let permission = std::env::args().any(|a| a == "--permission") || cfg.permission_timeout_s > 0;
    let hook = if uninstall {
        None
    } else {
        Some(find_office_hook().ok_or_else(|| {
            anyhow::anyhow!("office-hook not found next to this binary or in ~/.cargo/bin (cargo install --path crates/office-hook)")
        })?)
    };
    if claude {
        let path = claude_settings_path();
        let perm = permission && cfg.permission_timeout_s > 0;
        let changed = update_claude_settings(&path, hook.as_deref(), perm, cfg.permission_timeout_s, cfg.question_timeout_s)?;
        println!("claude: {} {}", if changed { "updated" } else { "unchanged" }, path.display());
        if permission && cfg.permission_timeout_s == 0 && !uninstall {
            println!("claude: PermissionRequest not installed (set permission_timeout_s > 0 in {})", paths::config_file().display());
        }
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

const OPENCODE_PLUGIN_MARKER: &str = "AGENT_OFFICE_MANAGED_PLUGIN v1";
const OPENCODE_PROTOCOL_MARKER: &str = "AGENT_OFFICE_MANAGED_PROTOCOL v1";

fn managed_file(path: &Path, marker: &str) -> anyhow::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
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
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    let mut f = opts.open(&tmp)?;
    f.write_all(contents.as_bytes())?;
    f.sync_all()?;
    drop(f);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// Install a global, metadata-only OpenCode plugin. Existing unowned files are never overwritten.
pub fn write_opencode_plugin(dir: &Path, hook: &Path) -> anyhow::Result<bool> {
    let directory_exists = match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_dir() => {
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
    let created = if directory_exists { false } else { std::fs::create_dir_all(dir)?; true };
    #[cfg(unix)]
    if created {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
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
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_dir() => {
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
        let base = hook_command("claude", h, "");
        for ev in CLAUDE_EVENTS {
            // PreToolUse may block on an AskUserQuestion answer for up to question_timeout_s.
            let timeout = if *ev == "PreToolUse" && question_timeout_s > 0 { question_timeout_s + 5 } else { 5 };
            push_group(hooks, ev, hook_entry(base.clone(), timeout));
        }
        if permission {
            push_group(
                hooks,
                "PermissionRequest",
                hook_entry(hook_command("claude", h, " --permission"), permission_timeout_s + 5),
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
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let orig_perms = std::fs::metadata(&target).ok().map(|m| m.permissions());
    if let Some(orig) = &original {
        let prefix = format!("{}.bak-office-", path.file_name().and_then(|s| s.to_str()).unwrap_or("settings.json"));
        let bak = path.with_file_name(format!("{prefix}{}", paths::now_ms() / 1000));
        write_backup(&bak, orig, orig_perms.as_ref())?;
        prune_backups(path, &prefix);
    }
    if let Some(d) = target.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = target.with_extension("json.office-tmp");
    std::fs::write(&tmp, &text)?;
    if let Some(perms) = orig_perms {
        let _ = std::fs::set_permissions(&tmp, perms);
    }
    std::fs::rename(&tmp, &target)?;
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
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_dir() => {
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
            "command": hook_command("antigravity", hook, &format!(" --hook-event {ev}"))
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
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_dir() => {
            anyhow::bail!("refusing non-directory or symlink Antigravity plugin directory {}", dir.display())
        }
        Ok(_) => {}
    }
    let mut removed = false;
    for name in ["plugin.json", "hooks.json"] {
        let f = dir.join(name);
        if std::fs::symlink_metadata(&f).is_ok_and(|m| m.file_type().is_file()) {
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
    let nowhere = std::env::temp_dir().join(format!("office-doctor-probe-{}", std::process::id()));
    let mut child = Command::new(hook)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("OFFICE_SOCKET", nowhere.join("s"))
        .env("OFFICE_RUNTIME_DIR", &nowhere)
        .spawn()
        .ok()?;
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
            Err(_) => return None,
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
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

/// First hook binary found in an Antigravity hooks.json.
fn antigravity_embedded_hook(v: &Value) -> Option<String> {
    fn walk(v: &Value) -> Option<String> {
        match v {
            Value::Object(m) => {
                if let Some(c) = m.get("command").and_then(Value::as_str) {
                    if is_ours(c) {
                        return extract_hook_bin(c);
                    }
                }
                m.values().find_map(walk)
            }
            Value::Array(a) => a.iter().find_map(walk),
            _ => None,
        }
    }
    walk(v)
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
    let main_source = main_template.replace("__OFFICE_HOOK_JSON__", &serde_json::to_string(&hook.to_string_lossy().to_string())?);
    if main_source.contains("__OFFICE_HOOK_JSON__") {
        anyhow::bail!("OpenCode plugin template was not fully rendered");
    }
    Ok((main_source, protocol_source))
}

pub fn doctor() -> anyhow::Result<()> {
    let cfg = Config::load();
    let ok = |b: bool| if b { "ok " } else { "-- " };
    println!("ROSSO office doctor");
    let cur_ver = env!("CARGO_PKG_VERSION");
    let exe = std::env::current_exe().ok();
    match &exe {
        Some(e) => println!("ok running      office {cur_ver} ({})", e.display()),
        None => println!("-- running      office {cur_ver} (current_exe unavailable)"),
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
            match std::fs::read_to_string(&sock) {
                Err(_) => "absent (office not running)",
                Ok(raw) => match raw.trim().parse::<std::net::SocketAddr>() {
                    Ok(addr)
                        if addr.ip().is_loopback()
                            && std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(200)).is_ok() =>
                    {
                        "listening"
                    }
                    _ => "stale (no listener)",
                },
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
                if let Some(b) = antigravity_embedded_hook(&v) {
                    embedded.push(("antigravity", b));
                }
                let events = v.get(AG_PLUGIN).and_then(Value::as_object);
                let present = events.map(|m| m.len()).unwrap_or(0);
                let missing: Vec<&str> = AG_EVENTS
                    .iter()
                    .copied()
                    .filter(|e| !events.is_some_and(|m| m.contains_key(*e)))
                    .collect();
                println!(
                    "{}antigravity  {} [{present}/{} events{}]",
                    ok(missing.is_empty()),
                    ag.display(),
                    AG_EVENTS.len(),
                    if missing.is_empty() { String::new() } else { format!(", missing: {}", missing.join(",")) }
                );
            }
        },
    }

    for (label, bin) in &embedded {
        audit_embedded_hook(label, bin, active_hook.as_deref());
    }

    let codex_dir = std::env::var_os("OFFICE_CODEX_SESSIONS")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex/sessions"));
    println!("   codex        sessions dir {} [{}]", codex_dir.display(), if codex_dir.is_dir() { "present" } else { "absent" });
    let (oh, op) = parse_ollama_endpoint(std::env::var("OLLAMA_HOST").ok().as_deref());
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

    let tdir = paths::claude_dir().join("projects");
    let recent = count_recent_jsonl(&tdir, 0);
    println!("{}transcripts  {} [{recent} modified in the last 2h]", ok(tdir.exists()), tdir.display());
    println!("   permission   timeout {} s ({})", cfg.permission_timeout_s, if cfg.permission_timeout_s > 0 { "approve/deny on" } else { "off" });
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
        assert_eq!(v["hooks"]["PreToolUse"][1]["hooks"][0]["command"], hook_command("claude", hook, ""));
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

    #[test]
    fn extract_hook_bin_parses_quoted_executable() {
        assert_eq!(
            extract_hook_bin("OFFICE_SOURCE=claude '/home/u/office-hook-src/target/release/office-hook' --permission").as_deref(),
            Some("/home/u/office-hook-src/target/release/office-hook")
        );
        assert_eq!(
            extract_hook_bin("OFFICE_SOURCE=claude '/a b/it'\\''s/office-hook'").as_deref(),
            Some("/a b/it's/office-hook")
        );
        assert_eq!(
            extract_hook_bin("\"C:\\Program Files\\office-hook.exe\" --source claude").as_deref(),
            Some("C:\\Program Files\\office-hook.exe")
        );
        let cmd = hook_command("claude", Path::new("/home/u/office-hook-src/bin/office-hook"), " --permission");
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
            { "hooks": [ { "type": "command", "command": hook_command("claude", &other, "") } ] }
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
                hook_command("antigravity", hook, &format!(" --hook-event {ev}"))
            );
        }
        for ev in ["PreToolUse", "PostToolUse"] {
            assert_eq!(h[AG_PLUGIN][ev][0]["matcher"], "*");
            assert_eq!(
                h[AG_PLUGIN][ev][0]["hooks"][0]["command"],
                hook_command("antigravity", hook, &format!(" --hook-event {ev}"))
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
}
