//! High-FPS virtual-scrolled text editor canvas (`EditorView`) built on `egui` and `craft-theme` tokens.
//!
//! Only visible rows are laid out into `egui::Galley` instances each frame, enabling smooth editing
//! of very large files while supporting multi-cursor carets, bracket matching, gutter bookmarks,
//! indentation/brace code folding, CJK IME composition, syntax highlighting, search-match overlays
//! and command-first mutations.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use craft_behavior::{Cursor, CursorIcon, CursorPriority};
use egui::text::LayoutJob;
use egui::{Align2, Color32, Event, FontId, Galley, ImeEvent, Key, Modifiers, Pos2, Rect, ScrollArea, Sense, Stroke, TextFormat, Ui, Vec2};
use serde::{Deserialize, Serialize};
use textcraft_buffer::{Position, Selection, SelectionSet, TextBuffer, find_matching_bracket, fold_range_at};
use textcraft_engine::DocumentId;
use textcraft_engine::git::{GitFileDiff, GitLineBlame};
use textcraft_search::MatchSpan;
use textcraft_syntax::{HighlightRole, HighlightSpan, LOG_LANGUAGE_NAME, LineHighlighter, highlight_log_line, is_language_ready};

use crate::context_menus::{EditorContextAction, EditorContextOpts, show_editor_context_menu};
use crate::display::{RefreshRateMode, hairline_stroke_width, request_adaptive_repaint, smooth_damp_step, snap_to_pixel, snap_to_pixel_center};
use crate::editor_overlays::{
    GitPeekAction, MINIMAP_WIDTH, MinimapInput, compute_sticky_scopes, paint_ghost_blame, paint_git_gutter_bars, show_git_hunk_peek,
    show_sticky_scroll_header, show_whisper_minimap,
};
use crate::palette::EditorPalette;

const BOOKMARK_ZONE_WIDTH: f32 = 14.0;
const FOLD_ZONE_WIDTH: f32 = 14.0;
/// Cap rendered characters per visual line so multi-MB single-line minified files never stall layout.
const MAX_RENDER_LINE_CHARS: usize = 8_192;

/// Actions emitted by [`EditorView`] so all mutations execute through `textcraft_engine::Command`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorAction {
    /// Replace character range `start..end` with `text`.
    ReplaceRange { start: usize, end: usize, text: String },
    /// Replace every active selection/cursor with `text` in one atomic transaction.
    EditSelections(String),
    /// Replace each active cursor `i` with `texts[i]` (column/block paste).
    EditSelectionsPerCursor(Vec<String>),
    /// Delete backward or forward at every active cursor.
    DeleteSelections { backward: bool },
    /// Indent (`outdent == false`) or outdent (`outdent == true`) selected lines atomically.
    IndentLines { outdent: bool },
    /// Move or update the primary selection (collapses multi-cursor).
    SetSelection(Selection),
    /// Replace the full multi-cursor selection set.
    SetSelections(SelectionSet),
    /// Toggle a bookmark on zero-based `line`.
    ToggleBookmark(usize),
    /// Toggle code folding on zero-based `line`.
    ToggleFold(usize),
    /// Request undo on the active document.
    Undo,
    /// Request redo on the active document.
    Redo,
    /// Action chosen from the editor right-click context menu.
    Context(EditorContextAction),
}

/// Caret geometry rendered in [`EditorView`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorStyle {
    /// Crisp vertical I-beam bar (width controlled by `EditorConfig::cursor_width`).
    #[default]
    Line,
    /// Translucent monospace character block.
    Block,
    /// Horizontal bar underneath the active character cell.
    Underline,
}

/// Visual and behavioral options for [`EditorView`].
#[derive(Clone, Copy, Debug)]
pub struct EditorConfig {
    /// Monospace font size in logical points.
    pub font_size: f32,
    /// Line-height multiplier relative to `font_size` (default `1.48`).
    pub line_height_scale: f32,
    /// Monospace font revision token bumped whenever the user switches OS font families.
    pub font_revision: u64,
    /// Render space (`·`) and tab (`→`) indicators.
    pub show_whitespace: bool,
    /// Show the line-number gutter.
    pub show_gutter: bool,
    /// Display relative line distances in the gutter (active line keeps its absolute number).
    pub relative_line_numbers: bool,
    /// Highlight the background of lines containing an active caret.
    pub highlight_current_line: bool,
    /// Highlight matching brackets (`()`, `[]`, `{}`) adjacent to the caret.
    pub highlight_matching_brackets: bool,
    /// Highlight all other visible occurrences of the identifier under the caret or selection.
    pub highlight_word_occurrences: bool,
    /// Render compact overview marks (bookmarks, search matches, caret) along the right scrollbar edge.
    pub show_overview_marks: bool,
    /// Render subtle vertical indentation guides at each `tab_width` column inside leading whitespace.
    pub show_indent_guides: bool,
    /// Optional vertical column ruler guide (`0` disables; typical values `80`, `100`, `120`).
    pub ruler_column: usize,
    /// Allow scrolling comfortably beyond the last line of non-empty documents.
    pub scroll_past_end: bool,
    /// Caret rendering style (`Line`, `Block`, `Underline`).
    pub cursor_style: CursorStyle,
    /// Caret width in logical pixels when `cursor_style == CursorStyle::Line` (`1.0..=4.0`).
    pub cursor_width: f32,
    /// Automatically preserve leading indentation when pressing `Enter`.
    pub auto_indent: bool,
    /// Automatically insert matching closing brackets/quotes (`()`, `[]`, `{}`, `""`, `''`).
    pub auto_close_brackets: bool,
    /// Soft-tab width in spaces when pressing `Tab`.
    pub tab_width: usize,
    /// Insert spaces instead of `\t` on `Tab`.
    pub expand_tabs: bool,
    /// Wrap long lines to the visible editor width.
    pub word_wrap: bool,
    /// Threshold in MiB above which Large File Protection Mode activates (`4..=128`, default `16`).
    pub large_file_threshold_mib: usize,
    /// Enable frame-rate-independent kinetic smooth scrolling on jumps.
    pub smooth_scrolling: bool,
    /// Snap row baselines, carets, dividers, and hairlines to exact physical pixels at any DPI.
    pub pixel_sharp_rendering: bool,
    /// Presentation & animation pacing profile (`Adaptive`, `UltraSmooth`, `PowerSaver`).
    pub refresh_rate_mode: RefreshRateMode,
    /// Show pure-Rust Git gutter diff bars & click-to-peek hunks when inside a `.git` repository (`v2.0`).
    pub show_git_gutter: bool,
    /// Show subtle ghost end-of-line Git blame annotation on the active caret line (`v2.0`).
    pub show_git_blame: bool,
    /// Freeze up to 2 enclosing structural scope headers at the top of the editor viewport (`v2.0`).
    pub sticky_scroll: bool,
    /// Show the whisper-thin right-edge Code Minimap (off by default in Pure Minimal Mode, `v2.0`).
    pub show_minimap: bool,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            font_size: 14.0,
            line_height_scale: 1.48,
            font_revision: 0,
            show_whitespace: false,
            show_gutter: true,
            relative_line_numbers: false,
            highlight_current_line: true,
            highlight_matching_brackets: true,
            highlight_word_occurrences: true,
            show_overview_marks: true,
            show_indent_guides: true,
            ruler_column: 0,
            scroll_past_end: true,
            cursor_style: CursorStyle::Line,
            cursor_width: 2.0,
            auto_indent: true,
            auto_close_brackets: true,
            tab_width: 4,
            expand_tabs: true,
            word_wrap: false,
            large_file_threshold_mib: 16,
            smooth_scrolling: true,
            pixel_sharp_rendering: true,
            refresh_rate_mode: RefreshRateMode::Adaptive,
            show_git_gutter: true,
            show_git_blame: false,
            sticky_scroll: true,
            show_minimap: false,
        }
    }
}

impl EditorConfig {
    /// Returns `true` when `byte_len` meets or exceeds the configured Large File Protection threshold.
    #[must_use]
    pub const fn is_large_file_bytes(&self, byte_len: usize) -> bool {
        let threshold_mib = if self.large_file_threshold_mib < 4 { 4 } else { self.large_file_threshold_mib };
        byte_len >= threshold_mib.saturating_mul(1024 * 1024)
    }
}

const MAX_SYNTAX_CACHED_DOCS: usize = 16;
const MAX_LINE_GALLEY_CACHE: usize = 512;
const SYNTAX_CHECKPOINT_STRIDE: usize = 256;
const SYNTAX_FRAME_BUDGET_MICROS: u128 = 2_500;
const WRAP_BLOCK_SIZE: usize = 256;

struct DocSyntaxEntry {
    revision: u64,
    language: String,
    highlighter: LineHighlighter,
    lines: Vec<Vec<HighlightSpan>>,
    line_hashes: Vec<u64>,
    /// Periodic parser checkpoints stored every [`SYNTAX_CHECKPOINT_STRIDE`] lines (`(line_idx, state)`).
    checkpoints: Vec<(usize, LineHighlighter)>,
    /// Line index where incremental re-lexing must resume after an edit (if any).
    dirty_cursor: Option<usize>,
    /// Line count at the last completed revision (used to detect line-count shifts vs in-place edits).
    last_line_count: usize,
}

/// Multi-document LRU incremental syntax highlight cache with per-frame `2.5 ms` time budgeting,
/// periodic parser checkpoints, and state-convergence early exit on single-line edits.
#[derive(Default)]
pub struct SyntaxCache {
    active_doc: Option<DocumentId>,
    entries: HashMap<DocumentId, DocSyntaxEntry>,
    lru_order: VecDeque<DocumentId>,
}

impl SyntaxCache {
    /// Ensures cached highlight spans are computed through `target_line` (inclusive) for `doc_id`
    /// within a strict per-frame time budget. Returns `true` when additional background frames are
    /// needed to finish highlighting the visible window.
    pub fn ensure_through(&mut self, doc_id: DocumentId, buffer: &TextBuffer, language: &str, target_line: usize) -> bool {
        self.active_doc = Some(doc_id);
        if language == "Plain Text" || !is_language_ready(language) {
            return false;
        }
        let rev = buffer.revision();
        let total_lines = buffer.len_lines();
        let max_line = target_line.min(total_lines.saturating_sub(1));

        let language_changed = self.entries.get(&doc_id).is_none_or(|e| e.language != language);
        if language_changed {
            let init = LineHighlighter::new(language);
            self.entries.insert(
                doc_id,
                DocSyntaxEntry {
                    revision: rev,
                    language: language.to_owned(),
                    highlighter: init.clone(),
                    lines: Vec::new(),
                    line_hashes: Vec::new(),
                    checkpoints: vec![(0, init)],
                    dirty_cursor: None,
                    last_line_count: total_lines,
                },
            );
            self.touch_lru(doc_id);
        } else if let Some(entry) = self.entries.get_mut(&doc_id)
            && entry.revision != rev
        {
            prepare_incremental_relex(entry, buffer, rev, total_lines);
        }

        let Some(entry) = self.entries.get_mut(&doc_id) else {
            return false;
        };

        let started = web_time::Instant::now();
        // Phase 1: Converge any in-place dirty region from the nearest checkpoint.
        if let Some(mut cursor) = entry.dirty_cursor {
            let limit = entry.lines.len().min(total_lines);
            while cursor < limit {
                if cursor > 0 && started.elapsed().as_micros() >= SYNTAX_FRAME_BUDGET_MICROS {
                    entry.dirty_cursor = Some(cursor);
                    return true;
                }
                let line = buffer.line(cursor).unwrap_or_default();
                let h = hash_str_fnv1a(&line);
                let prev_hash = entry.line_hashes.get(cursor).copied().unwrap_or(0);
                let spans = entry.highlighter.highlight_line(&line);
                if let Some(slot) = entry.lines.get_mut(cursor) {
                    *slot = spans;
                }
                if let Some(slot) = entry.line_hashes.get_mut(cursor) {
                    *slot = h;
                }
                cursor += 1;
                if cursor.is_multiple_of(SYNTAX_CHECKPOINT_STRIDE) {
                    let cp_idx = cursor / SYNTAX_CHECKPOINT_STRIDE;
                    if let Some((_, existing_cp)) = entry.checkpoints.get(cp_idx)
                        && prev_hash == h
                        && existing_cp.state_equals(&entry.highlighter)
                    {
                        // State converged with previous cache — skip re-lexing the rest of the file!
                        entry.dirty_cursor = None;
                        return false;
                    }
                    set_checkpoint(&mut entry.checkpoints, cursor, entry.highlighter.clone());
                }
            }
            entry.dirty_cursor = None;
        }

        if entry.lines.len() > max_line {
            return false;
        }

        // Phase 2: Extend frontier toward `max_line` within the 2.5 ms per-frame time budget.
        let mut processed = 0usize;
        while entry.lines.len() <= max_line {
            if processed >= 64 && started.elapsed().as_micros() >= SYNTAX_FRAME_BUDGET_MICROS {
                return true;
            }
            let line_idx = entry.lines.len();
            let line = buffer.line(line_idx).unwrap_or_default();
            let h = hash_str_fnv1a(&line);
            let spans = entry.highlighter.highlight_line(&line);
            entry.lines.push(spans);
            entry.line_hashes.push(h);
            let next_idx = entry.lines.len();
            if next_idx.is_multiple_of(SYNTAX_CHECKPOINT_STRIDE) {
                set_checkpoint(&mut entry.checkpoints, next_idx, entry.highlighter.clone());
            }
            processed += 1;
        }
        false
    }

