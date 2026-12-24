use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn is_reparse_or_symlink(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || (meta.file_attributes() & 0x0400) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn is_regular_non_link(meta: &std::fs::Metadata) -> bool {
    !is_reparse_or_symlink(meta) && meta.file_type().is_file()
}

pub fn win_system32_exe_from(sysroot: Option<&std::ffi::OsStr>, rel_under_system32: &str) -> PathBuf {
    if let Some(root) = sysroot.filter(|s| !s.is_empty()) {
        let mut p = PathBuf::from(root);
        p.push("System32");
        for seg in rel_under_system32.split(['\\', '/']).filter(|s| !s.is_empty()) {
            p.push(seg);
        }
        p
    } else {
        let name = rel_under_system32
            .split(['\\', '/']).rfind(|s| !s.is_empty())
            .unwrap_or(rel_under_system32);
        PathBuf::from(name)
    }
}

#[cfg(windows)]
pub fn win_system32_exe(rel_under_system32: &str) -> PathBuf {
    let sysroot = std::env::var_os("SystemRoot")
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var_os("WINDIR").filter(|s| !s.is_empty()));
    win_system32_exe_from(sysroot.as_deref(), rel_under_system32)
}

/// Runtime dir for the hook socket / IPC descriptor: $TMPDIR/agent-office-<uid>/ (0700 on Unix).
/// On Unix the default location is verified (not a symlink, owned by us, no group/other access);
/// if it is not, `$XDG_RUNTIME_DIR/agent-office` or a dir under the user cache dir is used instead.
pub fn runtime_dir() -> PathBuf {
    if let Ok(p) = std::env::var("OFFICE_RUNTIME_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    #[cfg(unix)]
    let uid = unsafe { libc::geteuid() }.to_string();
    #[cfg(not(unix))]
    let uid = std::env::var("UID")
        .ok()
        .or_else(|| std::env::var("USER").ok())
        .or_else(|| std::env::var("USERNAME").ok())
        .map(|s| sanitize_id(&s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "u".into());
    #[cfg(windows)]
    {
        let temp_fb = std::env::temp_dir().join(format!("agent-office-{uid}"));
        let Some(primary) = dirs::data_local_dir()
            .or_else(dirs::cache_dir)
            .map(|d| d.join("agent-office").join("run"))
        else {
            return temp_fb;
        };
        if let Ok(m) = std::fs::symlink_metadata(&primary) {
            if (is_reparse_or_symlink(&m) || !m.is_dir())
                && (is_private_dir(&temp_fb) || is_absent(&temp_fb))
            {
                return temp_fb;
            }
        }
        primary
    }
    #[cfg(not(windows))]
    {
        let primary = std::env::temp_dir().join(format!("agent-office-{uid}"));
        #[cfg(unix)]
        {
            if is_private_dir(&primary) || is_absent(&primary) {
                return primary;
            }
            let mut fallbacks = Vec::new();
            if let Some(x) = std::env::var_os("XDG_RUNTIME_DIR").filter(|s| !s.is_empty()) {
                fallbacks.push(PathBuf::from(x).join("agent-office"));
            }
            if let Some(c) = dirs::cache_dir() {
                fallbacks.push(c.join("agent-office").join("run"));
            }
            if let Some(f) = fallbacks.iter().find(|f| is_private_dir(f) || is_absent(f)) {
                return f.clone();
            }
            if let Some(f) = fallbacks.pop() {
                return f;
            }
        }
        primary
    }
}

#[cfg(any(unix, windows))]
fn is_absent(p: &Path) -> bool {
    matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Read-only check: true if `p` is an existing non-symlink directory owned by euid with mode 0700-safe (`mode & 0o077 == 0`).
/// Never mutates permissions.
pub fn is_private_dir(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let Ok(meta) = std::fs::symlink_metadata(p) else {
            return false;
        };
        !meta.file_type().is_symlink()
            && meta.is_dir()
            && meta.uid() == unsafe { libc::geteuid() }
            && (meta.permissions().mode() & 0o077) == 0
    }
    #[cfg(not(unix))]
    {
        std::fs::symlink_metadata(p).is_ok_and(|m| !is_reparse_or_symlink(&m) && m.is_dir())
    }
}

/// Create `p` (if absent) and ensure it is a private `0700` directory owned by euid.
#[cfg(unix)]
fn ensure_private_dir(p: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(p)?;
    let meta = std::fs::symlink_metadata(p)?;
    if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{} is not a private directory owned by this user", p.display()),
        ));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))?;
        let recheck = std::fs::symlink_metadata(p)?;
        if recheck.permissions().mode() & 0o077 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("failed to restrict permissions on {}", p.display()),
            ));
        }
    }
    Ok(())
}

