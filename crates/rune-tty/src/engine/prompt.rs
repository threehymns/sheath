//! Whether the shell sits at an empty prompt, read back out of libghostty: the OSC 133 mark,
//! the input cells on the prompt line the cursor sits in, and the input cells on the cursor's
//! own row. A range look walks the rows twice — once row-only to find the last prompt row,
//! then checking cells only from there to the cursor — so a screen full of finished prompts
//! is not cell-checked. A cursor-only look (what `at_prompt` and `sync_prompt` need) skips
//! the range walk and checks only the cursor row.

use ghostty_vt::render::{CellIterator, RowIterator, Snapshot};
use ghostty_vt::screen::{CellSemanticContent, RowSemanticPrompt};

use super::Engine;

/// Tracks OSC 133 semantic prompt marks in the byte stream as it is parsed, so a prompt cycle
/// that starts and finishes inside one parse batch still clears the input typed at the last
/// prompt. libghostty only exposes the final cursor-at-prompt state, which is true both before
/// and after a fast command's C/D/A marks; the scanner sees the transition between them.
///
/// At ground only ESC starts a sequence: libghostty decodes ground bytes as UTF-8 and ignores
/// C1 controls that arrive that way, so a UTF-8 continuation byte such as the 0x9d in `Ý` is
/// text, not an OSC introducer. C1 introducers are recognized only inside an escape sequence,
/// matching the VT parser.
#[derive(Default)]
pub(super) struct PromptMarks {
    state: ScanState,
    payload: [u8; 6],
    len: u8,
    marked: bool,
    /// Absolute stream index where the current escape sequence began.
    start: u64,
    /// Absolute stream index where the current OSC sequence began.
    osc_start: u64,
}

#[derive(Clone, Copy, Default)]
enum ScanState {
    #[default]
    Ground,
    Escape,
    Osc,
    OscEscape,
    String,
    StringEscape,
}

#[derive(Clone, Copy)]
enum PromptMark {
    Start,
    InputStart,
    OutputStart,
    CommandEnd,
}

impl PromptMarks {
    /// Scans `bytes` for OSC 133 marks and returns the stream index where the last new prompt
    /// cycle began: a prompt or input mark seen while the previous state was not at a prompt.
    /// A repeated prompt mark while already marked (a redraw) does not count, so input whose
    /// echo has not arrived stays protected. `base` is the stream index of `bytes[0]`.
    pub(super) fn scan(&mut self, bytes: &[u8], base: u64) -> Option<u64> {
        let mut started = None;
        for (offset, &byte) in bytes.iter().enumerate() {
            let pos = base.saturating_add(offset as u64);
            match self.state {
                ScanState::Ground => {
                    if byte == 0x1b {
                        self.state = ScanState::Escape;
                        self.start = pos;
                    }
                }
                ScanState::Escape => match byte {
                    b']' | 0x9d => self.begin_osc(self.start),
                    b'P' | 0x90 | b'X' | b'^' | b'_' | 0x98 | 0x9e | 0x9f => {
                        self.state = ScanState::String;
                    }
                    0x1b => {}
                    0x18 | 0x1a | 0x9c => self.state = ScanState::Ground,
                    _ => self.state = ScanState::Ground,
                },
                ScanState::Osc => match byte {
                    0x07 => {
                        if self.finish_osc() {
                            started = Some(self.osc_start);
                        }
                    }
                    0x18 | 0x1a => {
                        self.state = ScanState::Ground;
                        self.len = 0;
                    }
                    0x1b => {
                        self.state = ScanState::OscEscape;
                        self.start = pos;
                    }
                    _ if byte >= 0x20 && usize::from(self.len) < self.payload.len() => {
                        self.payload[usize::from(self.len)] = byte;
                        self.len += 1;
                    }
                    _ => {}
                },
                ScanState::OscEscape => match byte {
                    b'\\' => {
                        if self.finish_osc() {
                            started = Some(self.osc_start);
                        }
                    }
                    b']' | 0x9d => self.begin_osc(self.start),
                    b'P' | 0x90 | b'X' | b'^' | b'_' | 0x98 | 0x9e | 0x9f => {
                        self.state = ScanState::String;
                    }
                    0x1b => {}
                    0x18 | 0x1a | 0x9c => self.state = ScanState::Ground,
                    _ => self.state = ScanState::Ground,
                },
                ScanState::String => match byte {
                    0x9c | 0x18 | 0x1a => self.state = ScanState::Ground,
                    0x1b => {
                        self.state = ScanState::StringEscape;
                        self.start = pos;
                    }
                    _ => {}
                },
                ScanState::StringEscape => match byte {
                    b'\\' => self.state = ScanState::Ground,
                    b']' | 0x9d => self.begin_osc(self.start),
                    b'P' | 0x90 | b'X' | b'^' | b'_' | 0x98 | 0x9e | 0x9f => {
                        self.state = ScanState::String;
                    }
                    0x1b => {}
                    0x18 | 0x1a | 0x9c => self.state = ScanState::Ground,
                    _ => self.state = ScanState::Ground,
                },
            }
        }
        started
    }