    fn touch_lru(&mut self, doc_id: DocumentId) {
        self.lru_order.retain(|&id| id != doc_id);
        self.lru_order.push_back(doc_id);
        while self.lru_order.len() > MAX_SYNTAX_CACHED_DOCS {
            if let Some(evicted) = self.lru_order.pop_front() {
                let _ = self.entries.remove(&evicted);
            }
        }
    }

    /// Returns cached highlight spans for `line_idx` of the most recently ensured document.
    #[must_use]
    pub fn line_spans(&self, line_idx: usize) -> Option<&[HighlightSpan]> {
        let doc_id = self.active_doc?;
        self.entries.get(&doc_id)?.lines.get(line_idx).map(Vec::as_slice)
    }

    /// Returns how many lines are currently highlighted for `doc_id` (used as a cache key salt).
    #[must_use]
    pub fn cached_line_count(&self, doc_id: DocumentId) -> usize {
        self.entries.get(&doc_id).map_or(0, |e| e.lines.len())
    }
}

fn set_checkpoint(checkpoints: &mut Vec<(usize, LineHighlighter)>, line_idx: usize, state: LineHighlighter) {
    let slot = line_idx / SYNTAX_CHECKPOINT_STRIDE;
    if let Some(existing) = checkpoints.get_mut(slot) {
        *existing = (line_idx, state);
    } else {
        checkpoints.push((line_idx, state));
    }
}

fn prepare_incremental_relex(entry: &mut DocSyntaxEntry, buffer: &TextBuffer, rev: u64, total_lines: usize) {
    let cached_len = entry.lines.len();
    let same_line_count = entry.last_line_count == total_lines;
    entry.revision = rev;
    entry.last_line_count = total_lines;

    // Locate the first line whose text hash differs from the cached line.
    let probe_limit = cached_len.min(total_lines);
    let mut first_diff = probe_limit;
    for idx in 0..probe_limit {
        let line = buffer.line(idx).unwrap_or_default();
        if entry.line_hashes.get(idx).copied() != Some(hash_str_fnv1a(&line)) {
            first_diff = idx;
            break;
        }
    }

    // Rewind to the nearest checkpoint at or before `first_diff`.
    let cp_idx = (first_diff / SYNTAX_CHECKPOINT_STRIDE).min(entry.checkpoints.len().saturating_sub(1));
    let (resume_line, resume_state) = entry.checkpoints.get(cp_idx).cloned().unwrap_or_else(|| (0, LineHighlighter::new(&entry.language)));
    entry.highlighter = resume_state;

    if same_line_count && first_diff < cached_len {
        // In-place line edit (no lines inserted/deleted): keep tail spans for checkpoint state convergence!
        entry.dirty_cursor = Some(resume_line);
    } else {
        // Line count changed: truncate from checkpoint so future lines shift cleanly.
        entry.lines.truncate(resume_line);
        entry.line_hashes.truncate(resume_line);
        entry.checkpoints.truncate(cp_idx + 1);
        entry.dirty_cursor = None;
    }
}

/// `O(log N)` / `O(N / 256)` block prefix-sum row-height index for smooth 144/240 Hz Word Wrap.
#[derive(Default)]
pub struct WrapHeightIndex {
    doc_id: Option<DocumentId>,
    revision: u64,
    wrap_width_bits: u32,
    row_height_bits: u32,
    default_row_h: f32,
    row_heights: Vec<f32>,
    block_sums: Vec<f32>,
}

impl WrapHeightIndex {
    /// Synchronizes the index dimensions with the active document and wrap parameters.
    pub fn sync(&mut self, doc_id: DocumentId, revision: u64, wrap_width: f32, default_row_h: f32, row_count: usize) {
        let ww_bits = wrap_width.round().to_bits();
        let rh_bits = default_row_h.to_bits();
        if self.doc_id == Some(doc_id)
            && self.revision == revision
            && self.wrap_width_bits == ww_bits
            && self.row_height_bits == rh_bits
            && self.row_heights.len() == row_count
        {
            return;
        }
        self.doc_id = Some(doc_id);
        self.revision = revision;
        self.wrap_width_bits = ww_bits;
        self.row_height_bits = rh_bits;
        self.default_row_h = default_row_h;
        self.row_heights.clear();
        self.row_heights.resize(row_count, default_row_h);
        let blocks = row_count.div_ceil(WRAP_BLOCK_SIZE);
        self.block_sums.clear();
        self.block_sums.reserve(blocks);
        for b in 0..blocks {
            let start = b * WRAP_BLOCK_SIZE;
            let len = (row_count - start).min(WRAP_BLOCK_SIZE);
            self.block_sums.push(len as f32 * default_row_h);
        }
    }

    /// Updates the exact measured height of display row `idx` in `O(1)`.
    pub fn update_row_height(&mut self, idx: usize, measured_h: f32) {
        if let Some(slot) = self.row_heights.get_mut(idx) {
            let delta = measured_h - *slot;
            if delta.abs() > 0.05 {
                *slot = measured_h;
                if let Some(sum) = self.block_sums.get_mut(idx / WRAP_BLOCK_SIZE) {
                    *sum = (*sum + delta).max(0.0);
                }
            }
        }
    }

    /// Total document height in logical points (`O(N / 256)`).
    #[must_use]
    pub fn total_height(&self) -> f32 {
        self.block_sums.iter().copied().sum()
    }

    /// Returns `(display_row_index, top_y)` for vertical scroll offset `y` using block prefix skipping.
    #[must_use]
    pub fn row_at_y(&self, y: f32) -> (usize, f32) {
        if self.row_heights.is_empty() || y <= 0.0 {
            return (0, 0.0);
        }
        let mut acc = 0.0f32;
        let mut block_idx = 0usize;
        while block_idx < self.block_sums.len() {
            let bsum = self.block_sums[block_idx];
            if acc + bsum > y {
                break;
            }
            acc += bsum;
            block_idx += 1;
        }
        let start = block_idx * WRAP_BLOCK_SIZE;
        let end = (start + WRAP_BLOCK_SIZE).min(self.row_heights.len());
        for (idx, &h) in self.row_heights.iter().enumerate().take(end).skip(start) {
            if acc + h > y {
                return (idx, acc);
            }
            acc += h;
        }
        let last = self.row_heights.len().saturating_sub(1);
        (last, (acc - self.row_heights.get(last).copied().unwrap_or(0.0)).max(0.0))
    }

