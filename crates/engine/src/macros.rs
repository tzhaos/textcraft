//! Relative semantic macro recording, playback, and atomic persistence.
//!
//! Translates editor commands into cursor-relative [`MacroStep`] actions (coalescing
//! consecutive typed characters and converting absolute selection offsets into
//! line-start, line-end, or relative `(d_line, d_col)` movements) so recorded macros
//! replay accurately across arbitrary lines and documents.

use std::path::Path;

use craft_atomic::atomic_write;
use serde::{Deserialize, Serialize};
use textcraft_buffer::{Position, Selection};

use crate::{Command, Document, Engine, EngineError};

const MAX_RECORDED_STEPS: usize = 4_096;
const MAX_PLAYBACK_ITERATIONS: usize = 10_000;

/// One cursor-relative replayable editing step inside a recorded macro.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroStep {
    /// Insert or replace text at all active selections/carets.
    InsertText(String),
    /// Backspace at every active cursor.
    DeleteBackward,
    /// Forward-delete at every active cursor.
    DeleteForward,
    /// Move caret to column 0 of the current line (optionally extending selection).
    MoveLineStart { extend: bool },
    /// Move caret to the end of the current line (optionally extending selection).
    MoveLineEnd { extend: bool },
    /// Move caret by a signed line/column delta (optionally extending selection).
    MoveRelative { d_line: isize, d_col: isize, extend: bool },
    /// Replay a position-independent engine [`Command`] directly.
    Command(Command),
}

/// On-disk JSON payload for persisting the user's most recently recorded macro.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedMacro {
    version: u32,
    steps: Vec<MacroStep>,
}

/// Stateful macro recorder & player owned by the workbench.
#[derive(Clone, Debug, Default)]
pub struct MacroRecorder {
    recording: bool,
    current: Vec<MacroStep>,
    last_macro: Vec<MacroStep>,
}

impl MacroRecorder {
    /// Returns `true` while actively recording user edits.
    #[must_use]
    pub const fn is_recording(&self) -> bool {
        self.recording
    }

    /// Returns `true` if a completed macro with at least one step is ready to replay.
    #[must_use]
    pub fn has_macro(&self) -> bool {
        !self.last_macro.is_empty()
    }

    /// Number of steps in the active recording (when recording) or last saved macro.
    #[must_use]
    pub fn step_count(&self) -> usize {
        if self.recording { self.current.len() } else { self.last_macro.len() }
    }

    /// Starts or stops macro recording. Returns `true` when recording just started, `false` when stopped.
    pub fn toggle_recording(&mut self) -> bool {
        if self.recording {
            self.recording = false;
            if !self.current.is_empty() {
                self.last_macro = std::mem::take(&mut self.current);
            }
            false
        } else {
            self.recording = true;
            self.current.clear();
            true
        }
    }

    /// Records one command executed on `doc_before` (captured immediately prior to execution).
    pub fn record_command(&mut self, command: &Command, doc_before: Option<&Document>) {
        if !self.recording || self.current.len() >= MAX_RECORDED_STEPS {
            return;
        }
        let Some(step) = translate_command(command, doc_before) else {
            return;
        };
        // Coalesce consecutive typed text chunks into a single InsertText step.
        if let (Some(MacroStep::InsertText(prev)), MacroStep::InsertText(next)) = (self.current.last_mut(), &step) {
            prev.push_str(next);
            return;
        }
        self.current.push(step);
    }

    /// Replays the last recorded macro `times` times on `engine`, returning completed iterations.
    pub fn play(&self, engine: &mut Engine, times: usize) -> Result<usize, EngineError> {
        if self.last_macro.is_empty() || times == 0 {
            return Ok(0);
        }
        let capped = times.min(MAX_PLAYBACK_ITERATIONS);
        let mut completed = 0usize;
        for _ in 0..capped {
            self.execute_once(engine)?;
            completed += 1;
        }
        Ok(completed)
    }

