//! Antigravity (AGY)-aligned Markdown block & inline renderer with `syntect` code cards,
//! GitHub/AGY Alerts, proportional aligned GFM tables, interactive vector checkboxes,
//! and bounded-LRU local PNG image rendering.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use egui::text::LayoutJob;
use egui::{
    Align, Color32, ColorImage, CornerRadius, FontId, Frame, Galley, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, TextFormat, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use resvg::usvg;
use textcraft_engine::DocumentId;
use textcraft_syntax::LineHighlighter;
use tiny_skia::{Pixmap, Transform};
use web_time::Instant;

use crate::fonts::{font_atlas_epoch, md_bold_font, md_italic_font};
use crate::i18n::tr;
use crate::icons::{LucideIcon, paint_lucide_icon};
use crate::palette::EditorPalette;
use crate::storage::MarkdownStylePreset;
use crate::tooltip::{TooltipPlacement, show_codex_tooltip_placed};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

use super::parser::{
    AlertKind, BadgeItem, HtmlAlign, HtmlGridCell, InlineSpan, ListEntry, MdBlockKind, MdNode, TableAlign, beautify_math, parse_inlines,
};

const MAX_CACHED_IMAGES: usize = 24;
const MAX_IMAGE_BYTES: u64 = 12 * 1024 * 1024;

/// Interaction emitted while rendering Markdown blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderEvent {
    /// Toggle `- [ ]` ↔ `- [x]` on zero-based `line` in the source document.
    ToggleCheckbox { line: usize },
    /// Copy a fenced code block's text to the system clipboard.
    CopyCode { block_idx: usize, code: String },
    /// Open an external URL or relative local file path.
    OpenLink(String),
    /// User clicked a rendered block in Live WYSIWYG mode to edit its source lines.
    /// `rendered_char_idx` is the exact 2D character index from `Galley::cursor_from_pos` when available;
    /// `click_ratio_pct` (`0..=100`) is the horizontal fallback for non-galley blocks.
    ActivateBlock { start_line: usize, end_line: usize, rendered_char_idx: Option<usize>, click_ratio_pct: u8 },
}

enum ImageSlot {
    Loading,
    Ready(CachedTexture),
    Failed,
}

enum ImageLookup {
    Ready(egui::TextureId, [usize; 2]),
    Loading,
    Unavailable,
}

/// Non-blocking, bounded-LRU cache of decoded local Markdown images backed by a single lazy
/// background worker thread so disk I/O and image decoding never stall the UI thread.
#[derive(Default)]
pub struct MarkdownImageCache {
    slots: HashMap<PathBuf, ImageSlot>,
    worker_tx: Option<Sender<(PathBuf, egui::Context)>>,
    worker_rx: Option<Receiver<(PathBuf, Option<ColorImage>)>>,
    tick: u64,
}

struct CachedTexture {
    handle: TextureHandle,
    size: [usize; 2],
    last_used: u64,
}

impl MarkdownImageCache {
    /// Clears all GPU textures to reclaim memory when no Markdown documents remain open.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.worker_tx = None;
        self.worker_rx = None;
    }

    fn drain_ready(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.worker_rx.as_ref() else {
            return;
        };
        let mut completed = Vec::new();
        while let Ok(item) = rx.try_recv() {
            completed.push(item);
        }
        for (path, decoded) in completed {
            self.tick = self.tick.saturating_add(1);
            let now_tick = self.tick;
            if self.slots.len() >= MAX_CACHED_IMAGES && !self.slots.contains_key(&path) {
                self.evict_oldest();
            }
            let slot = match decoded {
                Some(img) => {
                    let size = img.size;
                    let handle = ctx.load_texture(format!("md_img:{}", path.display()), img, TextureOptions::LINEAR);
                    ImageSlot::Ready(CachedTexture { handle, size, last_used: now_tick })
                }
                None => ImageSlot::Failed,
            };
            self.slots.insert(path, slot);
        }
    }

    fn ensure_worker(&mut self) -> Option<&Sender<(PathBuf, egui::Context)>> {
        if self.worker_tx.is_none() {
            let (req_tx, req_rx) = mpsc::channel::<(PathBuf, egui::Context)>();
            let (resp_tx, resp_rx) = mpsc::channel::<(PathBuf, Option<ColorImage>)>();
            let spawn_ok = std::thread::Builder::new().name("textcraft-md-image".to_owned()).spawn(move || {
                while let Ok((path, repaint_ctx)) = req_rx.recv() {
                    let decoded = decode_image_file(&path);
                    if resp_tx.send((path, decoded)).is_err() {
                        break;
                    }
                    repaint_ctx.request_repaint();
                }
            });
            if spawn_ok.is_ok() {
                self.worker_tx = Some(req_tx);
                self.worker_rx = Some(resp_rx);
            }
        }
        self.worker_tx.as_ref()
    }

    fn resolve(&mut self, ctx: &egui::Context, base_dir: Option<&Path>, raw_src: &str) -> ImageLookup {
        self.drain_ready(ctx);
        let trimmed = raw_src.trim();
        if trimmed.is_empty() || trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return ImageLookup::Unavailable;
        }
        let Some(path) = resolve_local_image_path(base_dir, trimmed) else {
            return ImageLookup::Unavailable;
        };
        self.tick = self.tick.saturating_add(1);
        let now_tick = self.tick;

        if let Some(slot) = self.slots.get_mut(&path) {
            return match slot {
                ImageSlot::Ready(tex) => {
                    tex.last_used = now_tick;
                    ImageLookup::Ready(tex.handle.id(), tex.size)
                }
                ImageSlot::Loading => ImageLookup::Loading,
                ImageSlot::Failed => ImageLookup::Unavailable,
            };
        }

        if self.slots.len() >= MAX_CACHED_IMAGES {
            self.evict_oldest();
        }
        if let Some(tx) = self.ensure_worker()
            && tx.send((path.clone(), ctx.clone())).is_ok()
        {
            self.slots.insert(path, ImageSlot::Loading);
            return ImageLookup::Loading;
        }
        self.slots.insert(path, ImageSlot::Failed);
        ImageLookup::Unavailable
    }

    fn evict_oldest(&mut self) {
        let oldest_key = self
            .slots
            .iter()
            .filter_map(|(k, v)| match v {
                ImageSlot::Ready(t) => Some((k, t.last_used)),
                ImageSlot::Failed => Some((k, 0)),
                ImageSlot::Loading => None,
            })
            .min_by_key(|(_, ts)| *ts)
            .map(|(k, _)| k.clone());
        if let Some(key) = oldest_key {
            let _ = self.slots.remove(&key);
        }
    }
}

fn resolve_local_image_path(base_dir: Option<&Path>, raw_src: &str) -> Option<PathBuf> {
    let candidate = Path::new(raw_src);
    if candidate.is_absolute() {
        return candidate.is_file().then(|| candidate.to_path_buf());
    }
    if let Some(dir) = base_dir {
        let joined = dir.join(candidate);
        if joined.is_file() {
            return Some(joined);
        }
    }
    if candidate.is_file() {
        return Some(candidate.to_path_buf());
    }
    None
}

fn decode_image_file(path: &Path) -> Option<ColorImage> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext == "svg" {
        return decode_svg_file(path);
    }
    let reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let dyn_img = reader.decode().ok()?;
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let size = [usize::try_from(w).ok()?, usize::try_from(h).ok()?];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

fn decode_svg_file(path: &Path) -> Option<ColorImage> {
    let bytes = std::fs::read(path).ok()?;
    let tree = usvg::Tree::from_data(&bytes, &usvg::Options::default()).ok()?;
    let raw_size = tree.size();
    let src_w = raw_size.width().max(1.0);
    let src_h = raw_size.height().max(1.0);
    let max_dim = 1440.0_f32;
    let scale = if src_w.max(src_h) > max_dim { max_dim / src_w.max(src_h) } else { 1.0 };
    let out_w = (src_w * scale).round().clamp(1.0, max_dim) as u32;
    let out_h = (src_h * scale).round().clamp(1.0, max_dim) as u32;
    let mut pixmap = Pixmap::new(out_w, out_h)?;
    resvg::render(&tree, Transform::from_scale(scale, scale), &mut pixmap.as_mut());

    // Convert premultiplied tiny-skia RGBA to straight RGBA expected by egui::ColorImage.
    let mut rgba = Vec::with_capacity(pixmap.data().len());
    for &[r, g, b, a] in pixmap.data().as_chunks::<4>().0 {
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(&[r, g, b, 255]);
        } else {
            let af = f32::from(a) / 255.0;
            let ur = (f32::from(r) / af).round().clamp(0.0, 255.0) as u8;
            let ug = (f32::from(g) / af).round().clamp(0.0, 255.0) as u8;
            let ub = (f32::from(b) / af).round().clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[ur, ug, ub, a]);
        }
    }
    Some(ColorImage::from_rgba_unmultiplied([usize::try_from(out_w).ok()?, usize::try_from(out_h).ok()?], &rgba))
}

/// Invalidator key for [`MarkdownRenderCache`] ensuring exact visual fidelity across
/// document edits, theme/accent switches, font atlas updates, DPI changes, and resize.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderCacheKey {
    pub doc_id: DocumentId,
    pub revision: u64,
    pub style: MarkdownStylePreset,
    pub font_size_q: u16,
    pub content_w_q: u16,
    pub palette_sig: u64,
    pub font_epoch: u64,
    pub ppp_bits: u32,
}

