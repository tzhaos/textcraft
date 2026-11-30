//! MarkCraft-in-TextCraft: On-demand lazy Markdown workbench fusing Antigravity-grade rendering
//! with Typora-grade Live WYSIWYG editing, continuous keyboard flow, inline visual tables/math/code,
//! and zero overhead on plain-text files.

pub mod parser;
pub mod renderer;

use std::collections::HashMap;
use std::path::Path;

use egui::text::{CCursor, CCursorRange};
use egui::{
    Align2, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Margin, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
};
use textcraft_engine::{Document, DocumentId};
use web_time::Instant;

use crate::fonts::{ensure_markdown_typography_installed, md_bold_font, md_italic_font};
use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::storage::{MarkdownStylePreset, ToolbarPosition};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

use self::parser::{AlertKind, MarkdownStats, MdBlockKind, MdNode, TableAlign, beautify_math, compute_markdown_stats, parse_markdown};
use self::renderer::{BlockRenderCtx, MarkdownImageCache, RenderEvent, render_md_node};

const MAX_MARKDOWN_PARSE_BYTES: usize = 384 * 1024;

/// Active view mode for Markdown documents inside the MarkCraft-integrated workbench.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownViewMode {
    /// Standard raw source editor (`EditorView`).
    #[default]
    Source,
    /// Classic left source editor + right Antigravity live preview.
    Split,
    /// Typora-grade single-canvas Live WYSIWYG (seamless inline editing + continuous keyboard flow).
    Live,
}

/// Typora-style Markdown formatting action applied to the active selection or caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownFormatAction {
    ClearFormatting,
    Bold,
    Italic,
    InlineCode,
    Strike,
    Link,
    Heading(u8),
    TaskItem,
    BulletList,
    Quote,
    Alert(AlertKind),
    Table,
    CodeFence,
    Rule,
}

/// High-level events emitted by the Markdown toolbar, preview pane, or Live WYSIWYG canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownWorkbenchEvent {
    /// Toggle `- [ ]` ↔ `- [x]` on zero-based `line` in the active document.
    ToggleCheckbox { line: usize },
    /// Replace inclusive source lines `start_line..=end_line` with `new_text` (Live WYSIWYG edit).
    ReplaceLineRange { start_line: usize, end_line: usize, new_text: String },
    /// Delete inclusive source lines `start_line..=end_line` (e.g., Backspace on an empty block).
    DeleteLineRange { start_line: usize, end_line: usize },
    /// Append a new paragraph line at the end of the document (Live WYSIWYG click-below).
    AppendBlankParagraph,
    /// Apply a Typora-style inline/block formatting action.
    Format(MarkdownFormatAction),
    /// Open a link URL or relative local path.
    OpenLink(String),
    /// Toggle the Single-File Document Outline drawer.
    ToggleOutline,
    /// Copy code text to clipboard (shows subtle status note).
    CopiedCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveCursorPos {
    Start,
    End,
    Exact(usize),
}

#[derive(Clone, Debug)]
enum LiveBlockMode {
    Inline,
    Code { fence: String, lang: String },
    Math,
    Table { headers: Vec<String>, alignments: Vec<TableAlign>, rows: Vec<Vec<String>>, focused_cell: (usize, usize) },
}

struct ActiveLiveEdit {
    doc_id: DocumentId,
    start_line: usize,
    end_line: usize,
    text: String,
    mode: LiveBlockMode,
    cursor_req: Option<LiveCursorPos>,
    selection: (usize, usize),
    /// Line range pending in-flight buffer sync; prevents stale frame re-matching.
    is_virtual_blank: bool,
}

/// Action returned by an inline block editor during one frame of Live WYSIWYG rendering.
enum InlineEditOutcome {
    None,
    Changed,
    SplitAtCaret { before: String, after: String },
    TransformToRule,
    TransformToCode { lang: String },
    TransformToMath,
    ExitListToParagraph { remaining_list: String },
    ExitBlockBelow,
    NavigatePrev,
    NavigateNext,
    BackspaceAtStart,
}

/// Lazily-allocated MarkCraft subsystem (`Option<Box<MarkdownWorkbench>>` in `TextCraftApp`).
///
/// Never instantiated when editing `.txt`, `.log`, `.rs`, `.json`, `.csv`, etc. — guaranteeing
/// zero cold-start penalty and zero idle texture/AST RAM for plain-text workflows.
#[derive(Default)]
pub struct MarkdownWorkbench {
    /// Per-document Markdown view mode (`Source`, `Split`, `Live`).
    ///
    /// Keeping modes per document guarantees switching from a `.md` tab in Live mode to a `.rs`
    /// code tab never bleeds WYSIWYG onto code, AND switching a Markdown-enabled tab back to
    /// `Source` keeps its view-mode switcher permanently visible.
    doc_modes: HashMap<DocumentId, MarkdownViewMode>,
    /// Typora-style Focus Mode (dims surrounding blocks while editing a block in Live WYSIWYG).
    pub focus_mode: bool,
    cached_key: Option<(DocumentId, u64)>,
    nodes: Vec<MdNode>,
    stats: MarkdownStats,
    images: MarkdownImageCache,
    copied_block: Option<(usize, Instant)>,
    live_edit: Option<ActiveLiveEdit>,
}

/// One ordered visual slot in the Live WYSIWYG document stream (either a parsed block or a real blank line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveItem {
    Node(usize),
    BlankLine(usize),
}

impl MarkdownWorkbench {
    /// Returns `true` if `doc` is natively recognized as Markdown by syntax or file extension.
    #[must_use]
    pub fn is_markdown_doc(doc: &Document) -> bool {
        let lower_syn = doc.syntax_name.to_ascii_lowercase();
        if lower_syn.contains("markdown") {
            return true;
        }
        let lower_title = doc.title.to_ascii_lowercase();
        lower_title.ends_with(".md") || lower_title.ends_with(".markdown") || lower_title.ends_with(".mdx")
    }

    /// Returns the active [`MarkdownViewMode`] for `doc_id` (defaults to [`MarkdownViewMode::Source`]).
    #[must_use]
    pub fn mode_for(&self, doc_id: DocumentId) -> MarkdownViewMode {
        self.doc_modes.get(&doc_id).copied().unwrap_or(MarkdownViewMode::Source)
    }

    /// Updates the [`MarkdownViewMode`] for `doc_id` without affecting other open tabs.
    pub fn set_mode_for(&mut self, doc_id: DocumentId, mode: MarkdownViewMode) {
        self.doc_modes.insert(doc_id, mode);
        if mode != MarkdownViewMode::Live && self.live_edit.as_ref().is_some_and(|e| e.doc_id == doc_id) {
            self.live_edit = None;
        }
    }

    /// Returns `true` when the Markdown view-mode switcher (`Source | Split | Live`) should be shown
    /// for `doc` — stays visible even after switching back to `Source` mode!
    #[must_use]
    pub fn has_controls_for(&self, doc: &Document) -> bool {
        Self::is_markdown_doc(doc) || self.doc_modes.contains_key(&doc.id)
    }

    /// Drops per-document mode state when a tab is closed.
    pub fn remove_doc(&mut self, doc_id: DocumentId) {
        self.doc_modes.remove(&doc_id);
        if self.live_edit.as_ref().is_some_and(|e| e.doc_id == doc_id) {
            self.live_edit = None;
        }
    }

    /// Focuses and scrolls to the block or blank line containing `target_line` in Live WYSIWYG mode
    /// (used when clicking a heading in the Outline sidebar).
    pub fn focus_line(&mut self, doc: &Document, target_line: usize) {
        if let Some(node) = self
            .nodes
            .iter()
            .find(|n| target_line >= n.start_line && target_line <= n.end_line)
            .or_else(|| self.nodes.iter().find(|n| n.start_line >= target_line))
            .cloned()
        {
            self.live_edit = Some(open_edit_for_node(doc, &node, LiveCursorPos::Start));
        } else {
            let line = target_line.min(doc.buffer.len_lines().saturating_sub(1));
            let raw = extract_line_range_text(doc, line, line);
            self.live_edit = Some(build_edit_from_raw(doc.id, line, line, raw, Some(LiveCursorPos::Start)));
        }
    }

    /// Reclaims cached PNG textures and parsed AST blocks when no Markdown tabs remain open.
    pub fn evict_caches(&mut self) {
        self.images.clear();
        self.nodes.clear();
        self.cached_key = None;
        self.live_edit = None;
    }

