//! MarkCraft-in-TextCraft: On-demand lazy Markdown workbench fusing Antigravity-grade rendering
//! with Typora-style Live WYSIWYG editing, formatting shortcuts, and zero overhead on plain-text files.

pub mod parser;
pub mod renderer;

use std::path::Path;

use egui::{Align, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2};
use textcraft_engine::{Document, DocumentId};
use web_time::Instant;

use crate::fonts::ensure_markdown_typography_installed;
use crate::i18n::{tr, tr_fmt};
use crate::palette::EditorPalette;
use crate::ui_kit::UiRadius;

use self::parser::{MarkdownStats, MdNode, compute_markdown_stats, parse_markdown};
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
    /// Typora / Obsidian-style single-canvas Live WYSIWYG (click any block to edit inline).
    Live,
}

/// Typora-style Markdown formatting action applied to the active selection or caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownFormatAction {
    Bold,
    Italic,
    InlineCode,
    Strike,
    Link,
    Heading(u8),
    TaskItem,
    AlertNote,
    Table,
    CodeFence,
}

/// High-level events emitted by the Markdown toolbar, preview pane, or Live WYSIWYG canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownWorkbenchEvent {
    /// Toggle `- [ ]` ↔ `- [x]` on zero-based `line` in the active document.
    ToggleCheckbox { line: usize },
    /// Replace inclusive source lines `start_line..=end_line` with `new_text` (Live WYSIWYG edit).
    ReplaceLineRange { start_line: usize, end_line: usize, new_text: String },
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

struct ActiveLiveEdit {
    doc_id: DocumentId,
    start_line: usize,
    end_line: usize,
    text: String,
    request_focus: bool,
}

/// Lazily-allocated MarkCraft subsystem (`Option<Box<MarkdownWorkbench>>` in `TextCraftApp`).
///
/// Never instantiated when editing `.txt`, `.log`, `.rs`, `.json`, `.csv`, etc. — guaranteeing
/// zero cold-start penalty and zero idle texture/AST RAM for plain-text workflows.
#[derive(Default)]
pub struct MarkdownWorkbench {
    /// Active Markdown view mode (`Source`, `Split`, `Live`).
    pub mode: MarkdownViewMode,
    /// Typora-style Focus Mode (dims surrounding blocks while editing a block in Live WYSIWYG).
    pub focus_mode: bool,
    cached_key: Option<(DocumentId, u64)>,
    nodes: Vec<MdNode>,
    stats: MarkdownStats,
    images: MarkdownImageCache,
    copied_block: Option<(usize, Instant)>,
    live_edit: Option<ActiveLiveEdit>,
}

