mod app;
mod kitty;
mod terminal;
mod ui;

use std::io;
use std::time::Duration;

use crossterm::event::{self, Event};
use flatstore_core::worker::{WorkerCommand, WorkerHandle};

use crate::app::TuiApp;
use crate::kitty::{detect_kitty, detect_kitty_mode, KittyMode, KittyRenderer};
use crate::terminal::{install_panic_hook, TerminalGuard};

/// Launches the interactive Terminal UI (`ratatui` + `crossterm`).
pub fn run() -> anyhow::Result<()> {
    install_panic_hook();
    let worker = WorkerHandle::spawn();
    let mut guard = TerminalGuard::new()?;
    worker.send(WorkerCommand::LoadCatalog)?;

    let kitty_supported = detect_kitty();
    let (kitty_mode, env_warning) = detect_kitty_mode();
    let mut app = TuiApp::new_with_kitty(kitty_supported);
    app.set_env_warning(env_warning);
    let mut kitty_renderer = KittyRenderer::new_with_mode(kitty_mode);
    let mut dirty = true;

    while !app.should_quit() {
        while let Ok(evt) = worker.receiver().try_recv() {
            app.apply_worker_event(evt);
            for cmd in app.drain_worker_commands() {
                worker.send(cmd)?;
            }
            dirty = true;
        }

        if dirty {
            let mut frame_info = ui::RenderFrameInfo::default();
            guard.terminal_mut().draw(|frame| {
                let ids = if kitty_mode == KittyMode::TmuxPassthrough {
                    Some(kitty_renderer.placeholder_ids())
                } else {
                    None
                };
                frame_info = ui::render_with_placeholders(frame, &mut app, ids);
            })?;
            let needs_redraw = kitty_renderer.sync(
                &mut io::stdout(),
                frame_info.should_render_icons,
                &frame_info.icon_placements,
            )?;
            dirty = needs_redraw;
        }

        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key) => {
                    if let Some(cmd) = app.handle_key(key) {
                        worker.send(cmd)?;
                    }
                    for extra in app.drain_worker_commands() {
                        worker.send(extra)?;
                    }
                    dirty = true;
                }
                Event::Resize(_, _) => {
                    dirty = true;
                }
                _ => {}
            }
        }
    }

    let _ = kitty_renderer.sync(&mut io::stdout(), false, &[]);
    drop(guard);
    worker.shutdown();
    Ok(())
}