    /// Returns exact top-Y offset of `target_row` in `O(N / 256 + 256)`.
    #[must_use]
    pub fn y_of_row(&self, target_row: usize) -> f32 {
        let clamped = target_row.min(self.row_heights.len());
        let full_blocks = clamped / WRAP_BLOCK_SIZE;
        let mut y: f32 = self.block_sums.iter().take(full_blocks).copied().sum();
        let rem_start = full_blocks * WRAP_BLOCK_SIZE;
        for &h in self.row_heights.iter().take(clamped).skip(rem_start) {
            y += h;
        }
        y
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LineCacheContextKey {
    doc_id: DocumentId,
    revision: u64,
    font_size_bits: u32,
    font_revision: u64,
    font_atlas_epoch: u64,
    font_tex_size: [usize; 2],
    pixels_per_point_bits: u32,
    show_whitespace: bool,
    wrap_width_bits: u32,
    palette_key: (Color32, Color32, Color32, bool),
    syntax_tag: u64,
    syntax_ready: bool,
    rainbow_delim: u8,
}

#[derive(Clone)]
struct CachedLineVisual {
    galley: Arc<Galley>,
    line_char_len: usize,
    truncated: bool,
    foldable: bool,
    had_syntax: bool,
    last_used_tick: u64,
}

/// Bounded LRU per-line `Galley` and fold-state cache eliminating text shaping on scroll & selection drag.
#[derive(Default)]
struct LineRenderCache {
    context_key: Option<LineCacheContextKey>,
    lines: HashMap<usize, CachedLineVisual>,
    tick: u64,
}

impl LineRenderCache {
    fn sync_context(&mut self, key: LineCacheContextKey) {
        self.tick = self.tick.saturating_add(1);
        if self.context_key != Some(key) {
            self.context_key = Some(key);
            self.lines.clear();
        } else if self.lines.len() > MAX_LINE_GALLEY_CACHE {
            // Smooth LRU half-eviction (retains hottest viewport lines, zero cache-miss spike).
            let mut ages: Vec<(u64, usize)> = self.lines.iter().map(|(&line, v)| (v.last_used_tick, line)).collect();
            ages.sort_unstable_by_key(|(t, _)| *t);
            let evict_count = self.lines.len().saturating_sub(MAX_LINE_GALLEY_CACHE / 2);
            for (_, stale_line) in ages.into_iter().take(evict_count) {
                let _ = self.lines.remove(&stale_line);
            }
        }
    }

    fn get_touch(&mut self, line_idx: usize, has_spans: bool) -> Option<CachedLineVisual> {
        let entry = self.lines.get_mut(&line_idx)?;
        if entry.had_syntax != has_spans {
            return None;
        }
        entry.last_used_tick = self.tick;
        Some(entry.clone())
    }

    fn insert(&mut self, line_idx: usize, mut visual: CachedLineVisual) {
        visual.last_used_tick = self.tick;
        self.lines.insert(line_idx, visual);
    }
}

/// Persistent interactive state owned by the editor widget across frames.
#[derive(Default)]
pub struct EditorViewState {
    /// Active IME composition preedit text, if any.
    pub ime_preedit: String,
    /// Optional line index to scroll into view on the next frame.
    pub pending_scroll_line: Option<usize>,
    /// Active kinetic smooth-scroll target offset (in logical points), cleared on settle or user wheel input.
    smooth_scroll_target: Option<f32>,
    /// Last observed vertical scroll offset for smooth jump interpolation.
    last_scroll_y: f32,
    /// Zero-based buffer line currently at the top of the editor viewport (used for Markdown Split sync scroll).
    pub top_visible_line: usize,
    /// Cached syntax highlighting spans for up to 16 open documents.
    pub syntax_cache: SyntaxCache,
    /// Cached shaped text galleys & fold flags for visible viewport lines.
    line_cache: LineRenderCache,
    /// Block prefix-sum row height index accelerating Word Wrap virtual scrolling.
    wrap_index: WrapHeightIndex,
    /// Request initial keyboard focus on the editor once at startup.
    pub requested_initial_focus: bool,
    /// Virtual `(line, col)` anchor while dragging or stepping a rectangular column selection.
    column_anchor: Option<Position>,
    /// Virtual `(line, col)` head while dragging or stepping a rectangular column selection.
    column_head: Option<Position>,
    /// Active Inline Git Hunk Peek popover `(doc_id, hunk_idx, anchor_pos)`.
    pub git_peek: Option<(DocumentId, usize, Pos2)>,
}

/// Inputs bundled for one [`show_editor_view`] frame.
pub struct EditorFrame<'a> {
    /// Stable split-pane identifier so multiple panes viewing the same document keep distinct scroll IDs.
    pub pane_id: u64,
    /// `true` when this pane is the active focused pane in the split workspace.
    pub is_active_pane: bool,
    /// Optional synchronized vertical scroll offset forced by a sibling split pane.
    pub forced_scroll_y: Option<f32>,
    /// Active document identifier.
    pub doc_id: DocumentId,
    /// Read-only buffer reference for rendering and coordinate calculations.
    pub buffer: &'a TextBuffer,
    /// Active syntax language name.
    pub syntax_name: &'a str,
    /// Whether the document blocks text mutations.
    pub read_only: bool,
    /// Bookmarked zero-based line indices.
    pub bookmarks: &'a BTreeSet<usize>,
    /// Folded starting zero-based line indices.
    pub folded_lines: &'a BTreeSet<usize>,
    /// Resolved ArtCraft semantic color palette.
    pub palette: &'a EditorPalette,
    /// Editor display configuration.
    pub config: EditorConfig,
    /// Search match byte spans in the active document.
    pub search_matches: &'a [MatchSpan],
    /// Index of the currently focused search match inside `search_matches`.
    pub active_match: Option<usize>,
    /// Optional non-destructive live line filter (ordered zero-based buffer line indices to display).
    pub visible_line_filter: Option<&'a [usize]>,
    /// Optional delimiter (`','` or `'\t'`) enabling Rainbow CSV/TSV column coloring on visible lines.
    pub rainbow_csv_delimiter: Option<char>,
    /// Optional live line-level Git diff marks & hunks (`v2.0`).
    pub git_diff: Option<&'a GitFileDiff>,
    /// Optional per-line Git blame annotations (`v2.0`).
    pub git_blame: &'a [Option<GitLineBlame>],
}

struct LineMetrics {
    line_start_char: usize,
    line_char_len: usize,
    text_origin_x: f32,
    line_y: f32,
    row_height: f32,
}

struct VisibleRow {
    line_idx: usize,
    galley: Arc<Galley>,
    line_start_char: usize,
    line_char_len: usize,
    line_y: f32,
    line_height: f32,
    foldable: bool,
}

struct CanvasGeometry {
    canvas_rect: Rect,
    gutter_rect: Rect,
    show_gutter: bool,
    text_origin_x: f32,
    row_height: f32,
    char_width: f32,
    total_lines: usize,
}

/// One projected display row mapping visual row index to buffer line index.
#[derive(Clone, Copy)]
struct ProjectedLine {
    line_idx: usize,
    folded_hidden: Option<usize>,
}

fn build_projected_lines(buffer: &TextBuffer, folded: &BTreeSet<usize>) -> Vec<ProjectedLine> {
    let total = buffer.len_lines().max(1);
    let mut out = Vec::with_capacity(total);
    let mut line = 0usize;
    while line < total {
        if folded.contains(&line)
            && let Some(end) = fold_range_at(buffer, line)
            && end > line
        {
            out.push(ProjectedLine { line_idx: line, folded_hidden: Some(end - line) });
            line = end + 1;
            continue;
        }
        out.push(ProjectedLine { line_idx: line, folded_hidden: None });
        line += 1;
    }
    out
}

/// Output produced by one [`show_editor_view`] frame.
#[derive(Default)]
pub struct EditorOutput {
    /// Command-first mutations requested by the user inside this editor pane.
    pub actions: Vec<EditorAction>,
    /// `true` when the user clicked or began dragging inside this pane (requesting pane focus).
    pub activated: bool,
    /// Current vertical scroll offset in logical points.
    pub scroll_y: f32,
}

/// Renders the virtual-scrolled editor canvas and returns any user-initiated [`EditorAction`]s.
pub fn show_editor_view(ui: &mut Ui, frame: &EditorFrame<'_>, state: &mut EditorViewState) -> EditorOutput {
    if ui.is_sizing_pass() {
        let _ = ui.allocate_space(ui.available_size());
        return EditorOutput::default();
    }

    let mut actions = Vec::new();
    let mut activated = false;
    let mut scroll_y = 0.0f32;
    let ppp = ui.ctx().pixels_per_point();
    let sharp = frame.config.pixel_sharp_rendering;
    let snap = |v: f32| if sharp { snap_to_pixel(v, ppp) } else { v.round() };
    let font_id = FontId::monospace(frame.config.font_size);
    let raw_row_height = (frame.config.font_size * frame.config.line_height_scale.clamp(1.15, 2.2)).max(16.0);
    let row_height = snap(raw_row_height).max(16.0);
    let total_buffer_lines = frame.buffer.len_lines().max(1);
    let large_file = frame.config.is_large_file_bytes(frame.buffer.len_bytes());

    let projected = if let Some(filter_lines) = frame.visible_line_filter {
        Some(
            filter_lines
                .iter()
                .copied()
                .filter(|&l| l < total_buffer_lines)
                .map(|line_idx| ProjectedLine { line_idx, folded_hidden: None })
                .collect(),
        )
    } else if large_file || frame.folded_lines.is_empty() {
        None
    } else {
        Some(build_projected_lines(frame.buffer, frame.folded_lines))
    };
    let filter_empty = projected.as_ref().is_some_and(Vec::is_empty);
    let display_row_count = projected.as_ref().map_or(total_buffer_lines, Vec::len).max(1);

    let digit_width = ui.fonts_mut(|f| f.glyph_width(&font_id, '0')).max(7.0);
    let gutter_digits = total_buffer_lines.to_string().len().max(3);
    let gutter_width =
        if frame.config.show_gutter { snap(BOOKMARK_ZONE_WIDTH + (gutter_digits as f32 * digit_width) + 12.0 + FOLD_ZONE_WIDTH) } else { 0.0 };
    let text_pad_x = snap(8.0);

    let available = ui.available_size();
    let scroll_id = ui.make_persistent_id(("textcraft_editor_scroll", frame.pane_id, frame.doc_id));
    let mut scroll = if frame.config.word_wrap {
        ScrollArea::vertical().id_salt(scroll_id).auto_shrink([false, false])
    } else {
        ScrollArea::both().id_salt(scroll_id).auto_shrink([false, false])
    };
    let reduced_motion = ui.style().animation_time <= 0.0;
    let (user_wheeled, dt) = ui.ctx().input(|i| (i.smooth_scroll_delta.y.abs() > 0.1, i.stable_dt));
    if user_wheeled {
        state.smooth_scroll_target = None;
    }
    if let Some(target_line) = state.pending_scroll_line.take() {
        let display_row = projected.as_ref().and_then(|rows| rows.iter().position(|p| p.line_idx >= target_line)).unwrap_or(target_line);
        let raw_y = if frame.config.word_wrap {
            state.wrap_index.y_of_row(display_row.saturating_sub(3))
        } else {
            (display_row.saturating_sub(3) as f32) * row_height
        };
        let target_y = snap(raw_y).max(0.0);
        let allow_smooth = frame.config.smooth_scrolling && !reduced_motion && !cfg!(feature = "snapshot") && dt > 0.0 && dt < 0.05;
        if allow_smooth && (target_y - state.last_scroll_y).abs() > row_height * 0.5 {
            // Pre-warp huge multi-thousand-line jumps so arrival still feels brisk and silky.
            let max_glide = (available.y * 2.5).max(320.0);
            if (target_y - state.last_scroll_y).abs() > max_glide {
                state.last_scroll_y = if target_y > state.last_scroll_y { target_y - max_glide } else { target_y + max_glide };
            }
            state.smooth_scroll_target = Some(target_y);
        } else {
            state.smooth_scroll_target = None;
            scroll = scroll.vertical_scroll_offset(target_y);
        }
    } else if let Some(forced_y) = frame.forced_scroll_y {
        state.smooth_scroll_target = None;
        scroll = scroll.vertical_scroll_offset(snap(forced_y.max(0.0)));
    }
    if let Some(target_y) = state.smooth_scroll_target {
        let (next_y, settled) = smooth_damp_step(state.last_scroll_y, target_y, 18.0, dt, ppp);
        scroll = scroll.vertical_scroll_offset(next_y.max(0.0));
        if settled {
            state.smooth_scroll_target = None;
        } else {
            request_adaptive_repaint(ui.ctx(), frame.config.refresh_rate_mode);
        }
    }

    scroll.show_viewport(ui, |ui, viewport| {
        scroll_y = viewport.min.y;
        state.last_scroll_y = scroll_y;
        let content_width = if frame.config.word_wrap { available.x.max(viewport.width()) } else { available.x.max(viewport.width()).max(1600.0) };
        let wrap_width = if frame.config.word_wrap { Some((viewport.width() - gutter_width - text_pad_x * 2.0).max(120.0)) } else { None };
        let content_height = if let Some(ww) = wrap_width {
            state.wrap_index.sync(frame.doc_id, frame.buffer.revision(), ww, row_height, display_row_count);
            let total = state.wrap_index.total_height();
            let extra =
                if frame.config.scroll_past_end && !frame.buffer.is_empty() { (available.y * 0.5).max(row_height * 6.0) } else { row_height * 2.0 };
            (total + extra).max(available.y)
        } else {
            compute_editor_content_height(frame.buffer.is_empty(), display_row_count, row_height, available.y, frame.config.scroll_past_end)
        };
        let (canvas_rect, response) = ui.allocate_exact_size(Vec2::new(content_width, content_height), Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, !frame.read_only, "TextCraft Editor"));

        if response.clicked() || response.drag_started() {
            activated = true;
            state.requested_initial_focus = true;
            response.request_focus();
        } else if frame.is_active_pane && !state.requested_initial_focus {
            state.requested_initial_focus = true;
            response.request_focus();
        }

        let (visible_first, first_row_y_rel, visible_last, visible_rows) =
            compute_visible_row_window(frame.config.word_wrap, &state.wrap_index, viewport, row_height, display_row_count);
        state.top_visible_line = projected.as_ref().and_then(|p| p.get(visible_first)).map_or(visible_first, |p| p.line_idx);

        let max_buf_line = projected.as_ref().and_then(|p| p.get(visible_last)).map_or(visible_last, |p| p.line_idx);
        let is_log_syntax = frame.syntax_name == LOG_LANGUAGE_NAME;
        let rainbow_delim = frame.rainbow_csv_delimiter;
        if !large_file
            && !is_log_syntax
            && rainbow_delim.is_none()
            && state.syntax_cache.ensure_through(frame.doc_id, frame.buffer, frame.syntax_name, max_buf_line)
        {
            request_adaptive_repaint(ui.ctx(), frame.config.refresh_rate_mode);
        }
        let font_tex_size = ui.ctx().tex_manager().read().meta(egui::TextureId::Managed(0)).map_or([0, 0], |m| m.size);
        state.line_cache.sync_context(LineCacheContextKey {
            doc_id: frame.doc_id,
            revision: frame.buffer.revision(),
            font_size_bits: frame.config.font_size.to_bits(),
            font_revision: frame.config.font_revision,
            font_atlas_epoch: crate::fonts::font_atlas_epoch(ui.ctx()),
            font_tex_size,
            pixels_per_point_bits: ui.ctx().pixels_per_point().to_bits(),
            show_whitespace: frame.config.show_whitespace,
            wrap_width_bits: wrap_width.map_or(0, |w| w.round().to_bits()),
            palette_key: frame.palette.cache_key(),
            syntax_tag: hash_str_fnv1a(frame.syntax_name),
            syntax_ready: is_log_syntax
                || rainbow_delim.is_some()
                || (!large_file && frame.syntax_name != "Plain Text" && state.syntax_cache.cached_line_count(frame.doc_id) > 0),
            rainbow_delim: rainbow_delim.map_or(0, |c| c as u8),
        });

        let base_clip = canvas_rect.intersect(ui.clip_rect());
        let painter = ui.painter_at(base_clip);
        painter.rect_filled(canvas_rect, 0.0, frame.palette.editor_bg);

        let gutter_rect = Rect::from_min_max(
            Pos2::new(canvas_rect.min.x + viewport.min.x, canvas_rect.min.y),
            Pos2::new(canvas_rect.min.x + viewport.min.x + gutter_width, canvas_rect.max.y),
        );
        let text_clip = Rect::from_min_max(Pos2::new(gutter_rect.max.x.max(base_clip.min.x), base_clip.min.y), base_clip.max);
        let text_painter = ui.painter_at(text_clip);

        let all_selections = frame.buffer.selections().as_slice();
        let primary_sel = frame.buffer.selections().primary();
        let primary_pos = frame.buffer.char_to_position(primary_sel.head).unwrap_or_default();
        let bracket_pair = if frame.config.highlight_matching_brackets { find_matching_bracket(frame.buffer, primary_sel.head) } else { None };
        let active_word =
            if frame.config.highlight_word_occurrences && !large_file { active_word_for_occurrences(frame.buffer, primary_sel) } else { None };
        let text_origin_x = snap(canvas_rect.min.x + gutter_width + text_pad_x);

        // Optional vertical column ruler guide (e.g. 80 / 100 / 120 columns).
        paint_column_ruler(&text_painter, frame.config.ruler_column, text_origin_x, digit_width, gutter_rect.max.x, canvas_rect, frame.palette);

        let mut rows: Vec<VisibleRow> = Vec::with_capacity(visible_last - visible_first + 1);
        let mut cursor_y = canvas_rect.min.y + first_row_y_rel;

        if filter_empty {
            text_painter.text(
                Pos2::new(text_origin_x + 8.0, canvas_rect.min.y + row_height),
                Align2::LEFT_TOP,
                crate::i18n::tr("No lines match the active filter."),
                FontId::proportional(13.0),
                frame.palette.text_muted,
            );
        }

        for display_idx in visible_first..=visible_last {
            if filter_empty {
                break;
            }
            let proj =
                projected.as_ref().and_then(|p| p.get(display_idx).copied()).unwrap_or(ProjectedLine { line_idx: display_idx, folded_hidden: None });
            let line_idx = proj.line_idx;
            let line_y = if frame.config.word_wrap { cursor_y } else { canvas_rect.min.y + (display_idx as f32 * row_height) };

            let line_start_char = frame.buffer.line_to_char(line_idx).unwrap_or(0);
            let spans = if large_file || is_log_syntax || rainbow_delim.is_some() { None } else { state.syntax_cache.line_spans(line_idx) };
            let cached = resolve_line_visual(
                ui,
                &mut state.line_cache,
                &LineVisualReq { frame, line_idx, large_file, is_log_syntax, rainbow_delim, spans, font_id: &font_id, wrap_width },
            );
            let galley = cached.galley;
            let line_char_len = cached.line_char_len;
            let line_truncated = cached.truncated;
            let foldable = cached.foldable;
            let line_height = if frame.config.word_wrap {
                let measured = galley.size().y.max(row_height);
                state.wrap_index.update_row_height(display_idx, measured);
                measured
            } else {
                row_height
            };
            let line_rect = Rect::from_min_max(Pos2::new(gutter_rect.max.x, line_y), Pos2::new(canvas_rect.max.x, line_y + line_height));

            let has_caret_on_line = all_selections.iter().any(|s| frame.buffer.char_to_line(s.head).is_ok_and(|l| l == line_idx));
            if frame.config.highlight_current_line && has_caret_on_line {
                text_painter.rect_filled(line_rect, 0.0, frame.palette.current_line_bg);
            }

            let metrics = LineMetrics { line_start_char, line_char_len, text_origin_x, line_y, row_height: line_height };

            // Optional vertical indent guide hairlines at each `tab_width` stop inside leading whitespace.
            if frame.config.show_indent_guides && !frame.config.word_wrap {
                paint_line_indent_guides(&text_painter, frame, line_idx, digit_width, &metrics);
            }

            paint_line_highlights(&text_painter, frame, line_idx, active_word.as_ref(), bracket_pair, &metrics, &galley);

            let raw_text_y = if frame.config.word_wrap {
                line_y + ((row_height - frame.config.font_size) * 0.35).max(0.0)
            } else {
                line_y + ((row_height - galley.size().y) * 0.5).max(0.0)
            };
            let text_y = snap(raw_text_y);
            text_painter.galley(Pos2::new(text_origin_x, text_y), Arc::clone(&galley), frame.palette.text_normal);

            // Subtle v2.0 ghost end-of-line Git blame on the active caret line.
            if frame.config.show_git_blame
                && has_caret_on_line
                && let Some(Some(blame)) = frame.git_blame.get(line_idx)
            {
                paint_ghost_blame(
                    &text_painter,
                    text_origin_x + galley.size().x,
                    line_y + row_height * 0.5,
                    blame,
                    frame.config.font_size,
                    frame.palette,
                );
            }

            if let Some(hidden) = proj.folded_hidden {
                paint_fold_pill(&text_painter, text_origin_x + galley.size().x + 8.0, line_y, row_height, hidden, &font_id, frame.palette);
            } else if line_truncated {
                paint_inline_badge(
                    &text_painter,
                    text_origin_x + galley.size().x + 8.0,
                    line_y,
                    row_height,
                    "… line truncated for display",
                    &font_id,
                    frame.palette,
                );
            }

            if frame.is_active_pane && response.has_focus() {
                let carets_ctx = LineCaretContext {
                    frame,
                    line_idx,
                    font_id: &font_id,
                    galley: &galley,
                    digit_width,
                    metrics: &metrics,
                    ime_preedit: &state.ime_preedit,
                };
                paint_line_carets(ui, &text_painter, &carets_ctx);
            }

            rows.push(VisibleRow { line_idx, galley, line_start_char, line_char_len, line_y, line_height, foldable });
            cursor_y = line_y + line_height;
            if frame.config.word_wrap && cursor_y > canvas_rect.min.y + viewport.max.y + row_height {
                break;
            }
        }

        let geometry = CanvasGeometry {
            canvas_rect,
            gutter_rect,
            show_gutter: frame.config.show_gutter,
            text_origin_x,
            row_height,
            char_width: digit_width,
            total_lines: total_buffer_lines,
        };
        if frame.config.show_gutter {
            paint_opaque_gutter(ui, &painter, &geometry, &rows, primary_pos.line, &font_id, frame);
        }
        paint_editor_overlays(
            ui,
            &EditorOverlayParams {
                frame,
                rows: &rows,
                gutter_rect,
                gutter_width,
                base_clip,
                font_id: &font_id,
                large_file,
                total_buffer_lines,
                visible_rows,
                active_line: primary_pos.line,
            },
            state,
            &mut actions,
        );

        handle_pointer_input(ui, &response, &geometry, frame, &rows, state, &mut actions);
        update_editor_cursor(ui, &response, &geometry, &rows);

        if frame.is_active_pane && response.has_focus() {
            handle_keyboard_and_ime(ui, frame, primary_sel, visible_rows, state, &mut actions);
        }

        if handle_editor_context_menu(ui, &response, frame, &mut actions) {
            activated = true;
        }
    });

