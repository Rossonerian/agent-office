//! office: terminal agent office. See docs/DESIGN.md. main.rs is owned by workstream C.
use office::{app, cli};

const USAGE: &str = "\
office (office_mode): pixel-art terminal office for your AI coding agents

USAGE:
    office                      run the office (live sources)
    office demo                 run with synthetic agents (no hooks needed)
    office desktop [--demo] [--reduced-motion]
                                launch the native desktop app
    office setup [--yes] [--permission]
                                interactive onboarding: install hooks and check integrations
    office cleanup-legacy [--apply]
                                audit (or with --apply, remove) legacy office binaries in user dirs
    office import theme|sprite|ceo-outfit|sound ...
                                import custom themes, sprites, CEO outfits, or WAV sounds
    office install-hooks [--claude] [--antigravity] [--opencode] [--permission] [--uninstall]
                                install (or remove) the office-hook entries
    office doctor               check hooks, OpenCode plugin, socket, themes, desktop, audio, outfits, whiteboard, router, terminal and config
    office config               validate config.toml and print the effective settings
    office -h | --help          show this help
    office -V | --version       show the version

GLOBAL FLAGS (before or after subcommand):
    --text                      force text-mode dashboard (no pixel graphics)
    --ascii                     use ASCII box/icon glyphs instead of Unicode
    --color=<auto|truecolor|256|16|mono>
                                override terminal color depth
    --reduced-motion            freeze animations and slow UI repaint cadence

KEYS (in the office): q quit · ↑↓/jk select · enter details · a/d approve/deny
    Space actions palette · x cancel · K kill idle · o resume · p dispatch · f follow-up
    r/i reports/inbox · b whiteboard · m sound · t/T themes · v view menu · s sidebar
    n notifications · c clear alerts · L labels · ? help

CONFIG: ~/.config/agent-office/config.toml (override dir with $OFFICE_CONFIG_DIR)";

fn apply_color_flag(val: &str, cfg: &mut office_core::config::Config) -> Result<(), String> {
    match val {
        "auto" => {
            cfg.terminal.color = None;
            Ok(())
        }
        "truecolor" | "256" | "16" | "mono" => {
            cfg.terminal.color = Some(val.to_string());
            Ok(())
        }
        other => Err(format!(
            "office: unknown --color value {other:?} (expected auto, truecolor, 256, 16, or mono)"
        )),
    }
}

fn parse_cli_args(raw: &[String], cfg: &mut office_core::config::Config) -> Result<Vec<String>, String> {
    let mut rest = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let arg = &raw[i];
        if arg == "--text" {
            cfg.terminal.protocol = Some("text".into());
        } else if arg == "--ascii" {
            cfg.terminal.glyphs = Some("ascii".into());
        } else if arg == "--reduced-motion" {
            cfg.terminal.reduced_motion = true;
        } else if let Some(val) = arg.strip_prefix("--color=") {
            apply_color_flag(val, cfg)?;
        } else if arg == "--color" {
            let Some(val) = raw.get(i + 1) else {
                return Err("office: --color requires a value (auto, truecolor, 256, 16, or mono)".into());
            };
            apply_color_flag(val, cfg)?;
            i += 1;
        } else {
            rest.push(arg.clone());
        }
        i += 1;
    }
    Ok(rest)
}