impl RenderCacheKey {
    /// Constructs a compact cache key for the current Markdown frame.
    #[must_use]
    pub fn for_frame(
        ctx: &egui::Context,
        doc_id: DocumentId,
        revision: u64,
        style: MarkdownStylePreset,
        base_font_size: f32,
        content_w: f32,
        palette: &EditorPalette,
    ) -> Self {
        Self {
            doc_id,
            revision,
            style,
            font_size_q: (base_font_size * 4.0).round().clamp(0.0, f32::from(u16::MAX)) as u16,
            content_w_q: content_w.round().clamp(0.0, f32::from(u16::MAX)) as u16,
            palette_sig: palette_signature(palette),
            font_epoch: font_atlas_epoch(ctx),
            ppp_bits: ctx.pixels_per_point().to_bits(),
        }
    }
}

fn palette_signature(p: &EditorPalette) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    let mix = |acc: &mut u64, c: Color32| {
        let [r, g, b, a] = c.to_array();
        let v = u64::from(u32::from_le_bytes([r, g, b, a]));
        *acc ^= v;
        *acc = acc.wrapping_mul(0x0100_0000_01b3);
    };
    mix(&mut h, p.editor_bg);
    mix(&mut h, p.text_normal);
    mix(&mut h, p.text_muted);
    mix(&mut h, p.accent_solid);
    mix(&mut h, p.accent_text);
    mix(&mut h, p.gutter_bg);
    h ^ u64::from(p.is_dark)
}

#[derive(Clone, Debug)]
struct LinkRange {
    start_char: usize,
    end_char: usize,
    url: String,
}

type InlineCacheKey = (usize, u32, bool, u8);
type CachedInlineEntry = (Arc<Galley>, Vec<LinkRange>);

/// Clice-inspired unified derived render cache for Markdown preview & Live WYSIWYG.
///
/// Caches `syntect`-highlighted code block [`Galley`]s, pre-shaped inline text [`Galley`]s with
/// extracted link lists (eliminating duplicate `parse_inlines` per frame), and measured block
/// heights enabling O(visible) viewport culling.
#[derive(Default)]
pub struct MarkdownRenderCache {
    key: Option<RenderCacheKey>,
    code_galleys: HashMap<(usize, bool), Arc<Galley>>,
    inline_galleys: HashMap<InlineCacheKey, CachedInlineEntry>,
    block_heights: Vec<f32>,
}

impl MarkdownRenderCache {
    /// Synchronizes cache validity with `key` and `node_count`, clearing derived artifacts only on change.
    pub fn sync(&mut self, key: RenderCacheKey, node_count: usize) {
        if self.key != Some(key) {
            self.code_galleys.clear();
            self.inline_galleys.clear();
            self.block_heights.clear();
            self.block_heights.resize(node_count, 0.0);
            self.key = Some(key);
        } else if self.block_heights.len() != node_count {
            self.block_heights.resize(node_count, 0.0);
        }
    }

    /// Invalidates cached galleys and measured height for a single modified block (`block_idx`)
    /// while preserving all other blocks' cached galleys and heights (Live WYSIWYG fast path).
    pub fn invalidate_block(&mut self, block_idx: usize, new_revision: u64) {
        self.code_galleys.retain(|&(b, _), _| b != block_idx);
        self.inline_galleys.retain(|&(b, _, _, _), _| b != block_idx);
        if let Some(h) = self.block_heights.get_mut(block_idx) {
            *h = 0.0;
        }
        if let Some(k) = self.key.as_mut() {
            k.revision = new_revision;
        }
    }

    /// Clears all derived render caches to reclaim memory when no Markdown documents remain open.
    pub fn clear(&mut self) {
        self.key = None;
        self.code_galleys.clear();
        self.inline_galleys.clear();
        self.block_heights.clear();
    }

    /// Returns the last measured vertical height (`> 0.0`) for top-level block `idx`, if known.
    #[must_use]
    pub fn block_height(&self, idx: usize) -> Option<f32> {
        self.block_heights.get(idx).copied().filter(|&h| h > 0.0)
    }

    /// Records the measured vertical height for top-level block `idx`.
    pub fn set_block_height(&mut self, idx: usize, height: f32) {
        if idx >= self.block_heights.len() {
            self.block_heights.resize(idx + 1, 0.0);
        }
        self.block_heights[idx] = height.max(0.0);
    }

    fn get_or_build_code(&mut self, ui: &Ui, block_idx: usize, lang: &str, code: &str, spec: &CodeGalleySpec<'_>) -> Arc<Galley> {
        if let Some(existing) = self.code_galleys.get(&(block_idx, spec.dimmed)) {
            return Arc::clone(existing);
        }
        let job = build_highlighted_code_job(lang, code, spec.max_w, spec.font_sz, spec.palette, spec.dimmed);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        self.code_galleys.insert((block_idx, spec.dimmed), Arc::clone(&galley));
        galley
    }

    fn get_or_build_inline(
        &mut self,
        ui: &Ui,
        cache_key: InlineCacheKey,
        text: &str,
        spec: &InlineJobSpec,
        palette: &EditorPalette,
    ) -> CachedInlineEntry {
        if let Some((galley, links)) = self.inline_galleys.get(&cache_key) {
            return (Arc::clone(galley), links.clone());
        }
        let spans = parse_inlines(text);
        let mut job = LayoutJob::default();
        job.wrap.max_width = spec.max_width.max(60.0);
        job.halign = match spec.align {
            HtmlAlign::Left => Align::LEFT,
            HtmlAlign::Center => Align::Center,
            HtmlAlign::Right => Align::RIGHT,
        };
        let links = append_inline_spans(&mut job, ui.ctx(), &spans, spec, palette);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        self.inline_galleys.insert(cache_key, (Arc::clone(&galley), links.clone()));
        (galley, links)
    }
}

/// Shared context passed into block rendering calls.
pub struct BlockRenderCtx<'a> {
    pub palette: &'a EditorPalette,
    pub content_w: f32,
    /// Base document font size in points (`10.0..=48.0`, default `14.0`) for zoom-synced typography.
    pub base_font_size: f32,
    /// Active Markdown visual style preset (`GitHub`, `Antigravity`, `MinimalProse`).
    pub style: MarkdownStylePreset,
    /// Inherited horizontal alignment from surrounding `<div align="...">` / `<center>` containers.
    pub text_align: HtmlAlign,
    pub base_dir: Option<&'a Path>,
    pub images: &'a mut MarkdownImageCache,
    pub cache: &'a mut MarkdownRenderCache,
    pub copied_block: Option<(usize, Instant)>,
    pub click_to_edit: bool,
    pub dimmed: bool,
    /// Exact visual character index captured from `Galley::cursor_from_pos` on a Live WYSIWYG click.
    pub clicked_char_idx: Option<usize>,
}

/// Renders a single [`MdNode`] using the active [`MarkdownStylePreset`] and collects interactive [`RenderEvent`]s.
pub fn render_md_node(ui: &mut Ui, block_idx: usize, node: &MdNode, rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    if matches!(node.kind, MdBlockKind::HtmlComment) {
        return;
    }
    rctx.clicked_char_idx = None;
    let start_pos = ui.cursor().min;
    match &node.kind {
        MdBlockKind::Frontmatter(fields) => render_frontmatter(ui, fields, rctx),
        MdBlockKind::Heading { level, text } => render_heading(ui, block_idx, *level, text, rctx, events),
        MdBlockKind::Paragraph(text) => render_paragraph(ui, block_idx, text, rctx, events),
        MdBlockKind::Image { alt, src, width, height, link } => {
            let spec = ImageSpec { alt, src, width_hint: *width, height_hint: *height, link: link.as_deref() };
            render_image(ui, &spec, rctx, events);
        }
        MdBlockKind::BadgeRow(badges) => render_badge_row(ui, badges, rctx, events),
        MdBlockKind::CodeBlock { lang, code } => {
            if lang.eq_ignore_ascii_case("mermaid")
                && let Some(diagram) = super::mermaid::parse_mermaid_flowchart(code)
            {
                let edit_clicked = super::mermaid::show_mermaid_card(ui, &diagram, rctx.content_w, rctx.palette);
                ui.add_space(10.0);
                if edit_clicked && rctx.click_to_edit {
                    events.push(RenderEvent::ActivateBlock {
                        start_line: node.start_line,
                        end_line: node.end_line,
                        rendered_char_idx: None,
                        click_ratio_pct: 0,
                    });
                }
            } else {
                render_code_block(ui, block_idx, lang, code, rctx, events);
            }
        }
        MdBlockKind::MathBlock(formula) => render_math_block(ui, formula, rctx),
        MdBlockKind::Quote(lines) => render_quote(ui, block_idx, lines, rctx, events),
        MdBlockKind::Alert { kind, lines } => render_alert(ui, block_idx, *kind, lines, rctx, events),
        MdBlockKind::List(entries) => render_list(ui, block_idx, entries, rctx, events),
        MdBlockKind::Table { headers, alignments, rows } => render_table(ui, headers, alignments, rows, rctx),
        MdBlockKind::HtmlGrid(rows) => render_html_grid(ui, block_idx, rows, rctx, events),
        MdBlockKind::Details { summary, default_open, children } => {
            let spec = DetailsSpec { block_idx, start_line: node.start_line, summary, default_open: *default_open, children };
            render_details(ui, &spec, rctx, events);
        }
        MdBlockKind::Aligned { align, children } => render_aligned(ui, block_idx, *align, children, rctx, events),
        MdBlockKind::HtmlComment => {}
        MdBlockKind::Rule => render_rule(ui, rctx),
    }
    let end_y = ui.cursor().min.y;
    if rctx.click_to_edit && end_y > start_pos.y {
        let hit_rect = Rect::from_min_max(start_pos, Pos2::new(start_pos.x + rctx.content_w, end_y));
        let resp = ui.interact(hit_rect, ui.make_persistent_id(("md_live_blk", block_idx, node.start_line)), Sense::click());
        if resp.hovered() && !ui.ctx().input(|i| i.modifiers.command) {
            // Typora-grade calm paper: show I-beam cursor only — zero jarring hover boxes or left bars.
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if resp.clicked() && events.is_empty() {
            let click_ratio_pct = ui
                .ctx()
                .pointer_interact_pos()
                .map_or(100, |p| (((p.x - hit_rect.min.x) / hit_rect.width().max(1.0)).clamp(0.0, 1.0) * 100.0).round() as u8);
            events.push(RenderEvent::ActivateBlock {
                start_line: node.start_line,
                end_line: node.end_line,
                rendered_char_idx: rctx.clicked_char_idx.take(),
                click_ratio_pct,
            });
        }
    }
}

fn ink(color: Color32, dimmed: bool) -> Color32 {
    if dimmed { Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), ((u16::from(color.a()) * 145) / 255) as u8) } else { color }
}

