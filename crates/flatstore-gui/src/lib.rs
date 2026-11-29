/// Returns whether the native GUI frontend is implemented and launchable.
pub fn is_available() -> bool {
    false
}

/// Returns the Phase 3 schedule notice for the GUI frontend.
pub fn phase1_notice() -> &'static str {
    "Flat Store GUI (`eframe`/`egui`) is scheduled for Phase 3. Run `flatstore --tui` to use the interactive terminal interface now."
}

/// Attempts to launch the GUI frontend, returning an error if unavailable or no display exists.
pub fn run() -> anyhow::Result<()> {
    let has_wayland = std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty());
    let has_x11 = std::env::var("DISPLAY").is_ok_and(|v| !v.is_empty());
    if !has_wayland && !has_x11 {
        anyhow::bail!(
            "Cannot start GUI: no graphical display environment detected (WAYLAND_DISPLAY and DISPLAY are unset)."
        );
    }
    anyhow::bail!("Cannot start GUI: {}", phase1_notice());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_stub_returns_error_when_forced() {
        assert!(!is_available());
        assert!(phase1_notice().contains("Phase 3"));
        assert!(phase1_notice().contains("--tui"));
        assert!(run().is_err());
    }
}