    /// Keeps the scanner's prompt state aligned with libghostty's after a sync, so a mark the
    /// scanner could not see (or a reset) does not leave the two disagreeing.
    pub(super) fn set_marked(&mut self, marked: bool) {
        self.marked = marked;
    }

    fn begin_osc(&mut self, start: u64) {
        self.state = ScanState::Osc;
        self.len = 0;
        self.osc_start = start;
    }

    fn finish_osc(&mut self) -> bool {
        let payload = &self.payload[..usize::from(self.len)];
        let mark = if payload == b"133;A" || payload == b"133;A;" {
            Some(PromptMark::Start)
        } else if payload == b"133;B" || payload == b"133;B;" {
            Some(PromptMark::InputStart)
        } else if payload == b"133;C" || payload == b"133;C;" {
            Some(PromptMark::OutputStart)
        } else if payload == b"133;D" || payload == b"133;D;" {
            Some(PromptMark::CommandEnd)
        } else {
            None
        };
        self.state = ScanState::Ground;
        self.len = 0;
        let Some(mark) = mark else {
            return false;
        };
        match mark {
            PromptMark::Start | PromptMark::InputStart => {
                let started = !self.marked;
                self.marked = true;
                started
            }
            PromptMark::OutputStart | PromptMark::CommandEnd => {
                self.marked = false;
                false
            }
        }
    }
}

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
    /// mouse-tracking program in front, the cursor marked at a prompt, and nothing typed since
    /// the prompt began.
    pub ready: bool,
}

impl Engine {
    /// Reads the prompt state and refreshes the prompt fields exactly as
    /// [`sync_prompt`](Engine::sync_prompt) does: a mark newly seen starts a prompt cycle, so
    /// input typed at the last one no longer counts. The range walk reports the prompt line's
    /// input and the cursor row's own input separately, so the two readings the follow-up `cd`
    /// gates on — the prompt line's and the cursor line's — come from the one look.
    ///
    /// The readiness gates run first: an exited, mouse-tracking, or alternate-screen pane
    /// declines before the prompt mark is read or any field is written, and an unmarked cursor
    /// declines before the scan. A declined look therefore pays no render update.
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
            ready: !prompt_input && !self.input_since_prompt,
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
    /// look is [`sync_prompt`](Engine::sync_prompt)'s cursor-only scan; a cursor row that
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
    /// Honest cost: while marked, this pays one render update and one row walk to the cursor
    /// on every drain that changed (and every [`feed`](Engine::feed)) — the cursor row's
    /// echo is the record of typed input, so `line_has_input` cannot simply go stale. It
    /// cell-checks only that row, though, and skips the scan entirely when unmarked, so the
    /// range walk [`prompt_has_input`](Engine::prompt_has_input) needs stays out of it.
    pub fn sync_prompt(&mut self) {
        let marked = self.refresh_marked();
        self.line_has_input = marked && self.scan_prompt(false).1;
    }

    /// Reads the prompt mark, starting a prompt cycle (clearing `input_since_prompt`) when a
    /// mark is newly seen, and returns it. Writes no other prompt field.
    fn refresh_marked(&mut self) -> bool {
        let marked = self.vt.is_cursor_at_prompt().unwrap_or(false);
        if marked && !self.prompt_marked {
            self.input_since_prompt = false;
        }
        self.prompt_marked = marked;
        self.prompt_marks.set_marked(marked);
        marked
    }

    /// Whether typing at the pane would reach a shell sitting at an empty prompt: the
    /// primary screen, no mouse-tracking program in front, the cursor in a semantic prompt
    /// (OSC 133), and nothing typed since the prompt began. Anything unknown — a shell without
    /// prompt marks, a program holding the screen — is not ready, so a caller that types
    /// for the user (following a folder) leaves the shell where it is instead of guessing.
    /// The gates run before anything is scanned or synced: an exited, tracking,
    /// alternate-screen, unmarked, or typed-at pane returns `false` with no render update,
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
        if self.input_since_prompt {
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
    /// cells are checked from the last prompt row onward; without it, only the cursor row's
    /// cells are checked, as [`sync_prompt`](Engine::sync_prompt) needs. The pair is (typed
    /// on the prompt line, typed on the cursor row); a prompt line that cannot be read reports
    /// typed, and so does a cursor row that cannot be read (or was never reached), while an
    /// error on any other row does not stop the search for the cursor row.
    fn scan_prompt(&mut self, want_range: bool) -> (bool, bool) {
        let Ok(snapshot) = self.render.update(&self.vt) else {
            return (true, true);
        };
        prompt_scan_in(&snapshot, want_range)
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