fn render_frontmatter(ui: &mut Ui, fields: &[(String, String)], rctx: &BlockRenderCtx<'_>) {
    let p = rctx.palette;
    let frame = Frame::NONE
        .fill(p.gutter_bg)
        .stroke(Stroke::new(1.0, p.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(12, 8));
    frame.show(ui, |ui| {
        ui.set_min_width((rctx.content_w - 26.0).max(120.0));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 4.0);
            for (k, v) in fields {
                ui.label(RichText::new(format!("{k}:")).font(md_bold_font(ui.ctx(), 11.5)).color(ink(p.text_muted, rctx.dimmed)));
                ui.label(RichText::new(v).size(11.5).color(ink(p.text_normal, rctx.dimmed)));
            }
        });
    });
    ui.add_space(12.0);
}

fn render_heading(ui: &mut Ui, block_idx: usize, level: u8, text: &str, rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let scale = (rctx.base_font_size / 14.0).clamp(0.7, 3.5);
    let size = match (rctx.style, level) {
        (MarkdownStylePreset::GitHub, 1) => 28.0 * scale,
        (MarkdownStylePreset::GitHub, 2) => 21.0 * scale,
        (MarkdownStylePreset::GitHub, 3) => 17.5 * scale,
        (MarkdownStylePreset::Antigravity, 1) => 24.0 * scale,
        (MarkdownStylePreset::Antigravity, 2) => 19.0 * scale,
        (MarkdownStylePreset::Antigravity, 3) => 15.5 * scale,
        (MarkdownStylePreset::Antigravity, 4) => 14.5 * scale,
        (_, 1) => 25.0 * scale,
        (_, 2) => 19.5 * scale,
        (_, 3) => 16.5 * scale,
        (_, 4) => 14.8 * scale,
        _ => 13.8 * scale,
    };
    let top_space = match (rctx.style, level) {
        (MarkdownStylePreset::Antigravity, 1 | 2) => 18.0,
        (MarkdownStylePreset::Antigravity, 3) => 14.0,
        (MarkdownStylePreset::MinimalProse, 1) => 18.0,
        (MarkdownStylePreset::MinimalProse, 2) => 16.0,
        (_, 1) => 14.0,
        (_, 2) => 16.0,
        _ => 10.0,
    };
    ui.add_space(top_space);
    let bold_heading = rctx.style != MarkdownStylePreset::Antigravity || level <= 2;
    let base_color = ink(rctx.palette.text_normal, rctx.dimmed);
    let spec = InlineJobSpec::new(size, bold_heading, base_color, rctx.content_w, rctx.dimmed, rctx.style, rctx.text_align);
    let (galley, links) = rctx.cache.get_or_build_inline(ui, (block_idx, 0, rctx.dimmed, rctx.text_align as u8), text, &spec, rctx.palette);
    render_inline_label(ui, galley, &links, rctx, events);
    if level <= 2 && rctx.style == MarkdownStylePreset::GitHub {
        ui.add_space(5.0);
        let r = ui.available_rect_before_wrap();
        ui.painter()
            .line_segment([Pos2::new(r.min.x, r.min.y), Pos2::new(r.min.x + rctx.content_w, r.min.y)], Stroke::new(1.0, rctx.palette.gutter_divider));
        ui.add_space(9.0);
    } else if level <= 2 {
        ui.add_space(8.0);
    } else {
        ui.add_space(6.0);
    }
}

fn render_paragraph(ui: &mut Ui, block_idx: usize, text: &str, rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let base_color = ink(rctx.palette.text_normal, rctx.dimmed);
    let spec = InlineJobSpec::new(rctx.base_font_size.max(10.0), false, base_color, rctx.content_w, rctx.dimmed, rctx.style, rctx.text_align);
    let (galley, links) = rctx.cache.get_or_build_inline(ui, (block_idx, 0, rctx.dimmed, rctx.text_align as u8), text, &spec, rctx.palette);
    render_inline_label(ui, galley, &links, rctx, events);
    ui.add_space(if rctx.style == MarkdownStylePreset::MinimalProse { 13.0 } else { 10.0 });
}

fn render_inline_label(ui: &mut Ui, galley: Arc<Galley>, links: &[LinkRange], rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let alloc_w = match rctx.text_align {
        HtmlAlign::Left => galley.size().x,
        HtmlAlign::Center | HtmlAlign::Right => rctx.content_w.max(galley.size().x),
    };
    let ctrl_held = ui.ctx().input(|i| i.modifiers.command);
    let clickable = !links.is_empty() && (!rctx.click_to_edit || ctrl_held);
    let sense = if clickable { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(alloc_w, galley.size().y), sense);
    let galley_origin = match rctx.text_align {
        HtmlAlign::Left => Pos2::new(rect.min.x - galley.rect.min.x, rect.min.y - galley.rect.min.y),
        HtmlAlign::Center => Pos2::new(rect.center().x - galley.rect.center().x, rect.min.y - galley.rect.min.y),
        HtmlAlign::Right => Pos2::new(rect.max.x - galley.rect.max.x, rect.min.y - galley.rect.min.y),
    };
    ui.painter().galley(galley_origin, Arc::clone(&galley), rctx.palette.text_normal);

    if clickable
        && (resp.hovered() || resp.clicked())
        && let Some(ptr) = ui.ctx().pointer_latest_pos().or_else(|| ui.ctx().pointer_interact_pos())
        && let Some(url) = hovered_link_at(&galley, galley_origin, links, ptr)
    {
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            show_codex_tooltip_placed(ui, &resp, url, None, TooltipPlacement::Above, rctx.palette);
        }
        if resp.clicked() {
            events.push(RenderEvent::OpenLink(url.to_owned()));
        }
    } else if rctx.click_to_edit
        && rctx.clicked_char_idx.is_none()
        && ui.ctx().input(|i| i.pointer.primary_clicked())
        && let Some(ptr) = ui.ctx().pointer_interact_pos()
        && rect.expand2(Vec2::new(16.0, 4.0)).contains(ptr)
    {
        let idx = galley.cursor_from_pos(ptr - galley_origin).index.0;
        rctx.clicked_char_idx = Some(idx);
    }
}

fn hovered_link_at<'a>(galley: &Galley, galley_origin: Pos2, links: &'a [LinkRange], ptr: Pos2) -> Option<&'a str> {
    let local = ptr - galley_origin;
    let in_row = galley.rows.iter().any(|row| row.rect().expand2(Vec2::new(2.0, 2.0)).contains(local.to_pos2()));
    if !in_row {
        return None;
    }
    let idx = galley.cursor_from_pos(local).index.0;
    links.iter().find(|lr| idx >= lr.start_char && idx < lr.end_char).map(|lr| lr.url.as_str())
}

struct ImageSpec<'a> {
    alt: &'a str,
    src: &'a str,
    width_hint: Option<u32>,
    height_hint: Option<u32>,
    link: Option<&'a str>,
}