impl MarkdownWorkbench {
    /// Returns `true` if `doc` should activate the on-demand Markdown context bar & features.
    #[must_use]
    pub fn is_markdown_doc(doc: &Document) -> bool {
        let lower_syn = doc.syntax_name.to_ascii_lowercase();
        if lower_syn.contains("markdown") {
            return true;
        }
        let lower_title = doc.title.to_ascii_lowercase();
        lower_title.ends_with(".md") || lower_title.ends_with(".markdown") || lower_title.ends_with(".mdx")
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
        }
    }

    /// Renders the sleek 30px Typora/AGY Markdown context bar (shown ONLY for Markdown tabs).
    pub fn show_context_bar(&mut self, ui: &mut Ui, doc: &Document, outline_open: bool, palette: &EditorPalette) -> Option<MarkdownWorkbenchEvent> {
        self.ensure_synced(ui.ctx(), doc);
        let mut event = None;

        let bar_h = 32.0;
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());
        ui.painter().rect_filled(bar_rect, 0.0, palette.chrome_bg);
        ui.painter().line_segment(
            [egui::pos2(bar_rect.min.x, bar_rect.max.y), egui::pos2(bar_rect.max.x, bar_rect.max.y)],
            Stroke::new(1.0, palette.gutter_divider),
        );
        let inner_rect = bar_rect.shrink2(Vec2::new(10.0, 3.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;

                // 3-mode segmented pill: Source | Split | Live (WYSIWYG).
                for (mode, label) in [
                    (MarkdownViewMode::Source, tr("Source")),
                    (MarkdownViewMode::Split, tr("Split Preview")),
                    (MarkdownViewMode::Live, tr("Live WYSIWYG")),
                ] {
                    if mode_pill(ui, label, self.mode == mode, palette) {
                        self.mode = mode;
                        if mode != MarkdownViewMode::Live {
                            self.live_edit = None;
                        }
                    }
                }

                ui.add_space(6.0);
                // Compact Typora formatting quick triggers.
                for (label, act) in [
                    ("B", MarkdownFormatAction::Bold),
                    ("I", MarkdownFormatAction::Italic),
                    ("</>", MarkdownFormatAction::InlineCode),
                    ("H2", MarkdownFormatAction::Heading(2)),
                    (tr("Task"), MarkdownFormatAction::TaskItem),
                    (tr("Table"), MarkdownFormatAction::Table),
                    (tr("Alert"), MarkdownFormatAction::AlertNote),
                ] {
                    if format_pill(ui, label, palette) {
                        event = Some(MarkdownWorkbenchEvent::Format(act));
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if mode_pill(ui, tr("Outline"), outline_open, palette) {
                        event = Some(MarkdownWorkbenchEvent::ToggleOutline);
                    }
                    if self.mode == MarkdownViewMode::Live && mode_pill(ui, tr("Focus"), self.focus_mode, palette) {
                        self.focus_mode = !self.focus_mode;
                    }
                    let words_s = self.stats.words.to_string();
                    let mins_s = self.stats.read_minutes.to_string();
                    let stat_str = tr_fmt("{words} words · {min} min", &[("words", &words_s), ("min", &mins_s)]);
                    ui.label(RichText::new(stat_str).size(11.5).color(palette.text_muted));
                });
            });
        });

        event
    }

    /// Renders the Antigravity-grade side preview pane (used in [`MarkdownViewMode::Split`]).
    pub fn show_split_preview(&mut self, ui: &mut Ui, doc: &Document, palette: &EditorPalette) -> Vec<MarkdownWorkbenchEvent> {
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
                    ui.label(RichText::new(tr("Nothing to preview yet.")).size(13.5).color(palette.text_muted));
                    return;
                }
                let copied = self.copied_block;
                let mut rctx = BlockRenderCtx {
                    palette,
                    content_w,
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

    /// Renders the Typora-style single-canvas Live WYSIWYG editor (used in [`MarkdownViewMode::Live`]).
    pub fn show_live_wysiwyg(&mut self, ui: &mut Ui, doc: &Document, palette: &EditorPalette) -> Vec<MarkdownWorkbenchEvent> {
        self.ensure_synced(ui.ctx(), doc);
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, palette.editor_bg);
        if self.live_edit.as_ref().is_some_and(|e| e.doc_id != doc.id) {
            self.live_edit = None;
        }

        let base_dir = doc.path.as_deref().and_then(Path::parent);
        let content_w = (rect.width() - 64.0).clamp(240.0, 780.0);
        let side_pad = ((rect.width() - content_w) * 0.5).clamp(24.0, 120.0) as i8;
        let mut raw_events = Vec::new();
        let mut out_events = Vec::new();
        let mut finish_edit = false;
        let mut commit_edit: Option<(usize, usize, String)> = None;

        if self.live_edit.is_some() && ui.ctx().input(|i| i.key_pressed(Key::Escape)) {
            finish_edit = true;
        }

        ScrollArea::vertical().id_salt(("textcraft_md_live_wysiwyg", doc.id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            Frame::NONE.inner_margin(Margin::symmetric(side_pad, 24)).show(ui, |ui| {
                ui.set_max_width(content_w);
                if self.nodes.is_empty() {
                    let hint = tr("Start writing Markdown… Click here to add your first block.");
                    let resp = ui.add(
                        egui::Button::new(RichText::new(hint).size(14.0).color(palette.text_muted)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE),
                    );
                    if resp.clicked() {
                        out_events.push(MarkdownWorkbenchEvent::AppendBlankParagraph);
                    }
                    return;
                }

                let active_range = self.live_edit.as_ref().map(|e| (e.start_line, e.end_line));
                let has_active = active_range.is_some();
                let copied = self.copied_block;

                for (idx, node) in self.nodes.iter().enumerate() {
                    if active_range == Some((node.start_line, node.end_line)) {
                        if let Some(edit) = self.live_edit.as_mut() {
                            let changed = show_inline_block_editor(ui, edit, content_w, palette);
                            if changed {
                                commit_edit = Some((edit.start_line, edit.end_line, edit.text.clone()));
                            }
                        }
                    } else {
                        let mut rctx = BlockRenderCtx {
                            palette,
                            content_w,
                            base_dir,
                            images: &mut self.images,
                            copied_block: copied,
                            click_to_edit: true,
                            dimmed: self.focus_mode && has_active,
                        };
                        render_md_node(ui, idx, node, &mut rctx, &mut raw_events);
                    }
                }

                ui.add_space(18.0);
                let (tail_rect, tail_resp) = ui.allocate_exact_size(Vec2::new(content_w, 64.0), Sense::click());
                if tail_resp.hovered() {
                    ui.painter().text(
                        tail_rect.min + Vec2::new(4.0, 8.0),
                        egui::Align2::LEFT_TOP,
                        tr("+ Click to append a new paragraph"),
                        FontId::proportional(12.0),
                        palette.text_muted,
                    );
                }
                if tail_resp.clicked() {
                    if self.live_edit.is_some() {
                        finish_edit = true;
                    } else {
                        out_events.push(MarkdownWorkbenchEvent::AppendBlankParagraph);
                    }
                }
            });
        });

        if let Some((start_line, end_line, new_text)) = commit_edit {
            let new_line_count = new_text.lines().count().max(1);
            if let Some(edit) = self.live_edit.as_mut() {
                edit.end_line = start_line + new_line_count.saturating_sub(1);
            }
            out_events.push(MarkdownWorkbenchEvent::ReplaceLineRange { start_line, end_line, new_text });
        }

        for ev in raw_events {
            if let RenderEvent::ActivateBlock { start_line, end_line } = ev {
                let raw_source = extract_line_range_text(doc, start_line, end_line);
                self.live_edit = Some(ActiveLiveEdit { doc_id: doc.id, start_line, end_line, text: raw_source, request_focus: true });
                finish_edit = false;
            } else {
                out_events.extend(self.convert_render_events(ui.ctx(), vec![ev]));
            }
        }

        if finish_edit {
            self.live_edit = None;
        }
        out_events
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

fn show_inline_block_editor(ui: &mut Ui, edit: &mut ActiveLiveEdit, content_w: f32, palette: &EditorPalette) -> bool {
    let mut changed = false;
    let frame = Frame::NONE
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.5, palette.accent_solid))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(10, 8));
    frame.show(ui, |ui| {
        ui.set_min_width((content_w - 20.0).max(160.0));
        let rows = edit.text.lines().count().clamp(1, 18);
        let resp = ui.add(
            TextEdit::multiline(&mut edit.text)
                .font(FontId::monospace(13.5))
                .desired_width((content_w - 22.0).max(160.0))
                .desired_rows(rows)
                .frame(Frame::NONE),
        );
        if edit.request_focus {
            resp.request_focus();
            edit.request_focus = false;
        }
        if resp.changed() {
            changed = true;
        }
    });
    ui.add_space(10.0);
    changed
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
        MarkdownFormatAction::AlertNote => {
            if selected.is_empty() {
                "> [!NOTE]\n> Key information goes here.".to_owned()
            } else {
                format!("> [!NOTE]\n> {selected}")
            }
        }
        MarkdownFormatAction::Table => "| Column A | Column B | Column C |\n| :--- | :---: | ---: |\n| Value 1 | Value 2 | Value 3 |\n".to_owned(),
        MarkdownFormatAction::CodeFence => {
            if selected.is_empty() {
                "```rust\n\n```".to_owned()
            } else {
                format!("```\n{selected}\n```")
            }
        }
    }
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

