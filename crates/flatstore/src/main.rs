// Flat Store — Lightweight Flatpak Manager
// Copyright (C) 2026 Phạm Minh Duy (whilnew)
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

mod cli;

use clap::Parser;

use crate::cli::{resolve_mode, Cli, UiMode};

fn main() -> anyhow::Result<()> {
    let args = Cli::parse();
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let x11 = std::env::var("DISPLAY").ok();

    match resolve_mode(
        args.gui,
        args.tui,
        flatstore_gui::is_available(),
        wayland.as_deref(),
        x11.as_deref(),
    ) {
        UiMode::Gui => flatstore_gui::run(),
        UiMode::Tui => flatstore_tui::run(),
    }
}