    EditorOutput { actions, activated, scroll_y }
}

struct EditorOverlayParams<'a> {
    frame: &'a EditorFrame<'a>,
    rows: &'a [VisibleRow],
    gutter_rect: Rect,
    gutter_width: f32,
    base_clip: Rect,
    font_id: &'a FontId,
    large_file: bool,
    total_buffer_lines: usize,
    visible_rows: usize,
    active_line: usize,
}

fn paint_editor_overlays(ui: &mut Ui, p: &EditorOverlayParams<'_>, state: &mut EditorViewState, actions: &mut Vec<EditorAction>) {
    let frame = p.frame;
    if frame.config.show_gutter
        && frame.config.show_git_gutter
        && let Some(git_diff) = frame.git_diff
    {
        let row_spans: Vec<(usize, f32, f32)> = p.rows.iter().map(|r| (r.line_idx, r.line_y, r.line_height)).collect();
        if let Some((hunk_idx, anchor)) = paint_git_gutter_bars(ui, p.gutter_rect, &row_spans, git_diff, frame.palette) {
            if state.git_peek.is_some_and(|(d, h, _)| d == frame.doc_id && h == hunk_idx) {
                state.git_peek = None;
            } else {
                state.git_peek = Some((frame.doc_id, hunk_idx, anchor));
            }
        }
    }

    if frame.config.sticky_scroll && !p.large_file && !frame.config.word_wrap && state.top_visible_line > 0 {
        let scopes = compute_sticky_scopes(frame.buffer, state.top_visible_line, 2);
        let minimap_reserve = if frame.config.show_minimap { MINIMAP_WIDTH } else { 0.0 };
        let sticky_vp =
            Rect::from_min_max(p.base_clip.min, Pos2::new((p.base_clip.max.x - minimap_reserve).max(p.base_clip.min.x + 80.0), p.base_clip.max.y));
        if let Some(jump_ln) = show_sticky_scroll_header(ui, sticky_vp, p.gutter_width, &scopes, p.font_id, frame.palette) {
            state.pending_scroll_line = Some(jump_ln);
        }
    }

    if frame.config.show_minimap && !p.large_file && p.total_buffer_lines > 1 && p.base_clip.width() > 360.0 {
        let mm_rect = Rect::from_min_max(Pos2::new(p.base_clip.max.x - MINIMAP_WIDTH, p.base_clip.min.y), p.base_clip.max);
        let mm_in = MinimapInput {
            doc_id: frame.doc_id,
            buffer: frame.buffer,
            total_lines: p.total_buffer_lines,
            top_visible_line: state.top_visible_line,
            visible_rows: p.visible_rows,
            bookmarks: frame.bookmarks,
            search_matches: frame.search_matches,
            git_diff: frame.git_diff,
            palette: frame.palette,
        };
        if let Some(target_line) = show_whisper_minimap(ui, mm_rect, &mm_in) {
            state.pending_scroll_line = Some(target_line);
        }
    } else if frame.config.show_overview_marks && p.total_buffer_lines > 1 {
        paint_overview_marks(ui, frame, p.total_buffer_lines, p.visible_rows, p.active_line);
    }

    if let Some((peek_doc, hunk_idx, anchor)) = state.git_peek
        && peek_doc == frame.doc_id
        && let Some(git_diff) = frame.git_diff
    {
        if let Some(hunk) = git_diff.hunks.get(hunk_idx) {
            if let Some(peek_act) = show_git_hunk_peek(ui.ctx(), anchor, hunk_idx, git_diff.hunks.len(), hunk, frame.palette) {
                match peek_act {
                    GitPeekAction::RevertHunk(_) => {
                        if !frame.read_only {
                            let full_text = frame.buffer.text();
                            let (start, end, text) = hunk.revert_char_range(&full_text);
                            actions.push(EditorAction::ReplaceRange { start, end, text });
                        }
                        state.git_peek = None;
                    }
                    GitPeekAction::CopyOriginal(orig) => {
                        ui.ctx().copy_text(orig);
                        state.git_peek = None;
                    }
                    GitPeekAction::Close => state.git_peek = None,
                }
            }
        } else {
            state.git_peek = None;
        }
    }
}

fn paint_opaque_gutter(
    ui: &Ui,
    painter: &egui::Painter,
    geom: &CanvasGeometry,
    rows: &[VisibleRow],
    active_line: usize,
    font_id: &FontId,
    frame: &EditorFrame<'_>,
) {
    let gutter_rect = geom.gutter_rect;
    let gutter_painter = ui.painter_at(gutter_rect.intersect(painter.clip_rect()));
    gutter_painter.rect_filled(gutter_rect, 0.0, frame.palette.gutter_bg);
    for row in rows {
        let row_mid_y = row.line_y + geom.row_height * 0.5;
        if frame.bookmarks.contains(&row.line_idx) {
            gutter_painter.circle_filled(Pos2::new(gutter_rect.min.x + BOOKMARK_ZONE_WIDTH * 0.5 + 1.0, row_mid_y), 3.8, frame.palette.caret);
        }

        let num_color = if row.line_idx == active_line { frame.palette.gutter_active_text } else { frame.palette.gutter_text };
        let line_num_text = if frame.config.relative_line_numbers && row.line_idx != active_line {
            row.line_idx.abs_diff(active_line).to_string()
        } else {
            (row.line_idx + 1).to_string()
        };
        gutter_painter.text(
            Pos2::new(gutter_rect.max.x - FOLD_ZONE_WIDTH - 4.0, row_mid_y),
            Align2::RIGHT_CENTER,
            line_num_text,
            font_id.clone(),
            num_color,
        );

        if row.foldable {
            let is_folded = frame.folded_lines.contains(&row.line_idx);
            let color = if is_folded { frame.palette.accent_text } else { frame.palette.gutter_text };
            paint_fold_chevron(&gutter_painter, Pos2::new(gutter_rect.max.x - FOLD_ZONE_WIDTH * 0.5, row_mid_y), is_folded, color);
        }
    }
    let ppp = painter.pixels_per_point();
    let div_x = snap_to_pixel_center(gutter_rect.max.x, ppp);
    painter.line_segment(
        [Pos2::new(div_x, geom.canvas_rect.min.y), Pos2::new(div_x, geom.canvas_rect.max.y)],
        Stroke::new(hairline_stroke_width(ppp), frame.palette.gutter_divider),
    );
}

fn handle_editor_context_menu(ui: &mut Ui, response: &egui::Response, frame: &EditorFrame<'_>, actions: &mut Vec<EditorAction>) -> bool {
    let opts = EditorContextOpts {
        has_selection: frame.buffer.selections().as_slice().iter().any(|s| !s.is_empty()),
        read_only: frame.read_only,
        word_wrap: frame.config.word_wrap,
        is_markdown: frame.syntax_name.eq_ignore_ascii_case("markdown"),
    };
    let Some(ctx_action) = show_editor_context_menu(ui, response, opts, frame.palette) else {
        return false;
    };
    match ctx_action {
        EditorContextAction::Copy => copy_selections(ui, frame.buffer),
        EditorContextAction::Cut => {
            copy_selections(ui, frame.buffer);
            actions.push(EditorAction::DeleteSelections { backward: true });
        }
        EditorContextAction::SelectAll => {
            actions.push(EditorAction::SetSelection(Selection::new(0, frame.buffer.len_chars())));
        }
        other => actions.push(EditorAction::Context(other)),
    }
    true
}

fn update_editor_cursor(ui: &Ui, response: &egui::Response, geom: &CanvasGeometry, rows: &[VisibleRow]) {
    if !response.hovered() {
        return;
    }
    let Some(hover_pos) = ui.ctx().pointer_hover_pos() else {
        return;
    };
    let icon = if geom.show_gutter && hover_pos.x <= geom.gutter_rect.max.x {
        let over_fold = hover_pos.x >= geom.gutter_rect.max.x - FOLD_ZONE_WIDTH - 2.0
            && rows.iter().any(|r| r.foldable && hover_pos.y >= r.line_y && hover_pos.y < r.line_y + r.line_height);
        if over_fold { CursorIcon::PointingHand } else { CursorIcon::Default }
    } else {
        CursorIcon::Text
    };
    craft_ui::runtime::cursor::request(ui.ctx(), Cursor::System(icon), CursorPriority::Hover);
}

