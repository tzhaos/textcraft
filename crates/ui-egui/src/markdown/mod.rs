//! MarkCraft-in-TextCraft: On-demand lazy Markdown workbench fusing Antigravity/GitHub-grade
//! rendering with Typora-grade Live WYSIWYG editing, per-pane SplitWorkspace integration,
//! continuous keyboard flow, inline visual tables/math/code, derived render caching,
//! viewport culling, and zero overhead on plain-text files.

pub mod export_studio;
pub mod formatting;
mod live_edit;
mod live_layouter;
pub mod mermaid;
pub mod parser;
pub mod renderer;
pub mod slash_menu;
pub mod toc_margin;

use std::collections::HashMap;
use std::path::Path;

use egui::{Align, Align2, CursorIcon, FontId, Key, Pos2, Rect, RichText, ScrollArea, Sense, Ui, Vec2};
use textcraft_engine::{Document, DocumentId};
use web_time::Instant;

use crate::context_menus::{LiveContextAction, show_markdown_live_context_menu};
use crate::fonts::ensure_markdown_typography_installed;
use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::storage::MarkdownStylePreset;

pub use self::formatting::{MarkdownFormatAction, apply_format_to_selection};
use self::live_edit::{
    ActiveLiveEdit, InlineEditOutcome, LiveBlockMode, LiveCursorPos, LiveItem, build_edit_from_raw, char_slice, clamped_char_range,
    collect_live_items, extract_line_range_text, map_rendered_char_to_raw, open_edit_for_node, serialize_live_edit, show_active_live_block,
    strip_leading_block_prefix,
};
use self::parser::{HtmlAlign, MarkdownStats, MdBlockKind, MdNode, compute_markdown_stats, parse_markdown};
use self::renderer::{BlockRenderCtx, MarkdownImageCache, MarkdownRenderCache, RenderCacheKey, RenderEvent, render_md_node};
use self::toc_margin::{LiveTocState, TocHeading, TocMarginParams, show_live_margin_toc};

const MAX_MARKDOWN_PARSE_BYTES: usize = 384 * 1024;

/// Active view mode for Markdown documents inside any split pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownViewMode {
    /// Standard raw source editor (`EditorView`).
    Source,
    /// Classic left source editor + right Antigravity/GitHub live preview.
    Split,
    /// Typora-grade single-canvas Live editing (seamless inline editing + continuous keyboard flow).
    #[default]
    Live,
}

/// High-level events emitted by Markdown preview or Live WYSIWYG panes.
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
    /// Copy code text to clipboard (shows subtle status note).
    CopiedCode,
    /// Jump the paired Source editor to zero-based `line` (Split Preview block click).
    JumpToSourceLine(usize),
    /// Undo last document edit (from Live WYSIWYG right-click toolbox).
    Undo,
    /// Redo last document edit (from Live WYSIWYG right-click toolbox).
    Redo,
    /// Switch the active Markdown pane back to Source mode.
    SwitchToSource,
    /// User toggled Live WYSIWYG margin TOC left/right side or collapsed-lines state.
    TocPrefsChanged { side_right: bool, collapsed: bool },
}

/// Per-document parsed AST, reading stats, and derived layout cache so multiple split panes
/// viewing different Markdown documents never thrash each other's caches.
#[derive(Default)]
struct ParsedMarkdownDoc {
    revision: u64,
    parsed: bool,
    last_line_count: usize,
    nodes: Vec<MdNode>,
    headings: Vec<TocHeading>,
    stats: MarkdownStats,
    render_cache: MarkdownRenderCache,
}

struct LiveContextParams<'a> {
    pane_id: u64,
    doc: &'a Document,
    right_click_pos: Option<Pos2>,
    right_clicked_node: Option<(usize, usize)>,
    palette: &'a EditorPalette,
}

/// Lazily-allocated MarkCraft subsystem (`Option<Box<MarkdownWorkbench>>` in `TextCraftApp`).
///
/// Never instantiated when editing `.txt`, `.log`, `.rs`, `.json`, `.csv`, etc. — guaranteeing
/// zero cold-start penalty and zero idle texture/AST RAM for plain-text workflows.
#[derive(Default)]
pub struct MarkdownWorkbench {
    /// Default per-document Markdown view mode (`Source`, `Split`, `Live`).
    doc_modes: HashMap<DocumentId, MarkdownViewMode>,
    /// Per-(pane, document) Markdown view mode override so two split panes viewing the same
    /// Markdown file can independently run `Source`, `Split`, or `Live`.
    pane_doc_modes: HashMap<(u64, DocumentId), MarkdownViewMode>,
    /// Typora-style Focus Mode (dims surrounding blocks while editing a block in Live WYSIWYG).
    pub focus_mode: bool,
    /// Minimalist line-language Margin TOC state for Live WYSIWYG mode.
    pub toc: LiveTocState,
    docs: HashMap<DocumentId, ParsedMarkdownDoc>,
    images: MarkdownImageCache,
    copied_block: Option<(DocumentId, usize, Instant)>,
    live_edit: Option<ActiveLiveEdit>,
    pending_scroll_line: Option<(DocumentId, usize)>,
    last_synced_source_line: HashMap<(u64, DocumentId), usize>,
    live_context_target: Option<(u64, DocumentId, usize, usize)>,
}

