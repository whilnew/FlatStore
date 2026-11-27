mod cli;

use clap::Parser;

use crate::cli::{resolve_mode, Cli, UiMode};

fn main() -> anyhow::Result<()> {
    let args = Cli::parse();
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let x11 = std::env::var("DISPLAY").ok();

    match resolve_mode(args.gui, args.tui, wayland.as_deref(), x11.as_deref()) {
        UiMode::Gui => flatstore_gui::run(),
        UiMode::Tui => flatstore_tui::run(),
    }
}