fn render_image(ui: &mut Ui, spec: &ImageSpec<'_>, rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let max_w = rctx.content_w.max(32.0);
    match rctx.images.resolve(ui.ctx(), rctx.base_dir, spec.src) {
        ImageLookup::Ready(tex_id, [w, h]) => {
            let nat_w = w.max(1) as f32;
            let nat_h = h.max(1) as f32;
            let (disp_w, disp_h) = match (spec.width_hint, spec.height_hint) {
                (Some(wh), Some(hh)) => {
                    let target_w = (wh as f32).min(max_w);
                    let ratio = target_w / (wh.max(1) as f32);
                    (target_w, (hh as f32) * ratio)
                }
                (Some(wh), None) => {
                    let target_w = (wh as f32).min(max_w);
                    (target_w, target_w * (nat_h / nat_w))
                }
                (None, Some(hh)) => {
                    let target_h = (hh as f32).min(560.0);
                    let target_w = (target_h * (nat_w / nat_h)).min(max_w);
                    (target_w, target_h)
                }
                (None, None) => {
                    let scale = (max_w / nat_w).min(1.0);
                    (nat_w * scale, nat_h * scale)
                }
            };
            let disp = Vec2::new(disp_w.round().max(16.0), disp_h.round().max(16.0));
            let row_w = if rctx.text_align == HtmlAlign::Left { disp.x } else { max_w.max(disp.x) };
            let (row_rect, _) = ui.allocate_exact_size(Vec2::new(row_w, disp.y), Sense::hover());
            let img_x = match rctx.text_align {
                HtmlAlign::Left => row_rect.min.x,
                HtmlAlign::Center => (row_rect.center().x - disp.x * 0.5).round(),
                HtmlAlign::Right => (row_rect.max.x - disp.x).round(),
            };
            let img_rect = Rect::from_min_size(Pos2::new(img_x, row_rect.min.y), disp);
            ui.painter().image(tex_id, img_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            if let Some(url) = spec.link {
                let resp = ui.interact(img_rect, ui.make_persistent_id(("md_img_link", spec.src, img_rect.min.y as i32)), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    show_codex_tooltip_placed(ui, &resp, url, None, TooltipPlacement::Above, p);
                }
                if resp.clicked() {
                    events.push(RenderEvent::OpenLink(url.to_owned()));
                }
            }
            ui.add_space(10.0);
        }
        ImageLookup::Loading => {
            let disp_w = spec.width_hint.map_or(max_w.min(280.0), |wh| (wh as f32).min(max_w)).max(64.0);
            let disp_h = spec.height_hint.map_or(96.0, |hh| (hh as f32).min(360.0)).max(40.0);
            let row_w = if rctx.text_align == HtmlAlign::Left { disp_w } else { max_w.max(disp_w) };
            let (row_rect, _) = ui.allocate_exact_size(Vec2::new(row_w, disp_h), Sense::hover());
            let box_x = match rctx.text_align {
                HtmlAlign::Left => row_rect.min.x,
                HtmlAlign::Center => (row_rect.center().x - disp_w * 0.5).round(),
                HtmlAlign::Right => (row_rect.max.x - disp_w).round(),
            };
            let rect = Rect::from_min_size(Pos2::new(box_x, row_rect.min.y), Vec2::new(disp_w, disp_h));
            paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, p.gutter_bg, Stroke::new(1.0, p.card_border));
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, tr("Loading…"), FontId::proportional(11.5), ink(p.text_muted, rctx.dimmed));
            ui.add_space(10.0);
        }
        ImageLookup::Unavailable => {
            let frame = Frame::NONE
                .fill(p.gutter_bg)
                .stroke(Stroke::new(1.0, p.card_border))
                .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
                .inner_margin(Margin::symmetric(10, 6));
            let resp = frame
                .show(ui, |ui| {
                    let label = if spec.alt.is_empty() { format!("Image: {}", spec.src) } else { spec.alt.to_owned() };
                    let color = if spec.link.is_some() { markdown_link_color(rctx.style, p) } else { p.text_muted };
                    ui.label(RichText::new(label).size(12.0).color(ink(color, rctx.dimmed)))
                })
                .inner;
            if let Some(url) = spec.link
                && resp.interact(Sense::click()).clicked()
            {
                events.push(RenderEvent::OpenLink(url.to_owned()));
            }
            ui.add_space(8.0);
        }
    }
}

struct MeasuredBadge<'a> {
    badge: &'a BadgeItem,
    label_galley: Option<Arc<Galley>>,
    msg_galley: Arc<Galley>,
    label_w: f32,
    msg_w: f32,
    total_w: f32,
}

fn render_badge_row(ui: &mut Ui, badges: &[BadgeItem], rctx: &BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    if badges.is_empty() {
        return;
    }
    let badge_h = 20.0_f32;
    let pad_x = 6.5_f32;
    let gap_x = 5.0_f32;
    let gap_y = 5.0_f32;
    let font = UiType::proportional(11.0);
    let text_col = ink(Color32::WHITE, rctx.dimmed);

    let measured: Vec<MeasuredBadge<'_>> = badges
        .iter()
        .map(|badge| {
            let label_galley = (!badge.label.is_empty()).then(|| ui.fonts_mut(|f| f.layout_no_wrap(badge.label.clone(), font.clone(), text_col)));
            let msg_galley = ui.fonts_mut(|f| f.layout_no_wrap(badge.message.clone(), font.clone(), text_col));
            let label_w = label_galley.as_ref().map_or(0.0, |g| (g.size().x + pad_x * 2.0).ceil());
            let msg_w = (msg_galley.size().x + pad_x * 2.0).ceil();
            MeasuredBadge { badge, label_galley, msg_galley, label_w, msg_w, total_w: label_w + msg_w }
        })
        .collect();

    let max_w = rctx.content_w.max(120.0);
    let mut rows: Vec<(Vec<usize>, f32)> = Vec::new();
    let mut cur_row: Vec<usize> = Vec::new();
    let mut cur_w = 0.0_f32;
    for (idx, item) in measured.iter().enumerate() {
        let extra = if cur_row.is_empty() { item.total_w } else { gap_x + item.total_w };
        if !cur_row.is_empty() && cur_w + extra > max_w {
            rows.push((std::mem::take(&mut cur_row), cur_w));
            cur_w = item.total_w;
            cur_row.push(idx);
        } else {
            cur_w += extra;
            cur_row.push(idx);
        }
    }
    if !cur_row.is_empty() {
        rows.push((cur_row, cur_w));
    }

    for (r_idx, (indices, row_w)) in rows.iter().enumerate() {
        let (slot_rect, _) = ui.allocate_exact_size(Vec2::new(max_w, badge_h), Sense::hover());
        let mut x = match rctx.text_align {
            HtmlAlign::Left => slot_rect.min.x,
            HtmlAlign::Center => (slot_rect.center().x - row_w * 0.5).round(),
            HtmlAlign::Right => (slot_rect.max.x - row_w).round(),
        };
        for &idx in indices {
            let item = &measured[idx];
            let full_rect = Rect::from_min_size(Pos2::new(x, slot_rect.min.y), Vec2::new(item.total_w, badge_h));
            let radius = if item.badge.flat_square { 0u8 } else { 3u8 };
            let [lr, lg, lb] = item.badge.label_color;
            let [cr, cg, cb] = item.badge.color;
            let left_col = ink(Color32::from_rgb(lr, lg, lb), rctx.dimmed);
            let right_col = ink(Color32::from_rgb(cr, cg, cb), rctx.dimmed);

            if let Some(lg_galley) = &item.label_galley {
                let left_rect = Rect::from_min_size(full_rect.min, Vec2::new(item.label_w, badge_h));
                let right_rect = Rect::from_min_size(Pos2::new(left_rect.max.x, full_rect.min.y), Vec2::new(item.msg_w, badge_h));
                ui.painter().rect_filled(left_rect, CornerRadius { nw: radius, sw: radius, ne: 0, se: 0 }, left_col);
                ui.painter().rect_filled(right_rect, CornerRadius { nw: 0, sw: 0, ne: radius, se: radius }, right_col);
                let lp = Pos2::new(left_rect.center().x - lg_galley.size().x * 0.5, left_rect.center().y - lg_galley.size().y * 0.5);
                ui.painter().galley(lp, Arc::clone(lg_galley), text_col);
                let mp = Pos2::new(right_rect.center().x - item.msg_galley.size().x * 0.5, right_rect.center().y - item.msg_galley.size().y * 0.5);
                ui.painter().galley(mp, Arc::clone(&item.msg_galley), text_col);
            } else {
                ui.painter().rect_filled(full_rect, CornerRadius::same(radius), right_col);
                let mp = Pos2::new(full_rect.center().x - item.msg_galley.size().x * 0.5, full_rect.center().y - item.msg_galley.size().y * 0.5);
                ui.painter().galley(mp, Arc::clone(&item.msg_galley), text_col);
            }

            if let Some(url) = item.badge.link_url.as_deref()
                && !rctx.click_to_edit
            {
                let resp = ui.interact(full_rect, ui.make_persistent_id(("md_badge", idx, url)), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    ui.painter().rect_filled(full_rect, CornerRadius::same(radius), Color32::from_white_alpha(26));
                    show_codex_tooltip_placed(ui, &resp, url, None, TooltipPlacement::Above, rctx.palette);
                }
                if resp.clicked() {
                    events.push(RenderEvent::OpenLink(url.to_owned()));
                }
            }
            x += item.total_w + gap_x;
        }
        if r_idx + 1 < rows.len() {
            ui.add_space(gap_y);
        }
    }
    ui.add_space(10.0);
}