fn mode_pill(ui: &mut Ui, label: &str, active: bool, palette: &EditorPalette) -> bool {
    let fill = if active { palette.accent_soft } else { Color32::TRANSPARENT };
    let stroke = if active { Stroke::new(1.0, palette.accent_solid) } else { Stroke::NONE };
    let color = if active { palette.accent_text } else { palette.text_muted };
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(UiRadius::SM as u8))
            .min_size(Vec2::new(0.0, 22.0)),
    )
    .clicked()
}

fn format_pill(ui: &mut Ui, label: &str, palette: &EditorPalette) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(palette.text_normal))
            .fill(palette.control_fill)
            .stroke(Stroke::new(1.0, palette.control_border))
            .corner_radius(CornerRadius::same(UiRadius::SM as u8))
            .min_size(Vec2::new(24.0, 22.0)),
    )
    .clicked()
}

#[cfg(test)]
mod tests {
    use super::{MarkdownFormatAction, apply_format_to_selection};

    #[test]
    fn toggles_typora_inline_wraps_and_generates_blocks() {
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Bold, "hello"), "**hello**");
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Bold, "**hello**"), "hello");
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Italic, "word"), "*word*");
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Link, "Docs"), "[Docs](https://)");
        assert_eq!(apply_format_to_selection(MarkdownFormatAction::Heading(2), "# Title"), "## Title");
        assert!(apply_format_to_selection(MarkdownFormatAction::Table, "").contains("| :--- | :---: | ---: |"));
        assert!(apply_format_to_selection(MarkdownFormatAction::AlertNote, "").starts_with("> [!NOTE]"));
    }
}