    /// Ensures the parsed AST and lazy Bold/Italic OS typography are up to date for `doc`.
    pub fn ensure_synced(&mut self, ctx: &egui::Context, doc: &Document) {
        ensure_markdown_typography_installed(ctx);
        let key = (doc.id, doc.buffer.revision());
        if self.cached_key != Some(key) {
            let full = doc.buffer.text();
            let capped = if full.len() > MAX_MARKDOWN_PARSE_BYTES {
                let mut end = MAX_MARKDOWN_PARSE_BYTES;
                while end > 0 && !full.is_char_boundary(end) {
                    end -= 1;
                }
                &full[..end]
            } else {
                full.as_str()
            };
            self.nodes = parse_markdown(capped);
            self.stats = compute_markdown_stats(capped);
            self.cached_key = Some(key);

            // If an external edit (such as Ctrl+Z Undo / Ctrl+Y Redo / Find-Replace) changed the
            // buffer while a Live WYSIWYG block is open, re-hydrate that block from the new buffer.
            if let Some(edit) = self.live_edit.as_ref()
                && edit.doc_id == doc.id
                && !edit.is_virtual_blank
            {
                let buf_raw = extract_line_range_text(doc, edit.start_line, edit.end_line);
                if buf_raw != serialize_live_edit(edit) {
                    let target_line = edit.start_line;
                    if let Some(node) = self.nodes.iter().find(|n| target_line >= n.start_line && target_line <= n.end_line).cloned() {
                        self.live_edit = Some(open_edit_for_node(doc, &node, LiveCursorPos::End));
                    } else {
                        self.live_edit = None;
                    }
                }
            }
        }
    }

    /// Returns cached word/CJK count & reading-time stats for the active Markdown document.
    #[must_use]
    pub const fn stats(&self) -> MarkdownStats {
        self.stats
    }

    /// Clears any active inline Live WYSIWYG edit block (e.g. when leaving Live mode).
    pub fn clear_live_edit(&mut self) {
        self.live_edit = None;
    }

    /// Applies a formatting action directly inside the active Live WYSIWYG block (or creates one),
    /// returning the [`MarkdownWorkbenchEvent`] needed to persist the edit back to `doc`.
    pub fn apply_live_format(&mut self, doc: &Document, action: MarkdownFormatAction) -> Option<MarkdownWorkbenchEvent> {
        if self.live_edit.as_ref().is_none_or(|e| e.doc_id != doc.id) {
            let insert_line = doc.buffer.len_lines().saturating_sub(1);
            let formatted = apply_format_to_selection(action, "");
            let line_count = formatted.lines().count().max(1);
            let start_line = if doc.buffer.is_empty() { 0 } else { insert_line + 1 };
            let end_line = start_line + line_count.saturating_sub(1);
            self.live_edit = Some(build_edit_from_raw(doc.id, start_line, end_line, formatted.clone(), Some(LiveCursorPos::End)));
            let full_prefix = if doc.buffer.is_empty() { formatted } else { format!("\n\n{formatted}") };
            let last_line = doc.buffer.len_lines().saturating_sub(1);
            let existing = doc.buffer.line_without_eol(last_line).unwrap_or_default();
            return Some(MarkdownWorkbenchEvent::ReplaceLineRange {
                start_line: last_line,
                end_line: last_line,
                new_text: format!("{existing}{full_prefix}"),
            });
        }

        let edit = self.live_edit.as_mut()?;
        if !matches!(edit.mode, LiveBlockMode::Inline) {
            return None;
        }
        let (sel_start, sel_end) = clamped_char_range(&edit.text, edit.selection);
        let before = char_slice(&edit.text, 0, sel_start);
        let selected = char_slice(&edit.text, sel_start, sel_end);
        let after = char_slice(&edit.text, sel_end, edit.text.chars().count());

        let (next_text, next_cursor) = match action {
            MarkdownFormatAction::Heading(level) => {
                let transformed = apply_format_to_selection(MarkdownFormatAction::Heading(level), &edit.text);
                let len = transformed.chars().count();
                (transformed, len)
            }
            MarkdownFormatAction::ClearFormatting if selected.is_empty() => {
                let transformed = apply_format_to_selection(MarkdownFormatAction::ClearFormatting, &edit.text);
                let len = transformed.chars().count();
                (transformed, len)
            }
            _ => {
                let replacement = apply_format_to_selection(action, selected);
                let cursor_after = sel_start + replacement.chars().count();
                (format!("{before}{replacement}{after}"), cursor_after)
            }
        };

        let old_start = edit.start_line;
        let old_end = edit.end_line;
        edit.text = next_text.clone();
        edit.is_virtual_blank = false;
        let new_lines = edit.text.split('\n').count().max(1);
        edit.end_line = old_start + new_lines.saturating_sub(1);
        edit.cursor_req = Some(LiveCursorPos::Exact(next_cursor));
        edit.selection = (next_cursor, next_cursor);

        Some(MarkdownWorkbenchEvent::ReplaceLineRange { start_line: old_start, end_line: old_end, new_text: next_text })
    }

    /// Renders the side preview pane (used in [`MarkdownViewMode::Split`]).
    pub fn show_split_preview(
        &mut self,
        ui: &mut Ui,
        doc: &Document,
        base_font_size: f32,
        style: MarkdownStylePreset,
        palette: &EditorPalette,
    ) -> Vec<MarkdownWorkbenchEvent> {
        self.ensure_synced(ui.ctx(), doc);
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, palette.editor_bg);
        let base_dir = doc.path.as_deref().and_then(Path::parent);
        let mut raw_events = Vec::new();
        let content_w = (rect.width() - 48.0).clamp(180.0, 760.0);

        ScrollArea::vertical().id_salt(("textcraft_md_split_preview", doc.id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            let side_pad = (((rect.width() - content_w) * 0.5).max(18.0)) as i8;
            Frame::NONE.inner_margin(Margin::symmetric(side_pad, 18)).show(ui, |ui| {
                ui.set_max_width(content_w);
                if self.nodes.is_empty() {
                    ui.label(RichText::new(tr("Nothing to preview yet.")).size(base_font_size).color(palette.text_muted));
                    return;
                }
                let copied = self.copied_block;
                let mut rctx = BlockRenderCtx {
                    palette,
                    content_w,
                    base_font_size,
                    style,
                    base_dir,
                    images: &mut self.images,
                    copied_block: copied,
                    click_to_edit: false,
                    dimmed: false,
                };
                for (idx, node) in self.nodes.iter().enumerate() {
                    render_md_node(ui, idx, node, &mut rctx, &mut raw_events);
                }
            });
        });