fn paint_fold_chevron(painter: &egui::Painter, center: Pos2, folded: bool, color: egui::Color32) {
    let r = 3.2;
    let stroke = Stroke::new(1.4, color);
    if folded {
        // Right-pointing chevron `>`
        let top = Pos2::new(center.x - r * 0.45, center.y - r);
        let tip = Pos2::new(center.x + r * 0.55, center.y);
        let bot = Pos2::new(center.x - r * 0.45, center.y + r);
        painter.line_segment([top, tip], stroke);
        painter.line_segment([tip, bot], stroke);
    } else {
        // Down-pointing chevron `v`
        let left = Pos2::new(center.x - r, center.y - r * 0.45);
        let tip = Pos2::new(center.x, center.y + r * 0.55);
        let right = Pos2::new(center.x + r, center.y - r * 0.45);
        painter.line_segment([left, tip], stroke);
        painter.line_segment([tip, right], stroke);
    }
}

fn paint_bracket_highlight(painter: &egui::Painter, char_idx: usize, metrics: &LineMetrics, galley: &Galley, palette: &EditorPalette) {
    let line_end_char = metrics.line_start_char.saturating_add(metrics.line_char_len);
    if char_idx < metrics.line_start_char || char_idx >= line_end_char {
        return;
    }
    let col = char_idx - metrics.line_start_char;
    let x0 = metrics.text_origin_x + x_for_char_col(galley, col);
    let x1 = metrics.text_origin_x + x_for_char_col(galley, col + 1).max(x_for_char_col(galley, col) + 7.0);
    let rect = Rect::from_min_max(Pos2::new(x0 - 1.0, metrics.line_y + 1.0), Pos2::new(x1 + 1.0, metrics.line_y + metrics.row_height - 1.0));
    painter.rect_filled(rect, 2.0, palette.accent_soft);
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0, palette.caret), egui::StrokeKind::Inside);
}

fn paint_fold_pill(
    painter: &egui::Painter,
    origin_x: f32,
    line_y: f32,
    row_height: f32,
    hidden_lines: usize,
    font_id: &FontId,
    palette: &EditorPalette,
) {
    let label = format!("… +{hidden_lines} lines");
    paint_inline_badge(painter, origin_x, line_y, row_height, &label, font_id, palette);
}

fn paint_inline_badge(painter: &egui::Painter, origin_x: f32, line_y: f32, row_height: f32, label: &str, font_id: &FontId, palette: &EditorPalette) {
    let badge_font = FontId::proportional((font_id.size * 0.82).max(10.0));
    let approx_w = (label.chars().count() as f32 * badge_font.size * 0.56) + 12.0;
    let rect = Rect::from_min_size(Pos2::new(origin_x, line_y + 2.0), Vec2::new(approx_w, (row_height - 4.0).max(12.0)));
    painter.rect_filled(rect, 4.0, palette.accent_soft);
    painter.rect_stroke(rect, 4.0, Stroke::new(1.0, palette.border), egui::StrokeKind::Inside);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, badge_font, palette.accent_text);
}

struct CaretDraw<'a> {
    palette: &'a EditorPalette,
    font_id: &'a FontId,
    galley: &'a Galley,
    col: usize,
    char_width: f32,
    style: CursorStyle,
    width: f32,
    ime_preedit: &'a str,
}

fn paint_caret_and_ime(ui: &Ui, painter: &egui::Painter, draw: &CaretDraw<'_>, metrics: &LineMetrics) {
    let ppp = painter.pixels_per_point();
    let caret_x = snap_to_pixel(metrics.text_origin_x + x_for_char_col(draw.galley, draw.col), ppp);
    let caret_y = snap_to_pixel(metrics.line_y + 2.0, ppp);
    let caret_h = snap_to_pixel((metrics.row_height - 4.0).max(10.0), ppp);
    match draw.style {
        CursorStyle::Line => {
            let w = snap_to_pixel(draw.width.clamp(1.0, 4.0), ppp).max(hairline_stroke_width(ppp));
            painter.rect_filled(Rect::from_min_size(Pos2::new(caret_x, caret_y), Vec2::new(w, caret_h)), 0.0, draw.palette.caret);
        }
        CursorStyle::Block => {
            let block_fill = Color32::from_rgba_unmultiplied(draw.palette.caret.r(), draw.palette.caret.g(), draw.palette.caret.b(), 105);
            let rect = Rect::from_min_size(Pos2::new(caret_x, caret_y), Vec2::new(snap_to_pixel(draw.char_width.max(7.0), ppp), caret_h));
            painter.rect_filled(rect, 1.0, block_fill);
            painter.rect_stroke(rect, 1.0, Stroke::new(hairline_stroke_width(ppp), draw.palette.caret), egui::StrokeKind::Inside);
        }
        CursorStyle::Underline => {
            let rect = Rect::from_min_size(
                Pos2::new(caret_x, snap_to_pixel(metrics.line_y + metrics.row_height - 3.0, ppp)),
                Vec2::new(snap_to_pixel(draw.char_width.max(7.0), ppp), snap_to_pixel(2.0, ppp).max(hairline_stroke_width(ppp))),
            );
            painter.rect_filled(rect, 0.0, draw.palette.caret);
        }
    }
    if !draw.ime_preedit.is_empty() {
        let preedit_galley = ui.fonts_mut(|f| f.layout_no_wrap(draw.ime_preedit.to_owned(), draw.font_id.clone(), draw.palette.accent_text));
        let box_rect = Rect::from_min_size(Pos2::new(caret_x, metrics.line_y), preedit_galley.size() + Vec2::new(4.0, 2.0));
        let text_y = metrics.line_y + ((metrics.row_height - draw.galley.size().y) * 0.5).max(0.0);
        painter.rect_filled(box_rect, 2.0, draw.palette.accent_soft);
        painter.galley(Pos2::new(caret_x + 2.0, text_y), preedit_galley, draw.palette.accent_text);
    }
}

fn paint_column_ruler(
    painter: &egui::Painter,
    ruler_column: usize,
    text_origin_x: f32,
    digit_width: f32,
    gutter_max_x: f32,
    canvas_rect: Rect,
    palette: &EditorPalette,
) {
    if ruler_column == 0 {
        return;
    }
    let ppp = painter.pixels_per_point();
    let ruler_x = snap_to_pixel_center(text_origin_x + (ruler_column as f32 * digit_width), ppp);
    if ruler_x > gutter_max_x && ruler_x < canvas_rect.max.x {
        painter.line_segment(
            [Pos2::new(ruler_x, canvas_rect.min.y), Pos2::new(ruler_x, canvas_rect.max.y)],
            Stroke::new(hairline_stroke_width(ppp), palette.gutter_divider),
        );
    }
}

fn paint_line_indent_guides(painter: &egui::Painter, frame: &EditorFrame<'_>, line_idx: usize, digit_width: f32, metrics: &LineMetrics) {
    let step = frame.config.tab_width;
    if step == 0 {
        return;
    }
    let ppp = painter.pixels_per_point();
    let stroke = Stroke::new(hairline_stroke_width(ppp), frame.palette.gutter_divider);
    let leading_cols = leading_indent_columns(frame.buffer, line_idx, step);
    let mut col = step;
    while col < leading_cols {
        let gx = snap_to_pixel_center(metrics.text_origin_x + col as f32 * digit_width, ppp);
        painter.line_segment([Pos2::new(gx, metrics.line_y), Pos2::new(gx, metrics.line_y + metrics.row_height)], stroke);
        col += step;
    }
}

struct LineCaretContext<'a> {
    frame: &'a EditorFrame<'a>,
    line_idx: usize,
    font_id: &'a FontId,
    galley: &'a Galley,
    digit_width: f32,
    metrics: &'a LineMetrics,
    ime_preedit: &'a str,
}

fn paint_line_carets(ui: &Ui, painter: &egui::Painter, ctx: &LineCaretContext<'_>) {
    let primary_sel = ctx.frame.buffer.selections().primary();
    for &sel in ctx.frame.buffer.selections().as_slice() {
        if let Ok(pos) = ctx.frame.buffer.char_to_position(sel.head)
            && pos.line == ctx.line_idx
        {
            let preedit = if sel == primary_sel { ctx.ime_preedit } else { "" };
            let draw = CaretDraw {
                palette: ctx.frame.palette,
                font_id: ctx.font_id,
                galley: ctx.galley,
                col: pos.col,
                char_width: ctx.digit_width,
                style: ctx.frame.config.cursor_style,
                width: ctx.frame.config.cursor_width,
                ime_preedit: preedit,
            };
            paint_caret_and_ime(ui, painter, &draw, ctx.metrics);
        }
    }
}

fn leading_indent_columns(buffer: &TextBuffer, line_idx: usize, tab_width: usize) -> usize {
    let Some((prefix, _)) = buffer.line_prefix_without_eol(line_idx, 256) else {
        return 0;
    };
    let mut cols = 0usize;
    for ch in prefix.chars() {
        match ch {
            ' ' => cols += 1,
            '\t' => cols += tab_width.max(1),
            _ => break,
        }
    }
    cols
}

fn auto_close_pair(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        _ => None,
    }
}

fn is_closing_auto_pair_char(ch: char) -> bool {
    matches!(ch, ')' | ']' | '}' | '"' | '\'')
}

/// Extracts the active identifier under the caret or single-line selection for occurrence highlights.
fn active_word_for_occurrences(buffer: &TextBuffer, primary_sel: Selection) -> Option<(String, usize, usize)> {
    let (start, end) = if !primary_sel.is_empty() {
        let len = primary_sel.len();
        if !(2..=64).contains(&len) {
            return None;
        }
        (primary_sel.start(), primary_sel.end())
    } else {
        let (ws, we) = buffer.word_bounds_at(primary_sel.head);
        let len = we.saturating_sub(ws);
        if !(2..=64).contains(&len) {
            return None;
        }
        (ws, we)
    };
    let word = buffer.slice(start, end).ok()?;
    if word.chars().all(is_word_char) { Some((word, start, end)) } else { None }
}

fn paint_line_highlights(
    painter: &egui::Painter,
    frame: &EditorFrame<'_>,
    line_idx: usize,
    active_word: Option<&(String, usize, usize)>,
    bracket_pair: Option<(usize, usize)>,
    metrics: &LineMetrics,
    galley: &Galley,
) {
    paint_line_matches(painter, frame, metrics, galley);
    if let Some((word, src_start, src_end)) = active_word {
        let query = WordOccurrenceQuery { line_idx, word, source_span: (*src_start, *src_end) };
        paint_word_occurrences(painter, frame.buffer, &query, metrics, galley, frame.palette);
    }
    for &sel in frame.buffer.selections().as_slice() {
        if !sel.is_empty() {
            paint_line_selection(painter, sel, metrics, galley, frame.palette.selection_bg);
        }
    }
    if let Some((b0, b1)) = bracket_pair {
        paint_bracket_highlight(painter, b0, metrics, galley, frame.palette);
        paint_bracket_highlight(painter, b1, metrics, galley, frame.palette);
    }
}

struct WordOccurrenceQuery<'a> {
    line_idx: usize,
    word: &'a str,
    source_span: (usize, usize),
}

fn paint_word_occurrences(
    painter: &egui::Painter,
    buffer: &TextBuffer,
    query: &WordOccurrenceQuery<'_>,
    metrics: &LineMetrics,
    galley: &Galley,
    palette: &EditorPalette,
) {
    let Some((line_text, _)) = buffer.line_prefix_without_eol(query.line_idx, MAX_RENDER_LINE_CHARS) else {
        return;
    };
    let word = query.word;
    if !line_text.contains(word) {
        return;
    }
    let word_chars = word.chars().count();
    let chars: Vec<char> = line_text.chars().collect();
    if chars.len() < word_chars {
        return;
    }
    let fill = Color32::from_rgba_unmultiplied(
        palette.accent_solid.r(),
        palette.accent_solid.g(),
        palette.accent_solid.b(),
        if palette.is_dark { 36 } else { 22 },
    );
    let stroke_color = Color32::from_rgba_unmultiplied(
        palette.accent_solid.r(),
        palette.accent_solid.g(),
        palette.accent_solid.b(),
        if palette.is_dark { 110 } else { 78 },
    );
    let mut byte_offset = 0usize;
    while let Some(rel) = line_text[byte_offset..].find(word) {
        let match_byte = byte_offset + rel;
        let col = line_text[..match_byte].chars().count();
        let left_ok = col == 0 || !is_word_char(chars[col - 1]);
        let right_ok = col + word_chars >= chars.len() || !is_word_char(chars[col + word_chars]);
        let abs_start = metrics.line_start_char + col;
        let abs_end = abs_start + word_chars;
        if left_ok && right_ok && (abs_start, abs_end) != query.source_span {
            let x0 = metrics.text_origin_x + x_for_char_col(galley, col);
            let x1 = metrics.text_origin_x + x_for_char_col(galley, col + word_chars);
            if x1 > x0 {
                let rect = Rect::from_min_max(Pos2::new(x0, metrics.line_y + 1.0), Pos2::new(x1, metrics.line_y + metrics.row_height - 1.0));
                painter.rect_filled(rect, 3.0, fill);
                painter.rect_stroke(rect, 3.0, Stroke::new(1.0, stroke_color), egui::StrokeKind::Inside);
            }
        }
        byte_offset = match_byte + word.len();
    }
}