/// Unix socket the TUI listens on; office-hook writes one JSON line per hook event.
/// `$OFFICE_SOCKET` overrides the path (tests, multiple offices).
pub fn hook_socket() -> PathBuf {
    if let Ok(p) = std::env::var("OFFICE_SOCKET") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    runtime_dir().join("office.sock")
}

/// Where the TUI drops "allow"/"deny" for a waiting `office-hook --permission`.
pub fn decisions_dir() -> PathBuf {
    runtime_dir().join("decisions")
}

/// Request id for a Claude PermissionRequest payload: its `tool_use_id`, else a stable FNV-1a hash
/// of the payload's JSON text. office-hook also sends it in the socket line (`request_id`).
pub fn permission_request_id(payload: &serde_json::Value) -> String {
    if let Some(id) = payload.get("tool_use_id").and_then(|v| v.as_str()) {
        if !id.is_empty() {
            return sanitize_id(id);
        }
    }
    let text = serde_json::to_string(payload).unwrap_or_default();
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("req-{h:016x}")
}

/// Keep ids safe as file names.
pub fn sanitize_id(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(128).collect()
}

fn default_config_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".config/agent-office")
}

/// Validate `$OFFICE_CONFIG_DIR` as an advisory preflight check.
/// On Unix, verifies the directory (and any existing `config.toml`) is a non-symlink owned by
/// the current effective user and not group/world-writable; non-Unix platforms only check that the
/// path is absolute. Advisory only (non-TOCTOU).
pub fn validate_config_dir(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute() {
        return Err(format!("OFFICE_CONFIG_DIR must be absolute: {}", dir.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = std::fs::symlink_metadata(dir)
            .map_err(|e| format!("OFFICE_CONFIG_DIR {} unavailable: {e}", dir.display()))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!("OFFICE_CONFIG_DIR {} must be a non-symlink directory", dir.display()));
        }
        let euid = unsafe { libc::geteuid() };
        if meta.uid() != euid || (meta.permissions().mode() & 0o022) != 0 {
            return Err(format!("OFFICE_CONFIG_DIR {} must be owned by current user and not group/world-writable", dir.display()));
        }
        let cfg = dir.join("config.toml");
        if let Ok(cmeta) = std::fs::symlink_metadata(&cfg) {
            if cmeta.file_type().is_symlink()
                || !cmeta.is_file()
                || cmeta.uid() != euid
                || (cmeta.permissions().mode() & 0o022) != 0
            {
                return Err(format!("config.toml in {} must be a non-symlink file owned by current user and not group/world-writable", dir.display()));
            }
        }
    }
    #[cfg(windows)]
    {
        let meta = std::fs::symlink_metadata(dir)
            .map_err(|e| format!("OFFICE_CONFIG_DIR {} unavailable: {e}", dir.display()))?;
        if is_reparse_or_symlink(&meta) || !meta.is_dir() {
            return Err(format!("OFFICE_CONFIG_DIR {} must be a non-reparse directory", dir.display()));
        }
        let cfg = dir.join("config.toml");
        if let Ok(cmeta) = std::fs::symlink_metadata(&cfg) {
            if !is_regular_non_link(&cmeta) {
                return Err(format!("config.toml in {} must be a regular non-reparse file", dir.display()));
            }
        }
    }
    Ok(())
}

fn config_dir_quiet() -> PathBuf {
    if let Ok(raw) = std::env::var("OFFICE_CONFIG_DIR") {
        if !raw.is_empty() {
            let candidate = PathBuf::from(&raw);
            if validate_config_dir(&candidate).is_ok() {
                return candidate;
            }
        }
    }
    default_config_dir()
}

/// Config dir: `$OFFICE_CONFIG_DIR` (when safe) or `~/.config/agent-office`.
pub fn config_dir() -> PathBuf {
    if let Ok(raw) = std::env::var("OFFICE_CONFIG_DIR") {
        if !raw.is_empty() {
            let candidate = PathBuf::from(&raw);
            match validate_config_dir(&candidate) {
                Ok(()) => return candidate,
                Err(msg) => eprintln!("office: warning: {msg}; falling back to default config dir"),
            }
        }
    }
    default_config_dir()
}

/// Config file: `<config_dir>/config.toml`
pub fn config_file() -> PathBuf {
    config_dir().join("config.toml")
}

/// User theme packs dir: `<config_dir>/themes`
pub fn user_themes_dir() -> PathBuf {
    config_dir().join("themes")
}

/// User CEO outfit packs dir: `<config_dir>/outfits`
pub fn outfits_dir() -> PathBuf {
    config_dir().join("outfits")
}

/// User custom sound slots dir: `<config_dir>/sounds`
pub fn sounds_dir() -> PathBuf {
    config_dir().join("sounds")
}