        self.convert_render_events(ui.ctx(), raw_events)
    }

    /// Renders the single-canvas Live WYSIWYG editor (used in [`MarkdownViewMode::Live`]).
    pub fn show_live_wysiwyg(
        &mut self,
        ui: &mut Ui,
        doc: &Document,
        base_font_size: f32,
        style: MarkdownStylePreset,
        toolbar_dock: Option<ToolbarPosition>,
        palette: &EditorPalette,
    ) -> Vec<MarkdownWorkbenchEvent> {
        self.ensure_synced(ui.ctx(), doc);
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, palette.editor_bg);

        if self.live_edit.as_ref().is_some_and(|e| e.doc_id != doc.id) {
            self.live_edit = None;
        }
        // Empty documents start immediately ready to write at line 0 (zero extra click).
        if self.nodes.is_empty() && self.live_edit.is_none() {
            self.live_edit = Some(ActiveLiveEdit {
                doc_id: doc.id,
                start_line: 0,
                end_line: 0,
                text: String::new(),
                mode: LiveBlockMode::Inline,
                cursor_req: Some(LiveCursorPos::Start),
                selection: (0, 0),
                is_virtual_blank: true,
            });
        }

        let base_dir = doc.path.as_deref().and_then(Path::parent);
        let side_reserve = if matches!(toolbar_dock, Some(ToolbarPosition::FloatingLeft | ToolbarPosition::FloatingRight)) { 128.0 } else { 72.0 };
        let content_w = (rect.width() - side_reserve).clamp(260.0, 780.0);
        let side_pad = ((rect.width() - content_w) * 0.5).clamp(28.0, 124.0) as i8;
        let inner_margin = match toolbar_dock {
            Some(ToolbarPosition::FloatingTop) => Margin { left: side_pad, right: side_pad, top: 66, bottom: 26 },
            Some(ToolbarPosition::FloatingBottom) => Margin { left: side_pad, right: side_pad, top: 26, bottom: 64 },
            Some(ToolbarPosition::FloatingLeft) => Margin { left: side_pad.max(64), right: side_pad, top: 26, bottom: 26 },
            Some(ToolbarPosition::FloatingRight) => Margin { left: side_pad, right: side_pad.max(68), top: 26, bottom: 26 },
            None => Margin::symmetric(side_pad, 26),
        };
        let mut raw_events = Vec::new();
        let mut out_events = Vec::new();
        let mut edit_outcome = InlineEditOutcome::None;
        let mut tail_clicked = false;
        let mut active_block_rect: Option<Rect> = None;

        let escape_pressed = self.live_edit.is_some() && ui.ctx().input(|i| i.key_pressed(Key::Escape));

        ScrollArea::vertical().id_salt(("textcraft_md_live_wysiwyg", doc.id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            Frame::NONE.inner_margin(inner_margin).show(ui, |ui| {
                ui.set_max_width(content_w);

                let active_start = self.live_edit.as_ref().map(|e| e.start_line);
                let has_active = active_start.is_some();
                let copied = self.copied_block;
                let total_lines = doc.buffer.len_lines().max(1);
                let live_items = collect_live_items(&self.nodes, total_lines);
                let blank_row_h = (base_font_size * 1.65).round().max(20.0);
                let mut edit_rendered = false;

                for item in live_items {
                    let (item_start, item_end) = match item {
                        LiveItem::Node(idx) => (self.nodes[idx].start_line, self.nodes[idx].end_line),
                        LiveItem::BlankLine(line) => (line, line),
                    };

                    // Render any virtual blank active paragraph positioned before this item.
                    if !edit_rendered
                        && let Some(start) = active_start
                        && start < item_start
                        && let Some(edit) = self.live_edit.as_mut()
                    {
                        let (r, outcome) = show_active_live_block(ui, edit, content_w, base_font_size, palette);
                        active_block_rect = Some(r);
                        edit_outcome = outcome;
                        edit_rendered = true;
                    }

                    let matches_active = !edit_rendered && active_start.is_some_and(|s| s >= item_start && s <= item_end);
                    if matches_active && let Some(edit) = self.live_edit.as_mut() {
                        edit.start_line = item_start;
                        edit.end_line = item_end;
                        edit.is_virtual_blank = matches!(item, LiveItem::BlankLine(_));
                        let (r, outcome) = show_active_live_block(ui, edit, content_w, base_font_size, palette);
                        active_block_rect = Some(r);
                        edit_outcome = outcome;
                        edit_rendered = true;
                    } else {
                        match item {
                            LiveItem::Node(idx) => {
                                let node = &self.nodes[idx];
                                let mut rctx = BlockRenderCtx {
                                    palette,
                                    content_w,
                                    base_font_size,
                                    style,
                                    base_dir,
                                    images: &mut self.images,
                                    copied_block: copied,
                                    click_to_edit: true,
                                    dimmed: self.focus_mode && has_active,
                                };
                                render_md_node(ui, idx, node, &mut rctx, &mut raw_events);
                            }
                            LiveItem::BlankLine(line) => {
                                let (blank_rect, blank_resp) = ui.allocate_exact_size(Vec2::new(content_w, blank_row_h), Sense::click());
                                if blank_resp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                                    let tint = egui::Color32::from_rgba_unmultiplied(
                                        palette.accent_solid.r(),
                                        palette.accent_solid.g(),
                                        palette.accent_solid.b(),
                                        if palette.is_dark { 12 } else { 7 },
                                    );
                                    ui.painter().rect_filled(blank_rect.expand2(Vec2::new(8.0, 0.0)), 4.0, tint);
                                    let bar = Rect::from_min_max(
                                        Pos2::new(blank_rect.min.x - 10.0, blank_rect.min.y + 3.0),
                                        Pos2::new(blank_rect.min.x - 8.0, (blank_rect.max.y - 3.0).max(blank_rect.min.y + 8.0)),
                                    );
                                    ui.painter().rect_filled(
                                        bar,
                                        1.0,
                                        egui::Color32::from_rgba_unmultiplied(
                                            palette.accent_solid.r(),
                                            palette.accent_solid.g(),
                                            palette.accent_solid.b(),
                                            96,
                                        ),
                                    );
                                }
                                if blank_resp.clicked() {
                                    raw_events.push(RenderEvent::ActivateBlock { start_line: line, end_line: line, click_ratio_pct: 0 });
                                }
                            }
                        }
                    }
                }

                // Render active block at the end of document (empty doc or newly appended paragraph).
                if !edit_rendered && let Some(edit) = self.live_edit.as_mut() {
                    let (r, outcome) = show_active_live_block(ui, edit, content_w, base_font_size, palette);
                    active_block_rect = Some(r);
                    edit_outcome = outcome;
                }

                ui.add_space(24.0);
                let tail_h = (rect.height() * 0.28).clamp(80.0, 220.0);
                let (tail_rect, tail_resp) = ui.allocate_exact_size(Vec2::new(content_w, tail_h), Sense::click());
                if tail_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                    if self.live_edit.is_none() {
                        ui.painter().text(
                            tail_rect.min + Vec2::new(2.0, 6.0),
                            Align2::LEFT_TOP,
                            tr("Click to continue writing…"),
                            FontId::proportional((base_font_size - 1.0).max(11.5)),
                            palette.gutter_text,
                        );
                    }
                }
                if tail_resp.clicked() {
                    tail_clicked = true;
                }
            });
        });

        self.process_live_outcome(doc, edit_outcome, &mut out_events);

        let mut activated_other_block = false;
        for ev in raw_events {
            if let RenderEvent::ActivateBlock { start_line, end_line, click_ratio_pct } = ev {
                let cursor = if click_ratio_pct <= 8 {
                    LiveCursorPos::Start
                } else if click_ratio_pct >= 92 {
                    LiveCursorPos::End
                } else {
                    let raw = extract_line_range_text(doc, start_line, end_line);
                    let len = raw.chars().count();
                    let approx = (len * usize::from(click_ratio_pct)) / 100;
                    LiveCursorPos::Exact(approx)
                };
                self.activate_block_at(doc, start_line, end_line, cursor);
                activated_other_block = true;
            } else {
                out_events.extend(self.convert_render_events(ui.ctx(), vec![ev]));
            }
        }

        if tail_clicked {
            self.handle_tail_click(doc, &mut out_events);
        } else if escape_pressed {
            self.live_edit = None;
        } else if !activated_other_block
            && let Some(active_r) = active_block_rect
            && ui.ctx().input(|i| i.pointer.primary_clicked())
            && let Some(pos) = ui.ctx().pointer_interact_pos()
            && rect.contains(pos)
            && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
            && !active_r.expand(12.0).contains(pos)
            && out_events.is_empty()
            && !self.nodes.is_empty()
        {
            // Clicked on blank canvas margin outside the active block: commit & render cleanly.
            self.live_edit = None;
        }

        out_events
    }

    fn activate_block_at(&mut self, doc: &Document, start_line: usize, end_line: usize, cursor: LiveCursorPos) {
        if let Some(node) = self.nodes.iter().find(|n| n.start_line == start_line && n.end_line == end_line).cloned() {
            self.live_edit = Some(open_edit_for_node(doc, &node, cursor));
        } else {
            let raw = extract_line_range_text(doc, start_line, end_line);
            self.live_edit = Some(build_edit_from_raw(doc.id, start_line, end_line, raw, Some(cursor)));
        }
    }

    fn handle_tail_click(&mut self, doc: &Document, out_events: &mut Vec<MarkdownWorkbenchEvent>) {
        if let Some(edit) = &self.live_edit
            && edit.text.trim().is_empty()
        {
            return;
        }
        if let Some(last_node) = self.nodes.last().cloned() {
            let new_start = last_node.end_line + 2;
            let raw_last = extract_line_range_text(doc, last_node.start_line, last_node.end_line);
            out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange {
                start_line: last_node.start_line,
                end_line: last_node.end_line,
                new_text: format!("{raw_last}\n\n"),
            });
            self.live_edit = Some(ActiveLiveEdit {
                doc_id: doc.id,
                start_line: new_start,
                end_line: new_start,
                text: String::new(),
                mode: LiveBlockMode::Inline,
                cursor_req: Some(LiveCursorPos::Start),
                selection: (0, 0),
                is_virtual_blank: true,
            });
        } else {
            self.live_edit = Some(ActiveLiveEdit {
                doc_id: doc.id,
                start_line: 0,
                end_line: 0,
                text: String::new(),
                mode: LiveBlockMode::Inline,
                cursor_req: Some(LiveCursorPos::Start),
                selection: (0, 0),
                is_virtual_blank: true,
            });
        }
    }

    fn process_live_outcome(&mut self, doc: &Document, outcome: InlineEditOutcome, out_events: &mut Vec<MarkdownWorkbenchEvent>) {
        match outcome {
            InlineEditOutcome::None => {}
            InlineEditOutcome::Changed => {
                if let Some(edit) = self.live_edit.as_mut() {
                    let serialized = serialize_live_edit(edit);
                    let old_start = edit.start_line;
                    let old_end = edit.end_line;
                    let new_lines = serialized.split('\n').count().max(1);
                    edit.end_line = old_start + new_lines.saturating_sub(1);
                    edit.is_virtual_blank = serialized.trim().is_empty();
                    out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange { start_line: old_start, end_line: old_end, new_text: serialized });
                }
            }
            InlineEditOutcome::SplitAtCaret { before, after } => {
                if let Some(edit) = self.live_edit.as_mut() {
                    let old_start = edit.start_line;
                    let old_end = edit.end_line;
                    if before.trim().is_empty() && after.trim().is_empty() {
                        // Pressing Enter on an empty line adds exactly 1 visible blank line.
                        out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange {
                            start_line: old_start,
                            end_line: old_end,
                            new_text: String::from("\n"),
                        });
                        edit.start_line = old_start + 1;
                        edit.end_line = old_start + 1;
                        edit.text.clear();
                        edit.mode = LiveBlockMode::Inline;
                        edit.cursor_req = Some(LiveCursorPos::Start);
                        edit.selection = (0, 0);
                        edit.is_virtual_blank = true;
                    } else {
                        let before_lines = before.split('\n').count().max(1);
                        let combined = format!("{before}\n\n{after}");
                        out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange { start_line: old_start, end_line: old_end, new_text: combined });
                        let next_start = old_start + before_lines + 1;
                        let after_lines = after.split('\n').count().max(1);
                        edit.start_line = next_start;
                        edit.end_line = next_start + after_lines.saturating_sub(1);
                        edit.text = after;
                        edit.mode = LiveBlockMode::Inline;
                        edit.cursor_req = Some(LiveCursorPos::Start);
                        edit.selection = (0, 0);
                        edit.is_virtual_blank = edit.text.trim().is_empty();
                    }
                }
            }
            InlineEditOutcome::TransformToRule => {
                if let Some(edit) = self.live_edit.as_mut() {
                    let old_start = edit.start_line;
                    let old_end = edit.end_line;
                    out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange {
                        start_line: old_start,
                        end_line: old_end,
                        new_text: String::from("---\n\n"),
                    });
                    edit.start_line = old_start + 2;
                    edit.end_line = old_start + 2;
                    edit.text.clear();
                    edit.mode = LiveBlockMode::Inline;
                    edit.cursor_req = Some(LiveCursorPos::Start);
                    edit.selection = (0, 0);
                    edit.is_virtual_blank = true;
                }
            }
            InlineEditOutcome::TransformToCode { lang } => {
                if let Some(edit) = self.live_edit.as_mut() {
                    let old_start = edit.start_line;
                    let old_end = edit.end_line;
                    let raw = format!("```{lang}\n\n```");
                    out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange { start_line: old_start, end_line: old_end, new_text: raw });
                    edit.start_line = old_start;
                    edit.end_line = old_start + 2;
                    edit.text.clear();
                    edit.mode = LiveBlockMode::Code { fence: String::from("```"), lang };
                    edit.cursor_req = Some(LiveCursorPos::Start);
                    edit.selection = (0, 0);
                    edit.is_virtual_blank = false;
                }
            }
            InlineEditOutcome::TransformToMath => {
                if let Some(edit) = self.live_edit.as_mut() {
                    let old_start = edit.start_line;
                    let old_end = edit.end_line;
                    out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange {
                        start_line: old_start,
                        end_line: old_end,
                        new_text: String::from("$$\n\n$$"),
                    });
                    edit.start_line = old_start;
                    edit.end_line = old_start + 2;
                    edit.text.clear();
                    edit.mode = LiveBlockMode::Math;
                    edit.cursor_req = Some(LiveCursorPos::Start);
                    edit.selection = (0, 0);
                    edit.is_virtual_blank = false;
                }
            }
            InlineEditOutcome::ExitListToParagraph { remaining_list } => {
                if let Some(edit) = self.live_edit.as_mut() {
                    let old_start = edit.start_line;
                    let old_end = edit.end_line;
                    if remaining_list.trim().is_empty() {
                        out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange {
                            start_line: old_start,
                            end_line: old_end,
                            new_text: String::new(),
                        });
                        edit.end_line = old_start;
                        edit.text.clear();
                        edit.cursor_req = Some(LiveCursorPos::Start);
                        edit.is_virtual_blank = true;
                    } else {
                        let kept_lines = remaining_list.split('\n').count().max(1);
                        out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange {
                            start_line: old_start,
                            end_line: old_end,
                            new_text: format!("{remaining_list}\n\n"),
                        });
                        let next_start = old_start + kept_lines + 1;
                        edit.start_line = next_start;
                        edit.end_line = next_start;
                        edit.text.clear();
                        edit.mode = LiveBlockMode::Inline;
                        edit.cursor_req = Some(LiveCursorPos::Start);
                        edit.is_virtual_blank = true;
                    }
                }
            }
            InlineEditOutcome::ExitBlockBelow => {
                if let Some(edit) = self.live_edit.as_mut() {
                    let serialized = serialize_live_edit(edit);
                    let old_start = edit.start_line;
                    let old_end = edit.end_line;
                    let blk_lines = serialized.split('\n').count().max(1);
                    out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange {
                        start_line: old_start,
                        end_line: old_end,
                        new_text: format!("{serialized}\n\n"),
                    });
                    let next_start = old_start + blk_lines + 1;
                    edit.start_line = next_start;
                    edit.end_line = next_start;
                    edit.text.clear();
                    edit.mode = LiveBlockMode::Inline;
                    edit.cursor_req = Some(LiveCursorPos::Start);
                    edit.selection = (0, 0);
                    edit.is_virtual_blank = true;
                }
            }
            InlineEditOutcome::NavigatePrev => {
                if let Some(cur_start) = self.live_edit.as_ref().map(|e| e.start_line) {
                    let items = collect_live_items(&self.nodes, doc.buffer.len_lines().max(1));
                    let prev_item = items.into_iter().rev().find(|it| match *it {
                        LiveItem::Node(idx) => self.nodes[idx].end_line < cur_start,
                        LiveItem::BlankLine(line) => line < cur_start,
                    });
                    if let Some(item) = prev_item {
                        self.live_edit = Some(match item {
                            LiveItem::Node(idx) => open_edit_for_node(doc, &self.nodes[idx], LiveCursorPos::End),
                            LiveItem::BlankLine(line) => build_edit_from_raw(doc.id, line, line, String::new(), Some(LiveCursorPos::Start)),
                        });
                    }
                }
            }
            InlineEditOutcome::NavigateNext => {
                if let Some(cur_end) = self.live_edit.as_ref().map(|e| e.end_line) {
                    let items = collect_live_items(&self.nodes, doc.buffer.len_lines().max(1));
                    let next_item = items.into_iter().find(|it| match *it {
                        LiveItem::Node(idx) => self.nodes[idx].start_line > cur_end,
                        LiveItem::BlankLine(line) => line > cur_end,
                    });
                    if let Some(item) = next_item {
                        self.live_edit = Some(match item {
                            LiveItem::Node(idx) => open_edit_for_node(doc, &self.nodes[idx], LiveCursorPos::Start),
                            LiveItem::BlankLine(line) => build_edit_from_raw(doc.id, line, line, String::new(), Some(LiveCursorPos::Start)),
                        });
                    }
                }
            }
            InlineEditOutcome::BackspaceAtStart => {
                self.handle_backspace_at_start(doc, out_events);
            }
        }
    }

    fn handle_backspace_at_start(&mut self, doc: &Document, out_events: &mut Vec<MarkdownWorkbenchEvent>) {
        let Some(edit) = self.live_edit.as_mut() else {
            return;
        };
        // 1. If block has a Markdown prefix (`# `, `> `, `- `, `- [ ] `, `1. `), unwrap it first (Typora behavior).
        if let Some(unwrapped) = strip_leading_block_prefix(&edit.text) {
            let old_start = edit.start_line;
            let old_end = edit.end_line;
            edit.text = unwrapped.clone();
            edit.cursor_req = Some(LiveCursorPos::Start);
            edit.selection = (0, 0);
            out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange { start_line: old_start, end_line: old_end, new_text: unwrapped });
            return;
        }

        let cur_start = edit.start_line;
        let cur_end = edit.end_line;
        let cur_text = edit.text.clone();
        let prev_node = self.nodes.iter().rev().find(|n| n.end_line < cur_start).cloned();

        // 2. Empty block / blank line -> delete cleanly and jump focus to the previous item.
        if cur_text.trim().is_empty() {
            let items = collect_live_items(&self.nodes, doc.buffer.len_lines().max(1));
            let prev_item = items.iter().rev().copied().find(|it| match *it {
                LiveItem::Node(idx) => self.nodes[idx].end_line < cur_start,
                LiveItem::BlankLine(line) => line < cur_start,
            });
            match prev_item {
                Some(LiveItem::BlankLine(prev_line)) => {
                    out_events.push(MarkdownWorkbenchEvent::DeleteLineRange { start_line: cur_start, end_line: cur_end });
                    self.live_edit = Some(build_edit_from_raw(doc.id, prev_line, prev_line, String::new(), Some(LiveCursorPos::Start)));
                }
                Some(LiveItem::Node(prev_idx)) => {
                    let prev = self.nodes[prev_idx].clone();
                    let del_start = (prev.end_line + 1).min(cur_start);
                    out_events.push(MarkdownWorkbenchEvent::DeleteLineRange { start_line: del_start, end_line: cur_end });
                    self.live_edit = Some(open_edit_for_node(doc, &prev, LiveCursorPos::End));
                }
                None if cur_start == 0 && doc.buffer.len_lines() > 1 => {
                    out_events.push(MarkdownWorkbenchEvent::DeleteLineRange { start_line: 0, end_line: cur_end });
                }
                None => {}
            }
            return;
        }

        // 3. Non-empty plain paragraph -> merge onto end of previous Paragraph/Heading if available.
        if let Some(prev) = prev_node
            && matches!(prev.kind, MdBlockKind::Paragraph(_) | MdBlockKind::Heading { .. })
        {
            let prev_raw = extract_line_range_text(doc, prev.start_line, prev.end_line);
            let join_idx = prev_raw.chars().count();
            let merged = format!("{prev_raw}{cur_text}");
            out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange { start_line: prev.start_line, end_line: cur_end, new_text: merged.clone() });
            let merged_lines = merged.split('\n').count().max(1);
            self.live_edit = Some(ActiveLiveEdit {
                doc_id: doc.id,
                start_line: prev.start_line,
                end_line: prev.start_line + merged_lines.saturating_sub(1),
                text: merged,
                mode: LiveBlockMode::Inline,
                cursor_req: Some(LiveCursorPos::Exact(join_idx)),
                selection: (join_idx, join_idx),
                is_virtual_blank: false,
            });
        }
    }

    fn convert_render_events(&mut self, ctx: &egui::Context, raw: Vec<RenderEvent>) -> Vec<MarkdownWorkbenchEvent> {
        let mut out = Vec::new();
        for ev in raw {
            match ev {
                RenderEvent::ToggleCheckbox { line } => out.push(MarkdownWorkbenchEvent::ToggleCheckbox { line }),
                RenderEvent::CopyCode { block_idx, code } => {
                    ctx.copy_text(code);
                    self.copied_block = Some((block_idx, Instant::now()));
                    out.push(MarkdownWorkbenchEvent::CopiedCode);
                }
                RenderEvent::OpenLink(url) => out.push(MarkdownWorkbenchEvent::OpenLink(url)),
                RenderEvent::ActivateBlock { .. } => {}
            }
        }
        out
    }
}