/// Paints a sleek 5px overview marker lane along the far-right viewport edge showing bookmarks,
/// search matches, and the active caret line for instant spatial orientation in long files.
fn paint_overview_marks(ui: &Ui, frame: &EditorFrame<'_>, total_lines: usize, visible_rows: usize, active_line: usize) {
    let clip = ui.clip_rect();
    if clip.height() < 48.0 || clip.width() < 80.0 {
        return;
    }
    let has_marks = !frame.search_matches.is_empty() || !frame.bookmarks.is_empty();
    let overflows_vertically = total_lines > visible_rows;
    if !has_marks && !overflows_vertically {
        return;
    }
    let lane_w = 4.0;
    let lane_x = clip.max.x - lane_w - 5.0;
    let top_y = clip.min.y + 12.0;
    let span_h = (clip.height() - 24.0).max(1.0);
    let denom = (total_lines.saturating_sub(1)).max(1) as f32;
    let painter = ui.painter_at(clip);

    // Search match marks (sampled smoothly up to 240 ticks).
    let match_count = frame.search_matches.len();
    if match_count > 0 {
        let step = (match_count / 240).max(1);
        let mark_color = Color32::from_rgba_unmultiplied(
            frame.palette.match_current_bg.r(),
            frame.palette.match_current_bg.g(),
            frame.palette.match_current_bg.b(),
            210,
        );
        for span in frame.search_matches.iter().step_by(step) {
            if let Ok(ch) = frame.buffer.byte_to_char(span.start)
                && let Ok(line) = frame.buffer.char_to_line(ch)
            {
                let y = top_y + (line as f32 / denom) * span_h;
                painter.rect_filled(Rect::from_min_size(Pos2::new(lane_x, y.round()), Vec2::new(lane_w, 2.0)), 1.0, mark_color);
            }
        }
    }

    // Bookmark marks.
    for &bm_line in frame.bookmarks {
        let y = top_y + (bm_line.min(total_lines.saturating_sub(1)) as f32 / denom) * span_h;
        painter.rect_filled(Rect::from_min_size(Pos2::new(lane_x, y.round()), Vec2::new(lane_w, 3.0)), 1.0, frame.palette.accent_solid);
    }

    // Active caret line indicator (only for scrollable documents so short files stay spotless).
    if overflows_vertically {
        let caret_y = top_y + (active_line.min(total_lines.saturating_sub(1)) as f32 / denom) * span_h;
        let caret_mark = Color32::from_rgba_unmultiplied(
            frame.palette.accent_solid.r(),
            frame.palette.accent_solid.g(),
            frame.palette.accent_solid.b(),
            if frame.palette.is_dark { 120 } else { 110 },
        );
        painter.rect_filled(Rect::from_min_size(Pos2::new(lane_x - 1.0, caret_y.round()), Vec2::new(lane_w + 1.0, 2.0)), 1.0, caret_mark);
    }
}

fn build_rainbow_csv_layout_job(
    line_text: &str,
    delim: char,
    font_id: &FontId,
    palette: &EditorPalette,
    show_whitespace: bool,
    wrap_width: Option<f32>,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    if let Some(max_width) = wrap_width {
        job.wrap.max_width = max_width;
    }
    if line_text.is_empty() {
        return job;
    }
    let mut col = 0usize;
    let mut seg_start = 0usize;
    let mut in_quotes = false;
    let mut iter = line_text.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if ch == '"' && delim == ',' {
            if in_quotes && iter.peek().is_some_and(|&(_, next)| next == '"') {
                let _ = iter.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if ch == delim && !in_quotes {
            if idx > seg_start {
                append_styled_segment(
                    &mut job,
                    &line_text[seg_start..idx],
                    font_id,
                    palette.rainbow_csv_color(col),
                    palette.whitespace_ink,
                    show_whitespace,
                );
            }
            let delim_end = idx + ch.len_utf8();
            append_styled_segment(&mut job, &line_text[idx..delim_end], font_id, palette.text_muted, palette.whitespace_ink, show_whitespace);
            seg_start = delim_end;
            col = col.saturating_add(1);
        }
    }
    if seg_start < line_text.len() {
        append_styled_segment(&mut job, &line_text[seg_start..], font_id, palette.rainbow_csv_color(col), palette.whitespace_ink, show_whitespace);
    }
    job
}

fn build_line_layout_job(
    line_text: &str,
    spans: Option<&[HighlightSpan]>,
    font_id: &FontId,
    palette: &EditorPalette,
    show_whitespace: bool,
    wrap_width: Option<f32>,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    if let Some(max_width) = wrap_width {
        job.wrap.max_width = max_width;
    }
    if line_text.is_empty() {
        return job;
    }

    if let Some(spans) = spans
        && !spans.is_empty()
    {
        for span in spans {
            let start = span.start.min(line_text.len());
            let end = span.end.min(line_text.len());
            if start >= end || !line_text.is_char_boundary(start) || !line_text.is_char_boundary(end) {
                continue;
            }
            let slice = &line_text[start..end];
            append_styled_segment(&mut job, slice, font_id, palette.syntax_color(span.role), palette.whitespace_ink, show_whitespace);
        }
        return job;
    }

    append_styled_segment(&mut job, line_text, font_id, palette.syntax_color(HighlightRole::Plain), palette.whitespace_ink, show_whitespace);
    job
}

fn append_styled_segment(job: &mut LayoutJob, text: &str, font_id: &FontId, color: egui::Color32, ws_color: egui::Color32, show_ws: bool) {
    if !show_ws {
        job.append(text, 0.0, TextFormat::simple(font_id.clone(), color));
        return;
    }
    let mut run = String::new();
    for ch in text.chars() {
        if ch == ' ' || ch == '\t' {
            if !run.is_empty() {
                job.append(&run, 0.0, TextFormat::simple(font_id.clone(), color));
                run.clear();
            }
            let glyph = if ch == ' ' { "·" } else { "→   " };
            job.append(glyph, 0.0, TextFormat::simple(font_id.clone(), ws_color));
        } else {
            run.push(ch);
        }
    }
    if !run.is_empty() {
        job.append(&run, 0.0, TextFormat::simple(font_id.clone(), color));
    }
}

fn x_for_char_col(galley: &Galley, char_col: usize) -> f32 {
    let cursor = egui::text::CCursor::new(char_col);
    galley.pos_from_cursor(cursor).min.x
}

fn paint_line_selection(painter: &egui::Painter, sel: Selection, metrics: &LineMetrics, galley: &Galley, fill: egui::Color32) {
    let line_end_char = metrics.line_start_char.saturating_add(metrics.line_char_len);
    if sel.end() <= metrics.line_start_char || sel.start() > line_end_char {
        return;
    }
    let local_start = sel.start().saturating_sub(metrics.line_start_char).min(metrics.line_char_len);
    let local_end = sel.end().saturating_sub(metrics.line_start_char).min(metrics.line_char_len);
    let x0 = metrics.text_origin_x + x_for_char_col(galley, local_start);
    let mut x1 = metrics.text_origin_x + x_for_char_col(galley, local_end);
    if sel.end() > line_end_char {
        x1 += 8.0;
    }
    if x1 > x0 {
        painter.rect_filled(Rect::from_min_max(Pos2::new(x0, metrics.line_y), Pos2::new(x1, metrics.line_y + metrics.row_height)), 0.0, fill);
    }
}

fn paint_line_matches(painter: &egui::Painter, frame: &EditorFrame<'_>, metrics: &LineMetrics, galley: &Galley) {
    if frame.search_matches.is_empty() {
        return;
    }
    let Ok(line_start_byte) = frame.buffer.char_to_byte(metrics.line_start_char) else {
        return;
    };
    let Ok(line_end_byte) = frame.buffer.char_to_byte(metrics.line_start_char.saturating_add(metrics.line_char_len)) else {
        return;
    };

    for (idx, span) in frame.search_matches.iter().enumerate() {
        if span.end <= line_start_byte {
            continue;
        }
        if span.start >= line_end_byte {
            break;
        }
        let s_char = frame.buffer.byte_to_char(span.start.max(line_start_byte)).unwrap_or(metrics.line_start_char);
        let e_char = frame.buffer.byte_to_char(span.end.min(line_end_byte)).unwrap_or(metrics.line_start_char);
        let x0 = metrics.text_origin_x + x_for_char_col(galley, s_char.saturating_sub(metrics.line_start_char));
        let x1 = metrics.text_origin_x + x_for_char_col(galley, e_char.saturating_sub(metrics.line_start_char));
        let color = if frame.active_match == Some(idx) { frame.palette.match_current_bg } else { frame.palette.match_bg };
        if x1 > x0 {
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, metrics.line_y + 1.0), Pos2::new(x1, metrics.line_y + metrics.row_height - 1.0)),
                2.0,
                color,
            );
        }
    }
}

fn handle_pointer_input(
    ui: &Ui,
    response: &egui::Response,
    geom: &CanvasGeometry,
    frame: &EditorFrame<'_>,
    rows: &[VisibleRow],
    state: &mut EditorViewState,
    actions: &mut Vec<EditorAction>,
) {
    let buffer = frame.buffer;
    let primary_sel = buffer.selections().primary();
    if response.drag_stopped() {
        state.column_anchor = None;
        state.column_head = None;
    }
    let Some(pointer) = response.interact_pointer_pos() else {
        return;
    };

    // Gutter click: left zone toggles bookmark, right fold zone toggles code fold.
    if geom.show_gutter
        && response.clicked()
        && pointer.x >= geom.gutter_rect.min.x
        && pointer.x <= geom.gutter_rect.max.x
        && let Some(row) = rows.iter().find(|r| pointer.y >= r.line_y && pointer.y < r.line_y + r.line_height)
    {
        if row.foldable && pointer.x >= geom.gutter_rect.max.x - FOLD_ZONE_WIDTH - 2.0 {
            actions.push(EditorAction::ToggleFold(row.line_idx));
        } else {
            actions.push(EditorAction::ToggleBookmark(row.line_idx));
        }
        return;
    }

    let local_x = (pointer.x - geom.text_origin_x).max(0.0);
    let (line_idx, char_offset, virtual_col) = if let Some(row) = rows.iter().find(|r| pointer.y >= r.line_y && pointer.y < r.line_y + r.line_height)
    {
        let local_y = (pointer.y - row.line_y).max(0.0);
        let ccursor = row.galley.cursor_from_pos(Vec2::new(local_x, local_y));
        let col: usize = ccursor.index.into();
        let clamped_col = col.min(row.line_char_len);
        let approx_col = (local_x / geom.char_width.max(4.0)).round() as usize;
        let vcol = if local_x > row.galley.size().x + geom.char_width * 0.4 { approx_col.max(clamped_col) } else { clamped_col };
        (row.line_idx, row.line_start_char.saturating_add(clamped_col), vcol)
    } else {
        let rel_y = (pointer.y - geom.canvas_rect.min.y).max(0.0);
        let idx = ((rel_y / geom.row_height).floor() as usize).min(geom.total_lines.saturating_sub(1));
        let vcol = (local_x / geom.char_width.max(4.0)).round() as usize;
        (idx, buffer.line_to_char(idx).unwrap_or(0), vcol)
    };

    let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
    let pointer_pos = Position::new(line_idx, virtual_col);

    if response.triple_clicked() {
        state.column_anchor = None;
        state.column_head = None;
        let line_start = buffer.line_to_char(line_idx).unwrap_or(0);
        let line_end = line_start.saturating_add(buffer.line_len_chars_without_eol(line_idx).unwrap_or(0));
        actions.push(EditorAction::SetSelection(Selection::new(line_start, line_end)));
    } else if response.double_clicked() {
        state.column_anchor = None;
        state.column_head = None;
        let (ws, we) = word_bounds_at(buffer, char_offset);
        actions.push(EditorAction::SetSelection(Selection::new(ws, we)));
    } else if response.drag_started() && alt && shift {
        state.column_anchor = Some(pointer_pos);
        state.column_head = Some(pointer_pos);
        actions.push(EditorAction::SetSelections(buffer.build_column_selection(pointer_pos, pointer_pos)));
    } else if response.dragged() {
        if let Some(anchor) = state.column_anchor {
            state.column_head = Some(pointer_pos);
            actions.push(EditorAction::SetSelections(buffer.build_column_selection(anchor, pointer_pos)));
        } else if alt && shift {
            let anchor = buffer.char_to_position(primary_sel.anchor).unwrap_or(pointer_pos);
            state.column_anchor = Some(anchor);
            state.column_head = Some(pointer_pos);
            actions.push(EditorAction::SetSelections(buffer.build_column_selection(anchor, pointer_pos)));
        } else {
            actions.push(EditorAction::SetSelection(Selection::new(primary_sel.anchor, char_offset)));
        }
    } else if response.clicked() {
        if alt && shift {
            let anchor = buffer.char_to_position(primary_sel.anchor).unwrap_or(pointer_pos);
            state.column_anchor = Some(anchor);
            state.column_head = Some(pointer_pos);
            actions.push(EditorAction::SetSelections(buffer.build_column_selection(anchor, pointer_pos)));
        } else if alt {
            state.column_anchor = None;
            state.column_head = None;
            let mut next = buffer.selections().clone();
            next.add(Selection::caret(char_offset));
            actions.push(EditorAction::SetSelections(next));
        } else {
            state.column_anchor = None;
            state.column_head = None;
            let next = if shift { Selection::new(primary_sel.anchor, char_offset) } else { Selection::caret(char_offset) };
            actions.push(EditorAction::SetSelection(next));
        }
    }
}