fn render_html_grid(ui: &mut Ui, block_idx: usize, rows: &[Vec<HtmlGridCell>], rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    if rows.is_empty() {
        return;
    }
    let p = rctx.palette;
    let table_w = rctx.content_w.max(200.0);
    let cell_pad = 12.0_f32;
    let old_w = rctx.content_w;
    let old_align = rctx.text_align;
    let old_click = rctx.click_to_edit;
    rctx.text_align = HtmlAlign::Left;
    rctx.click_to_edit = false;

    let outer = Frame::NONE
        .fill(if rctx.style == MarkdownStylePreset::GitHub { p.card_bg } else { p.editor_bg })
        .stroke(Stroke::new(1.0, p.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::ZERO);
    outer.show(ui, |ui| {
        ui.set_min_width(table_w);
        ui.set_max_width(table_w);
        for (r_idx, row) in rows.iter().enumerate() {
            if r_idx > 0 {
                let line_r = ui.available_rect_before_wrap();
                ui.painter().line_segment(
                    [Pos2::new(line_r.min.x, line_r.min.y), Pos2::new(line_r.min.x + table_w, line_r.min.y)],
                    Stroke::new(1.0, p.card_divider),
                );
            }
            let widths = compute_html_grid_widths(row, table_w);
            let row_resp = ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (c_idx, (cell, &col_w)) in row.iter().zip(widths.iter()).enumerate() {
                    let inner_w = (col_w - cell_pad * 2.0).max(60.0);
                    rctx.content_w = inner_w;
                    ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Min), |ui| {
                        Frame::NONE.inner_margin(Margin::same(cell_pad as i8)).show(ui, |ui| {
                            ui.set_min_width(inner_w);
                            ui.set_max_width(inner_w);
                            for (n_idx, child) in cell.children.iter().enumerate() {
                                let sub_id = block_idx.wrapping_mul(1009).wrapping_add(r_idx * 97).wrapping_add(c_idx * 17).wrapping_add(n_idx + 1);
                                render_md_node(ui, sub_id, child, rctx, events);
                            }
                        });
                    });
                }
            });
            let row_rect = row_resp.response.rect;
            let mut sep_x = row_rect.min.x;
            for &col_w in widths.iter().take(widths.len().saturating_sub(1)) {
                sep_x += col_w;
                ui.painter().line_segment([Pos2::new(sep_x, row_rect.min.y), Pos2::new(sep_x, row_rect.max.y)], Stroke::new(1.0, p.card_divider));
            }
        }
    });

    rctx.content_w = old_w;
    rctx.text_align = old_align;
    rctx.click_to_edit = old_click;
    ui.add_space(14.0);
}

fn compute_html_grid_widths(row: &[HtmlGridCell], total_w: f32) -> Vec<f32> {
    if row.is_empty() {
        return Vec::new();
    }
    let weights: Vec<f32> = row.iter().map(|c| c.width_pct.map_or_else(|| f32::from(c.colspan.max(1)), f32::from)).collect();
    let sum: f32 = weights.iter().sum::<f32>().max(1.0);
    weights.into_iter().map(|w| (w / sum) * total_w).collect()
}

struct DetailsSpec<'a> {
    block_idx: usize,
    start_line: usize,
    summary: &'a str,
    default_open: bool,
    children: &'a [MdNode],
}

fn render_details(ui: &mut Ui, spec: &DetailsSpec<'_>, rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let state_id = ui.make_persistent_id(("md_html_details_open", spec.block_idx, spec.start_line));
    let mut is_open = ui.ctx().data(|d| d.get_temp::<bool>(state_id)).unwrap_or(spec.default_open);
    let box_w = rctx.content_w.max(160.0);

    if rctx.style != MarkdownStylePreset::GitHub {
        let hdr_resp = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (tri_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                paint_disclosure_triangle(ui.painter(), tri_rect.center(), is_open, ink(p.text_normal, rctx.dimmed));
                ui.label(RichText::new(spec.summary).size(rctx.base_font_size.max(11.0)).color(ink(p.text_normal, rctx.dimmed)));
            })
            .response
            .interact(Sense::click());
        if hdr_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if hdr_resp.clicked() {
            is_open = !is_open;
            ui.ctx().data_mut(|d| d.insert_temp(state_id, is_open));
        }
        if is_open && !spec.children.is_empty() {
            ui.add_space(6.0);
            render_details_children(ui, spec, box_w, rctx, events);
        }
        ui.add_space(6.0);
        return;
    }

    let frame = Frame::NONE
        .fill(p.gutter_bg)
        .stroke(Stroke::new(1.0, p.card_border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8));
    frame.show(ui, |ui| {
        ui.set_min_width((box_w - 24.0).max(120.0));
        ui.set_max_width((box_w - 24.0).max(120.0));
        let hdr_resp = ui
            .horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                let icon = if is_open { LucideIcon::ChevronDown } else { LucideIcon::ChevronRight };
                paint_lucide_icon(ui.ctx(), ui.painter(), icon_rect.center(), 14.0, icon, ink(p.text_muted, rctx.dimmed));
                ui.label(
                    RichText::new(spec.summary).font(md_bold_font(ui.ctx(), rctx.base_font_size.max(11.0))).color(ink(p.text_normal, rctx.dimmed)),
                );
            })
            .response
            .interact(Sense::click());
        if hdr_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if hdr_resp.clicked() {
            is_open = !is_open;
            ui.ctx().data_mut(|d| d.insert_temp(state_id, is_open));
        }
        if is_open && !spec.children.is_empty() {
            ui.add_space(6.0);
            render_details_children(ui, spec, (box_w - 30.0).max(120.0), rctx, events);
        }
    });
    ui.add_space(10.0);
}

fn render_details_children(ui: &mut Ui, spec: &DetailsSpec<'_>, inner_w: f32, rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let old_w = rctx.content_w;
    let old_click = rctx.click_to_edit;
    rctx.content_w = inner_w;
    rctx.click_to_edit = false;
    for (c_idx, child) in spec.children.iter().enumerate() {
        render_md_node(ui, spec.block_idx * 100 + c_idx + 1, child, rctx, events);
    }
    rctx.content_w = old_w;
    rctx.click_to_edit = old_click;
}

fn paint_disclosure_triangle(painter: &egui::Painter, center: Pos2, open: bool, color: Color32) {
    let pts = if open {
        vec![Pos2::new(center.x - 4.0, center.y - 2.2), Pos2::new(center.x + 4.0, center.y - 2.2), Pos2::new(center.x, center.y + 3.2)]
    } else {
        vec![Pos2::new(center.x - 2.2, center.y - 4.0), Pos2::new(center.x + 3.2, center.y), Pos2::new(center.x - 2.2, center.y + 4.0)]
    };
    painter.add(egui::epaint::PathShape::convex_polygon(pts, color, Stroke::NONE));
}

fn render_aligned(
    ui: &mut Ui,
    block_idx: usize,
    align: HtmlAlign,
    children: &[MdNode],
    rctx: &mut BlockRenderCtx<'_>,
    events: &mut Vec<RenderEvent>,
) {
    let old_click = rctx.click_to_edit;
    let old_align = rctx.text_align;
    rctx.click_to_edit = false;
    rctx.text_align = align;
    for (c_idx, child) in children.iter().enumerate() {
        render_md_node(ui, block_idx.wrapping_mul(131).wrapping_add(c_idx + 1), child, rctx, events);
    }
    rctx.text_align = old_align;
    rctx.click_to_edit = old_click;
}

struct CodeGalleySpec<'a> {
    max_w: f32,
    font_sz: f32,
    palette: &'a EditorPalette,
    dimmed: bool,
}

