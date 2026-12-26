//! Terminal lifecycle: raw mode, the alternate screen, and putting both back.

use std::io::{self, Stdout};
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

/// RAII guard around raw-mode + the alternate screen. A client that
/// panics must never strand the user's shell in raw/alt
/// mode, so restoration happens both here (`Drop`, for the ordinary exit
/// path) and in the panic hook installed by `init` (for the panicking path,
/// which never reaches `Drop` in time to matter to the user before the
/// panic message prints).
pub struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    pub fn init() -> io::Result<Self> {
        enable_raw_mode()?;
        // If anything below fails, raw mode is already on and possibly the
        // alternate screen too, but no `TerminalGuard` exists yet for `Drop`
        // to clean it up — restore both ourselves before propagating the
        // error. `restore_terminal` is safe to call even if
        // `EnterAlternateScreen` never actually ran: emitting
        // `LeaveAlternateScreen` when not in the alternate screen is a
        // harmless no-op on real terminals.
        SHOWN.store(true, Ordering::SeqCst);
        match Self::init_after_raw_mode() {
            Ok(guard) => Ok(guard),
            Err(err) => {
                let _ = restore_terminal();
                Err(err)
            }
        }
    }

    fn init_after_raw_mode() -> io::Result<Self> {
        let mut stdout = io::stdout();
        // Start from a blank screen even where the alternate screen isn't
        // cleared on entry, so first-run setup text can't show through.
        // Cleared here rather than with `Terminal::clear`, which (since
        // ratatui 0.30) asks the terminal for its cursor position and fails
        // startup outright on one that doesn't answer.
        execute!(
            stdout,
            EnterAlternateScreen,
            // A paste arrives as one `Event::Paste`, not as keystrokes: its
            // newlines would otherwise send each line as a message, and its
            // letters would answer an open approval prompt.
            EnableBracketedPaste,
            // "Alternate scroll": the mouse wheel sends ↑/↓ on this screen,
            // which scroll the transcript — without capturing the mouse,
            // so selecting and copying text still works. Ignored by
            // terminals that don't know it.
            crossterm::style::Print("\x1b[?1007h"),
            crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
            crossterm::cursor::MoveTo(0, 0)
        )?;
        let terminal = Terminal::new(CrosstermBackend::new(stdout))?;
        install_panic_hook();
        Ok(Self { terminal })
    }

    pub fn terminal(&mut self) -> &mut Terminal<CrosstermBackend<Stdout>> {
        &mut self.terminal
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = restore_terminal();
    }
}

/// Whether the terminal is ours, to be put back.
static SHOWN: AtomicBool = AtomicBool::new(false);

/// Puts the terminal back when the program is about to end without dropping
/// its [`TerminalGuard`], as on a signal. Does nothing when no terminal UI is
/// shown.
pub fn put_back() {
    if SHOWN.load(Ordering::SeqCst) {
        let _ = restore_terminal();
    }
}

fn restore_terminal() -> io::Result<()> {
    SHOWN.store(false, Ordering::SeqCst);
    // Both steps are attempted independently — a failure in one must not
    // skip the other, since they restore unrelated pieces of terminal
    // state (raw mode vs. the alternate screen buffer).
    let raw_mode_result = disable_raw_mode();
    let alt_screen_result = write_restore(&mut io::stdout());
    raw_mode_result?;
    alt_screen_result?;
    Ok(())
}

fn write_restore(out: &mut impl io::Write) -> io::Result<()> {
    execute!(out, crossterm::style::Print("\x1b[?1007l"), DisableBracketedPaste, LeaveAlternateScreen, crossterm::cursor::Show)
}

fn install_panic_hook() {
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let _ = restore_terminal();
        original_hook(panic_info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_puts_the_cursor_and_the_screen_back() {
        let mut out = Vec::new();
        write_restore(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("\x1b[?25h"), "cursor: {out:?}");
        assert!(out.contains("\x1b[?1049l") && out.contains("\x1b[?2004l"), "{out:?}");
    }
}