    /// Replays the last recorded macro repeatedly until the primary caret reaches the last line
    /// and stops advancing (or hits the safety iteration cap).
    pub fn play_until_eof(&self, engine: &mut Engine) -> Result<usize, EngineError> {
        if self.last_macro.is_empty() {
            return Ok(0);
        }
        let mut completed = 0usize;
        for _ in 0..MAX_PLAYBACK_ITERATIONS {
            let before = engine.active_document().map(|d| (d.buffer.selections().primary().head, d.buffer.len_chars(), d.buffer.len_lines()));
            self.execute_once(engine)?;
            completed += 1;
            let after = engine.active_document().map(|d| (d.buffer.selections().primary().head, d.buffer.len_chars(), d.buffer.len_lines()));
            let Some((head_after, len_after, lines_after)) = after else {
                break;
            };
            let caret_line = engine.active_document().and_then(|d| d.buffer.char_to_line(head_after).ok()).unwrap_or(0);
            let unchanged = before == Some((head_after, len_after, lines_after));
            if unchanged || (caret_line + 1 >= lines_after && head_after >= len_after) {
                break;
            }
        }
        Ok(completed)
    }

    fn execute_once(&self, engine: &mut Engine) -> Result<(), EngineError> {
        for step in &self.last_macro {
            match step {
                MacroStep::InsertText(text) => {
                    let _ = engine.execute(Command::EditSelections { text: text.clone() })?;
                }
                MacroStep::DeleteBackward => {
                    let _ = engine.execute(Command::DeleteSelections { backward: true })?;
                }
                MacroStep::DeleteForward => {
                    let _ = engine.execute(Command::DeleteSelections { backward: false })?;
                }
                MacroStep::MoveLineStart { extend } => {
                    apply_relative_move(engine, |_doc, pos| Position::new(pos.line, 0), *extend)?;
                }
                MacroStep::MoveLineEnd { extend } => {
                    apply_relative_move(
                        engine,
                        |doc, pos| {
                            let len = doc.buffer.line_len_chars_without_eol(pos.line).unwrap_or(0);
                            Position::new(pos.line, len)
                        },
                        *extend,
                    )?;
                }
                MacroStep::MoveRelative { d_line, d_col, extend } => {
                    let dl = *d_line;
                    let dc = *d_col;
                    apply_relative_move(
                        engine,
                        |doc, pos| {
                            let max_line = doc.buffer.len_lines().saturating_sub(1);
                            let next_line = apply_delta(pos.line, dl).min(max_line);
                            let line_len = doc.buffer.line_len_chars_without_eol(next_line).unwrap_or(0);
                            let next_col = apply_delta(pos.col, dc).min(line_len);
                            Position::new(next_line, next_col)
                        },
                        *extend,
                    )?;
                }
                MacroStep::Command(cmd) => {
                    let _ = engine.execute(cmd.clone())?;
                }
            }
        }
        Ok(())
    }

    /// Saves the last completed macro atomically to `path`.
    pub fn save_last_macro(&self, path: &Path) {
        if self.last_macro.is_empty() {
            return;
        }
        let payload = PersistedMacro { version: 1, steps: self.last_macro.clone() };
        if let Ok(bytes) = serde_json::to_vec_pretty(&payload) {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = atomic_write(path, &bytes);
        }
    }

    /// Loads a previously persisted macro from `path`, ignoring missing or corrupt files cleanly.
    pub fn load_last_macro(&mut self, path: &Path) {
        let Ok(raw) = std::fs::read(path) else {
            return;
        };
        if let Ok(payload) = serde_json::from_slice::<PersistedMacro>(&raw)
            && !payload.steps.is_empty()
        {
            self.last_macro = payload.steps;
        }
    }
}

fn apply_delta(base: usize, delta: isize) -> usize {
    if delta >= 0 { base.saturating_add(delta.unsigned_abs()) } else { base.saturating_sub(delta.unsigned_abs()) }
}

fn apply_relative_move(engine: &mut Engine, compute: impl FnOnce(&Document, Position) -> Position, extend: bool) -> Result<(), EngineError> {
    let next_sel = {
        let Some(doc) = engine.active_document() else {
            return Err(EngineError::NoActiveDocument);
        };
        let sel = doc.buffer.selections().primary();
        let pos = doc.buffer.char_to_position(sel.head).unwrap_or_default();
        let target_pos = compute(doc, pos);
        let head = doc.buffer.position_to_char(target_pos).unwrap_or(sel.head);
        if extend { Selection::new(sel.anchor, head) } else { Selection::caret(head) }
    };
    let _ = engine.execute(Command::SetSelection { selection: next_sel })?;
    Ok(())
}