fn render_code_block(ui: &mut Ui, block_idx: usize, lang: &str, code: &str, rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let box_w = rctx.content_w.max(140.0);
    let is_github = rctx.style == MarkdownStylePreset::GitHub;
    let recently_copied = rctx.copied_block.is_some_and(|(idx, at)| idx == block_idx && at.elapsed().as_secs() < 2);
    let code_spec =
        CodeGalleySpec { max_w: (box_w - 28.0).max(100.0), font_sz: (rctx.base_font_size - 1.5).max(10.5), palette: p, dimmed: rctx.dimmed };
    let code_galley = rctx.cache.get_or_build_code(ui, block_idx, lang, code, &code_spec);

    let card = Frame::NONE
        .fill(p.gutter_bg)
        .stroke(Stroke::new(1.0, p.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::ZERO);
    card.show(ui, |ui| {
        ui.set_min_width(box_w);
        ui.set_max_width(box_w);

        let header_h = if is_github { 28.0 } else { 30.0 };
        let (header_rect, _) = ui.allocate_exact_size(Vec2::new(box_w, header_h), Sense::hover());
        let header_bg = if is_github { p.chrome_bg } else { p.gutter_bg };
        ui.painter().rect_filled(header_rect, CornerRadius { nw: UiRadius::CONTROL as u8, ne: UiRadius::CONTROL as u8, sw: 0, se: 0 }, header_bg);
        let divider_col = if is_github { p.card_border } else { p.card_divider };
        ui.painter().line_segment(
            [Pos2::new(header_rect.min.x, header_rect.max.y), Pos2::new(header_rect.max.x, header_rect.max.y)],
            Stroke::new(1.0, divider_col),
        );

        let inner_hdr = header_rect.shrink2(Vec2::new(12.0, 2.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner_hdr), |ui| {
            ui.horizontal_centered(|ui| {
                let lang_label = if lang.is_empty() { "text" } else { lang };
                let lang_font = if is_github { FontId::monospace(11.0) } else { UiType::proportional(11.5) };
                ui.label(RichText::new(lang_label).font(lang_font).color(ink(p.text_muted, rctx.dimmed)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    render_code_copy_button(ui, block_idx, code, recently_copied, is_github, p, events);
                });
            });
        });

        // Syntax-highlighted code body powered by `textcraft-syntax` (`syntect`), served O(1) from `MarkdownRenderCache`.
        let body_margin = if is_github { Margin::symmetric(12, 10) } else { Margin::symmetric(14, 12) };
        Frame::NONE.inner_margin(body_margin).show(ui, |ui| {
            ui.add(egui::Label::new(code_galley));
        });
    });
    ui.add_space(12.0);
}

fn render_code_copy_button(
    ui: &mut Ui,
    block_idx: usize,
    code: &str,
    recently_copied: bool,
    with_label: bool,
    p: &EditorPalette,
    events: &mut Vec<RenderEvent>,
) {
    let copy_label = if recently_copied { tr("Copied") } else { tr("Copy") };
    let copy_color = if recently_copied { p.accent_text } else { p.text_muted };
    let copy_icon = if recently_copied { LucideIcon::Check } else { LucideIcon::Copy };
    let btn_size = if with_label { Vec2::new(56.0, 20.0) } else { Vec2::new(24.0, 22.0) };
    let (btn_rect, resp) = ui.allocate_exact_size(btn_size, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        paint_smooth_rounded_rect(ui.painter(), btn_rect, UiRadius::SM, p.card_row_hover_bg, Stroke::NONE);
    }
    if with_label {
        let icon_c = Pos2::new(btn_rect.min.x + 10.0, btn_rect.center().y);
        paint_lucide_icon(ui.ctx(), ui.painter(), icon_c, 12.5, copy_icon, copy_color);
        ui.painter().text(
            Pos2::new(btn_rect.min.x + 19.0, btn_rect.center().y),
            egui::Align2::LEFT_CENTER,
            copy_label,
            FontId::proportional(11.0),
            copy_color,
        );
    } else {
        paint_lucide_icon(ui.ctx(), ui.painter(), btn_rect.center(), 13.5, copy_icon, copy_color);
        show_codex_tooltip_placed(ui, &resp, copy_label, None, TooltipPlacement::Above, p);
    }
    if resp.clicked() {
        events.push(RenderEvent::CopyCode { block_idx, code: code.to_owned() });
    }
}

fn build_highlighted_code_job(lang: &str, code: &str, max_w: f32, font_sz: f32, palette: &EditorPalette, dimmed: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = max_w;
    let font_id = FontId::monospace(font_sz);
    let syntax_name = map_fence_lang_to_syntax(lang);
    let mut hl = syntax_name.map(LineHighlighter::new);

    for (idx, line) in code.lines().enumerate() {
        if idx > 0 {
            job.append("\n", 0.0, TextFormat::simple(font_id.clone(), ink(palette.text_normal, dimmed)));
        }
        if let Some(highlighter) = hl.as_mut() {
            let with_nl = format!("{line}\n");
            let spans = highlighter.highlight_line(&with_nl);
            if spans.is_empty() {
                job.append(line, 0.0, TextFormat::simple(font_id.clone(), ink(palette.text_normal, dimmed)));
            } else {
                for span in spans {
                    let s = span.start.min(line.len());
                    let e = span.end.min(line.len());
                    if s < e && line.is_char_boundary(s) && line.is_char_boundary(e) {
                        job.append(&line[s..e], 0.0, TextFormat::simple(font_id.clone(), ink(palette.syntax_color(span.role), dimmed)));
                    }
                }
            }
        } else {
            job.append(line, 0.0, TextFormat::simple(font_id.clone(), ink(palette.text_normal, dimmed)));
        }
    }
    job
}

fn map_fence_lang_to_syntax(lang: &str) -> Option<&'static str> {
    match lang.to_ascii_lowercase().as_str() {
        "rs" | "rust" => Some("Rust"),
        "py" | "python" => Some("Python"),
        "js" | "javascript" => Some("JavaScript"),
        "ts" | "typescript" => Some("TypeScript"),
        "json" | "jsonc" => Some("JSON"),
        "toml" => Some("TOML"),
        "yaml" | "yml" => Some("YAML"),
        "xml" | "svg" => Some("XML"),
        "html" => Some("HTML"),
        "css" => Some("CSS"),
        "sh" | "bash" | "zsh" | "shell" => Some("Bourne Again Shell (bash)"),
        "ps1" | "pwsh" | "powershell" => Some("PowerShell"),
        "sql" => Some("SQL"),
        "c" => Some("C"),
        "cpp" | "cc" | "cxx" | "c++" => Some("C++"),
        "go" => Some("Go"),
        "java" => Some("Java"),
        "md" | "markdown" => Some("Markdown"),
        _ => None,
    }
}

fn render_math_block(ui: &mut Ui, formula: &str, rctx: &BlockRenderCtx<'_>) {
    let p = rctx.palette;
    let pretty = beautify_math(formula);
    let box_w = rctx.content_w.max(140.0);
    if rctx.style != MarkdownStylePreset::GitHub {
        ui.add_space(12.0);
        ui.allocate_ui_with_layout(Vec2::new(box_w, 0.0), Layout::top_down(Align::Center), |ui| {
            let math_sz = (rctx.base_font_size + 4.0).clamp(16.0, 28.0);
            ui.label(RichText::new(pretty).font(md_italic_font(ui.ctx(), math_sz)).color(ink(p.text_normal, rctx.dimmed)));
        });
        ui.add_space(16.0);
        return;
    }
    let frame = Frame::NONE
        .fill(p.gutter_bg)
        .stroke(Stroke::new(1.0, p.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::symmetric(16, 12));
    frame.show(ui, |ui| {
        ui.set_min_width((box_w - 32.0).max(120.0));
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(pretty).font(md_italic_font(ui.ctx(), 16.0)).color(ink(p.text_normal, rctx.dimmed)));
        });
    });
    ui.add_space(10.0);
}

fn render_quote(ui: &mut Ui, block_idx: usize, lines: &[String], rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let text = lines.join("\n");
    let box_w = (rctx.content_w - 22.0).max(120.0);
    let is_agy = rctx.style == MarkdownStylePreset::Antigravity;
    let bar_color = match rctx.style {
        MarkdownStylePreset::Antigravity | MarkdownStylePreset::GitHub => p.card_border,
        MarkdownStylePreset::MinimalProse => p.gutter_text,
    };
    let text_ink = if is_agy { ink(p.text_normal, rctx.dimmed) } else { ink(p.text_muted, rctx.dimmed) };
    let font_sz = if is_agy { rctx.base_font_size.max(10.5) } else { (rctx.base_font_size - 0.5).max(10.5) };
    let spec = InlineJobSpec::new(font_sz, false, text_ink, box_w, rctx.dimmed, rctx.style, HtmlAlign::Left);
    let (galley, links) = rctx.cache.get_or_build_inline(ui, (block_idx, 0, rctx.dimmed, HtmlAlign::Left as u8), &text, &spec, p);
    let margin = if is_agy { Margin { left: 14, right: 8, top: 3, bottom: 3 } } else { Margin { left: 14, right: 12, top: 6, bottom: 6 } };
    let old_align = rctx.text_align;
    rctx.text_align = HtmlAlign::Left;
    let resp = Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.set_min_width(box_w);
        ui.set_max_width(box_w);
        render_inline_label(ui, galley, &links, rctx, events);
    });
    rctx.text_align = old_align;
    let bar_w = if is_agy { 2.5 } else { 3.5 };
    let bar = Rect::from_min_size(resp.response.rect.min, Vec2::new(bar_w, resp.response.rect.height()));
    ui.painter().rect_filled(bar, 1.0, ink(bar_color, rctx.dimmed));
    ui.add_space(10.0);
}

fn render_alert(ui: &mut Ui, block_idx: usize, kind: AlertKind, lines: &[String], rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let (accent, bg) = alert_colors(kind, p);
    let box_w = (rctx.content_w - 24.0).max(120.0);
    let body_font_sz = if rctx.style == MarkdownStylePreset::GitHub { (rctx.base_font_size - 0.5).max(10.5) } else { rctx.base_font_size.max(10.5) };
    let body_cached = (!lines.is_empty()).then(|| {
        let body = lines.join(" ");
        let spec = InlineJobSpec::new(body_font_sz, false, ink(p.text_normal, rctx.dimmed), box_w, rctx.dimmed, rctx.style, HtmlAlign::Left);
        rctx.cache.get_or_build_inline(ui, (block_idx, 0, rctx.dimmed, HtmlAlign::Left as u8), &body, &spec, p)
    });

    if rctx.style != MarkdownStylePreset::GitHub {
        let frame = Frame::NONE.inner_margin(Margin { left: 14, right: 8, top: 2, bottom: 2 });
        let resp = frame.show(ui, |ui| {
            ui.set_min_width(box_w);
            ui.set_max_width(box_w);
            ui.label(RichText::new(kind.title().to_ascii_uppercase()).size(12.5).color(ink(accent, rctx.dimmed)));
            if let Some((galley, links)) = body_cached {
                ui.add_space(3.0);
                render_inline_label(ui, galley, &links, rctx, events);
            }
        });
        let bar = Rect::from_min_size(resp.response.rect.min, Vec2::new(3.0, resp.response.rect.height()));
        ui.painter().rect_filled(bar, 1.0, ink(accent, rctx.dimmed));
        ui.add_space(14.0);
        return;
    }

    let frame = Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 48)))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin { left: 16, right: 12, top: 10, bottom: 10 });
    let resp = frame.show(ui, |ui| {
        ui.set_min_width(box_w);
        ui.set_max_width(box_w);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
            paint_alert_vector_icon(ui.ctx(), ui.painter(), icon_rect, kind, ink(accent, rctx.dimmed));
            ui.label(RichText::new(kind.title()).font(md_bold_font(ui.ctx(), 12.0)).color(ink(accent, rctx.dimmed)));
        });
        if let Some((galley, links)) = body_cached {
            ui.add_space(4.0);
            render_inline_label(ui, galley, &links, rctx, events);
        }
    });
    let bar = Rect::from_min_size(resp.response.rect.min, Vec2::new(3.5, resp.response.rect.height()));
    ui.painter().rect_filled(bar, 2.0, ink(accent, rctx.dimmed));
    ui.add_space(10.0);
}

