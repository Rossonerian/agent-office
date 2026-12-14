//! Terminal capability detection for any-terminal rendering.

use crate::config::TerminalConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorDepth {
    TrueColor,
    Color256,
    Color16,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlyphMode {
    Unicode,
    Ascii,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Multiplexer {
    None,
    Tmux,
    Screen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderProtocol {
    Auto,
    Halfblocks,
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermCaps {
    pub color: ColorDepth,
    pub glyphs: GlyphMode,
    pub multiplexer: Multiplexer,
    pub protocol: RenderProtocol,
    pub reduced_motion: bool,
    pub is_dumb: bool,
}

impl Default for TermCaps {
    fn default() -> Self {
        Self {
            color: ColorDepth::TrueColor,
            glyphs: GlyphMode::Unicode,
            multiplexer: Multiplexer::None,
            protocol: RenderProtocol::Auto,
            reduced_motion: false,
            is_dumb: false,
        }
    }
}

/// Environment snapshot for pure `TermCaps::detect(env, cfg)` testing.
#[derive(Debug, Clone, Default)]
pub struct TermEnv {
    pub term: Option<String>,
    pub colorterm: Option<String>,
    pub no_color: Option<String>,
    pub tmux: Option<String>,
    pub sty: Option<String>,
    pub no_motion: Option<String>,
}

impl TermEnv {
    pub fn from_process() -> Self {
        Self {
            term: std::env::var("TERM").ok(),
            colorterm: std::env::var("COLORTERM").ok(),
            no_color: std::env::var("NO_COLOR").ok(),
            tmux: std::env::var("TMUX").ok(),
            sty: std::env::var("STY").ok(),
            no_motion: std::env::var("NO_MOTION").ok(),
        }
    }
}

impl TermCaps {
    pub fn detect(env: &TermEnv, cfg: &TerminalConfig) -> Self {
        let term = env.term.as_deref().unwrap_or("");
        let is_dumb = term.eq_ignore_ascii_case("dumb") || term.is_empty();

        let multiplexer = if env.tmux.as_deref().is_some_and(|v| !v.is_empty()) {
            Multiplexer::Tmux
        } else if env.sty.as_deref().is_some_and(|v| !v.is_empty()) || term.starts_with("screen") {
            Multiplexer::Screen
        } else {
            Multiplexer::None
        };

        let color = match cfg.color.as_deref() {
            Some("truecolor") => ColorDepth::TrueColor,
            Some("256") => ColorDepth::Color256,
            Some("16") => ColorDepth::Color16,
            Some("mono") => ColorDepth::Mono,
            _ => {
                if env.no_color.as_deref().is_some_and(|v| !v.is_empty()) || is_dumb {
                    ColorDepth::Mono
                } else if env
                    .colorterm
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case("truecolor") || v.eq_ignore_ascii_case("24bit"))
                {
                    ColorDepth::TrueColor
                } else if term.contains("256color") {
                    ColorDepth::Color256
                } else {
                    ColorDepth::Color16
                }
            }
        };

        let glyphs = match cfg.glyphs.as_deref() {
            Some("ascii") => GlyphMode::Ascii,
            Some("unicode") => GlyphMode::Unicode,
            _ => {
                if is_dumb {
                    GlyphMode::Ascii
                } else {
                    GlyphMode::Unicode
                }
            }
        };

        let protocol = match cfg.protocol.as_deref() {
            Some("text") => RenderProtocol::Text,
            Some("halfblocks") => RenderProtocol::Halfblocks,
            _ => {
                if is_dumb {
                    RenderProtocol::Text
                } else if multiplexer == Multiplexer::Screen {
                    RenderProtocol::Halfblocks
                } else {
                    RenderProtocol::Auto
                }
            }
        };

        let reduced_motion =
            cfg.reduced_motion || env.no_motion.as_deref().is_some_and(|v| !v.is_empty() && v != "0");

        Self {
            color,
            glyphs,
            multiplexer,
            protocol,
            reduced_motion,
            is_dumb,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_no_color_and_dumb() {
        let env = TermEnv {
            term: Some("dumb".into()),
            no_color: Some("1".into()),
            ..Default::default()
        };
        let caps = TermCaps::detect(&env, &TerminalConfig::default());
        assert_eq!(caps.color, ColorDepth::Mono);
        assert_eq!(caps.glyphs, GlyphMode::Ascii);
        assert_eq!(caps.protocol, RenderProtocol::Text);
        assert!(caps.is_dumb);
    }

    #[test]
    fn detect_truecolor_and_tmux() {
        let env = TermEnv {
            term: Some("tmux-256color".into()),
            colorterm: Some("truecolor".into()),
            tmux: Some("/tmp/tmux-1000/default,1,0".into()),
            ..Default::default()
        };
        let caps = TermCaps::detect(&env, &TerminalConfig::default());
        assert_eq!(caps.color, ColorDepth::TrueColor);
        assert_eq!(caps.multiplexer, Multiplexer::Tmux);
        assert_eq!(caps.protocol, RenderProtocol::Auto);
    }

    #[test]
    fn detect_screen_forces_halfblocks() {
        let env = TermEnv {
            term: Some("screen-256color".into()),
            sty: Some("1234.pts-0.host".into()),
            ..Default::default()
        };
        let caps = TermCaps::detect(&env, &TerminalConfig::default());
        assert_eq!(caps.multiplexer, Multiplexer::Screen);
        assert_eq!(caps.protocol, RenderProtocol::Halfblocks);
        assert_eq!(caps.color, ColorDepth::Color256);
    }

    #[test]
    fn detect_no_motion_and_config_overrides() {
        let env = TermEnv {
            term: Some("xterm-256color".into()),
            no_motion: Some("1".into()),
            ..Default::default()
        };
        let cfg = TerminalConfig {
            color: Some("16".into()),
            glyphs: Some("ascii".into()),
            protocol: Some("text".into()),
            reduced_motion: false,
        };
        let caps = TermCaps::detect(&env, &cfg);
        assert_eq!(caps.color, ColorDepth::Color16);
        assert_eq!(caps.glyphs, GlyphMode::Ascii);
        assert_eq!(caps.protocol, RenderProtocol::Text);
        assert!(caps.reduced_motion);
    }
}
