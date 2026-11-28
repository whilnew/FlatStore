use std::io::{self, Stdout, Write};
use std::sync::Once;

use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

use crate::kitty::{
    check_tmux_passthrough, detect_kitty, encode_delete_all, in_tmux, wrap_tmux_passthrough,
};

static PANIC_HOOK_ONCE: Once = Once::new();

/// Installs a panic hook once that restores terminal state before printing the panic.
pub fn install_panic_hook() {
    PANIC_HOOK_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal_raw();
            prev(info);
        }));
    });
}

fn run_cleanup_steps<F1, F2, F3>(disable_raw: F1, show_cursor: F2, leave_alt: F3)
where
    F1: FnOnce() -> io::Result<()>,
    F2: FnOnce() -> io::Result<()>,
    F3: FnOnce() -> io::Result<()>,
{
    let _ = disable_raw();
    let _ = show_cursor();
    let _ = leave_alt();
}

fn restore_terminal_raw() {
    run_cleanup_steps(
        disable_raw_mode,
        || {
            if detect_kitty() {
                let mut out = io::stdout();
                if in_tmux() {
                    if check_tmux_passthrough() {
                        let _ = out.write_all(&wrap_tmux_passthrough(encode_delete_all()));
                    }
                } else {
                    let _ = out.write_all(encode_delete_all());
                }
                let _ = out.flush();
            }
            execute!(io::stdout(), crossterm::cursor::Show)
        },
        || execute!(io::stdout(), LeaveAlternateScreen),
    );
}

/// RAII guard owning the raw-mode alternate-screen ratatui terminal.
pub struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    pub fn new() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen) {
            restore_terminal_raw();
            return Err(err);
        }
        let backend = CrosstermBackend::new(stdout);
        match Terminal::new(backend) {
            Ok(mut terminal) => {
                if let Err(err) = terminal.hide_cursor() {
                    restore_terminal_raw();
                    return Err(err);
                }
                Ok(Self { terminal })
            }
            Err(err) => {
                restore_terminal_raw();
                Err(err)
            }
        }
    }

    pub fn terminal_mut(&mut self) -> &mut Terminal<CrosstermBackend<Stdout>> {
        &mut self.terminal
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = self.terminal.show_cursor();
        restore_terminal_raw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn cleanup_runs_all_steps_even_if_first_fails() {
        let showed = Cell::new(false);
        let left = Cell::new(false);
        run_cleanup_steps(
            || Err(io::Error::other("raw fail")),
            || {
                showed.set(true);
                Ok(())
            },
            || {
                left.set(true);
                Ok(())
            },
        );
        assert!(showed.get());
        assert!(left.get());
    }
}