fn paint_alert_vector_icon(ctx: &egui::Context, painter: &egui::Painter, rect: Rect, kind: AlertKind, color: Color32) {
    let icon = match kind {
        AlertKind::Note => LucideIcon::Info,
        AlertKind::Tip => LucideIcon::Lightbulb,
        AlertKind::Important => LucideIcon::MessageSquareWarning,
        AlertKind::Warning => LucideIcon::TriangleAlert,
        AlertKind::Caution => LucideIcon::OctagonAlert,
    };
    paint_lucide_icon(ctx, painter, rect.center(), 14.5, icon, color);
}

fn alert_colors(kind: AlertKind, p: &EditorPalette) -> (Color32, Color32) {
    match kind {
        AlertKind::Note => (p.accent_solid, p.accent_soft),
        AlertKind::Tip => (p.diff_add_fg, p.diff_add_bg),
        AlertKind::Important => {
            let fg = if p.is_dark { Color32::from_rgb(179, 146, 255) } else { Color32::from_rgb(122, 62, 212) };
            let bg = Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), if p.is_dark { 28 } else { 18 });
            (fg, bg)
        }
        AlertKind::Warning => (p.warn_fg, p.warn_bg),
        AlertKind::Caution => (p.diff_del_fg, p.diff_del_bg),
    }
}

fn render_list(ui: &mut Ui, block_idx: usize, entries: &[ListEntry], rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let is_github = rctx.style == MarkdownStylePreset::GitHub;
    let indent_step = if is_github { 18.0 } else { 20.0 };
    for (item_idx, entry) in entries.iter().enumerate() {
        let indent_px = f32::from(entry.indent) * indent_step;
        let marker_w = if entry.checked.is_some() || entry.ordered_prefix.is_some() { 24.0 } else { 14.0 };
        let item_w = (rctx.content_w - indent_px - marker_w - 8.0).max(100.0);
        let text_color = if entry.checked == Some(true) { ink(p.text_muted, rctx.dimmed) } else { ink(p.text_normal, rctx.dimmed) };
        let spec = InlineJobSpec::new(rctx.base_font_size.max(10.0), false, text_color, item_w, rctx.dimmed, rctx.style, HtmlAlign::Left);
        let (galley, links) =
            rctx.cache.get_or_build_inline(ui, (block_idx, item_idx as u32 + 1, rctx.dimmed, HtmlAlign::Left as u8), &entry.text, &spec, p);
        let old_align = rctx.text_align;
        rctx.text_align = HtmlAlign::Left;
        ui.horizontal_top(|ui| {
            ui.add_space(indent_px);
            if let Some(is_checked) = entry.checked {
                let (box_rect, resp) = ui.allocate_exact_size(Vec2::new(16.0, 18.0), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                paint_task_checkbox(ui.painter(), box_rect, is_checked, resp.hovered(), rctx.style, p, rctx.dimmed);
                if resp.clicked() {
                    events.push(RenderEvent::ToggleCheckbox { line: entry.line });
                }
            } else if let Some(prefix) = &entry.ordered_prefix {
                let prefix_col = if is_github { p.text_muted } else { p.text_normal };
                ui.label(RichText::new(prefix).size(rctx.base_font_size.max(10.0)).color(ink(prefix_col, rctx.dimmed)));
            } else {
                let bullet_col = if is_github { p.accent_text } else { p.text_normal };
                ui.label(RichText::new("•").size(14.5).color(ink(bullet_col, rctx.dimmed)));
            }
            render_inline_label(ui, galley, &links, rctx, events);
        });
        rctx.text_align = old_align;
        ui.add_space(4.0);
    }
    ui.add_space(6.0);
}

fn paint_task_checkbox(
    painter: &egui::Painter,
    slot: Rect,
    checked: bool,
    hovered: bool,
    style: MarkdownStylePreset,
    p: &EditorPalette,
    dimmed: bool,
) {
    let center = Pos2::new(slot.center().x, slot.min.y + 9.5);
    if style != MarkdownStylePreset::GitHub {
        if checked {
            let stroke = Stroke::new(1.5, ink(if hovered { p.text_normal } else { p.text_muted }, dimmed));
            let p0 = Pos2::new(center.x - 4.0, center.y + 0.2);
            let p1 = Pos2::new(center.x - 1.2, center.y + 3.0);
            let p2 = Pos2::new(center.x + 4.0, center.y - 3.0);
            painter.line_segment([p0, p1], stroke);
            painter.line_segment([p1, p2], stroke);
        } else {
            let border = if hovered { p.text_muted } else { p.card_border };
            painter.circle_stroke(center, 5.5, Stroke::new(1.1, ink(border, dimmed)));
        }
        return;
    }

    let sq = Rect::from_center_size(center, Vec2::splat(14.0));
    if checked {
        let fill = ink(p.accent_solid, dimmed);
        paint_smooth_rounded_rect(painter, sq, 3.5, fill, Stroke::NONE);
        let stroke = Stroke::new(1.7, p.accent_on_solid);
        let p0 = Pos2::new(sq.min.x + 3.2, sq.center().y + 0.3);
        let p1 = Pos2::new(sq.center().x - 0.6, sq.max.y - 3.4);
        let p2 = Pos2::new(sq.max.x - 3.0, sq.min.y + 3.8);
        painter.line_segment([p0, p1], stroke);
        painter.line_segment([p1, p2], stroke);
    } else {
        paint_smooth_rounded_rect(painter, sq, 3.5, p.editor_bg, Stroke::new(1.3, ink(p.control_border, dimmed)));
    }
}

fn render_table(ui: &mut Ui, headers: &[String], alignments: &[TableAlign], rows: &[Vec<String>], rctx: &BlockRenderCtx<'_>) {
    let p = rctx.palette;
    let is_github = rctx.style == MarkdownStylePreset::GitHub;
    let cols = headers.len().max(1);
    let table_w = rctx.content_w.max(180.0);
    let col_widths = compute_table_column_widths(headers, rows, cols, table_w - 2.0);
    let row_pad_y = if is_github { 6 } else { 9 };

    let outer = Frame::NONE
        .fill(if is_github { p.card_bg } else { p.editor_bg })
        .stroke(Stroke::new(1.0, p.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::ZERO);
    outer.show(ui, |ui| {
        ui.set_min_width(table_w);
        ui.set_max_width(table_w);

        // Header row with subtle top-rounded tinted background.
        let hdr_frame = Frame::NONE
            .fill(p.gutter_bg)
            .corner_radius(CornerRadius { nw: UiRadius::CONTROL as u8, ne: UiRadius::CONTROL as u8, sw: 0, se: 0 })
            .inner_margin(Margin::symmetric(0, row_pad_y));
        hdr_frame.show(ui, |ui| {
            ui.set_min_width(table_w);
            render_table_row_cells(ui, headers, alignments, &col_widths, true, rctx);
        });

        for (r_idx, row) in rows.iter().enumerate() {
            let line_r = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [Pos2::new(line_r.min.x, line_r.min.y), Pos2::new(line_r.min.x + table_w, line_r.min.y)],
                Stroke::new(1.0, p.card_divider),
            );
            let row_bg = if is_github && r_idx % 2 == 1 {
                Color32::from_rgba_unmultiplied(p.gutter_bg.r(), p.gutter_bg.g(), p.gutter_bg.b(), 110)
            } else {
                Color32::TRANSPARENT
            };
            Frame::NONE.fill(row_bg).inner_margin(Margin::symmetric(0, row_pad_y)).show(ui, |ui| {
                ui.set_min_width(table_w);
                render_table_row_cells(ui, row, alignments, &col_widths, false, rctx);
            });
        }
    });
    ui.add_space(14.0);
}

fn render_table_row_cells(ui: &mut Ui, cells: &[String], alignments: &[TableAlign], col_widths: &[f32], is_header: bool, rctx: &BlockRenderCtx<'_>) {
    let palette = rctx.palette;
    let dimmed = rctx.dimmed;
    let style = rctx.style;
    let cell_pad_x = if style == MarkdownStylePreset::GitHub { 8 } else { 12 };
    let header_bold = is_header && style == MarkdownStylePreset::GitHub;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (col_idx, &w) in col_widths.iter().enumerate() {
            let cell = cells.get(col_idx).map_or("", String::as_str);
            let align = alignments.get(col_idx).copied().unwrap_or(TableAlign::Left);
            let inner_w = (w - f32::from(cell_pad_x) * 2.0).max(40.0);
            let layout = match align {
                TableAlign::Left => Layout::left_to_right(Align::Min),
                TableAlign::Center => Layout::centered_and_justified(egui::Direction::LeftToRight),
                TableAlign::Right => Layout::right_to_left(Align::Min),
            };
            let cell_resp = ui.allocate_ui_with_layout(Vec2::new(w, 0.0), layout, |ui| {
                Frame::NONE.inner_margin(Margin::symmetric(cell_pad_x, 0)).show(ui, |ui| {
                    ui.set_max_width(inner_w);
                    let cell_font_sz = (rctx.base_font_size - 1.0).clamp(11.0, 22.0);
                    let job = build_inline_layout_job(
                        ui.ctx(),
                        cell,
                        &InlineJobSpec::new(cell_font_sz, header_bold, ink(palette.text_normal, dimmed), inner_w, dimmed, style, HtmlAlign::Left),
                        palette,
                    );
                    ui.add(egui::Label::new(job).wrap());
                });
            });
            // GitHub style draws crisp vertical cell separators between columns.
            if style == MarkdownStylePreset::GitHub && col_idx > 0 {
                let r = cell_resp.response.rect;
                ui.painter()
                    .line_segment([Pos2::new(r.min.x, r.min.y - 6.0), Pos2::new(r.min.x, r.max.y + 6.0)], Stroke::new(1.0, palette.card_divider));
            }
        }
    });
}

