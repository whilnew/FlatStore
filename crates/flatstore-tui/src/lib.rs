mod app;
mod kitty;
mod sixel;
mod terminal;
mod ui;

use std::io;
use std::time::Duration;

use crossterm::event::{self, Event};
use flatstore_core::worker::{WorkerCommand, WorkerHandle};

use crate::app::TuiApp;
use crate::kitty::{detect_terminal_graphics, KittyMode, KittyRenderer};
use crate::sixel::{query_cell_pixel_size, SixelRenderer, TerminalGraphics};
use crate::terminal::{install_panic_hook, TerminalGuard};

/// Launches the interactive Terminal UI (`ratatui` + `crossterm`).
pub fn run() -> anyhow::Result<()> {
    install_panic_hook();
    let worker = WorkerHandle::spawn();
    let mut guard = TerminalGuard::new()?;
    worker.send(WorkerCommand::LoadCatalog)?;

    let (graphics, kitty_mode, env_warning) = detect_terminal_graphics();
    if graphics.is_supported() {
        worker.send(WorkerCommand::FetchPromoIcon)?;
    }
    let mut app = TuiApp::new_with_graphics(graphics);
    app.set_env_warning(env_warning);
    let mut kitty_renderer = KittyRenderer::new_with_mode(kitty_mode);
    let mut sixel_renderer = SixelRenderer::new(graphics == TerminalGraphics::Foot);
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
            sixel_renderer.clear_previous(&mut io::stdout())?;
            let mut frame_info = ui::RenderFrameInfo::default();
            guard.terminal_mut().draw(|frame| {
                let ids = if kitty_mode == KittyMode::TmuxPassthrough {
                    Some(kitty_renderer.placeholder_ids())
                } else {
                    None
                };
                frame_info = ui::render_with_placeholders(frame, &mut app, ids);
            })?;
            dirty = if graphics == TerminalGraphics::Foot {
                sixel_renderer.draw(
                    &mut io::stdout(),
                    frame_info.should_render_icons,
                    &frame_info.icon_placements,
                    query_cell_pixel_size(),
                )?;
                false
            } else {
                kitty_renderer.sync(
                    &mut io::stdout(),
                    frame_info.should_render_icons,
                    &frame_info.icon_placements,
                )?
            };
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

    let _ = sixel_renderer.clear_previous(&mut io::stdout());
    let _ = kitty_renderer.sync(&mut io::stdout(), false, &[]);
    drop(guard);
    worker.shutdown();
    Ok(())
}
