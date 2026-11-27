/// Returns the Phase 1 placeholder notice for the GUI frontend.
pub fn phase1_notice() -> &'static str {
    "Flat Store GUI (`eframe`/`egui`) is scheduled for Phase 3. Run `flatstore --tui` to use the interactive terminal interface now."
}

/// Runs the GUI frontend (Phase 1 stub).
pub fn run() -> anyhow::Result<()> {
    println!("{}", phase1_notice());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_stub_reports_phase3_notice_without_error() {
        assert!(phase1_notice().contains("Phase 3"));
        assert!(phase1_notice().contains("--tui"));
    }
}
