use ghostty_vt::render::{CellIteration, CellIterator, Dirty, RowIterator, Snapshot};
use ghostty_vt::screen::{CellSemanticContent, RowSemanticPrompt};

use super::Engine;

/// One look at the prompt, as [`prompt_probe`](Engine::prompt_probe) read it.
pub struct PromptProbe {
    /// libghostty reported the cursor at an OSC 133 prompt (A seen, no command running).
    pub marked: bool,
    /// An input cell holding a character sits on the prompt line (the last prompt row at or
    /// above the cursor, or a continuation below it up to the cursor). Also true when that
    /// cannot be read or a readiness gate declined the look — unknown counts as typed, so a
    /// caller errs toward leaving the line alone.
    pub prompt_input: bool,
    /// An input cell holding a character sits on the cursor's own row. Also true when that
    /// row cannot be read or the look was declined, so a conjunction on it declines too.
    pub cursor_input: bool,
    /// Input was written since this prompt began, through [`write`](Engine::write) or a key in
    /// `send_key`, before any echo came back: a half-typed command.
    pub input_since_prompt: bool,
    /// Typing at the pane would reach a shell at an empty prompt: the primary screen, no
    /// mouse-tracking program in front, the cursor marked at a prompt, and nothing typed on
    /// its line yet.
    pub ready: bool,
}

impl Engine {
    /// Reads the prompt state and refreshes the prompt fields exactly as
    /// [`sync_prompt`](Engine::sync_prompt) does: a mark newly seen starts a prompt cycle, so
    /// input typed at the last one no longer counts. The range walk reports the prompt line's
    /// input and the cursor row's own input separately, so the two readings the follow-up `cd`
    /// gates on — the prompt line's and the cursor line's — come from the one look.
    ///
    /// The readiness gates run first, in [`shell_input_ready`](Engine::shell_input_ready)'s old
    /// order: an exited, mouse-tracking, or alternate-screen pane declines before the prompt
    /// mark is read or any field is written, and an unmarked cursor declines before the scan.
    /// A declined look therefore pays no render update and forces no `Dirty::Full`, as the
    /// early returns it replaces did.
    pub fn prompt_probe(&mut self) -> PromptProbe {
        if self.exited
            || self.tracking
            || !matches!(
                self.vt.active_screen(),
                Ok(ghostty_vt::screen::Screen::Primary)
            )
        {
            return self.declined_probe();
        }
        if !self.refresh_marked() {
            self.line_has_input = false;
            return self.declined_probe();
        }
        let (prompt_input, cursor_input) = self.scan_prompt();
        self.line_has_input = cursor_input;
        PromptProbe {
            marked: true,
            prompt_input,
            cursor_input,
            input_since_prompt: self.input_since_prompt,
            ready: !prompt_input,
        }
    }

    fn declined_probe(&self) -> PromptProbe {
        PromptProbe {
            marked: false,
            prompt_input: true,
            cursor_input: true,
            input_since_prompt: self.input_since_prompt,
            ready: false,
        }
    }

    /// Whether the shell sits at an empty prompt: libghostty's OSC 133 mark (A seen, no
    /// command running through C/D) and nothing typed since it — neither written through
    /// [`write`](Engine::write) nor echoed into the cursor line's input cells. A shell that
    /// never marks its prompts is never at one, so a follow-up `cd` declines into it. The
    /// look is [`sync_prompt`](Engine::sync_prompt)'s cursor-only scan, so a marked call
    /// forces no `Dirty::Full` the way the prompt-line range look does; a cursor row that
    /// cannot be read counts as typed, so the conjunction declines on it.
    pub fn at_prompt(&mut self) -> bool {
        self.sync_prompt();
        self.prompt_marked && !self.input_since_prompt && !self.line_has_input
    }

    /// Refreshes the prompt mark from libghostty and the cursor line from the screen. A mark
    /// newly seen starts a prompt cycle, so input typed at the last one no longer counts;
    /// a mark missed because a whole command cycle arrived in one chunk keeps its input
    /// marked, which declines a follow-up rather than typing into the wrong line.
    pub fn sync_prompt(&mut self) {
        let marked = self.refresh_marked();
        self.line_has_input = marked && self.scan_cursor_row();
    }

    fn refresh_marked(&mut self) -> bool {
        let marked = self.vt.is_cursor_at_prompt().unwrap_or(false);
        if marked && !self.prompt_marked {
            self.input_since_prompt = false;
        }
        self.prompt_marked = marked;
        marked
    }

    /// Whether typing at the pane would reach a shell sitting at an empty prompt: the
    /// primary screen, no mouse-tracking program in front, the cursor in a semantic prompt
    /// (OSC 133), and nothing typed on its line yet. Anything unknown — a shell without
    /// prompt marks, a program holding the screen — is not ready, so a caller that types
    /// for the user (following a folder) leaves the shell where it is instead of guessing.
    /// The gates run in their old order before anything is scanned or synced: an exited,
    /// tracking, alternate-screen, or unmarked pane returns `false` with no render update,
    /// no prompt-field writes, and no forced dirty.
    pub fn shell_input_ready(&mut self) -> bool {
        if self.exited || self.tracking {
            return false;
        }
        if !matches!(
            self.vt.active_screen(),
            Ok(ghostty_vt::screen::Screen::Primary)
        ) {
            return false;
        }
        if !self.vt.is_cursor_at_prompt().unwrap_or(false) {
            return false;
        }
        !self.prompt_has_input()
    }

