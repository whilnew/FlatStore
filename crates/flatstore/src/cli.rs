use clap::Parser;

/// Target frontend mode selected by flags or display environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiMode {
    Gui,
    Tui,
}

/// Command-line flags for `flatstore`.
#[derive(Debug, Parser)]
#[command(
    name = "flatstore",
    version,
    about = "Flat Store — Lightweight Flatpak Manager"
)]
pub struct Cli {
    /// Force graphical interface mode.
    #[arg(long, conflicts_with = "tui")]
    pub gui: bool,

    /// Force terminal interface mode.
    #[arg(long, conflicts_with = "gui")]
    pub tui: bool,
}

/// Resolves whether to launch GUI or TUI based on CLI flags and display env vars.
pub fn resolve_mode(
    gui: bool,
    tui: bool,
    wayland_display: Option<&str>,
    x11_display: Option<&str>,
) -> UiMode {
    if tui {
        return UiMode::Tui;
    }
    if gui {
        return UiMode::Gui;
    }
    let has_wayland = wayland_display.is_some_and(|v| !v.is_empty());
    let has_x11 = x11_display.is_some_and(|v| !v.is_empty());
    if has_wayland || has_x11 {
        UiMode::Gui
    } else {
        UiMode::Tui
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_flags_and_display_environment() {
        assert_eq!(
            resolve_mode(false, true, Some("wayland-0"), Some(":0")),
            UiMode::Tui
        );
        assert_eq!(resolve_mode(true, false, None, None), UiMode::Gui);
        assert_eq!(
            resolve_mode(false, false, Some("wayland-0"), None),
            UiMode::Gui
        );
        assert_eq!(resolve_mode(false, false, None, Some(":0")), UiMode::Gui);
        assert_eq!(resolve_mode(false, false, Some(""), Some("")), UiMode::Tui);
        assert_eq!(resolve_mode(false, false, None, None), UiMode::Tui);
    }

    #[test]
    fn clap_rejects_conflicting_gui_and_tui_flags() {
        assert!(Cli::try_parse_from(["flatstore", "--gui", "--tui"]).is_err());
    }
}