/// Persistent whiteboard file: `<config_dir>/whiteboard.json`
pub fn whiteboard_file() -> PathBuf {
    config_dir().join("whiteboard.json")
}

/// Ensure `runtime_dir()` exists with 0700 permissions on Unix, returning its path.
pub fn ensure_runtime_dir() -> std::io::Result<PathBuf> {
    let dir = runtime_dir();
    #[cfg(unix)]
    {
        ensure_private_dir(&dir)?;
    }
    #[cfg(windows)]
    {
        std::fs::create_dir_all(&dir)?;
        let meta = std::fs::symlink_metadata(&dir)?;
        if is_reparse_or_symlink(&meta) || !meta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{} is not a non-reparse directory", dir.display()),
            ));
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::create_dir_all(&dir)?;
    }
    Ok(dir)
}

/// Atomically write `bytes` to `path` via a unique same-directory temp file (`create_new(true)`).
/// Refuses to write if `path` already exists as a symlink or reparse point.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if is_reparse_or_symlink(&meta) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("refusing to write through symlink: {}", path.display()),
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }

    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = parent.join(format!("{fname}.{}.{seq}.tmp", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    if let Err(e) = replace_file(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    Ok(())
}

#[cfg(unix)]
fn replace_file(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::rename(tmp, dst)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn win_replace_retry_delay_ms(os_err: i32, attempt: usize) -> Option<u64> {
    match os_err {
        32 => [10, 25, 50, 100].get(attempt).copied(),
        5 => [10, 25].get(attempt).copied(),
        _ => None,
    }
}

#[cfg(windows)]
fn replace_file(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let src_w: Vec<u16> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();

    let mut attempt = 0usize;
    loop {
        let ok = unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok != 0 {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        if let Some(delay_ms) = err.raw_os_error().and_then(|code| win_replace_retry_delay_ms(code, attempt)) {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            attempt += 1;
            continue;
        }
        return Err(err);
    }
}

#[cfg(not(any(unix, windows)))]
fn replace_file(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::rename(tmp, dst)
}

fn push_unique(out: &mut Vec<PathBuf>, p: PathBuf) {
    if !p.as_os_str().is_empty() && !out.contains(&p) {
        out.push(p);
    }
}

/// Theme search path:
/// 1. `$OFFICE_CONFIG_DIR/themes` (or `~/.config/agent-office/themes`)
/// 2. `$OFFICE_ASSETS/themes`
/// 3. Bundled themes next to the executable, in `.app/Contents/Resources/assets/themes`, or in `../share/office_mode/assets/themes`
/// 4. Standard system share paths on Unix
pub fn theme_dirs() -> Vec<PathBuf> {
    let user_themes = config_dir_quiet().join("themes");
    let office_assets = std::env::var("OFFICE_ASSETS").ok();
    let mut exes = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        exes.push(exe.clone());
        if let Ok(canon) = std::fs::canonicalize(&exe) {
            if canon != exe {
                exes.push(canon);
            }
        }
    }
    theme_dirs_from(Some(&user_themes), office_assets.as_deref(), &exes)
}

fn theme_dirs_from(user_themes: Option<&Path>, office_assets: Option<&str>, exes: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(ut) = user_themes {
        push_unique(&mut v, ut.to_path_buf());
    }
    if let Some(p) = office_assets.filter(|s| !s.is_empty()) {
        push_unique(&mut v, PathBuf::from(p).join("themes"));
    }
    for exe in exes {
        if let Some(bin_dir) = exe.parent() {
            push_unique(&mut v, bin_dir.join("assets/themes"));
            if let Some(prefix) = bin_dir.parent() {
                if bin_dir.file_name() == Some(std::ffi::OsStr::new("MacOS"))
                    && prefix.file_name() == Some(std::ffi::OsStr::new("Contents"))
                {
                    push_unique(&mut v, prefix.join("Resources/assets/themes"));
                }
                push_unique(&mut v, prefix.join("share/office_mode/assets/themes"));
                push_unique(&mut v, prefix.join("share/agent-office/assets/themes"));
            }
        }
    }
    #[cfg(unix)]
    {
        push_unique(&mut v, PathBuf::from("/opt/homebrew/share/office_mode/assets/themes"));
        push_unique(&mut v, PathBuf::from("/usr/local/share/office_mode/assets/themes"));
    }
    v
}

pub fn claude_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".claude")
}

pub fn agy_run_dir() -> PathBuf {
    run_dir()
}

/// `$OFFICE_RUN_DIR`, else `~/.claude/run`.
pub fn run_dir() -> PathBuf {
    match std::env::var_os("OFFICE_RUN_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => claude_dir().join("run"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_dirs_prioritize_user_env_and_exe_locations() {
        let user_themes = PathBuf::from("/home/u/.config/agent-office/themes");
        let exes = vec![
            PathBuf::from("/usr/local/bin/office"),
            PathBuf::from("/opt/pkg/bin/office"),
            PathBuf::from("/Applications/Agent Office.app/Contents/MacOS/office-desktop"),
        ];
        let dirs = theme_dirs_from(Some(&user_themes), Some("/custom/assets"), &exes);
        assert_eq!(dirs[0], PathBuf::from("/home/u/.config/agent-office/themes"));
        assert_eq!(dirs[1], PathBuf::from("/custom/assets/themes"));
        assert!(dirs.contains(&PathBuf::from("/usr/local/bin/assets/themes")));
        assert!(dirs.contains(&PathBuf::from("/usr/local/share/office_mode/assets/themes")));
        assert!(dirs.contains(&PathBuf::from("/opt/pkg/share/office_mode/assets/themes")));
        assert!(dirs.contains(&PathBuf::from("/Applications/Agent Office.app/Contents/Resources/assets/themes")));
        assert!(!dirs.contains(&PathBuf::from("/usr/local/Resources/assets/themes")));
        // Deduplicated
        let unique: std::collections::HashSet<&PathBuf> = dirs.iter().collect();
        assert_eq!(unique.len(), dirs.len());
    }

    fn test_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!(
            "office-paths-test-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn atomic_write_creates_and_overwrites_cleanly() {
        let dir = test_dir("atomic");
        let target = dir.join("nested/state.json");

        atomic_write(&target, b"first payload").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"first payload");

        atomic_write(&target, b"second payload").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"second payload");

        // Ensure no leftover .tmp files in parent dir.
        let leftover: Vec<_> = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover.is_empty(), "leftover tmp files: {leftover:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_rejects_symlink_destination() {
        let dir = test_dir("symlink");
        let real = dir.join("real.txt");
        let link = dir.join("link.txt");
        std::fs::write(&real, b"untouched").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let err = atomic_write(&link, b"evil").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::read(&real).unwrap(), b"untouched");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn validate_config_dir_rejects_relative_missing_symlink_and_world_writable() {
        use std::os::unix::fs::PermissionsExt;

        assert!(validate_config_dir(Path::new("relative/config")).is_err());

        let base = test_dir("cfg_validate");
        let missing = base.join("does_not_exist");
        assert!(validate_config_dir(&missing).is_err());

        let real = base.join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(validate_config_dir(&real).is_ok());

        let link = base.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(validate_config_dir(&link).is_err());

        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(validate_config_dir(&real).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn is_private_dir_is_read_only_and_rejects_loose_perms() {
        use std::os::unix::fs::PermissionsExt;
        let dir = test_dir("private_ro");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!is_private_dir(&dir));
        let mode_after = std::fs::symlink_metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode_after, 0o755, "is_private_dir must not chmod");

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(is_private_dir(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn win_system32_exe_from_handles_sysroot_segments_and_fallback() {
        use std::ffi::OsStr;

        assert_eq!(
            win_system32_exe_from(Some(OsStr::new("C:\\Windows")), "cmd.exe"),
            PathBuf::from("C:\\Windows").join("System32").join("cmd.exe")
        );
        assert_eq!(
            win_system32_exe_from(
                Some(OsStr::new("C:\\Windows")),
                "WindowsPowerShell\\v1.0\\powershell.exe"
            ),
            PathBuf::from("C:\\Windows")
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        );
        assert_eq!(
            win_system32_exe_from(Some(OsStr::new("C:\\Windows")), "wbem/wmic.exe"),
            PathBuf::from("C:\\Windows").join("System32").join("wbem").join("wmic.exe")
        );
        assert_eq!(win_system32_exe_from(None, "cmd.exe"), PathBuf::from("cmd.exe"));
        assert_eq!(
            win_system32_exe_from(Some(OsStr::new("")), "WindowsPowerShell\\v1.0\\powershell.exe"),
            PathBuf::from("powershell.exe")
        );
        assert_eq!(win_system32_exe_from(None, "wbem/wmic.exe"), PathBuf::from("wmic.exe"));
    }

    #[test]
    fn win_replace_retry_delay_ms_matches_backoff_schedule() {
        assert_eq!(
            (0..5).map(|i| win_replace_retry_delay_ms(32, i)).collect::<Vec<_>>(),
            vec![Some(10), Some(25), Some(50), Some(100), None]
        );
        assert_eq!(
            (0..3).map(|i| win_replace_retry_delay_ms(5, i)).collect::<Vec<_>>(),
            vec![Some(10), Some(25), None]
        );
        assert_eq!(win_replace_retry_delay_ms(2, 0), None);
        assert_eq!(win_replace_retry_delay_ms(183, 0), None);
    }
}