fn collect_live_items(nodes: &[MdNode], total_lines: usize) -> Vec<LiveItem> {
    let mut items = Vec::with_capacity(nodes.len() + 4);
    if nodes.is_empty() {
        if total_lines > 1 {
            for line in 0..total_lines {
                items.push(LiveItem::BlankLine(line));
            }
        }
        return items;
    }

    // Leading blank lines before the first parsed block.
    for line in 0..nodes[0].start_line {
        items.push(LiveItem::BlankLine(line));
    }

    for (idx, node) in nodes.iter().enumerate() {
        if idx > 0 {
            let prev_end = nodes[idx - 1].end_line;
            // One blank line (`prev_end + 1`) is the standard Markdown paragraph separator;
            // every additional blank line renders as a real visible, editable blank row.
            for line in (prev_end + 2)..node.start_line {
                items.push(LiveItem::BlankLine(line));
            }
        }
        items.push(LiveItem::Node(idx));
    }

    // Trailing blank lines beyond a single POSIX trailing newline.
    let last_end = nodes[nodes.len() - 1].end_line;
    for line in (last_end + 2)..total_lines {
        items.push(LiveItem::BlankLine(line));
    }
    items
}

fn open_edit_for_node(doc: &Document, node: &MdNode, cursor: LiveCursorPos) -> ActiveLiveEdit {
    match &node.kind {
        MdBlockKind::CodeBlock { lang, code } => {
            let open_line = doc.buffer.line_without_eol(node.start_line).unwrap_or_default();
            let fence = if open_line.trim_start().starts_with("~~~") { String::from("~~~") } else { String::from("```") };
            ActiveLiveEdit {
                doc_id: doc.id,
                start_line: node.start_line,
                end_line: node.end_line,
                text: code.clone(),
                mode: LiveBlockMode::Code { fence, lang: lang.clone() },
                cursor_req: Some(cursor),
                selection: (0, 0),
                is_virtual_blank: false,
            }
        }
        MdBlockKind::MathBlock(formula) => ActiveLiveEdit {
            doc_id: doc.id,
            start_line: node.start_line,
            end_line: node.end_line,
            text: formula.clone(),
            mode: LiveBlockMode::Math,
            cursor_req: Some(cursor),
            selection: (0, 0),
            is_virtual_blank: false,
        },
        MdBlockKind::Table { headers, alignments, rows } => ActiveLiveEdit {
            doc_id: doc.id,
            start_line: node.start_line,
            end_line: node.end_line,
            text: String::new(),
            mode: LiveBlockMode::Table { headers: headers.clone(), alignments: alignments.clone(), rows: rows.clone(), focused_cell: (0, 0) },
            cursor_req: Some(cursor),
            selection: (0, 0),
            is_virtual_blank: false,
        },
        _ => {
            let raw = extract_line_range_text(doc, node.start_line, node.end_line);
            build_edit_from_raw(doc.id, node.start_line, node.end_line, raw, Some(cursor))
        }
    }
}