fn handle_keyboard_and_ime(
    ui: &Ui,
    frame: &EditorFrame<'_>,
    primary_sel: Selection,
    visible_rows: usize,
    state: &mut EditorViewState,
    actions: &mut Vec<EditorAction>,
) {
    let events = ui.input(|i| i.events.clone());
    let mut sel = primary_sel;

    for event in events {
        if dispatch_single_event(ui, event, frame, &mut sel, visible_rows, state, actions) {
            return;
        }
    }
}

fn dispatch_single_event(
    ui: &Ui,
    event: Event,
    frame: &EditorFrame<'_>,
    sel: &mut Selection,
    visible_rows: usize,
    state: &mut EditorViewState,
    actions: &mut Vec<EditorAction>,
) -> bool {
    let multi = frame.buffer.selections().is_multi();
    match event {
        Event::Text(text) if !frame.read_only && !text.is_empty() => {
            if multi {
                actions.push(EditorAction::EditSelections(text));
            } else if frame.config.auto_close_brackets && text.chars().count() == 1 {
                if let Some(ch) = text.chars().next() {
                    // Smart overtype: typing a closing delimiter immediately before the same char advances past it.
                    if sel.is_empty() && is_closing_auto_pair_char(ch) && frame.buffer.char_at(sel.head) == Some(ch) {
                        actions.push(EditorAction::SetSelection(Selection::caret(sel.head + 1)));
                        return true;
                    }
                    if let Some(close) = auto_close_pair(ch) {
                        if !sel.is_empty() {
                            let inner = frame.buffer.slice(sel.start(), sel.end()).unwrap_or_default();
                            let wrapped = format!("{ch}{inner}{close}");
                            let inner_start = sel.start() + 1;
                            let inner_end = inner_start + inner.chars().count();
                            actions.push(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text: wrapped });
                            actions.push(EditorAction::SetSelection(Selection::new(inner_start, inner_end)));
                            return true;
                        }
                        let next_char =
                            frame.buffer.slice(sel.end(), (sel.end() + 1).min(frame.buffer.len_chars())).ok().and_then(|s| s.chars().next());
                        let next_is_word = next_char.is_some_and(is_word_char);
                        if !next_is_word {
                            let pair = format!("{ch}{close}");
                            let mid = sel.start() + 1;
                            actions.push(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text: pair });
                            actions.push(EditorAction::SetSelection(Selection::caret(mid)));
                            return true;
                        }
                    }
                }
                actions.push(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text });
            } else {
                actions.push(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text });
            }
            true
        }
        Event::Ime(ImeEvent::Preedit { text: preedit, .. }) => {
            state.ime_preedit = preedit;
            false
        }
        Event::Ime(ImeEvent::Commit(committed)) if !frame.read_only => {
            state.ime_preedit.clear();
            if committed.is_empty() {
                return false;
            }
            if multi {
                actions.push(EditorAction::EditSelections(committed));
            } else {
                actions.push(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text: committed });
            }
            true
        }
        Event::Copy => {
            copy_selections(ui, frame.buffer);
            false
        }
        Event::Cut => {
            copy_selections(ui, frame.buffer);
            if !frame.read_only {
                if multi {
                    actions.push(EditorAction::EditSelections(String::new()));
                    return true;
                } else if !sel.is_empty() {
                    actions.push(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text: String::new() });
                    return true;
                }
            }
            false
        }
        Event::Paste(pasted) if !frame.read_only && !pasted.is_empty() => {
            if multi {
                let pasted_lines: Vec<String> = split_pasted_lines(&pasted);
                if pasted_lines.len() == frame.buffer.selections().len() {
                    actions.push(EditorAction::EditSelectionsPerCursor(pasted_lines));
                } else {
                    actions.push(EditorAction::EditSelections(pasted));
                }
            } else {
                actions.push(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text: pasted });
            }
            true
        }
        Event::Key { key, pressed: true, modifiers, .. } => handle_key_press(key, modifiers, frame, sel, visible_rows, state, actions),
        _ => false,
    }
}

fn copy_selections(ui: &Ui, buffer: &TextBuffer) {
    let sels = buffer.selections().as_slice();
    if sels.len() <= 1 {
        let sel = buffer.selections().primary();
        if !sel.is_empty()
            && let Ok(copied) = buffer.slice(sel.start(), sel.end())
        {
            ui.ctx().copy_text(copied);
        }
        return;
    }
    if sels.iter().all(|s| s.is_empty()) {
        return;
    }
    let eol = buffer.line_ending().as_str();
    let mut parts = Vec::with_capacity(sels.len());
    for sel in sels {
        if let Ok(slice) = buffer.slice(sel.start(), sel.end()) {
            parts.push(slice);
        }
    }
    ui.ctx().copy_text(parts.join(eol));
}

fn split_pasted_lines(text: &str) -> Vec<String> {
    let trimmed = text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).or_else(|| text.strip_suffix('\r')).unwrap_or(text);
    trimmed.split('\n').map(|s| s.strip_suffix('\r').unwrap_or(s).to_owned()).collect()
}

fn handle_key_press(
    key: Key,
    modifiers: Modifiers,
    frame: &EditorFrame<'_>,
    sel: &mut Selection,
    visible_rows: usize,
    state: &mut EditorViewState,
    actions: &mut Vec<EditorAction>,
) -> bool {
    let cmd = modifiers.command || modifiers.ctrl;
    let multi = frame.buffer.selections().is_multi();

    if key == Key::Escape && multi {
        state.column_anchor = None;
        state.column_head = None;
        actions.push(EditorAction::SetSelection(*sel));
        return true;
    }

    // Alt+Shift+Arrow keys create and extend rectangular column/block selections.
    if modifiers.alt && modifiers.shift && !cmd && matches!(key, Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight) {
        let anchor = state.column_anchor.unwrap_or_else(|| frame.buffer.char_to_position(sel.anchor).unwrap_or_default());
        let mut head = state.column_head.unwrap_or_else(|| frame.buffer.char_to_position(sel.head).unwrap_or_default());
        let max_line = frame.buffer.len_lines().saturating_sub(1);
        match key {
            Key::ArrowUp => head.line = head.line.saturating_sub(1),
            Key::ArrowDown => head.line = (head.line + 1).min(max_line),
            Key::ArrowLeft => head.col = head.col.saturating_sub(1),
            Key::ArrowRight => {
                let line_len = frame.buffer.line_len_chars_without_eol(head.line).unwrap_or(0);
                head.col = (head.col + 1).min(line_len.max(head.col));
            }
            _ => {}
        }
        state.column_anchor = Some(anchor);
        state.column_head = Some(head);
        state.pending_scroll_line = Some(head.line);
        actions.push(EditorAction::SetSelections(frame.buffer.build_column_selection(anchor, head)));
        return true;
    }

    // Reserve Alt+Up / Alt+Down and Ctrl+Alt+Up / Down for global line/multi-cursor shortcuts.
    if modifiers.alt && matches!(key, Key::ArrowUp | Key::ArrowDown) {
        return false;
    }

    if let Some(action) = editing_key_action(key, cmd, modifiers.shift, frame, *sel, multi) {
        state.column_anchor = None;
        state.column_head = None;
        actions.push(action);
        return true;
    }

    if matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::PageUp | Key::PageDown) {
        state.column_anchor = None;
        state.column_head = None;
        if multi {
            let moved: Vec<Selection> = frame
                .buffer
                .selections()
                .as_slice()
                .iter()
                .map(|s| {
                    let head = compute_navigation_head(key, cmd, frame.buffer, s.head, visible_rows);
                    if modifiers.shift { Selection::new(s.anchor, head) } else { Selection::caret(head) }
                })
                .collect();
            let last_idx = moved.len().saturating_sub(1);
            actions.push(EditorAction::SetSelections(SelectionSet::from_selections(moved, last_idx)));
            return true;
        }
        let next_head = compute_navigation_head(key, cmd, frame.buffer, sel.head, visible_rows);
        let next_sel = if modifiers.shift { Selection::new(sel.anchor, next_head) } else { Selection::caret(next_head) };
        *sel = next_sel;
        if let Ok(pos) = frame.buffer.char_to_position(next_head) {
            state.pending_scroll_line = Some(pos.line);
        }
        actions.push(EditorAction::SetSelection(next_sel));
        return true;
    }
    false
}

fn editing_key_action(key: Key, cmd: bool, shift: bool, frame: &EditorFrame<'_>, sel: Selection, multi: bool) -> Option<EditorAction> {
    match key {
        Key::A if cmd => Some(EditorAction::SetSelection(Selection::new(0, frame.buffer.len_chars()))),
        Key::Z if cmd && shift => Some(EditorAction::Redo),
        Key::Z if cmd => Some(EditorAction::Undo),
        Key::Y if cmd => Some(EditorAction::Redo),
        Key::Enter if !frame.read_only => {
            if multi {
                return Some(EditorAction::EditSelections(frame.buffer.line_ending().as_str().to_owned()));
            }
            let text = if frame.config.auto_indent {
                let pos = frame.buffer.char_to_position(sel.start()).unwrap_or_default();
                let current_line = frame.buffer.line_without_eol(pos.line).unwrap_or_default();
                let indent: String = current_line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
                format!("{}{indent}", frame.buffer.line_ending().as_str())
            } else {
                frame.buffer.line_ending().as_str().to_owned()
            };
            Some(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text })
        }
        Key::Tab if !frame.read_only && shift => Some(EditorAction::IndentLines { outdent: true }),
        Key::Tab if !frame.read_only => {
            if !multi && !sel.is_empty() {
                let spans_lines =
                    frame.buffer.char_to_line(sel.start()).ok().zip(frame.buffer.char_to_line(sel.end()).ok()).is_some_and(|(a, b)| a != b);
                if spans_lines {
                    return Some(EditorAction::IndentLines { outdent: false });
                }
            }
            let text = if frame.config.expand_tabs { " ".repeat(frame.config.tab_width) } else { "\t".to_owned() };
            if multi {
                Some(EditorAction::EditSelections(text))
            } else {
                Some(EditorAction::ReplaceRange { start: sel.start(), end: sel.end(), text })
            }
        }
        Key::Backspace if !frame.read_only => {
            if multi {
                Some(EditorAction::DeleteSelections { backward: true })
            } else if frame.config.auto_close_brackets
                && sel.is_empty()
                && sel.head > 0
                && let Some(prev_ch) = frame.buffer.char_at(sel.head - 1)
                && let Some(expected_close) = auto_close_pair(prev_ch)
                && frame.buffer.char_at(sel.head) == Some(expected_close)
            {
                Some(EditorAction::ReplaceRange { start: sel.head - 1, end: sel.head + 1, text: String::new() })
            } else {
                delete_action(sel, true, frame.buffer.len_chars())
            }
        }
        Key::Delete if !frame.read_only => {
            if multi {
                Some(EditorAction::DeleteSelections { backward: false })
            } else {
                delete_action(sel, false, frame.buffer.len_chars())
            }
        }
        _ => None,
    }
}

fn delete_action(sel: Selection, backward: bool, len_chars: usize) -> Option<EditorAction> {
    let (start, end) = if !sel.is_empty() {
        (sel.start(), sel.end())
    } else if backward && sel.head > 0 {
        (sel.head - 1, sel.head)
    } else if !backward && sel.head < len_chars {
        (sel.head, sel.head + 1)
    } else {
        return None;
    };
    Some(EditorAction::ReplaceRange { start, end, text: String::new() })
}

