mod app;
mod kitty;
mod terminal;
mod ui;

use std::time::Duration;

use crossterm::event::{self, Event};
use flatstore_core::worker::{WorkerCommand, WorkerHandle};

use crate::app::TuiApp;
use crate::terminal::{install_panic_hook, TerminalGuard};

/// Launches the interactive Terminal UI (`ratatui` + `crossterm`).
pub fn run() -> anyhow::Result<()> {
    install_panic_hook();
    let mut guard = TerminalGuard::new()?;
    let worker = WorkerHandle::spawn();
    worker.send(WorkerCommand::LoadCatalog)?;

    let mut app = TuiApp::new();
    let mut dirty = true;

    while !app.should_quit() {
        while let Ok(evt) = worker.receiver().try_recv() {
            app.apply_worker_event(evt);
            dirty = true;
        }

        if dirty {
            guard.terminal_mut().draw(|frame| ui::render(frame, &mut app))?;
            dirty = false;
        }

        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key) => {
                    if let Some(cmd) = app.handle_key(key) {
                        worker.send(cmd)?;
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

    worker.shutdown();
    Ok(())
}