fn compute_table_column_widths(headers: &[String], rows: &[Vec<String>], cols: usize, total_w: f32) -> Vec<f32> {
    let mut weights = vec![6.0f32; cols];
    for (idx, h) in headers.iter().enumerate().take(cols) {
        weights[idx] = weights[idx].max((h.chars().count() as f32 * 1.15).clamp(6.0, 26.0));
    }
    for row in rows.iter().take(40) {
        for (idx, c) in row.iter().enumerate().take(cols) {
            weights[idx] = weights[idx].max((c.chars().count() as f32).clamp(6.0, 58.0));
        }
    }
    let sum: f32 = weights.iter().sum::<f32>().max(1.0);
    weights.into_iter().map(|w| ((w / sum) * total_w).max(56.0)).collect()
}

fn render_rule(ui: &mut Ui, rctx: &BlockRenderCtx<'_>) {
    ui.add_space(8.0);
    let r = ui.available_rect_before_wrap();
    let line_rect = Rect::from_min_size(r.min, Vec2::new(rctx.content_w, 1.0));
    paint_smooth_rounded_rect(ui.painter(), line_rect, 0.0, rctx.palette.gutter_divider, Stroke::NONE);
    ui.add_space(12.0);
}

fn markdown_link_color(style: MarkdownStylePreset, p: &EditorPalette) -> Color32 {
    match style {
        MarkdownStylePreset::GitHub => {
            if p.is_dark {
                Color32::from_rgb(68, 147, 248)
            } else {
                Color32::from_rgb(9, 105, 218)
            }
        }
        MarkdownStylePreset::Antigravity | MarkdownStylePreset::MinimalProse => p.accent_text,
    }
}

struct InlineJobSpec {
    font_size: f32,
    bold_base: bool,
    base_color: Color32,
    max_width: f32,
    dimmed: bool,
    style: MarkdownStylePreset,
    align: HtmlAlign,
}

impl InlineJobSpec {
    const fn new(
        font_size: f32,
        bold_base: bool,
        base_color: Color32,
        max_width: f32,
        dimmed: bool,
        style: MarkdownStylePreset,
        align: HtmlAlign,
    ) -> Self {
        Self { font_size, bold_base, base_color, max_width, dimmed, style, align }
    }
}

fn build_inline_layout_job(ctx: &egui::Context, text: &str, spec: &InlineJobSpec, palette: &EditorPalette) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = spec.max_width.max(60.0);
    let _ = append_inline_spans(&mut job, ctx, &parse_inlines(text), spec, palette);
    job
}

fn append_inline_spans(job: &mut LayoutJob, ctx: &egui::Context, spans: &[InlineSpan], a: &InlineJobSpec, p: &EditorPalette) -> Vec<LinkRange> {
    let base_font = if a.bold_base { md_bold_font(ctx, a.font_size) } else { UiType::proportional(a.font_size) };
    let bold_font = md_bold_font(ctx, a.font_size);
    let italic_font = md_italic_font(ctx, a.font_size);
    let code_font = FontId::monospace((a.font_size - 1.5).max(11.0));
    let small_font = UiType::proportional((a.font_size * 0.78).max(9.5));
    let mut links = Vec::new();
    let mut char_cursor = job.text.chars().count();

    for span in spans {
        match span {
            InlineSpan::Text(s) => {
                job.append(s, 0.0, TextFormat::simple(base_font.clone(), a.base_color));
                char_cursor += s.chars().count();
            }
            InlineSpan::Bold(s) | InlineSpan::BoldItalic(s) => {
                job.append(s, 0.0, TextFormat::simple(bold_font.clone(), ink(p.text_normal, a.dimmed)));
                char_cursor += s.chars().count();
            }
            InlineSpan::Italic(s) => {
                job.append(s, 0.0, TextFormat::simple(italic_font.clone(), a.base_color));
                char_cursor += s.chars().count();
            }
            InlineSpan::Strike(s) => {
                let mut fmt = TextFormat::simple(base_font.clone(), ink(p.text_muted, a.dimmed));
                fmt.strikethrough = Stroke::new(1.0, ink(p.text_muted, a.dimmed));
                job.append(s, 0.0, fmt);
                char_cursor += s.chars().count();
            }
            InlineSpan::Underline(s) => {
                let mut fmt = TextFormat::simple(base_font.clone(), a.base_color);
                fmt.underline = Stroke::new(1.0, a.base_color);
                job.append(s, 0.0, fmt);
                char_cursor += s.chars().count();
            }
            InlineSpan::Code(s) => {
                let (fg, bg) = if a.style == MarkdownStylePreset::MinimalProse {
                    (ink(p.accent_text, a.dimmed), p.accent_soft)
                } else {
                    (ink(p.text_normal, a.dimmed), p.gutter_bg)
                };
                let mut fmt = TextFormat::simple(code_font.clone(), fg);
                fmt.background = bg;
                let padded = format!(" {s} ");
                char_cursor += padded.chars().count();
                job.append(&padded, 0.0, fmt);
            }
            InlineSpan::Kbd(s) => {
                let mut fmt = TextFormat::simple(FontId::monospace((a.font_size - 2.0).max(10.5)), ink(p.text_normal, a.dimmed));
                fmt.background = p.control_fill;
                let padded = format!(" {s} ");
                char_cursor += padded.chars().count();
                job.append(&padded, 0.0, fmt);
            }
            InlineSpan::Highlight(s) => {
                let mut fmt = TextFormat::simple(base_font.clone(), ink(p.text_normal, a.dimmed));
                fmt.background = p.warn_bg;
                job.append(s, 0.0, fmt);
                char_cursor += s.chars().count();
            }
            InlineSpan::Sup(s) => {
                let mut fmt = TextFormat::simple(small_font.clone(), a.base_color);
                fmt.valign = Align::TOP;
                job.append(s, 0.0, fmt);
                char_cursor += s.chars().count();
            }
            InlineSpan::Sub(s) => {
                let mut fmt = TextFormat::simple(small_font.clone(), a.base_color);
                fmt.valign = Align::BOTTOM;
                job.append(s, 0.0, fmt);
                char_cursor += s.chars().count();
            }
            InlineSpan::Math(s) => {
                let mut fmt = TextFormat::simple(md_italic_font(ctx, a.font_size + 0.5), ink(p.text_normal, a.dimmed));
                if a.style == MarkdownStylePreset::GitHub {
                    fmt.background = p.gutter_bg;
                    let padded = format!(" {s} ");
                    char_cursor += padded.chars().count();
                    job.append(&padded, 0.0, fmt);
                } else {
                    job.append(s, 0.0, fmt);
                    char_cursor += s.chars().count();
                }
            }
            InlineSpan::LineBreak => {
                job.append("\n", 0.0, TextFormat::simple(base_font.clone(), a.base_color));
                char_cursor += 1;
            }
            InlineSpan::Link { label, url } => {
                let color = ink(markdown_link_color(a.style, p), a.dimmed);
                let mut fmt = TextFormat::simple(base_font.clone(), color);
                if a.style != MarkdownStylePreset::Antigravity {
                    fmt.underline = Stroke::new(1.0, color);
                }
                let start_char = char_cursor;
                let len_chars = label.chars().count();
                job.append(label, 0.0, fmt);
                char_cursor += len_chars;
                if !url.is_empty() && len_chars > 0 {
                    links.push(LinkRange { start_char, end_char: char_cursor, url: url.clone() });
                }
            }
        }
    }
    links
}