fn translate_command(command: &Command, doc_before: Option<&Document>) -> Option<MacroStep> {
    match command {
        Command::ReplaceRange { start, end, text } => {
            if text.is_empty() {
                let caret = doc_before.map_or(*end, |d| d.buffer.selections().primary().head);
                if *start < caret && *end == caret { Some(MacroStep::DeleteBackward) } else { Some(MacroStep::DeleteForward) }
            } else {
                Some(MacroStep::InsertText(text.clone()))
            }
        }
        Command::EditSelections { text } => Some(MacroStep::InsertText(text.clone())),
        Command::DeleteSelections { backward } => Some(if *backward { MacroStep::DeleteBackward } else { MacroStep::DeleteForward }),
        Command::SetSelection { selection } => {
            let doc = doc_before?;
            let old = doc.buffer.selections().primary();
            if *selection == old {
                return None;
            }
            let old_pos = doc.buffer.char_to_position(old.head).ok()?;
            let new_pos = doc.buffer.char_to_position(selection.head).ok()?;
            let extend = !selection.is_empty() && selection.anchor == old.anchor;
            let line_len = doc.buffer.line_len_chars_without_eol(new_pos.line).unwrap_or(0);
            if old_pos.line == new_pos.line && new_pos.col == 0 && old_pos.col > 0 {
                return Some(MacroStep::MoveLineStart { extend });
            }
            if old_pos.line == new_pos.line && new_pos.col == line_len && new_pos.col > old_pos.col {
                return Some(MacroStep::MoveLineEnd { extend });
            }
            let d_line = new_pos.line as isize - old_pos.line as isize;
            let d_col = new_pos.col as isize - old_pos.col as isize;
            Some(MacroStep::MoveRelative { d_line, d_col, extend })
        }
        Command::DuplicateLines
        | Command::MoveLines { .. }
        | Command::DeleteLines
        | Command::SortLines { .. }
        | Command::TrimTrailingWhitespace
        | Command::RemoveEmptyLines
        | Command::FormatJson { .. }
        | Command::AlignByDelimiter { .. }
        | Command::TransformCase { .. }
        | Command::ToggleLineComment
        | Command::SelectNextOccurrence
        | Command::SelectAllOccurrences
        | Command::AddCursorVertical { .. } => Some(MacroStep::Command(command.clone())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use textcraft_buffer::{Position, Selection};

    use super::MacroRecorder;
    use crate::{Command, Engine};

    #[test]
    fn records_relative_line_macro_and_replays_multiple_times() {
        let mut engine = Engine::new();
        let _ = engine.execute(Command::InsertText { char_idx: 0, text: "alpha\nbeta\ngamma".to_owned() });
        let _ = engine.execute(Command::SetSelection { selection: Selection::caret(0) });

        let mut rec = MacroRecorder::default();
        assert!(rec.toggle_recording());

        // Type "- ", jump to end, type ";", move down 1 line and to column 0.
        let steps =
            [Command::ReplaceRange { start: 0, end: 0, text: "-".to_owned() }, Command::ReplaceRange { start: 1, end: 1, text: " ".to_owned() }];
        for cmd in steps {
            rec.record_command(&cmd, engine.active_document());
            let _ = engine.execute(cmd);
        }
        let end_off = engine.active_document().and_then(|d| d.buffer.position_to_char(Position::new(0, 7)).ok()).unwrap_or(0);
        let cmd_end = Command::SetSelection { selection: Selection::caret(end_off) };
        rec.record_command(&cmd_end, engine.active_document());
        let _ = engine.execute(cmd_end);

        let cmd_semi = Command::ReplaceRange { start: end_off, end: end_off, text: ";".to_owned() };
        rec.record_command(&cmd_semi, engine.active_document());
        let _ = engine.execute(cmd_semi);

        let line1_start = engine.active_document().and_then(|d| d.buffer.position_to_char(Position::new(1, 0)).ok()).unwrap_or(0);
        let cmd_down = Command::SetSelection { selection: Selection::caret(line1_start) };
        rec.record_command(&cmd_down, engine.active_document());
        let _ = engine.execute(cmd_down);

        assert!(!rec.toggle_recording());
        assert!(rec.has_macro());

        // Replay twice for lines "beta" and "gamma".
        let ran = rec.play(&mut engine, 2);
        assert_eq!(ran.ok(), Some(2));
        let text = engine.active_document().map(|d| d.buffer.text()).unwrap_or_default();
        assert_eq!(text, "- alpha;\n- beta;\n- gamma;");
    }
}