fn build_edit_from_raw(doc_id: DocumentId, start_line: usize, end_line: usize, raw: String, cursor: Option<LiveCursorPos>) -> ActiveLiveEdit {
    let is_blank = raw.trim().is_empty();
    ActiveLiveEdit {
        doc_id,
        start_line,
        end_line,
        text: raw,
        mode: LiveBlockMode::Inline,
        cursor_req: cursor,
        selection: (0, 0),
        is_virtual_blank: is_blank,
    }
}

fn serialize_live_edit(edit: &ActiveLiveEdit) -> String {
    match &edit.mode {
        LiveBlockMode::Inline => edit.text.clone(),
        LiveBlockMode::Code { fence, lang } => format!("{fence}{}\n{}\n{fence}", lang.trim(), edit.text),
        LiveBlockMode::Math => format!("$$\n{}\n$$", edit.text),
        LiveBlockMode::Table { headers, alignments, rows, .. } => serialize_gfm_table(headers, alignments, rows),
    }
}

fn serialize_gfm_table(headers: &[String], alignments: &[TableAlign], rows: &[Vec<String>]) -> String {
    let cols = headers.len().max(1);
    let fmt_row = |cells: &[String]| -> String {
        let mut s = String::from("|");
        for idx in 0..cols {
            let cell = cells.get(idx).map_or("", String::as_str).trim().replace('|', "\\|");
            s.push(' ');
            s.push_str(&cell);
            s.push_str(" |");
        }
        s
    };
    let mut sep = String::from("|");
    for idx in 0..cols {
        let a = alignments.get(idx).copied().unwrap_or(TableAlign::Left);
        let tok = match a {
            TableAlign::Left => " :--- |",
            TableAlign::Center => " :---: |",
            TableAlign::Right => " ---: |",
        };
        sep.push_str(tok);
    }
    let mut lines = Vec::with_capacity(rows.len() + 2);
    lines.push(fmt_row(headers));
    lines.push(sep);
    for row in rows {
        lines.push(fmt_row(row));
    }
    lines.join("\n")
}

fn show_active_live_block(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    match edit.mode {
        LiveBlockMode::Inline => show_inline_live_editor(ui, edit, content_w, base_font_size, palette),
        LiveBlockMode::Code { .. } => show_code_live_editor(ui, edit, content_w, base_font_size, palette),
        LiveBlockMode::Math => show_math_live_editor(ui, edit, content_w, base_font_size, palette),
        LiveBlockMode::Table { .. } => show_table_live_editor(ui, edit, content_w, base_font_size, palette),
    }
}

fn show_inline_live_editor(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    let edit_id = ui.make_persistent_id(("md_live_inline_edit", edit.doc_id, edit.start_line));
    let (caret_idx, sel_range) = read_text_edit_selection(ui.ctx(), edit_id, &edit.text);
    edit.selection = sel_range;

    let heading_lvl = detect_heading_level(&edit.text);
    let is_quote = edit.text.trim_start().starts_with('>');
    let is_list = detect_list_line_prefix(line_containing_char(&edit.text, caret_idx).0).is_some();

    let had_cursor_req = edit.cursor_req.is_some();
    let mut outcome = intercept_inline_keys(ui.ctx(), edit, edit_id, caret_idx, is_list, is_quote);

    let scale = (base_font_size / 14.0).clamp(0.7, 3.5);
    let font = if let Some(lvl) = heading_lvl {
        let sz = match lvl {
            1 => 25.0 * scale,
            2 => 19.5 * scale,
            3 => 16.5 * scale,
            4 => 14.8 * scale,
            _ => 13.8 * scale,
        };
        md_bold_font(ui.ctx(), sz)
    } else {
        UiType::proportional(base_font_size.max(10.0))
    };

    if let Some(lvl) = heading_lvl {
        ui.add_space(if lvl <= 2 { 14.0 } else { 10.0 });
    }

    let start_pos = ui.cursor().min;
    let frame = if is_quote {
        Frame::NONE.fill(palette.gutter_bg).corner_radius(CornerRadius::same(UiRadius::SM as u8)).inner_margin(Margin {
            left: 14,
            right: 12,
            top: 8,
            bottom: 8,
        })
    } else {
        Frame::NONE.inner_margin(Margin::symmetric(0, 2))
    };

    let inner_w = if is_quote { (content_w - 26.0).max(160.0) } else { content_w };
    let hint_text =
        if edit.text.is_empty() && edit.start_line == 0 { tr("Start writing Markdown… (# Heading, **bold**, - list, ```code)") } else { "" };

    let frame_resp = frame.show(ui, |ui| {
        ui.set_min_width(inner_w);
        let rows = edit.text.split('\n').count().clamp(1, 24);
        let te = TextEdit::multiline(&mut edit.text)
            .id(edit_id)
            .font(font)
            .desired_width(inner_w)
            .desired_rows(rows)
            .frame(Frame::NONE)
            .hint_text(RichText::new(hint_text).color(palette.gutter_text));
        let out = te.show(ui);
        apply_cursor_request(ui.ctx(), edit_id, &edit.text, &mut edit.cursor_req, &out.response);
        if let Some(cr) = out.cursor_range {
            let a = usize::from(cr.primary.index);
            let b = usize::from(cr.secondary.index);
            edit.selection = (a.min(b), a.max(b));
        }
        if out.response.changed() && matches!(outcome, InlineEditOutcome::None) {
            outcome = InlineEditOutcome::Changed;
        }
    });

    let block_rect = frame_resp.response.rect;
    if is_quote {
        let bar = Rect::from_min_size(block_rect.min, Vec2::new(3.0, block_rect.height()));
        ui.painter().rect_filled(bar, 1.5, palette.accent_solid);
    } else {
        // Subtle Typora-like left-margin indicator & optional H1–H6 tag without shifting text.
        let bar = Rect::from_min_max(
            Pos2::new(start_pos.x - 10.0, block_rect.min.y + 3.0),
            Pos2::new(start_pos.x - 8.0, (block_rect.max.y - 3.0).max(block_rect.min.y + 10.0)),
        );
        ui.painter().rect_filled(bar, 1.0, palette.accent_solid);
        if let Some(lvl) = heading_lvl {
            ui.painter().text(
                Pos2::new(start_pos.x - 15.0, block_rect.center().y),
                Align2::RIGHT_CENTER,
                format!("H{lvl}"),
                FontId::monospace(10.5),
                palette.gutter_text,
            );
        }
    }

    if let Some(lvl) = heading_lvl {
        if lvl <= 2 {
            ui.add_space(4.0);
            let r = ui.available_rect_before_wrap();
            ui.painter()
                .line_segment([Pos2::new(r.min.x, r.min.y), Pos2::new(r.min.x + content_w, r.min.y)], Stroke::new(1.0, palette.gutter_divider));
            ui.add_space(8.0);
        } else {
            ui.add_space(5.0);
        }
    } else {
        ui.add_space(10.0);
    }

    if had_cursor_req {
        ui.scroll_to_rect(block_rect.expand(24.0), None);
    }

    (block_rect, outcome)
}