fn compute_navigation_head(key: Key, cmd: bool, buffer: &TextBuffer, head: usize, visible_rows: usize) -> usize {
    let len = buffer.len_chars();
    let pos = buffer.char_to_position(head).unwrap_or_default();
    match key {
        Key::ArrowLeft if cmd => prev_word_boundary(buffer, head),
        Key::ArrowRight if cmd => next_word_boundary(buffer, head),
        Key::ArrowLeft => head.saturating_sub(1),
        Key::ArrowRight => (head + 1).min(len),
        Key::ArrowUp => buffer.position_to_char(Position::new(pos.line.saturating_sub(1), pos.col)).unwrap_or(0),
        Key::ArrowDown => {
            let target = (pos.line + 1).min(buffer.len_lines().saturating_sub(1));
            buffer.position_to_char(Position::new(target, pos.col)).unwrap_or(len)
        }
        Key::Home if cmd => 0,
        Key::End if cmd => len,
        Key::Home => buffer.line_to_char(pos.line).unwrap_or(0),
        Key::End => {
            let line_start = buffer.line_to_char(pos.line).unwrap_or(0);
            line_start.saturating_add(buffer.line_len_chars_without_eol(pos.line).unwrap_or(0))
        }
        Key::PageUp => buffer.position_to_char(Position::new(pos.line.saturating_sub(visible_rows), pos.col)).unwrap_or(0),
        Key::PageDown => {
            let target = pos.line.saturating_add(visible_rows).min(buffer.len_lines().saturating_sub(1));
            buffer.position_to_char(Position::new(target, pos.col)).unwrap_or(len)
        }
        _ => head,
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn word_bounds_at(buffer: &TextBuffer, offset: usize) -> (usize, usize) {
    let Ok(pos) = buffer.char_to_position(offset) else {
        return (offset, offset);
    };
    let line_start = buffer.line_to_char(pos.line).unwrap_or(0);
    let line = buffer.line_without_eol(pos.line).unwrap_or_default();
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return (line_start, line_start);
    }
    let col = pos.col.min(chars.len().saturating_sub(1));
    let target_word = is_word_char(chars[col]);
    let mut start = col;
    while start > 0 && is_word_char(chars[start - 1]) == target_word {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && is_word_char(chars[end]) == target_word {
        end += 1;
    }
    (line_start + start, line_start + end)
}

fn prev_word_boundary(buffer: &TextBuffer, offset: usize) -> usize {
    if offset == 0 {
        return 0;
    }
    let start_window = offset.saturating_sub(128);
    let Ok(slice) = buffer.slice(start_window, offset) else {
        return offset.saturating_sub(1);
    };
    let chars: Vec<char> = slice.chars().collect();
    let mut i = chars.len();
    while i > 0 && !is_word_char(chars[i - 1]) {
        i -= 1;
    }
    while i > 0 && is_word_char(chars[i - 1]) {
        i -= 1;
    }
    start_window + i
}

fn next_word_boundary(buffer: &TextBuffer, offset: usize) -> usize {
    let len = buffer.len_chars();
    if offset >= len {
        return len;
    }
    let end_window = (offset + 128).min(len);
    let Ok(slice) = buffer.slice(offset, end_window) else {
        return (offset + 1).min(len);
    };
    let chars: Vec<char> = slice.chars().collect();
    let mut i = 0;
    while i < chars.len() && is_word_char(chars[i]) {
        i += 1;
    }
    while i < chars.len() && !is_word_char(chars[i]) {
        i += 1;
    }
    offset + i
}

/// Computes scrollable vertical canvas height for the editor:
/// - Empty files (`is_empty == true`) stay flush with `viewport_height` (no vertical scroll).
/// - When `scroll_past_end` is enabled, non-empty files get natural downward overscroll past the last line.
/// - When `scroll_past_end` is disabled, canvas height stops cleanly at the last line (or viewport height).
#[must_use]
fn compute_editor_content_height(is_empty: bool, display_row_count: usize, row_height: f32, viewport_height: f32, scroll_past_end: bool) -> f32 {
    if is_empty {
        return viewport_height;
    }
    let raw_height = display_row_count as f32 * row_height;
    if !scroll_past_end {
        return (raw_height + row_height * 0.5).max(viewport_height);
    }
    let beyond_last = (viewport_height * 0.65).max(row_height * 6.0);
    let short_doc_slack = (viewport_height * 0.22).clamp(row_height * 4.0, row_height * 7.0);
    (raw_height + beyond_last).max(viewport_height + short_doc_slack)
}

fn hash_str_fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn compute_visible_row_window(
    word_wrap: bool,
    wrap_index: &WrapHeightIndex,
    viewport: Rect,
    row_height: f32,
    display_row_count: usize,
) -> (usize, f32, usize, usize) {
    let (visible_first, first_row_y_rel) = if word_wrap {
        wrap_index.row_at_y(viewport.min.y)
    } else {
        let first = ((viewport.min.y / row_height).floor().max(0.0) as usize).min(display_row_count.saturating_sub(1));
        (first, first as f32 * row_height)
    };
    let visible_rows = (viewport.height() / row_height).floor().max(1.0) as usize;
    let visible_last = if word_wrap {
        (visible_first + visible_rows + 8).min(display_row_count.saturating_sub(1))
    } else {
        (((viewport.max.y / row_height).ceil().max(0.0) as usize) + 1).min(display_row_count.saturating_sub(1))
    };
    (visible_first, first_row_y_rel, visible_last, visible_rows)
}

struct LineVisualReq<'a> {
    frame: &'a EditorFrame<'a>,
    line_idx: usize,
    large_file: bool,
    is_log_syntax: bool,
    rainbow_delim: Option<char>,
    spans: Option<&'a [HighlightSpan]>,
    font_id: &'a FontId,
    wrap_width: Option<f32>,
}

fn resolve_line_visual(ui: &mut Ui, cache: &mut LineRenderCache, req: &LineVisualReq<'_>) -> CachedLineVisual {
    let has_spans = req.is_log_syntax || req.rainbow_delim.is_some() || req.spans.is_some();
    if let Some(entry) = cache.get_touch(req.line_idx, has_spans) {
        return entry;
    }
    let (line_text, truncated) = req.frame.buffer.line_prefix_without_eol(req.line_idx, MAX_RENDER_LINE_CHARS).unwrap_or_default();
    let line_char_len = line_text.chars().count();
    let job = if let Some(delim) = req.rainbow_delim {
        build_rainbow_csv_layout_job(&line_text, delim, req.font_id, req.frame.palette, req.frame.config.show_whitespace, req.wrap_width)
    } else {
        let owned_log_spans = if req.is_log_syntax && !truncated { Some(highlight_log_line(&line_text)) } else { None };
        let eff_spans = if truncated {
            None
        } else if let Some(log_spans) = owned_log_spans.as_deref() {
            Some(log_spans)
        } else {
            req.spans
        };
        build_line_layout_job(&line_text, eff_spans, req.font_id, req.frame.palette, req.frame.config.show_whitespace, req.wrap_width)
    };
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let foldable = !req.large_file && fold_range_at(req.frame.buffer, req.line_idx).is_some();
    let built = CachedLineVisual { galley, line_char_len, truncated, foldable, had_syntax: has_spans, last_used_tick: 0 };
    cache.insert(req.line_idx, built.clone());
    built
}

#[cfg(test)]
mod tests {
    use egui::{Color32, Context, FontId};
    use textcraft_engine::DocumentId;

    use super::{CachedLineVisual, LineCacheContextKey, LineRenderCache, compute_editor_content_height};

    fn sample_cache_key() -> LineCacheContextKey {
        LineCacheContextKey {
            doc_id: DocumentId(1),
            revision: 1,
            font_size_bits: 14.0_f32.to_bits(),
            font_revision: 1,
            font_atlas_epoch: 1,
            font_tex_size: [2048, 256],
            pixels_per_point_bits: 1.0_f32.to_bits(),
            show_whitespace: false,
            wrap_width_bits: f32::INFINITY.to_bits(),
            palette_key: (Color32::WHITE, Color32::BLACK, Color32::BLUE, false),
            syntax_tag: 0,
            syntax_ready: true,
            rainbow_delim: 0,
        }
    }

    fn dummy_cached_line() -> Option<CachedLineVisual> {
        let ctx = Context::default();
        let mut galley = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            galley = Some(ui.fonts_mut(|f| f.layout_no_wrap("hello".to_owned(), FontId::monospace(14.0), Color32::WHITE)));
        });
        output.textures_delta.clear();
        galley.map(|galley| CachedLineVisual { galley, line_char_len: 5, truncated: false, foldable: false, had_syntax: true, last_used_tick: 0 })
    }

    #[test]
    fn wrap_height_index_resolves_rows_and_offsets_across_blocks() {
        let mut idx = super::WrapHeightIndex::default();
        idx.sync(DocumentId(1), 1, 600.0, 20.0, 1000);
        assert!((idx.total_height() - 20_000.0).abs() < 0.01);
        idx.update_row_height(10, 60.0); // +40px in block 0
        idx.update_row_height(300, 80.0); // +60px in block 1
        assert!((idx.total_height() - 20_100.0).abs() < 0.01);
        assert!((idx.y_of_row(11) - 260.0).abs() < 0.01);
        assert!((idx.y_of_row(301) - (301.0 * 20.0 + 100.0)).abs() < 0.01);
        let (row, y) = idx.row_at_y(301.0 * 20.0 + 105.0);
        assert_eq!(row, 301);
        assert!((y - (301.0 * 20.0 + 100.0)).abs() < 0.01);
    }

    #[test]
    fn syntax_cache_checkpoints_converge_after_in_place_edit() {
        let _ = textcraft_syntax::syntax_set();
        let mut text = String::new();
        for i in 0..600 {
            text.push_str(&format!("let var_{i}: usize = {i};\n"));
        }
        let mut buf = textcraft_buffer::TextBuffer::from_text(&text);
        let mut cache = super::SyntaxCache::default();
        while cache.ensure_through(DocumentId(1), &buf, "Rust", 599) {}
        assert_eq!(cache.cached_line_count(DocumentId(1)), 600);
        // Edit line 5 in-place (same line count): checkpoint convergence keeps tail cached!
        let start = buf.line_to_char(5).expect("line 5");
        buf.replace_range(start, start + 3, "let").expect("edit");
        while cache.ensure_through(DocumentId(1), &buf, "Rust", 599) {}
        assert_eq!(cache.cached_line_count(DocumentId(1)), 600);
        assert!(cache.line_spans(599).is_some());
    }

    #[test]
    fn non_empty_documents_scroll_beyond_last_line_while_empty_stays_fixed() {
        let vp = 700.0;
        let row = 21.0;

        // Completely empty file -> exact viewport height (no scrollbar / no scrolling).
        assert_eq!(compute_editor_content_height(true, 1, row, vp, true), vp);

        // Even a 1-line non-empty file scrolls comfortably below the viewport when scroll_past_end is on.
        let one_line = compute_editor_content_height(false, 1, row, vp, true);
        assert!(one_line > vp + row * 3.0);

        // With scroll_past_end disabled, a short file stays flush with viewport height.
        assert_eq!(compute_editor_content_height(false, 1, row, vp, false), vp);

        // Large file -> scrolls comfortably past the final line when enabled.
        let big = compute_editor_content_height(false, 500, row, vp, true);
        assert!(big > 500.0 * row + vp * 0.5);
        let big_tight = compute_editor_content_height(false, 500, row, vp, false);
        assert!(big_tight < big);
    }

    #[test]
    fn line_render_cache_invalidates_on_atlas_epoch_tex_size_and_dpi_change() {
        let mut cache = LineRenderCache::default();
        let base = sample_cache_key();
        let entry = dummy_cached_line();
        assert!(entry.is_some());
        let Some(entry) = entry else {
            return;
        };

        cache.sync_context(base);
        cache.lines.insert(0, entry.clone());
        // Identical key preserves cached galleys.
        cache.sync_context(base);
        assert_eq!(cache.lines.len(), 1);

        // Atlas epoch bump (e.g. CJK glyph growth / font rebuild) must invalidate.
        let mut epoch_changed = base;
        epoch_changed.font_atlas_epoch += 1;
        cache.sync_context(epoch_changed);
        assert!(cache.lines.is_empty());

        // Font texture resize must invalidate.
        cache.lines.insert(0, entry.clone());
        let mut tex_changed = epoch_changed;
        tex_changed.font_tex_size = [2048, 512];
        cache.sync_context(tex_changed);
        assert!(cache.lines.is_empty());

        // DPI / pixels_per_point change must invalidate.
        cache.lines.insert(0, entry);
        let mut dpi_changed = tex_changed;
        dpi_changed.pixels_per_point_bits = 1.5_f32.to_bits();
        cache.sync_context(dpi_changed);
        assert!(cache.lines.is_empty());
    }
}