    /// Whether anything is typed on the prompt line the cursor sits on: an input cell (OSC
    /// 133) holding a character, on the prompt row or a continuation below it up to the
    /// cursor. `true` also when that cannot be read — unknown counts as typed, so a caller
    /// that acts on the answer errs toward leaving the line alone.
    pub fn prompt_has_input(&mut self) -> bool {
        self.scan_prompt().0
    }

    fn scan_prompt(&mut self) -> (bool, bool) {
        let Ok(snapshot) = self.render.update(&self.vt) else {
            return (true, true);
        };
        let found = prompt_scan_in(&snapshot);
        let _ = snapshot.set_dirty(Dirty::Full);
        found
    }

    fn scan_cursor_row(&mut self) -> bool {
        let Ok(snapshot) = self.render.update(&self.vt) else {
            return true;
        };
        cursor_row_has_input(&snapshot)
    }
}

fn prompt_scan_in(snapshot: &Snapshot<'_>) -> (bool, bool) {
    let Some(cursor) = snapshot.cursor_viewport().ok().flatten() else {
        return (true, true);
    };
    let target = i32::from(cursor.y);
    let mut start = None;
    let mut unknown = false;
    let Ok(mut rows_iter) = RowIterator::new() else {
        return (true, true);
    };
    let Ok(mut iter) = rows_iter.update(snapshot) else {
        return (true, true);
    };
    while let Some(row) = iter.next() {
        let y = match row.viewport_y() {
            Ok(y) => y,
            Err(_) => {
                unknown = true;
                continue;
            }
        };
        if y > target {
            break;
        }
        let is_prompt = match row.raw_row() {
            Ok(raw) => match raw.semantic_prompt() {
                Ok(RowSemanticPrompt::Prompt) => true,
                Ok(_) => false,
                Err(_) => {
                    unknown = true;
                    false
                }
            },
            Err(_) => {
                unknown = true;
                false
            }
        };
        if is_prompt {
            start = Some(y);
        }
    }
    let Ok(mut rows_iter) = RowIterator::new() else {
        return (true, true);
    };
    let Ok(mut iter) = rows_iter.update(snapshot) else {
        return (true, true);
    };
    let Ok(mut cells_iter) = CellIterator::new() else {
        return (true, true);
    };
    let mut range_input = false;
    let mut cursor_input = false;
    let mut cursor_found = false;
    let mut cursor_unknown = false;
    while let Some(row) = iter.next() {
        let y = match row.viewport_y() {
            Ok(y) => y,
            Err(_) => {
                unknown = true;
                continue;
            }
        };
        if y > target {
            break;
        }
        let in_range = matches!(start, Some(s) if y >= s);
        let is_cursor = y == target;
        if !in_range && !is_cursor {
            continue;
        }
        if is_cursor {
            cursor_found = true;
        }
        let Ok(mut cells) = cells_iter.update(row) else {
            unknown = true;
            if is_cursor {
                cursor_unknown = true;
            }
            continue;
        };
        let (input, cell_unknown) = row_input(&mut cells);
        if cell_unknown {
            unknown = true;
            if is_cursor {
                cursor_unknown = true;
            }
        }
        if in_range && input {
            range_input = true;
        }
        if is_cursor {
            cursor_input = input;
        }
    }
    let cursor_input = cursor_unknown || !cursor_found || cursor_input;
    let prompt_input = unknown || start.is_none() || range_input;
    (prompt_input, cursor_input)
}

fn cursor_row_has_input(snapshot: &Snapshot<'_>) -> bool {
    let Some(cursor) = snapshot.cursor_viewport().ok().flatten() else {
        return true;
    };
    let target = i32::from(cursor.y);
    let Ok(mut rows_iter) = RowIterator::new() else {
        return true;
    };
    let Ok(mut iter) = rows_iter.update(snapshot) else {
        return true;
    };
    let Ok(mut cells_iter) = CellIterator::new() else {
        return true;
    };
    while let Some(row) = iter.next() {
        let y = match row.viewport_y() {
            Ok(y) => y,
            Err(_) => continue,
        };
        if y > target {
            break;
        }
        if y != target {
            continue;
        }
        let Ok(mut cells) = cells_iter.update(row) else {
            return true;
        };
        let (input, unknown) = row_input(&mut cells);
        return input || unknown;
    }
    true
}

fn row_input(cells: &mut CellIteration<'_>) -> (bool, bool) {
    let mut input = false;
    let mut unknown = false;
    while let Some(cell) = cells.next() {
        match cell.raw_cell() {
            Ok(raw) => {
                if raw
                    .semantic_content()
                    .unwrap_or(CellSemanticContent::Output)
                    == CellSemanticContent::Input
                    && raw.codepoint().unwrap_or(0) != 0
                {
                    input = true;
                    break;
                }
            }
            Err(_) => unknown = true,
        }
    }
    (input, unknown)
}