fn intercept_inline_keys(
    ctx: &egui::Context,
    edit: &mut ActiveLiveEdit,
    edit_id: Id,
    caret_idx: usize,
    is_list: bool,
    is_quote: bool,
) -> InlineEditOutcome {
    if !ctx.memory(|m| m.has_focus(edit_id)) {
        return InlineEditOutcome::None;
    }

    let (line_text, line_start_char) = {
        let (line, start) = line_containing_char(&edit.text, caret_idx);
        (line.to_owned(), start)
    };
    let on_first_line = !char_slice(&edit.text, 0, caret_idx).contains('\n');
    let on_last_line = !char_slice(&edit.text, caret_idx, edit.text.chars().count()).contains('\n');
    let no_selection = edit.selection.0 == edit.selection.1;

    // 1. ArrowUp at first line -> previous block.
    if on_first_line && no_selection && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
        return InlineEditOutcome::NavigatePrev;
    }
    // 2. ArrowDown at last line -> next block.
    if on_last_line && no_selection && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
        return InlineEditOutcome::NavigateNext;
    }
    // 3. Backspace at position 0 -> strip prefix / delete empty / merge with previous block.
    if caret_idx == 0 && no_selection && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace)) {
        return InlineEditOutcome::BackspaceAtStart;
    }
    // 4. Tab / Shift+Tab inside list -> indent / outdent current line by 2 spaces.
    if is_list {
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Tab)) {
            if outdent_line_at(&mut edit.text, line_start_char) {
                edit.cursor_req = Some(LiveCursorPos::Exact(caret_idx.saturating_sub(2)));
                return InlineEditOutcome::Changed;
            }
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
            indent_line_at(&mut edit.text, line_start_char, "  ");
            edit.cursor_req = Some(LiveCursorPos::Exact(caret_idx + 2));
            return InlineEditOutcome::Changed;
        }
    }

    // 5. Plain Enter (Shift+Enter stays as soft newline inside TextEdit).
    let ctrl_enter = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
    if ctrl_enter {
        return InlineEditOutcome::ExitBlockBelow;
    }
    let plain_enter = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if !plain_enter {
        return InlineEditOutcome::None;
    }

    let trimmed = edit.text.trim();
    if trimmed == "---" || trimmed == "***" || trimmed == "___" {
        return InlineEditOutcome::TransformToRule;
    }
    if let Some(rest) = trimmed.strip_prefix("```")
        && !trimmed.contains('\n')
        && !rest.contains('`')
    {
        return InlineEditOutcome::TransformToCode { lang: rest.trim().to_owned() };
    }
    if trimmed == "$$" {
        return InlineEditOutcome::TransformToMath;
    }

    if is_list && let Some(next_marker) = next_list_continuation(&line_text) {
        if next_marker.is_empty() {
            // Empty list item -> exit list cleanly into a new paragraph below.
            let remaining = remove_line_at(&edit.text, line_start_char);
            return InlineEditOutcome::ExitListToParagraph { remaining_list: remaining };
        }
        let insertion = format!("\n{next_marker}");
        insert_at_char(&mut edit.text, caret_idx, &insertion);
        let next_pos = caret_idx + insertion.chars().count();
        edit.cursor_req = Some(LiveCursorPos::Exact(next_pos));
        return InlineEditOutcome::Changed;
    }

    if is_quote {
        let stripped = line_text.trim_start().strip_prefix('>').unwrap_or("").trim();
        if stripped.is_empty() {
            let remaining = remove_line_at(&edit.text, line_start_char);
            return InlineEditOutcome::ExitListToParagraph { remaining_list: remaining };
        }
        let insertion = "\n> ";
        insert_at_char(&mut edit.text, caret_idx, insertion);
        edit.cursor_req = Some(LiveCursorPos::Exact(caret_idx + insertion.chars().count()));
        return InlineEditOutcome::Changed;
    }

    // Standard Paragraph / Heading -> split cleanly into two paragraphs and focus the new one!
    let before = char_slice(&edit.text, 0, caret_idx).to_owned();
    let after = char_slice(&edit.text, caret_idx, edit.text.chars().count()).to_owned();
    InlineEditOutcome::SplitAtCaret { before, after }
}

fn show_code_live_editor(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    let edit_id = ui.make_persistent_id(("md_live_code_edit", edit.doc_id, edit.start_line));
    let (caret_idx, sel_range) = read_text_edit_selection(ui.ctx(), edit_id, &edit.text);
    edit.selection = sel_range;

    let had_cursor_req = edit.cursor_req.is_some();
    let mut outcome = InlineEditOutcome::None;
    if ui.ctx().memory(|m| m.has_focus(edit_id)) {
        if ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
            outcome = InlineEditOutcome::ExitBlockBelow;
        } else {
            let on_first = !char_slice(&edit.text, 0, caret_idx).contains('\n');
            let on_last = !char_slice(&edit.text, caret_idx, edit.text.chars().count()).contains('\n');
            if on_first && sel_range.0 == sel_range.1 && ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
                outcome = InlineEditOutcome::NavigatePrev;
            } else if on_last && sel_range.0 == sel_range.1 && ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                outcome = InlineEditOutcome::NavigateNext;
            } else if ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
                insert_at_char(&mut edit.text, caret_idx, "    ");
                edit.cursor_req = Some(LiveCursorPos::Exact(caret_idx + 4));
                outcome = InlineEditOutcome::Changed;
            }
        }
    }

    let box_w = content_w.max(180.0);
    let card = Frame::NONE
        .fill(palette.gutter_bg)
        .stroke(Stroke::new(1.2, palette.accent_solid))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::ZERO);
    let frame_resp = card.show(ui, |ui| {
        ui.set_min_width(box_w);
        ui.set_max_width(box_w);

        let header_h = 30.0;
        let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(box_w, header_h), Sense::hover());
        ui.painter().rect_filled(
            hdr_rect,
            CornerRadius { nw: UiRadius::CONTROL as u8, ne: UiRadius::CONTROL as u8, sw: 0, se: 0 },
            palette.chrome_bg,
        );
        ui.painter().line_segment(
            [Pos2::new(hdr_rect.min.x, hdr_rect.max.y), Pos2::new(hdr_rect.max.x, hdr_rect.max.y)],
            Stroke::new(1.0, palette.card_border),
        );

        let inner_hdr = hdr_rect.shrink2(Vec2::new(10.0, 4.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner_hdr), |ui| {
            ui.horizontal_centered(|ui| {
                if let LiveBlockMode::Code { lang, .. } = &mut edit.mode {
                    let lang_resp = ui.add(
                        TextEdit::singleline(lang)
                            .font(FontId::monospace(11.5))
                            .desired_width(96.0)
                            .hint_text(RichText::new("language").color(palette.gutter_text))
                            .frame(Frame::NONE),
                    );
                    if lang_resp.changed() {
                        outcome = InlineEditOutcome::Changed;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(tr("Ctrl+Enter to exit")).size(11.0).color(palette.gutter_text));
                });
            });
        });

        Frame::NONE.inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
            let code_w = (box_w - 24.0).max(120.0);
            let rows = edit.text.split('\n').count().clamp(2, 28);
            let out = TextEdit::multiline(&mut edit.text)
                .id(edit_id)
                .font(FontId::monospace((base_font_size - 1.5).max(10.5)))
                .desired_width(code_w)
                .desired_rows(rows)
                .code_editor()
                .frame(Frame::NONE)
                .show(ui);
            apply_cursor_request(ui.ctx(), edit_id, &edit.text, &mut edit.cursor_req, &out.response);
            if out.response.changed() && matches!(outcome, InlineEditOutcome::None) {
                outcome = InlineEditOutcome::Changed;
            }
        });
    });
    if had_cursor_req {
        ui.scroll_to_rect(frame_resp.response.rect.expand(24.0), None);
    }
    ui.add_space(10.0);
    (frame_resp.response.rect, outcome)
}