fn collect_headings_recursive(nodes: &[MdNode], out: &mut Vec<(usize, u8, String)>) {
    for node in nodes {
        match &node.kind {
            MdBlockKind::Heading { level, text } => out.push((node.start_line, *level, text.clone())),
            MdBlockKind::Details { children, .. } | MdBlockKind::Aligned { children, .. } => collect_headings_recursive(children, out),
            MdBlockKind::HtmlGrid(rows) => {
                for row in rows {
                    for cell in row {
                        collect_headings_recursive(&cell.children, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn looks_like_special_block_prefix(trimmed: &str) -> bool {
    trimmed.starts_with('#')
        || trimmed.starts_with('>')
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
        || trimmed.starts_with("$$")
        || trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || trimmed.starts_with("![")
        || trimmed.starts_with('<')
        || trimmed.starts_with('|')
        || trimmed.starts_with("---")
        || trimmed.starts_with("***")
        || trimmed.starts_with("___")
        || trimmed.as_bytes().first().is_some_and(u8::is_ascii_digit)
}

/// Rendering parameters for [`MarkdownWorkbench::show_split_preview`].
#[derive(Clone, Copy, Debug)]
pub struct SplitPreviewSpec {
    pub pane_id: u64,
    pub base_font_size: f32,
    pub style: MarkdownStylePreset,
    pub source_top_line: Option<usize>,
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

    /// Returns the default [`MarkdownViewMode`] for `doc_id` (defaults to [`MarkdownViewMode::Live`]).
    #[must_use]
    pub fn mode_for(&self, doc_id: DocumentId) -> MarkdownViewMode {
        self.doc_modes.get(&doc_id).copied().unwrap_or(MarkdownViewMode::Live)
    }

    /// Returns the active [`MarkdownViewMode`] for `(pane_id, doc_id)`, falling back to `doc_id`'s default mode.
    #[must_use]
    pub fn mode_for_pane(&self, pane_id: u64, doc_id: DocumentId) -> MarkdownViewMode {
        self.pane_doc_modes.get(&(pane_id, doc_id)).copied().unwrap_or_else(|| self.mode_for(doc_id))
    }

    /// Updates the default [`MarkdownViewMode`] for `doc_id` across panes without overrides.
    pub fn set_mode_for(&mut self, doc_id: DocumentId, mode: MarkdownViewMode) {
        self.doc_modes.insert(doc_id, mode);
        self.pane_doc_modes.retain(|&(_, id), _| id != doc_id);
        if mode != MarkdownViewMode::Live && self.live_edit.as_ref().is_some_and(|e| e.doc_id == doc_id) {
            self.live_edit = None;
        }
    }

    /// Updates the [`MarkdownViewMode`] for one specific `(pane_id, doc_id)` split pane while
    /// also recording `mode` as the document's latest preference for newly split panes.
    pub fn set_mode_for_pane(&mut self, pane_id: u64, doc_id: DocumentId, mode: MarkdownViewMode) {
        self.pane_doc_modes.insert((pane_id, doc_id), mode);
        self.doc_modes.insert(doc_id, mode);
        if mode != MarkdownViewMode::Live && self.live_edit.as_ref().is_some_and(|e| e.pane_id == pane_id && e.doc_id == doc_id) {
            self.live_edit = None;
        }
    }

    /// Copies the active Markdown view mode from `from_pane` to `to_pane` when splitting a pane.
    pub fn copy_pane_mode(&mut self, from_pane: u64, to_pane: u64, doc_id: DocumentId) {
        let mode = self.mode_for_pane(from_pane, doc_id);
        self.pane_doc_modes.insert((to_pane, doc_id), mode);
    }

    /// Returns `true` when the Markdown view-mode switcher (`Source | Split | Live`) should be shown
    /// for `doc` — stays visible even after switching back to `Source` mode!
    #[must_use]
    pub fn has_controls_for(&self, doc: &Document) -> bool {
        Self::is_markdown_doc(doc) || self.doc_modes.contains_key(&doc.id)
    }

    /// Drops per-document mode state and caches when a tab is closed.
    pub fn remove_doc(&mut self, doc_id: DocumentId) {
        self.doc_modes.remove(&doc_id);
        self.pane_doc_modes.retain(|&(_, id), _| id != doc_id);
        self.docs.remove(&doc_id);
        self.last_synced_source_line.retain(|&(_, id), _| id != doc_id);
        self.toc.remove_doc(doc_id);
        if self.live_edit.as_ref().is_some_and(|e| e.doc_id == doc_id) {
            self.live_edit = None;
        }
        if self.pending_scroll_line.is_some_and(|(id, _)| id == doc_id) {
            self.pending_scroll_line = None;
        }
    }

    /// Requests the Split Preview scroll area for `doc_id` to scroll directly to `target_line`.
    pub fn scroll_to_line(&mut self, doc_id: DocumentId, target_line: usize) {
        self.pending_scroll_line = Some((doc_id, target_line));
    }

    /// Focuses and scrolls to the block or blank line containing `target_line` in Live WYSIWYG mode
    /// (used when clicking a heading in the Outline sidebar).
    pub fn focus_line(&mut self, pane_id: u64, doc: &Document, target_line: usize) {
        self.pending_scroll_line = Some((doc.id, target_line));
        let found = self.docs.get(&doc.id).and_then(|st| {
            st.nodes
                .iter()
                .find(|n| target_line >= n.start_line && target_line <= n.end_line)
                .or_else(|| st.nodes.iter().find(|n| n.start_line >= target_line))
                .cloned()
        });
        if let Some(node) = found {
            self.live_edit = Some(open_edit_for_node(pane_id, doc, &node, LiveCursorPos::Start));
        } else {
            let line = target_line.min(doc.buffer.len_lines().saturating_sub(1));
            let raw = extract_line_range_text(doc, line, line);
            self.live_edit = Some(build_edit_from_raw(pane_id, doc.id, line, line, raw, Some(LiveCursorPos::Start)));
        }
    }

    /// Reclaims cached textures, derived galleys, and parsed AST blocks when no Markdown tabs remain open.
    pub fn evict_caches(&mut self) {
        self.images.clear();
        self.docs.clear();
        self.pane_doc_modes.clear();
        self.live_edit = None;
        self.last_synced_source_line.clear();
        self.pending_scroll_line = None;
        self.toc.folded_lines.clear();
    }

    /// Returns cached headings `(zero_based_line, level, text)` if this workbench already holds an
    /// up-to-date parsed AST for `(doc_id, revision)`, allowing the Document Outline panel to skip
    /// scanning the rope a second time.
    #[must_use]
    pub fn cached_headings(&self, doc_id: DocumentId, revision: u64) -> Option<Vec<(usize, u8, String)>> {
        let st = self.docs.get(&doc_id)?;
        if !st.parsed || st.revision != revision {
            return None;
        }
        let mut out = Vec::new();
        collect_headings_recursive(&st.nodes, &mut out);
        Some(out)
    }

    /// Ensures the parsed AST and lazy Bold/Italic OS typography are up to date for `doc`.
    pub fn ensure_synced(&mut self, ctx: &egui::Context, doc: &Document) {
        ensure_markdown_typography_installed(ctx);
        let rev = doc.buffer.revision();
        let entry = self.docs.entry(doc.id).or_default();
        if entry.parsed && entry.revision == rev {
            return;
        }

        // Single-block fast path for Live WYSIWYG inline typing: avoids cloning the entire rope
        // and re-parsing the whole document on every keystroke when line count & block kind hold.
        let cur_lines = doc.buffer.len_lines();
        if entry.parsed
            && cur_lines == entry.last_line_count
            && let Some(edit) = self.live_edit.as_ref()
            && edit.doc_id == doc.id
            && !edit.is_virtual_blank
            && edit.start_line == edit.end_line
            && matches!(edit.mode, LiveBlockMode::Inline)
            && let Some(node_idx) = entry.nodes.iter().position(|n| n.start_line == edit.start_line && n.end_line == edit.end_line)
            && matches!(entry.nodes[node_idx].kind, MdBlockKind::Paragraph(_))
        {
            let trimmed = edit.text.trim();
            if !trimmed.is_empty() && !trimmed.contains('\n') && !looks_like_special_block_prefix(trimmed) {
                let buf_raw = extract_line_range_text(doc, edit.start_line, edit.end_line);
                if buf_raw == edit.text {
                    entry.nodes[node_idx].kind = MdBlockKind::Paragraph(trimmed.to_owned());
                    entry.revision = rev;
                    entry.render_cache.invalidate_block(node_idx, rev);
                    return;
                }
            }
        }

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
        entry.nodes = parse_markdown(capped);
        let mut raw_headings = Vec::new();
        collect_headings_recursive(&entry.nodes, &mut raw_headings);
        entry.headings = raw_headings.into_iter().map(|(line, level, title)| TocHeading { line, level, title }).collect();
        entry.stats = compute_markdown_stats(capped);
        entry.revision = rev;
        entry.parsed = true;
        entry.last_line_count = cur_lines;

        // If an external edit (such as Ctrl+Z Undo / Ctrl+Y Redo / Find-Replace / sibling split pane)
        // changed the buffer while a Live WYSIWYG block is open, re-hydrate that block cleanly.
        if let Some(edit) = self.live_edit.as_ref()
            && edit.doc_id == doc.id
            && !edit.is_virtual_blank
        {
            let buf_raw = extract_line_range_text(doc, edit.start_line, edit.end_line);
            if buf_raw != serialize_live_edit(edit) {
                let target_line = edit.start_line;
                let edit_pane = edit.pane_id;
                if let Some(node) = entry.nodes.iter().find(|n| target_line >= n.start_line && target_line <= n.end_line).cloned() {
                    self.live_edit = Some(open_edit_for_node(edit_pane, doc, &node, LiveCursorPos::End));
                } else {
                    self.live_edit = None;
                }
            }
        }
    }

    /// Returns cached word/CJK count & reading-time stats for `doc_id`.
    #[must_use]
    pub fn stats_for(&self, doc_id: DocumentId) -> MarkdownStats {
        self.docs.get(&doc_id).map_or_else(MarkdownStats::default, |d| d.stats)
    }

    /// Clears any active inline Live WYSIWYG edit block.
    pub fn clear_live_edit(&mut self) {
        self.live_edit = None;
    }

    /// Applies a formatting action directly inside the active Live WYSIWYG block (or creates one),
    /// returning the [`MarkdownWorkbenchEvent`] needed to persist the edit back to `doc`.
    pub fn apply_live_format(&mut self, pane_id: u64, doc: &Document, action: MarkdownFormatAction) -> Option<MarkdownWorkbenchEvent> {
        if self.live_edit.as_ref().is_none_or(|e| e.pane_id != pane_id || e.doc_id != doc.id) {
            let insert_line = doc.buffer.len_lines().saturating_sub(1);
            let formatted = apply_format_to_selection(action, "");
            let line_count = formatted.lines().count().max(1);
            let start_line = if doc.buffer.is_empty() { 0 } else { insert_line + 1 };
            let end_line = start_line + line_count.saturating_sub(1);
            self.live_edit = Some(build_edit_from_raw(pane_id, doc.id, start_line, end_line, formatted.clone(), Some(LiveCursorPos::End)));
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

    fn resolve_split_scroll_target(
        &mut self,
        ui: &Ui,
        rect: Rect,
        pane_id: u64,
        doc_id: DocumentId,
        source_top_line: Option<usize>,
    ) -> Option<usize> {
        if self.pending_scroll_line.is_some_and(|(id, _)| id == doc_id)
            && let Some((_, explicit)) = self.pending_scroll_line.take()
        {
            if let Some(src) = source_top_line {
                self.last_synced_source_line.insert((pane_id, doc_id), src);
            }
            return Some(explicit);
        }
        let src_line = source_top_line?;
        let user_scrolling_preview =
            ui.ctx().input(|i| i.pointer.hover_pos().is_some_and(|p| rect.contains(p)) && i.smooth_scroll_delta.y.abs() > 0.1);
        let prev = self.last_synced_source_line.insert((pane_id, doc_id), src_line);
        if prev != Some(src_line) && !user_scrolling_preview { Some(src_line) } else { None }
    }

    /// Renders the side preview pane inside a split leaf (used in [`MarkdownViewMode::Split`]).
    pub fn show_split_preview(
        &mut self,
        ui: &mut Ui,
        doc: &Document,
        spec: SplitPreviewSpec,
        palette: &EditorPalette,
    ) -> Vec<MarkdownWorkbenchEvent> {
        let SplitPreviewSpec { pane_id, base_font_size, style, source_top_line } = spec;
        self.ensure_synced(ui.ctx(), doc);
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, palette.editor_bg);
        let base_dir = doc.path.as_deref().and_then(Path::parent);
        let mut raw_events = Vec::new();
        let content_w = (rect.width() - 48.0).clamp(180.0, 820.0).floor();
        let scroll_target = self.resolve_split_scroll_target(ui, rect, pane_id, doc.id, source_top_line);
        let click_pos = ui.ctx().input(|i| i.pointer.primary_clicked().then(|| i.pointer.interact_pos()).flatten());
        let mut clicked_source_line: Option<usize> = None;
        let copied = self.copied_block.and_then(|(id, blk, ts)| (id == doc.id).then_some((blk, ts)));
        let cache_key = RenderCacheKey::for_frame(ui.ctx(), doc.id, doc.buffer.revision(), style, base_font_size, content_w, palette);

        let Some(doc_state) = self.docs.get_mut(&doc.id) else {
            return Vec::new();
        };
        doc_state.render_cache.sync(cache_key, doc_state.nodes.len());
        let images = &mut self.images;

        ScrollArea::vertical().id_salt(("textcraft_md_split_preview", pane_id, doc.id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            let vis_clip = ui.clip_rect();
            let vis_top = vis_clip.min.y - 240.0;
            let vis_bot = vis_clip.max.y + 240.0;
            let left_pad = ((ui.available_width() - content_w) * 0.5).max(18.0).floor();
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(left_pad);
                ui.vertical(|ui| {
                    ui.set_min_width(content_w);
                    ui.set_max_width(content_w);
                    if doc_state.nodes.is_empty() {
                        ui.label(RichText::new(tr("Nothing to preview yet.")).size(base_font_size).color(palette.text_muted));
                        return;
                    }
                    let mut rctx = BlockRenderCtx {
                        palette,
                        content_w,
                        base_font_size,
                        style,
                        text_align: HtmlAlign::Left,
                        base_dir,
                        images,
                        cache: &mut doc_state.render_cache,
                        copied_block: copied,
                        click_to_edit: false,
                        dimmed: false,
                        clicked_char_idx: None,
                    };
                    let mut scrolled = false;
                    for (idx, node) in doc_state.nodes.iter().enumerate() {
                        let x0 = ui.cursor().min.x;
                        let y0 = ui.cursor().min.y;
                        let is_scroll_hit = !scrolled && scroll_target.is_some_and(|t| node.end_line >= t);
                        if !is_scroll_hit
                            && let Some(known_h) = rctx.cache.block_height(idx)
                            && (y0 + known_h < vis_top || y0 > vis_bot)
                        {
                            let _ = ui.allocate_exact_size(Vec2::new(content_w, known_h), Sense::hover());
                            continue;
                        }
                        let ev_before = raw_events.len();
                        render_md_node(ui, idx, node, &mut rctx, &mut raw_events);
                        let measured = (ui.cursor().min.y - y0).max(0.0);
                        if measured > 0.0 {
                            rctx.cache.set_block_height(idx, measured);
                        }
                        let block_rect = Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(content_w, measured.max(24.0)));
                        if is_scroll_hit {
                            ui.scroll_to_rect_animation(block_rect, Some(Align::TOP), egui::style::ScrollAnimation::none());
                            scrolled = true;
                        }
                        if clicked_source_line.is_none()
                            && raw_events.len() == ev_before
                            && let Some(pos) = click_pos
                            && rect.contains(pos)
                            && block_rect.contains(pos)
                            && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
                        {
                            clicked_source_line = Some(node.start_line);
                        }
                    }
                });
            });
            ui.add_space(24.0);
        });

        let mut events = self.convert_render_events(ui.ctx(), doc.id, raw_events);
        if let Some(line) = clicked_source_line {
            events.push(MarkdownWorkbenchEvent::JumpToSourceLine(line));
        }
        events
    }

    /// Renders the single-canvas Live WYSIWYG editor inside any split pane (used in [`MarkdownViewMode::Live`]).
    pub fn show_live_wysiwyg(
        &mut self,
        ui: &mut Ui,
        pane_id: u64,
        doc: &Document,
        base_font_size: f32,
        style: MarkdownStylePreset,
        palette: &EditorPalette,
    ) -> Vec<MarkdownWorkbenchEvent> {
        self.ensure_synced(ui.ctx(), doc);
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, palette.editor_bg);

        let is_empty_doc = self.docs.get(&doc.id).is_none_or(|d| d.nodes.is_empty());
        // Empty documents start immediately ready to write at line 0 (zero extra click).
        if is_empty_doc && self.live_edit.is_none() {
            self.live_edit = Some(ActiveLiveEdit {
                pane_id,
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
        let content_w = (rect.width() - 56.0).clamp(220.0, 820.0).floor();
        let top_pad = 26.0_f32;
        let bottom_pad = 26.0_f32;
        let min_pad_x = 24.0_f32;
        let mut raw_events = Vec::new();
        let mut out_events = Vec::new();
        let mut edit_outcome = InlineEditOutcome::None;
        let mut tail_clicked = false;
        let mut active_block_rect: Option<Rect> = None;
        let mut last_visible_top_line: Option<usize> = None;

        let active_in_this_pane = self.live_edit.as_ref().is_some_and(|e| e.pane_id == pane_id && e.doc_id == doc.id);
        let escape_pressed = active_in_this_pane && ui.ctx().input(|i| i.key_pressed(Key::Escape));
        let right_click_pos =
            ui.ctx().input(|i| i.pointer.secondary_clicked().then(|| i.pointer.interact_pos()).flatten()).filter(|p| rect.contains(*p));
        let mut right_clicked_node: Option<(usize, usize)> = None;
        let scroll_target =
            if self.pending_scroll_line.is_some_and(|(id, _)| id == doc.id) { self.pending_scroll_line.take().map(|(_, line)| line) } else { None };
        let copied = self.copied_block.and_then(|(id, blk, ts)| (id == doc.id).then_some((blk, ts)));
        let focus_mode = self.focus_mode;
        let cache_key = RenderCacheKey::for_frame(ui.ctx(), doc.id, doc.buffer.revision(), style, base_font_size, content_w, palette);

        if let Some(doc_state) = self.docs.get_mut(&doc.id) {
            doc_state.render_cache.sync(cache_key, doc_state.nodes.len());
            let images = &mut self.images;
            let live_edit = &mut self.live_edit;

            ScrollArea::vertical().id_salt(("textcraft_md_live_wysiwyg", pane_id, doc.id)).auto_shrink([false, false]).show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let vis_clip = ui.clip_rect();
                let vis_top = vis_clip.min.y - 240.0;
                let vis_bot = vis_clip.max.y + 240.0;
                let avail_w = ui.available_width();
                let left_pad = ((avail_w - content_w) * 0.5).max(min_pad_x).floor();
                ui.add_space(top_pad);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(left_pad);
                    ui.vertical(|ui| {
                        ui.set_min_width(content_w);
                        ui.set_max_width(content_w);

                        let active_start = live_edit.as_ref().filter(|e| e.pane_id == pane_id && e.doc_id == doc.id).map(|e| e.start_line);
                        let has_active = active_start.is_some();
                        let total_lines = doc.buffer.len_lines().max(1);
                        let live_items = collect_live_items(&doc_state.nodes, total_lines);
                        let blank_row_h = (base_font_size * 1.65).round().max(20.0);
                        let mut edit_rendered = false;
                        let mut scrolled = false;

                        for item in live_items {
                            let (item_start, item_end) = match item {
                                LiveItem::Node(idx) => (doc_state.nodes[idx].start_line, doc_state.nodes[idx].end_line),
                                LiveItem::BlankLine(line) => (line, line),
                            };

                            if !edit_rendered
                                && let Some(start) = active_start
                                && start < item_start
                                && let Some(edit) = live_edit.as_mut()
                            {
                                let (r, outcome) = show_active_live_block(ui, edit, content_w, base_font_size, style, palette);
                                active_block_rect = Some(r);
                                edit_outcome = outcome;
                                edit_rendered = true;
                            }

                            let matches_active = !edit_rendered && active_start.is_some_and(|s| s >= item_start && s <= item_end);
                            if matches_active && let Some(edit) = live_edit.as_mut() {
                                edit.start_line = item_start;
                                edit.end_line = item_end;
                                edit.is_virtual_blank = matches!(item, LiveItem::BlankLine(_));
                                let (r, outcome) = show_active_live_block(ui, edit, content_w, base_font_size, style, palette);
                                if !scrolled && scroll_target.is_some_and(|t| item_end >= t) {
                                    ui.scroll_to_rect_animation(r, Some(Align::TOP), egui::style::ScrollAnimation::none());
                                    scrolled = true;
                                }
                                active_block_rect = Some(r);
                                edit_outcome = outcome;
                                edit_rendered = true;
                            } else {
                                match item {
                                    LiveItem::Node(idx) => {
                                        let node = &doc_state.nodes[idx];
                                        let y0 = ui.cursor().min.y;
                                        if y0 <= vis_clip.min.y + 84.0 {
                                            last_visible_top_line = Some(node.start_line);
                                        }
                                        let is_scroll_hit = !scrolled && scroll_target.is_some_and(|t| node.end_line >= t);
                                        if !is_scroll_hit
                                            && let Some(known_h) = doc_state.render_cache.block_height(idx)
                                            && (y0 + known_h < vis_top || y0 > vis_bot)
                                        {
                                            let _ = ui.allocate_exact_size(Vec2::new(content_w, known_h), Sense::hover());
                                        } else {
                                            let mut rctx = BlockRenderCtx {
                                                palette,
                                                content_w,
                                                base_font_size,
                                                style,
                                                text_align: HtmlAlign::Left,
                                                base_dir,
                                                images,
                                                cache: &mut doc_state.render_cache,
                                                copied_block: copied,
                                                click_to_edit: true,
                                                dimmed: focus_mode && has_active,
                                                clicked_char_idx: None,
                                            };
                                            let x0 = ui.cursor().min.x;
                                            render_md_node(ui, idx, node, &mut rctx, &mut raw_events);
                                            let measured = (ui.cursor().min.y - y0).max(0.0);
                                            if measured > 0.0 {
                                                rctx.cache.set_block_height(idx, measured);
                                            }
                                            let node_rect = Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(content_w, measured.max(24.0)));
                                            if right_clicked_node.is_none() && right_click_pos.is_some_and(|p| node_rect.contains(p)) {
                                                right_clicked_node = Some((node.start_line, node.end_line));
                                            }
                                            if is_scroll_hit {
                                                ui.scroll_to_rect_animation(node_rect, Some(Align::TOP), egui::style::ScrollAnimation::none());
                                                scrolled = true;
                                            }
                                        }
                                    }
                                    LiveItem::BlankLine(line) => {
                                        let (_blank_rect, blank_resp) = ui.allocate_exact_size(Vec2::new(content_w, blank_row_h), Sense::click());
                                        if blank_resp.hovered() {
                                            ui.ctx().set_cursor_icon(CursorIcon::Text);
                                        }
                                        if blank_resp.clicked() {
                                            raw_events.push(RenderEvent::ActivateBlock {
                                                start_line: line,
                                                end_line: line,
                                                rendered_char_idx: Some(0),
                                                click_ratio_pct: 0,
                                            });
                                        }
                                    }
                                }
                            }
                        }

                        if !edit_rendered
                            && let Some(edit) = live_edit.as_mut()
                            && edit.pane_id == pane_id
                            && edit.doc_id == doc.id
                        {
                            let (r, outcome) = show_active_live_block(ui, edit, content_w, base_font_size, style, palette);
                            active_block_rect = Some(r);
                            edit_outcome = outcome;
                        }

                        ui.add_space(24.0);
                        let tail_h = (rect.height() * 0.28).clamp(80.0, 220.0);
                        let (tail_rect, tail_resp) = ui.allocate_exact_size(Vec2::new(content_w, tail_h), Sense::click());
                        if tail_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::Text);
                            if !has_active {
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
                ui.add_space(bottom_pad);
            });
        }

        self.process_live_outcome(pane_id, doc, edit_outcome, &mut out_events);

        // Minimalist line-language Margin TOC floating organically in the left/right whitespace margin.
        let active_edit_visible = active_block_rect.is_some_and(|r| r.intersects(rect));
        let active_edit_line = if active_edit_visible {
            self.live_edit.as_ref().filter(|e| e.pane_id == pane_id && e.doc_id == doc.id).map(|e| e.start_line)
        } else {
            None
        };
        let mut toc_interacted = false;
        if let Some(headings) = self.docs.get(&doc.id).map(|d| d.headings.as_slice())
            && !headings.is_empty()
        {
            let probe_line = active_edit_line.or(last_visible_top_line);
            let active_heading_line =
                probe_line.and_then(|line| headings.iter().rfind(|h| h.line <= line).map(|h| h.line)).or_else(|| headings.first().map(|h| h.line));
            let toc_out = show_live_margin_toc(
                ui,
                &mut self.toc,
                &TocMarginParams { doc_id: doc.id, canvas_rect: rect, content_w, headings, active_heading_line, palette },
            );
            if let Some(target_line) = toc_out.jump_to_line {
                self.pending_scroll_line = Some((doc.id, target_line));
                self.live_edit = None;
                toc_interacted = true;
                ui.ctx().request_repaint();
            }
            if toc_out.prefs_changed {
                toc_interacted = true;
                out_events.push(MarkdownWorkbenchEvent::TocPrefsChanged { side_right: self.toc.side_right, collapsed: self.toc.collapsed });
            }
        }

        let mut activated_other_block = false;
        for ev in raw_events {
            if let RenderEvent::ActivateBlock { start_line, end_line, rendered_char_idx, click_ratio_pct } = ev {
                let cursor = if let Some(vis_idx) = rendered_char_idx {
                    let raw = extract_line_range_text(doc, start_line, end_line);
                    LiveCursorPos::Exact(map_rendered_char_to_raw(&raw, vis_idx))
                } else if click_ratio_pct <= 8 {
                    LiveCursorPos::Start
                } else if click_ratio_pct >= 92 {
                    LiveCursorPos::End
                } else {
                    let raw = extract_line_range_text(doc, start_line, end_line);
                    let len = raw.chars().count();
                    let approx = (len * usize::from(click_ratio_pct)) / 100;
                    LiveCursorPos::Exact(approx)
                };
                self.activate_block_at(pane_id, doc, start_line, end_line, cursor);
                activated_other_block = true;
            } else {
                out_events.extend(self.convert_render_events(ui.ctx(), doc.id, vec![ev]));
            }
        }

        if tail_clicked {
            self.handle_tail_click(pane_id, doc, &mut out_events);
        } else if escape_pressed {
            self.live_edit = None;
        } else if !activated_other_block
            && !toc_interacted
            && let Some(active_r) = active_block_rect
            && ui.ctx().input(|i| i.pointer.primary_clicked())
            && let Some(pos) = ui.ctx().pointer_interact_pos()
            && rect.contains(pos)
            && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
            && !active_r.expand(12.0).contains(pos)
            && out_events.is_empty()
            && !is_empty_doc
        {
            self.live_edit = None;
        }

        self.handle_live_context_menu(ui, LiveContextParams { pane_id, doc, right_click_pos, right_clicked_node, palette }, &mut out_events);

        out_events
    }

    fn handle_live_context_menu(&mut self, ui: &Ui, p: LiveContextParams<'_>, out_events: &mut Vec<MarkdownWorkbenchEvent>) {
        let pane_id = p.pane_id;
        let doc = p.doc;
        if p.right_click_pos.is_some() {
            self.live_context_target = p.right_clicked_node.map(|(s, e)| (pane_id, doc.id, s, e));
        }
        let target_matches_pane = self.live_context_target.is_some_and(|(pid, id, _, _)| pid == pane_id && id == doc.id);
        if p.right_click_pos.is_none() && !target_matches_pane && self.live_context_target.is_some() {
            return;
        }
        let has_copyable = self.live_edit.as_ref().is_some_and(|e| e.pane_id == pane_id && !e.text.is_empty()) || !doc.buffer.is_empty();
        let Some(action) = show_markdown_live_context_menu(ui, p.right_click_pos, doc.read_only, has_copyable, p.palette) else {
            return;
        };
        let target_node = self.live_context_target.take().filter(|(p, id, _, _)| *p == pane_id && *id == doc.id);
        match action {
            LiveContextAction::Format(fmt) => {
                if !doc.read_only
                    && let Some((_, _, start_line, end_line)) = target_node
                    && self.live_edit.as_ref().is_none_or(|e| e.pane_id != pane_id || e.start_line != start_line || e.end_line != end_line)
                {
                    self.activate_block_at(pane_id, doc, start_line, end_line, LiveCursorPos::End);
                }
                out_events.push(MarkdownWorkbenchEvent::Format(fmt));
            }
            LiveContextAction::Undo => out_events.push(MarkdownWorkbenchEvent::Undo),
            LiveContextAction::Redo => out_events.push(MarkdownWorkbenchEvent::Redo),
            LiveContextAction::Copy => {
                let copied = if let Some(edit) = self.live_edit.as_ref().filter(|e| e.pane_id == pane_id && e.doc_id == doc.id) {
                    let (a, b) = clamped_char_range(&edit.text, edit.selection);
                    if a < b { char_slice(&edit.text, a, b).to_owned() } else { serialize_live_edit(edit) }
                } else if let Some((_, _, start_line, end_line)) = target_node {
                    extract_line_range_text(doc, start_line, end_line)
                } else {
                    doc.buffer.text()
                };
                if !copied.is_empty() {
                    ui.ctx().copy_text(copied);
                }
            }
            LiveContextAction::SwitchToSource => out_events.push(MarkdownWorkbenchEvent::SwitchToSource),
        }
    }

    fn activate_block_at(&mut self, pane_id: u64, doc: &Document, start_line: usize, end_line: usize, cursor: LiveCursorPos) {
        let found = self.docs.get(&doc.id).and_then(|st| st.nodes.iter().find(|n| n.start_line == start_line && n.end_line == end_line).cloned());
        if let Some(node) = found {
            self.live_edit = Some(open_edit_for_node(pane_id, doc, &node, cursor));
        } else {
            let raw = extract_line_range_text(doc, start_line, end_line);
            self.live_edit = Some(build_edit_from_raw(pane_id, doc.id, start_line, end_line, raw, Some(cursor)));
        }
    }

    fn handle_tail_click(&mut self, pane_id: u64, doc: &Document, out_events: &mut Vec<MarkdownWorkbenchEvent>) {
        if let Some(edit) = &self.live_edit
            && edit.pane_id == pane_id
            && edit.doc_id == doc.id
            && edit.text.trim().is_empty()
        {
            return;
        }
        let last_node = self.docs.get(&doc.id).and_then(|st| st.nodes.last().cloned());
        if let Some(last_node) = last_node {
            let new_start = last_node.end_line + 2;
            let raw_last = extract_line_range_text(doc, last_node.start_line, last_node.end_line);
            out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange {
                start_line: last_node.start_line,
                end_line: last_node.end_line,
                new_text: format!("{raw_last}\n\n"),
            });
            self.live_edit = Some(ActiveLiveEdit {
                pane_id,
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
                pane_id,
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

    fn process_live_outcome(&mut self, pane_id: u64, doc: &Document, outcome: InlineEditOutcome, out_events: &mut Vec<MarkdownWorkbenchEvent>) {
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
                        let list_lines = remaining_list.split('\n').count().max(1);
                        let combined = format!("{remaining_list}\n\n");
                        out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange { start_line: old_start, end_line: old_end, new_text: combined });
                        let next_start = old_start + list_lines + 1;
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
                if let Some(cur_start) = self.live_edit.as_ref().map(|e| e.start_line)
                    && let Some(nodes) = self.docs.get(&doc.id).map(|d| &d.nodes)
                {
                    let items = collect_live_items(nodes, doc.buffer.len_lines().max(1));
                    let prev_item = items.into_iter().rev().find(|it| match *it {
                        LiveItem::Node(idx) => nodes[idx].end_line < cur_start,
                        LiveItem::BlankLine(line) => line < cur_start,
                    });
                    if let Some(item) = prev_item {
                        self.live_edit = Some(match item {
                            LiveItem::Node(idx) => open_edit_for_node(pane_id, doc, &nodes[idx], LiveCursorPos::End),
                            LiveItem::BlankLine(line) => build_edit_from_raw(pane_id, doc.id, line, line, String::new(), Some(LiveCursorPos::Start)),
                        });
                    }
                }
            }
            InlineEditOutcome::NavigateNext => {
                if let Some(cur_end) = self.live_edit.as_ref().map(|e| e.end_line)
                    && let Some(nodes) = self.docs.get(&doc.id).map(|d| &d.nodes)
                {
                    let items = collect_live_items(nodes, doc.buffer.len_lines().max(1));
                    let next_item = items.into_iter().find(|it| match *it {
                        LiveItem::Node(idx) => nodes[idx].start_line > cur_end,
                        LiveItem::BlankLine(line) => line > cur_end,
                    });
                    if let Some(item) = next_item {
                        self.live_edit = Some(match item {
                            LiveItem::Node(idx) => open_edit_for_node(pane_id, doc, &nodes[idx], LiveCursorPos::Start),
                            LiveItem::BlankLine(line) => build_edit_from_raw(pane_id, doc.id, line, line, String::new(), Some(LiveCursorPos::Start)),
                        });
                    }
                }
            }
            InlineEditOutcome::BackspaceAtStart => {
                self.handle_backspace_at_start(pane_id, doc, out_events);
            }
        }
    }

    fn handle_backspace_at_start(&mut self, pane_id: u64, doc: &Document, out_events: &mut Vec<MarkdownWorkbenchEvent>) {
        let Some(edit) = self.live_edit.as_mut() else {
            return;
        };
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
        let Some(nodes) = self.docs.get(&doc.id).map(|d| d.nodes.clone()) else {
            return;
        };
        let prev_node = nodes.iter().rev().find(|n| n.end_line < cur_start).cloned();

        if cur_text.trim().is_empty() {
            let items = collect_live_items(&nodes, doc.buffer.len_lines().max(1));
            let prev_item = items.iter().rev().copied().find(|it| match *it {
                LiveItem::Node(idx) => nodes[idx].end_line < cur_start,
                LiveItem::BlankLine(line) => line < cur_start,
            });
            match prev_item {
                Some(LiveItem::BlankLine(prev_line)) => {
                    out_events.push(MarkdownWorkbenchEvent::DeleteLineRange { start_line: cur_start, end_line: cur_end });
                    self.live_edit = Some(build_edit_from_raw(pane_id, doc.id, prev_line, prev_line, String::new(), Some(LiveCursorPos::Start)));
                }
                Some(LiveItem::Node(prev_idx)) => {
                    let prev = nodes[prev_idx].clone();
                    let del_start = (prev.end_line + 1).min(cur_start);
                    out_events.push(MarkdownWorkbenchEvent::DeleteLineRange { start_line: del_start, end_line: cur_end });
                    self.live_edit = Some(open_edit_for_node(pane_id, doc, &prev, LiveCursorPos::End));
                }
                None if cur_start == 0 && doc.buffer.len_lines() > 1 => {
                    out_events.push(MarkdownWorkbenchEvent::DeleteLineRange { start_line: 0, end_line: cur_end });
                }
                None => {}
            }
            return;
        }

        if let Some(prev) = prev_node
            && matches!(prev.kind, MdBlockKind::Paragraph(_) | MdBlockKind::Heading { .. })
        {
            let prev_raw = extract_line_range_text(doc, prev.start_line, prev.end_line);
            let join_idx = prev_raw.chars().count();
            let merged = format!("{prev_raw}{cur_text}");
            out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange { start_line: prev.start_line, end_line: cur_end, new_text: merged.clone() });
            let merged_lines = merged.split('\n').count().max(1);
            self.live_edit = Some(ActiveLiveEdit {
                pane_id,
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

    fn convert_render_events(&mut self, ctx: &egui::Context, doc_id: DocumentId, raw: Vec<RenderEvent>) -> Vec<MarkdownWorkbenchEvent> {
        let mut out = Vec::new();
        for ev in raw {
            match ev {
                RenderEvent::ToggleCheckbox { line } => out.push(MarkdownWorkbenchEvent::ToggleCheckbox { line }),
                RenderEvent::CopyCode { block_idx, code } => {
                    ctx.copy_text(code);
                    self.copied_block = Some((doc_id, block_idx, Instant::now()));
                    out.push(MarkdownWorkbenchEvent::CopiedCode);
                }
                RenderEvent::OpenLink(url) => out.push(MarkdownWorkbenchEvent::OpenLink(url)),
                RenderEvent::ActivateBlock { .. } => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::live_edit::{
        LiveItem, collect_live_items, detect_heading_level, next_list_continuation, serialize_gfm_table, strip_leading_block_prefix,
    };
    use super::parser::TableAlign;
    use super::{MarkdownFormatAction, MarkdownViewMode, MarkdownWorkbench, apply_format_to_selection};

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
        let items = collect_live_items(&nodes, total_lines);
        assert_eq!(
            items,
            vec![
                LiveItem::BlankLine(0),
                LiveItem::Node(0),
                LiveItem::BlankLine(3),
                LiveItem::BlankLine(4),
                LiveItem::Node(1),
                LiveItem::BlankLine(7),
            ]
        );
    }

    #[test]
    fn per_pane_markdown_modes_isolate_and_copy_cleanly_across_splits() {
        let mut wb = MarkdownWorkbench::default();
        let doc = textcraft_engine::DocumentId(7);
        assert_eq!(wb.mode_for(doc), MarkdownViewMode::Live);
        wb.set_mode_for_pane(1, doc, MarkdownViewMode::Live);
        wb.copy_pane_mode(1, 2, doc);
        assert_eq!(wb.mode_for_pane(1, doc), MarkdownViewMode::Live);
        assert_eq!(wb.mode_for_pane(2, doc), MarkdownViewMode::Live);
        // Switching pane 2 to Source does not clobber pane 1's Live WYSIWYG view.
        wb.set_mode_for_pane(2, doc, MarkdownViewMode::Source);
        assert_eq!(wb.mode_for_pane(1, doc), MarkdownViewMode::Live);
        assert_eq!(wb.mode_for_pane(2, doc), MarkdownViewMode::Source);
    }
}
