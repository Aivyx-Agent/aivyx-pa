//! How far the open strip is scrolled, and whether it follows new text.

use aivyx_desk::Board;
use aivyx_line::Id;
use aivyx_line::tui::Scroll;

/// Rows one press of an arrow key (or a third of a wheel notch) scrolls.
const STEP: usize = 3;

#[derive(Default)]
pub(crate) struct Page {
    pub scroll: Scroll,
    /// The strip open at the last frame, to notice when it changes.
    drawn: Option<Id>,
    /// Keep the newest rows of the open page in view.
    follow: bool,
}

impl Page {
    /// Call before drawing: another strip starts at its top, and the reply
    /// being written stays at its end.
    pub fn keep_up(&mut self, board: &Board) {
        let open = board.open_id();
        if open != self.drawn {
            self.drawn = open;
            self.follow = !board.is_picked() && open.is_some() && open == board.reply();
            self.scroll.offset = 0;
        }
        if self.follow {
            self.scroll.offset = usize::MAX;
        }
    }

    /// The next frame starts afresh.
    pub fn forget(&mut self) {
        self.drawn = None;
    }

    /// Scrolls the open page. Reading back stops it following new text.
    pub fn scroll_by(&mut self, board: &mut Board, rows: isize) {
        self.follow = false;
        let last = self.scroll.total.saturating_sub(self.scroll.shown);
        let to = self.scroll.offset.min(last).saturating_add_signed(rows);
        // The end is wherever it is once drawn: the page may have less room
        // by then, and its last line must still be on screen.
        self.scroll.offset = if rows > 0 && to >= last { usize::MAX } else { to };
        if board.line.signable().is_none()
            && let Some(id) = board.line.open().map(|s| s.id)
        {
            board.pick(id);
        }
    }

    pub fn scroll_page(&mut self, board: &mut Board, down: bool) {
        if board.open_id().is_none() {
            return board.go(true);
        }
        let rows = self.scroll.shown.saturating_sub(1).max(1) as isize;
        self.scroll_by(board, if down { rows } else { -rows });
    }

    /// An arrow key: scrolls the open page, and at its end opens the strip
    /// after it.
    pub fn arrow(&mut self, board: &mut Board, down: bool) {
        let last = self.scroll.total.saturating_sub(self.scroll.shown);
        let at = self.scroll.offset.min(last);
        let more = if down { at < last } else { at > 0 };
        if board.open_id().is_some() && more {
            self.scroll_by(board, if down { STEP as isize } else { -(STEP as isize) });
        } else {
            board.go(down);
        }
    }
}