fn show_math_live_editor(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    let edit_id = ui.make_persistent_id(("md_live_math_edit", edit.doc_id, edit.start_line));
    let had_cursor_req = edit.cursor_req.is_some();
    let mut outcome = InlineEditOutcome::None;
    if ui.ctx().memory(|m| m.has_focus(edit_id)) && ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
        outcome = InlineEditOutcome::ExitBlockBelow;
    }
    let box_w = content_w.max(180.0);
    let card = Frame::NONE
        .fill(palette.gutter_bg)
        .stroke(Stroke::new(1.2, palette.accent_solid))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(14, 10));
    let frame_resp = card.show(ui, |ui| {
        ui.set_min_width((box_w - 28.0).max(140.0));
        ui.horizontal(|ui| {
            ui.label(RichText::new("$$").font(FontId::monospace(11.5)).color(palette.accent_text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(tr("Ctrl+Enter to exit")).size(11.0).color(palette.gutter_text));
            });
        });
        ui.add_space(4.0);
        let rows = edit.text.split('\n').count().clamp(1, 10);
        let out = TextEdit::multiline(&mut edit.text)
            .id(edit_id)
            .font(FontId::monospace((base_font_size - 1.0).max(11.0)))
            .desired_width((box_w - 28.0).max(140.0))
            .desired_rows(rows)
            .frame(Frame::NONE)
            .hint_text(RichText::new("E = mc^2").color(palette.gutter_text))
            .show(ui);
        apply_cursor_request(ui.ctx(), edit_id, &edit.text, &mut edit.cursor_req, &out.response);
        if out.response.changed() && matches!(outcome, InlineEditOutcome::None) {
            outcome = InlineEditOutcome::Changed;
        }
        if !edit.text.trim().is_empty() {
            ui.add_space(8.0);
            let r = ui.available_rect_before_wrap();
            ui.painter().line_segment([Pos2::new(r.min.x, r.min.y), Pos2::new(r.max.x, r.min.y)], Stroke::new(1.0, palette.card_divider));
            ui.add_space(8.0);
            let pretty = beautify_math(&edit.text);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(pretty).font(md_italic_font(ui.ctx(), (base_font_size + 2.0).max(15.0))).color(palette.text_normal));
            });
        }
    });
    if had_cursor_req {
        ui.scroll_to_rect(frame_resp.response.rect.expand(24.0), None);
    }
    ui.add_space(10.0);
    (frame_resp.response.rect, outcome)
}

fn show_table_live_editor(
    ui: &mut Ui,
    edit: &mut ActiveLiveEdit,
    content_w: f32,
    base_font_size: f32,
    palette: &EditorPalette,
) -> (Rect, InlineEditOutcome) {
    let mut outcome = InlineEditOutcome::None;
    let table_w = content_w.max(220.0);

    let LiveBlockMode::Table { headers, alignments, rows, focused_cell } = &mut edit.mode else {
        return (Rect::NOTHING, InlineEditOutcome::None);
    };

    if ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
        outcome = InlineEditOutcome::ExitBlockBelow;
    }

    let card = Frame::NONE
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.2, palette.accent_solid))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(8, 8));
    let frame_resp = card.show(ui, |ui| {
        ui.set_min_width((table_w - 16.0).max(200.0));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if paint_mini_table_action(ui, tr("+ Row"), palette) {
                rows.push(vec![String::new(); headers.len().max(1)]);
                outcome = InlineEditOutcome::Changed;
            }
            if paint_mini_table_action(ui, tr("+ Column"), palette) {
                headers.push(format!("Col {}", headers.len() + 1));
                alignments.push(TableAlign::Left);
                for row in rows.iter_mut() {
                    row.push(String::new());
                }
                outcome = InlineEditOutcome::Changed;
            }
            if rows.len() > 1 && paint_mini_table_action(ui, tr("- Row"), palette) {
                rows.pop();
                outcome = InlineEditOutcome::Changed;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(tr("Ctrl+Enter to exit")).size(11.0).color(palette.gutter_text));
            });
        });
        ui.add_space(6.0);

        let cols = headers.len().max(1);
        let cell_w = ((table_w - 24.0 - (cols.saturating_sub(1) as f32) * 6.0) / cols as f32).max(56.0);
        let cell_font = UiType::proportional((base_font_size - 1.0).max(11.5));

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (c_idx, h) in headers.iter_mut().enumerate() {
                let cid = ui.make_persistent_id(("md_live_tbl_h", edit.doc_id, edit.start_line, c_idx));
                let r = ui.add(TextEdit::singleline(h).id(cid).font(md_bold_font(ui.ctx(), cell_font.size)).desired_width(cell_w));
                if edit.cursor_req.is_some() && *focused_cell == (0, c_idx) {
                    r.request_focus();
                    edit.cursor_req = None;
                }
                if r.has_focus() {
                    *focused_cell = (0, c_idx);
                }
                if r.changed() {
                    outcome = InlineEditOutcome::Changed;
                }
            }
        });
        ui.add_space(4.0);

        for (r_idx, row) in rows.iter_mut().enumerate() {
            if row.len() < cols {
                row.resize(cols, String::new());
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (c_idx, cell) in row.iter_mut().take(cols).enumerate() {
                    let cid = ui.make_persistent_id(("md_live_tbl_c", edit.doc_id, edit.start_line, r_idx, c_idx));
                    let r = ui.add(TextEdit::singleline(cell).id(cid).font(cell_font.clone()).desired_width(cell_w));
                    if r.has_focus() {
                        *focused_cell = (r_idx + 1, c_idx);
                    }
                    if r.changed() {
                        outcome = InlineEditOutcome::Changed;
                    }
                }
            });
            ui.add_space(3.0);
        }
    });
    ui.add_space(12.0);
    (frame_resp.response.rect, outcome)
}

fn paint_mini_table_action(ui: &mut Ui, label: &str, palette: &EditorPalette) -> bool {
    let font = UiType::proportional(11.5);
    let tw = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), palette.text_normal).size().x);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new((tw + 14.0).round(), 22.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() { palette.control_hover_fill } else { palette.control_fill };
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::SM, fill, Stroke::new(1.0, palette.control_border));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, palette.text_normal);
    resp.clicked()
}

fn read_text_edit_selection(ctx: &egui::Context, id: Id, text: &str) -> (usize, (usize, usize)) {
    let len = text.chars().count();
    if let Some(state) = TextEdit::load_state(ctx, id)
        && let Some(cr) = state.cursor.char_range()
    {
        let p = usize::from(cr.primary.index).min(len);
        let s = usize::from(cr.secondary.index).min(len);
        return (p, (p.min(s), p.max(s)));
    }
    (len, (len, len))
}

fn apply_cursor_request(ctx: &egui::Context, id: Id, text: &str, req: &mut Option<LiveCursorPos>, resp: &egui::Response) {
    let Some(pos) = req.take() else {
        return;
    };
    resp.request_focus();
    let len = text.chars().count();
    let idx = match pos {
        LiveCursorPos::Start => 0,
        LiveCursorPos::End => len,
        LiveCursorPos::Exact(i) => i.min(len),
    };
    if let Some(mut state) = TextEdit::load_state(ctx, id) {
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(idx))));
        state.store(ctx, id);
    }
}

fn detect_heading_level(text: &str) -> Option<u8> {
    if text.contains('\n') {
        return None;
    }
    let hashes = text.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && text.as_bytes().get(hashes) == Some(&b' ') { u8::try_from(hashes).ok() } else { None }
}

fn detect_list_line_prefix(line: &str) -> Option<&str> {
    let indent_len = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let rest = &line[indent_len..];
    for pfx in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ "] {
        if rest.starts_with(pfx) {
            return Some(&line[..indent_len + pfx.len()]);
        }
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && rest[digits..].starts_with(". ") {
        return Some(&line[..indent_len + digits + 2]);
    }
    None
}

/// Computes the next line's list continuation prefix, or `Some("")` when the current line is an empty
/// list item (signalling Typora-style list exit), or `None` when not a list line.
fn next_list_continuation(line: &str) -> Option<String> {
    let prefix = detect_list_line_prefix(line)?;
    let content = &line[prefix.len()..];
    if content.trim().is_empty() {
        return Some(String::new());
    }
    let indent_len = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let indent = &line[..indent_len];
    let marker = &prefix[indent_len..];
    if marker.starts_with("- [") {
        Some(format!("{indent}- [ ] "))
    } else if let Some(num_str) = marker.strip_suffix(". ")
        && let Ok(n) = num_str.parse::<usize>()
    {
        Some(format!("{indent}{}. ", n.saturating_add(1)))
    } else {
        Some(prefix.to_owned())
    }
}

/// Strips a leading Markdown block syntax prefix (`# `..`###### `, `> `, `- [ ] `, `- `, `* `, `1. `)
/// for Typora-style `Backspace` at column 0.
fn strip_leading_block_prefix(text: &str) -> Option<String> {
    if let Some(lvl) = detect_heading_level(text) {
        return Some(text[usize::from(lvl) + 1..].to_owned());
    }
    if let Some(rest) = text.strip_prefix("> ") {
        return Some(rest.to_owned());
    }
    if let Some(pfx) = detect_list_line_prefix(text) {
        return Some(text[pfx.len()..].to_owned());
    }
    None
}

