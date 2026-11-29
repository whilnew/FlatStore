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

/// Resolves whether to launch GUI or TUI based on CLI flags, GUI availability, and display env.
///
/// - `--tui` always selects TUI.
/// - `--gui` strictly forces GUI (never falls back to TUI; errors if GUI cannot start).
/// - No flags: uses GUI when available and a graphical display is present, else falls back to TUI.
pub fn resolve_mode(
    gui: bool,
    tui: bool,
    gui_available: bool,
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
    if gui_available && (has_wayland || has_x11) {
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
            resolve_mode(false, true, true, Some("wayland-0"), Some(":0")),
            UiMode::Tui
        );
        // --gui strictly forces Gui even with no display or unavailable GUI
        assert_eq!(resolve_mode(true, false, false, None, None), UiMode::Gui);
        assert_eq!(
            resolve_mode(true, false, true, None, None),
            UiMode::Gui
        );
        // No flags: uses GUI only if gui_available && display exists, else falls back to TUI
        assert_eq!(
            resolve_mode(false, false, false, Some("wayland-0"), None),
            UiMode::Tui
        );
        assert_eq!(
            resolve_mode(false, false, true, Some("wayland-0"), None),
            UiMode::Gui
        );
        assert_eq!(
            resolve_mode(false, false, true, None, Some(":0")),
            UiMode::Gui
        );
        assert_eq!(
            resolve_mode(false, false, true, Some(""), Some("")),
            UiMode::Tui
        );
        assert_eq!(resolve_mode(false, false, true, None, None), UiMode::Tui);
    }

    #[test]
    fn clap_rejects_conflicting_gui_and_tui_flags() {
        assert!(Cli::try_parse_from(["flatstore", "--gui", "--tui"]).is_err());
    }
}