fn main() -> anyhow::Result<()> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.iter().any(|a| a == "-h" || a == "--help" || a == "help") {
        println!("{USAGE}");
        return Ok(());
    }
    if raw_args.iter().any(|a| a == "-V" || a == "--version") {
        println!("office {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut cfg = office_core::config::Config::load();
    let args = match parse_cli_args(&raw_args, &mut cfg) {
        Ok(rest) => rest,
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    };
    match args.first().map(String::as_str) {
        Some("desktop") => cli::launch_desktop(
            args[1..].iter().any(|a| a == "--demo"),
            cfg.terminal.reduced_motion,
        ),
        Some("import") => cli::import_asset(&args[1..]),
        Some("setup") => cli::setup(
            args[1..].iter().any(|a| a == "--yes" || a == "-y"),
            args[1..].iter().any(|a| a == "--permission"),
        ),
        Some("cleanup-legacy") => cli::cleanup_legacy(args[1..].iter().any(|a| a == "--apply")),
        Some("install-hooks") => {
            let sub = &args[1..];
            let selected = sub.iter().any(|a| matches!(a.as_str(), "--claude" | "--antigravity" | "--opencode"));
            cli::install_hooks(
                sub.iter().any(|a| a == "--claude") || !selected,
                sub.iter().any(|a| a == "--antigravity") || !selected,
                sub.iter().any(|a| a == "--opencode"),
                sub.iter().any(|a| a == "--uninstall"),
                sub.iter().any(|a| a == "--permission"),
            )
        }
        Some("doctor") => cli::doctor_with(&cfg),
        Some("config") => {
            let path = office_core::paths::config_file();
            match std::fs::read_to_string(&path) {
                Err(_) => println!("# {} not found: using defaults", path.display()),
                Ok(s) => match toml::from_str::<office_core::config::Config>(&s) {
                    Ok(_) => println!("# {}: OK", path.display()),
                    Err(e) => {
                        eprintln!("# {}: INVALID, so the office falls back to defaults\n{e}", path.display());
                        std::process::exit(1);
                    }
                },
            }
            println!("{}", toml::to_string_pretty(&cfg)?);
            Ok(())
        }
        Some("demo") => app::run(cfg, true),
        None => app::run(cfg, false),
        Some(other) => {
            eprintln!("office: unknown command {other:?}\n\n{USAGE}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn global_flags_parse_before_and_after_subcommands() {
        let mut cfg = office_core::config::Config::default();
        let rest = parse_cli_args(&s(&["--text"]), &mut cfg).unwrap();
        assert!(rest.is_empty());
        assert_eq!(cfg.terminal.protocol.as_deref(), Some("text"));

        let mut cfg = office_core::config::Config::default();
        let rest = parse_cli_args(&s(&["--ascii", "demo"]), &mut cfg).unwrap();
        assert_eq!(rest, s(&["demo"]));
        assert_eq!(cfg.terminal.glyphs.as_deref(), Some("ascii"));

        let mut cfg = office_core::config::Config::default();
        let rest = parse_cli_args(
            &s(&["demo", "--text", "--reduced-motion", "--color=256"]),
            &mut cfg,
        )
        .unwrap();
        assert_eq!(rest, s(&["demo"]));
        assert_eq!(cfg.terminal.protocol.as_deref(), Some("text"));
        assert_eq!(cfg.terminal.color.as_deref(), Some("256"));
        assert!(cfg.terminal.reduced_motion);

        let mut cfg = office_core::config::Config::default();
        cfg.terminal.color = Some("16".into());
        let rest = parse_cli_args(&s(&["--color=auto", "setup", "--yes", "--permission"]), &mut cfg).unwrap();
        assert_eq!(rest, s(&["setup", "--yes", "--permission"]));
        assert_eq!(cfg.terminal.color, None);

        let mut cfg = office_core::config::Config::default();
        let rest = parse_cli_args(&s(&["cleanup-legacy", "--apply", "--ascii"]), &mut cfg).unwrap();
        assert_eq!(rest, s(&["cleanup-legacy", "--apply"]));
        assert_eq!(cfg.terminal.glyphs.as_deref(), Some("ascii"));
    }

    #[test]
    fn unknown_color_flag_returns_error_for_exit_2() {
        let mut cfg = office_core::config::Config::default();
        assert!(parse_cli_args(&s(&["--color=bogus"]), &mut cfg).is_err());
        assert!(parse_cli_args(&s(&["demo", "--color=rgb"]), &mut cfg).is_err());
        assert!(parse_cli_args(&s(&["--color"]), &mut cfg).is_err());
    }
}
