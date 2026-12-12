//! Whether the shell sits at an empty prompt, read back out of libghostty in one pass: the OSC
//! 133 mark, the input cells on the prompt line the cursor sits in, and the input cells on the
//! cursor's own row. One render update and one walk to the cursor serve all three, where asking
//! both questions separately updated the render state twice and walked the rows three times.

use ghostty_vt::render::{CellIterator, Dirty, RowIterator, Snapshot};
use ghostty_vt::screen::{CellSemanticContent, RowSemanticPrompt};

use super::Engine;

/// One look at the prompt, as [`prompt_probe`](Engine::prompt_probe) read it.
pub struct PromptProbe {
    /// libghostty reported the cursor at an OSC 133 prompt (A seen, no command running).
    pub marked: bool,
    /// An input cell holding a character sits on the prompt line (the last prompt row at or
    /// above the cursor, or a continuation below it up to the cursor). Also true when that
    /// cannot be read — unknown counts as typed, so a caller errs toward leaving the line alone.
    pub prompt_input: bool,
    /// An input cell holding a character sits on the cursor's own row.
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
    /// Reads the prompt state in one pass and refreshes the prompt fields exactly as
    /// [`sync_prompt`](Engine::sync_prompt) does: a mark newly seen starts a prompt cycle, so
    /// input typed at the last one no longer counts. The row walk to the cursor resets
    /// `prompt_input` at each prompt row, accumulates input cells from that row onward, and
    /// reports the cursor row's own input separately, so the two readings the follow-up `cd`
    /// gates on — the prompt line's and the cursor line's — come from the one walk.
    pub fn prompt_probe(&mut self) -> PromptProbe {
        let marked = self.vt.is_cursor_at_prompt().unwrap_or(false);
        if marked && !self.prompt_marked {
            self.input_since_prompt = false;
        }
        self.prompt_marked = marked;
        if !marked {
            self.line_has_input = false;
            return PromptProbe {
                marked,
                prompt_input: true,
                cursor_input: false,
                input_since_prompt: self.input_since_prompt,
                ready: false,
            };
        }
        let (prompt_input, cursor_input) = self.scan_prompt(true);
        self.line_has_input = cursor_input;
        let ready = !self.exited
            && !self.tracking
            && matches!(
                self.vt.active_screen(),
                Ok(ghostty_vt::screen::Screen::Primary)
            )
            && marked
            && !prompt_input;
        PromptProbe {
            marked,
            prompt_input,
            cursor_input,
            input_since_prompt: self.input_since_prompt,
            ready,
        }
    }

    /// Whether the shell sits at an empty prompt: libghostty's OSC 133 mark (A seen, no
    /// command running through C/D) and nothing typed since it — neither written through
    /// [`write`](Engine::write) nor echoed into the cursor line's input cells. A shell that
    /// never marks its prompts is never at one, so a follow-up `cd` declines into it.
    pub fn at_prompt(&mut self) -> bool {
        let probe = self.prompt_probe();
        probe.marked && !probe.input_since_prompt && !probe.cursor_input
    }

    /// Refreshes the prompt mark from libghostty and the cursor line from the screen. A mark
    /// newly seen starts a prompt cycle, so input typed at the last one no longer counts;
    /// a mark missed because a whole command cycle arrived in one chunk keeps its input
    /// marked, which declines a follow-up rather than typing into the wrong line.
    pub fn sync_prompt(&mut self) {
        let marked = self.vt.is_cursor_at_prompt().unwrap_or(false);
        if marked && !self.prompt_marked {
            self.input_since_prompt = false;
        }
        self.prompt_marked = marked;
        self.line_has_input = marked && self.scan_prompt(false).1;
    }

    /// Whether typing at the pane would reach a shell sitting at an empty prompt: the
    /// primary screen, no mouse-tracking program in front, the cursor in a semantic prompt
    /// (OSC 133), and nothing typed on its line yet. Anything unknown — a shell without
    /// prompt marks, a program holding the screen — is not ready, so a caller that types
    /// for the user (following a folder) leaves the shell where it is instead of guessing.
    pub fn shell_input_ready(&mut self) -> bool {
        self.prompt_probe().ready
    }

    /// Whether anything is typed on the prompt line the cursor sits on: an input cell (OSC
    /// 133) holding a character, on the prompt row or a continuation below it up to the
    /// cursor. `true` also when that cannot be read — unknown counts as typed, so a caller
    /// that acts on the answer errs toward leaving the line alone.
    pub fn prompt_has_input(&mut self) -> bool {
        self.scan_prompt(true).0
    }

    /// One render update and one row walk to the cursor, reading input cells. With
    /// `want_range`, every row from the last prompt row onward is checked and the snapshot is
    /// marked dirty in full afterwards — reading the rows consumed its dirty state, so the
    /// next fill reads the screen in full rather than trusting rows this look skipped. Without
    /// it, only the cursor row's cells are checked, as [`sync_prompt`](Engine::sync_prompt)
    /// needs. The pair is (typed on the prompt line, typed on the cursor row); a prompt line
    /// that cannot be read reports typed, a cursor row that cannot be read reports clean.
    fn scan_prompt(&mut self, want_range: bool) -> (bool, bool) {
        let Ok(snapshot) = self.render.update(&self.vt) else {
            return (true, false);
        };
        let found = prompt_scan_in(&snapshot, want_range);
        if want_range {
            let _ = snapshot.set_dirty(Dirty::Full);
        }
        found
    }
}

/// Whether the prompt the cursor sits in has typed input on it, and whether the cursor row
/// does, in one snapshot look: the last prompt row at or above the cursor bounds the current
/// prompt (earlier prompts are finished commands), and any input cell from there to the cursor
/// row is a partial line. With `want_range` false the earlier rows are walked without checking
/// their cells, since only the cursor row's answer is kept.
fn prompt_scan_in(snapshot: &Snapshot<'_>, want_range: bool) -> (bool, bool) {
    let Some(cursor) = snapshot.cursor_viewport().ok().flatten() else {
        return (true, false);
    };
    let target = i32::from(cursor.y);
    let Ok(mut rows_iter) = RowIterator::new() else {
        return (true, false);
    };
    let Ok(mut iter) = rows_iter.update(snapshot) else {
        return (true, false);
    };
    let Ok(mut cells_iter) = CellIterator::new() else {
        return (true, false);
    };
    let mut in_prompt = false;
    let mut prompt_input = false;
    let mut unknown = false;
    let mut cursor_input = false;
    while let Some(row) = iter.next() {
        let y = match row.viewport_y() {
            Ok(y) => y,
            Err(_) => {
                unknown = true;
                break;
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
            in_prompt = true;
            prompt_input = false;
        }
        if !(want_range && in_prompt) && y != target {
            continue;
        }
        let Ok(mut cells) = cells_iter.update(row) else {
            unknown = true;
            break;
        };
        let mut row_input = false;
        while let Some(cell) = cells.next() {
            match cell.raw_cell() {
                Ok(raw) => {
                    if raw
                        .semantic_content()
                        .unwrap_or(CellSemanticContent::Output)
                        == CellSemanticContent::Input
                        && raw.codepoint().unwrap_or(0) != 0
                    {
                        row_input = true;
                        break;
                    }
                }
                Err(_) => unknown = true,
            }
        }
        if in_prompt && row_input {
            prompt_input = true;
        }
        if y == target {
            cursor_input = row_input;
        }
    }
    (unknown || !in_prompt || prompt_input, cursor_input)
}