fn line_containing_char(text: &str, char_idx: usize) -> (&str, usize) {
    let byte_idx = char_to_byte(text, char_idx);
    let line_start_byte = text[..byte_idx].rfind('\n').map_or(0, |i| i + 1);
    let line_end_byte = text[byte_idx..].find('\n').map_or(text.len(), |off| byte_idx + off);
    let line_start_char = text[..line_start_byte].chars().count();
    (&text[line_start_byte..line_end_byte], line_start_char)
}

fn remove_line_at(text: &str, line_start_char: usize) -> String {
    let start_byte = char_to_byte(text, line_start_char);
    let end_byte = text[start_byte..].find('\n').map_or(text.len(), |off| start_byte + off);
    let before = if start_byte > 0 && text.as_bytes().get(start_byte - 1) == Some(&b'\n') { &text[..start_byte - 1] } else { &text[..start_byte] };
    let after = if end_byte < text.len() && before.is_empty() { &text[end_byte + 1..] } else { &text[end_byte..] };
    format!("{before}{after}")
}

fn indent_line_at(text: &mut String, line_start_char: usize, pad: &str) {
    let byte_idx = char_to_byte(text, line_start_char);
    text.insert_str(byte_idx, pad);
}

fn outdent_line_at(text: &mut String, line_start_char: usize) -> bool {
    let byte_idx = char_to_byte(text, line_start_char);
    if text[byte_idx..].starts_with("  ") {
        text.drain(byte_idx..byte_idx + 2);
        true
    } else if text[byte_idx..].starts_with('\t') || text[byte_idx..].starts_with(' ') {
        text.drain(byte_idx..byte_idx + 1);
        true
    } else {
        false
    }
}

fn insert_at_char(text: &mut String, char_idx: usize, s: &str) {
    let byte_idx = char_to_byte(text, char_idx);
    text.insert_str(byte_idx, s);
}

fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices().nth(char_idx).map_or(text.len(), |(b, _)| b)
}

fn char_slice(text: &str, start_char: usize, end_char: usize) -> &str {
    let s = char_to_byte(text, start_char);
    let e = char_to_byte(text, end_char.max(start_char));
    &text[s..e]
}

fn clamped_char_range(text: &str, range: (usize, usize)) -> (usize, usize) {
    let len = text.chars().count();
    let a = range.0.min(len);
    let b = range.1.min(len);
    (a.min(b), a.max(b))
}

fn extract_line_range_text(doc: &Document, start_line: usize, end_line: usize) -> String {
    let total = doc.buffer.len_lines();
    let end = end_line.min(total.saturating_sub(1));
    let mut lines = Vec::new();
    for line in start_line..=end {
        if let Some(s) = doc.buffer.line_without_eol(line) {
            lines.push(s);
        }
    }
    lines.join("\n")
}

/// Applies a [`MarkdownFormatAction`] to `selected` text, returning the formatted replacement string.
#[must_use]
pub fn apply_format_to_selection(action: MarkdownFormatAction, selected: &str) -> String {
    match action {
        MarkdownFormatAction::ClearFormatting => strip_markdown_formatting(selected),
        MarkdownFormatAction::Bold => toggle_wrap(selected, "**", "bold"),
        MarkdownFormatAction::Italic => toggle_wrap(selected, "*", "italic"),
        MarkdownFormatAction::InlineCode => toggle_wrap(selected, "`", "code"),
        MarkdownFormatAction::Strike => toggle_wrap(selected, "~~", "strikethrough"),
        MarkdownFormatAction::Link => {
            if selected.is_empty() {
                "[link](https://)".to_owned()
            } else {
                format!("[{selected}](https://)")
            }
        }
        MarkdownFormatAction::Heading(0) => selected.trim_start_matches('#').trim_start().to_owned(),
        MarkdownFormatAction::Heading(level) => {
            let hashes = "#".repeat(usize::from(level.clamp(1, 6)));
            let stripped = selected.trim_start_matches('#').trim_start();
            if stripped.is_empty() { format!("{hashes} Heading") } else { format!("{hashes} {stripped}") }
        }
        MarkdownFormatAction::TaskItem => {
            if selected.is_empty() {
                "- [ ] ".to_owned()
            } else {
                selected.lines().map(|l| format!("- [ ] {l}")).collect::<Vec<_>>().join("\n")
            }
        }
        MarkdownFormatAction::BulletList => {
            if selected.is_empty() {
                "- ".to_owned()
            } else {
                selected.lines().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")
            }
        }
        MarkdownFormatAction::Quote => {
            if selected.is_empty() {
                "> ".to_owned()
            } else {
                selected.lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n")
            }
        }
        MarkdownFormatAction::Alert(kind) => {
            let tag = format!("[!{}]", kind.title());
            if selected.is_empty() { format!("> {tag}\n> ") } else { format!("> {tag}\n> {selected}") }
        }
        MarkdownFormatAction::Table => "| Column A | Column B | Column C |\n| :--- | :---: | ---: |\n| Value 1 | Value 2 | Value 3 |".to_owned(),
        MarkdownFormatAction::CodeFence => {
            if selected.is_empty() {
                "```rust\n\n```".to_owned()
            } else {
                format!("```\n{selected}\n```")
            }
        }
        MarkdownFormatAction::Rule => "---".to_owned(),
    }
}

fn strip_markdown_formatting(input: &str) -> String {
    let mut lines = Vec::new();
    for line in input.lines() {
        let mut s = line.trim_start();
        s = s.trim_start_matches('#').trim_start();
        s = s.strip_prefix("> ").unwrap_or(s);
        s = s
            .strip_prefix("- [x] ")
            .or_else(|| s.strip_prefix("- [X] "))
            .or_else(|| s.strip_prefix("- [ ] "))
            .or_else(|| s.strip_prefix("- "))
            .or_else(|| s.strip_prefix("* "))
            .unwrap_or(s);
        let cleaned = s.replace("**", "").replace("__", "").replace("~~", "").replace(['`', '*'], "");
        lines.push(cleaned);
    }
    lines.join("\n")
}

fn toggle_wrap(selected: &str, marker: &str, placeholder: &str) -> String {
    if selected.is_empty() {
        return format!("{marker}{placeholder}{marker}");
    }
    if selected.len() >= marker.len() * 2 && selected.starts_with(marker) && selected.ends_with(marker) {
        selected[marker.len()..selected.len() - marker.len()].to_owned()
    } else {
        format!("{marker}{selected}{marker}")
    }
}

#[cfg(test)]
mod tests {
    use super::parser::TableAlign;
    use super::{
        MarkdownFormatAction, apply_format_to_selection, detect_heading_level, next_list_continuation, serialize_gfm_table,
        strip_leading_block_prefix,
    };

    #[test]
    fn toggles_typora_inline_wraps_and_generates_blocks() {
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Bold, "hello"), "**hello**");
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Bold, "**hello**"), "hello");
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Italic, "word"), "*word*");
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Link, "Docs"), "[Docs](https://)");
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Heading(2), "# Title"), "## Title");
        assert!(apply_format_to_selection(MarkdownFormatAction::Table, "").contains("| :--- | :---: | ---: |"));
        assert!(apply_format_to_selection(MarkdownFormatAction::Alert(super::parser::AlertKind::Note), "").starts_with("> [!NOTE]"));
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::ClearFormatting, "## **Hello** `world`"), "Hello world");
    }

    #[test]
    fn typora_live_helpers_handle_headings_lists_prefixes_and_tables() {
        assert_eq!(detect_heading_level("## Section"), Some(2));
        assert_eq!(detect_heading_level("plain text"), None);
        assert_eq!(next_list_continuation("  - [x] Done").as_deref(), Some("  - [ ] "));
        assert_eq!(next_list_continuation("3. Third item").as_deref(), Some("4. "));
        assert_eq!(next_list_continuation("- ").as_deref(), Some(""));
        assert_eq!(strip_leading_block_prefix("### Heading").as_deref(), Some("Heading"));
        assert_eq!(strip_leading_block_prefix("> Quoted").as_deref(), Some("Quoted"));
        assert_eq!(strip_leading_block_prefix("- [ ] Task").as_deref(), Some("Task"));
        let tbl = serialize_gfm_table(
            &[String::from("A"), String::from("B")],
            &[TableAlign::Left, TableAlign::Right],
            &[vec![String::from("1"), String::from("2")]],
        );
        assert_eq!(tbl, "| A | B |\n| :--- | ---: |\n| 1 | 2 |");
    }

    #[test]
    fn live_wysiwyg_preserves_leading_extra_and_trailing_blank_lines() {
        let src = "\n# Title\n\n\n\nBody\n\n";
        let nodes = super::parser::parse_markdown(src);
        let total_lines = src.split('\n').count();
        let items = super::collect_live_items(&nodes, total_lines);
        assert_eq!(
            items,
            vec![
                super::LiveItem::BlankLine(0),
                super::LiveItem::Node(0),
                super::LiveItem::BlankLine(3),
                super::LiveItem::BlankLine(4),
                super::LiveItem::Node(1),
                super::LiveItem::BlankLine(7),
            ]
        );
    }
}
