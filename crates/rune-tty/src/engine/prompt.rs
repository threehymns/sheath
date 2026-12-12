//! Whether the shell sits at an empty prompt, read back out of libghostty: the OSC 133 mark,
//! the input cells on the prompt line the cursor sits in, and the input cells on the cursor's
//! own row. A range look walks the rows twice — once row-only to find the last prompt row,
//! then checking cells only from there to the cursor — so a screen full of finished prompts
//! is not cell-checked. A cursor-only look (what `at_prompt` and `sync_prompt` need) skips
//! the range walk and checks only the cursor row.

use ghostty_vt::render::{CellIterator, Dirty, RowIterator, Snapshot};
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
        let (prompt_input, cursor_input) = self.scan_prompt(true);
        self.line_has_input = cursor_input;
        PromptProbe {
            marked: true,
            prompt_input,
            cursor_input,
            input_since_prompt: self.input_since_prompt,
            ready: !prompt_input,
        }
    }

    /// A probe a gate declined before any scan: nothing was read, so both input readings
    /// report typed and `ready` is false, whatever the last synced fields held.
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
    ///
    /// Honest cost: while marked and nothing was typed through the pane, this pays one render
    /// update and one row walk to the cursor on every drain that changed (and every
    /// [`feed`](Engine::feed)) — the cursor row's echo is the record of input the pane did
    /// not send itself, so `line_has_input` cannot simply go stale. Once input was written
    /// (`input_since_prompt`), the scan is skipped and the line reports typed: `at_prompt`
    /// already declines on the flag alone, `line_has_input` has no other reader, and
    /// [`prompt_probe`](Engine::prompt_probe) does its own scan, so the walk could only
    /// re-derive that the prompt is no longer empty — per keystroke echo, at O(cursor row)
    /// FFI steps apiece, on top of the render update the pane's fill then pays again. A mark
    /// newly seen clears the flag in `refresh_marked` before this gate, so the next prompt
    /// cycle is scanned again.
    pub fn sync_prompt(&mut self) {
        let marked = self.refresh_marked();
        if !marked {
            self.line_has_input = false;
        } else if self.input_since_prompt {
            self.line_has_input = true;
        } else {
            self.line_has_input = self.scan_prompt(false).1;
        }
    }

    /// Reads the prompt mark, starting a prompt cycle (clearing `input_since_prompt`) when a
    /// mark is newly seen, and returns it. Writes no other prompt field.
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
        self.scan_prompt(true).0
    }

    /// One render update and a walk to the cursor, reading input cells. With `want_range`,
    /// cells are checked from the last prompt row onward and the snapshot is marked dirty in
    /// full afterwards — reading the rows consumed its dirty state, so the next fill reads
    /// the screen in full rather than trusting rows this look skipped. Without it, only the
    /// cursor row's cells are checked and nothing is marked dirty, as
    /// [`sync_prompt`](Engine::sync_prompt) needs. The pair is (typed on the prompt line,
    /// typed on the cursor row); a prompt line that cannot be read reports typed, and so
    /// does a cursor row that cannot be read (or was never reached), while an error on any
    /// other row does not stop the search for the cursor row.
    fn scan_prompt(&mut self, want_range: bool) -> (bool, bool) {
        let Ok(snapshot) = self.render.update(&self.vt) else {
            return (true, true);
        };
        let found = prompt_scan_in(&snapshot, want_range);
        if want_range {
            let _ = snapshot.set_dirty(Dirty::Full);
        }
        found
    }
}

/// Whether the prompt the cursor sits in has typed input on it, and whether the cursor row
/// does, in one snapshot look, in two phases. Phase one (range looks only) walks rows without
/// checking any cells and records the last prompt row at or above the cursor, which bounds
/// the current prompt — earlier prompts are finished commands whose cells are never read.
/// Phase two checks cells only from that row to the cursor (or only on the cursor row, when
/// `want_range` is false).
///
/// Errors never abort the walk: an unreadable row is skipped and the search for the cursor
/// row continues. What an error costs depends on where it landed — it makes the prompt-line
/// reading report typed, and it makes the cursor reading report typed only when the cursor
/// row itself could not be read or reached, so `at_prompt`'s conjunction declines on an
/// unknown cursor row but not on an unknown finished row.
fn prompt_scan_in(snapshot: &Snapshot<'_>, want_range: bool) -> (bool, bool) {
    let Some(cursor) = snapshot.cursor_viewport().ok().flatten() else {
        return (true, true);
    };
    let target = i32::from(cursor.y);
    let mut start = None;
    let mut unknown = false;
    if want_range {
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
                Err(_) => {
                    unknown = true;
                    if is_cursor {
                        cursor_unknown = true;
                    }
                }
            }
        }
        if in_range && row_input {
            range_input = true;
        }
        if is_cursor {
            cursor_input = row_input;
        }
    }
    let cursor_input = cursor_unknown || !cursor_found || cursor_input;
    let prompt_input = unknown || (want_range && start.is_none()) || range_input;
    (prompt_input, cursor_input)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::sync::Arc;

    use rune::Waker;

    use super::Engine;

    /// Input written at a marked prompt closes the gate before its echo — and without the
    /// scan that used to re-derive it from the still-empty cursor row. The echo arriving
    /// changes nothing, and the next prompt cycle scans again.
    #[test]
    fn sync_prompt_skips_the_scan_once_input_is_typed() {
        let dir = std::env::temp_dir();
        let wake: Waker = Arc::new(|| {});
        let mut engine =
            Engine::spawn(&dir, 40, 10, (8.0, 16.0), 2.0, crate::theme(true), wake)
                .expect("a shell on a pty");
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(engine.at_prompt(), "an empty marked prompt is followable");

        engine.write(b"x");
        engine.sync_prompt();
        assert!(
            engine.line_has_input,
            "typed input reports typed with no echo on the cursor row to scan"
        );
        assert!(!engine.at_prompt(), "typed input is not an empty prompt");

        engine.feed(b"x");
        assert!(
            !engine.at_prompt(),
            "the echo of typed input is not an empty prompt either"
        );

        engine.feed(b"\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(
            engine.at_prompt(),
            "the next empty prompt is scanned and followable again"
        );
        engine.kill();
    }
}
