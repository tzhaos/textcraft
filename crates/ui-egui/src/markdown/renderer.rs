//! Antigravity (AGY)-aligned Markdown block & inline renderer with `syntect` code cards,
//! GitHub/AGY Alerts, proportional aligned GFM tables, interactive vector checkboxes,
//! and bounded-LRU local PNG image rendering.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use egui::text::LayoutJob;
use egui::{
    Align, Color32, ColorImage, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, TextFormat, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use textcraft_syntax::LineHighlighter;
use web_time::Instant;

use crate::fonts::{md_bold_font, md_italic_font};
use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

use super::parser::{AlertKind, InlineSpan, ListEntry, MdBlockKind, MdNode, TableAlign, beautify_math, parse_inlines};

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
    ActivateBlock { start_line: usize, end_line: usize },
}

/// Bounded LRU cache of decoded local PNG textures (allocated lazily inside `MarkdownWorkbench`).
#[derive(Default)]
pub struct MarkdownImageCache {
    textures: HashMap<PathBuf, Option<CachedTexture>>,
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
        self.textures.clear();
    }

    fn resolve(&mut self, ctx: &egui::Context, base_dir: Option<&Path>, raw_src: &str) -> Option<(egui::TextureId, [usize; 2])> {
        let trimmed = raw_src.trim();
        if trimmed.is_empty() || trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return None;
        }
        let path = resolve_local_image_path(base_dir, trimmed)?;
        self.tick = self.tick.saturating_add(1);
        let now_tick = self.tick;

        if let Some(slot) = self.textures.get_mut(&path) {
            if let Some(tex) = slot.as_mut() {
                tex.last_used = now_tick;
                return Some((tex.handle.id(), tex.size));
            }
            return None;
        }

        if self.textures.len() >= MAX_CACHED_IMAGES {
            self.evict_oldest();
        }
        let decoded = decode_png_file(&path).map(|img| {
            let size = img.size;
            let handle = ctx.load_texture(format!("md_img:{}", path.display()), img, TextureOptions::LINEAR);
            CachedTexture { handle, size, last_used: now_tick }
        });
        let result = decoded.as_ref().map(|t| (t.handle.id(), t.size));
        self.textures.insert(path, decoded);
        result
    }

    fn evict_oldest(&mut self) {
        if let Some(oldest_key) = self.textures.iter().min_by_key(|(_, v)| v.as_ref().map_or(0, |t| t.last_used)).map(|(k, _)| k.clone()) {
            let _ = self.textures.remove(&oldest_key);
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

fn decode_png_file(path: &Path) -> Option<ColorImage> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let ext = path.extension().and_then(|e| e.to_str())?.to_ascii_lowercase();
    if ext != "png" {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let buf_size = reader.output_buffer_size()?;
    let mut bytes = vec![0u8; buf_size];
    let info = reader.next_frame(&mut bytes).ok()?;
    let w = usize::try_from(info.width).ok()?;
    let h = usize::try_from(info.height).ok()?;
    let raw = &bytes[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => Some(ColorImage::from_rgba_unmultiplied([w, h], raw)),
        png::ColorType::Rgb => Some(ColorImage::from_rgb([w, h], raw)),
        png::ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity(w * h * 4);
            for &[g, a] in raw.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[g, g, g, a]);
            }
            Some(ColorImage::from_rgba_unmultiplied([w, h], &rgba))
        }
        png::ColorType::Grayscale => {
            let mut rgba = Vec::with_capacity(w * h * 4);
            for &g in raw {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
            Some(ColorImage::from_rgba_unmultiplied([w, h], &rgba))
        }
        png::ColorType::Indexed => None,
    }
}

/// Shared context passed into block rendering calls.
pub struct BlockRenderCtx<'a> {
    pub palette: &'a EditorPalette,
    pub content_w: f32,
    pub base_dir: Option<&'a Path>,
    pub images: &'a mut MarkdownImageCache,
    pub copied_block: Option<(usize, Instant)>,
    pub click_to_edit: bool,
    pub dimmed: bool,
}

/// Renders a single [`MdNode`] in Antigravity visual style and collects any interactive [`RenderEvent`].
pub fn render_md_node(ui: &mut Ui, block_idx: usize, node: &MdNode, rctx: &mut BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let start_pos = ui.cursor().min;
    match &node.kind {
        MdBlockKind::Frontmatter(fields) => render_frontmatter(ui, fields, rctx),
        MdBlockKind::Heading { level, text } => render_heading(ui, *level, text, rctx, events),
        MdBlockKind::Paragraph(text) => render_paragraph(ui, text, rctx, events),
        MdBlockKind::Image { alt, src } => render_image(ui, alt, src, rctx),
        MdBlockKind::CodeBlock { lang, code } => render_code_block(ui, block_idx, lang, code, rctx, events),
        MdBlockKind::MathBlock(formula) => render_math_block(ui, formula, rctx),
        MdBlockKind::Quote(lines) => render_quote(ui, lines, rctx, events),
        MdBlockKind::Alert { kind, lines } => render_alert(ui, *kind, lines, rctx, events),
        MdBlockKind::List(entries) => render_list(ui, entries, rctx, events),
        MdBlockKind::Table { headers, alignments, rows } => render_table(ui, headers, alignments, rows, rctx),
        MdBlockKind::Rule => render_rule(ui, rctx),
    }
    let end_y = ui.cursor().min.y;
    if rctx.click_to_edit && end_y > start_pos.y {
        let hit_rect = Rect::from_min_max(start_pos, Pos2::new(start_pos.x + rctx.content_w, end_y));
        let resp = ui.interact(hit_rect, ui.make_persistent_id(("md_live_blk", block_idx, node.start_line)), Sense::click());
        if resp.hovered() {
            let tint = Color32::from_rgba_unmultiplied(
                rctx.palette.accent_solid.r(),
                rctx.palette.accent_solid.g(),
                rctx.palette.accent_solid.b(),
                if rctx.palette.is_dark { 18 } else { 10 },
            );
            ui.painter().rect_filled(hit_rect.expand2(Vec2::new(6.0, 2.0)), 6.0, tint);
        }
        if resp.clicked() && events.is_empty() {
            events.push(RenderEvent::ActivateBlock { start_line: node.start_line, end_line: node.end_line });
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

fn render_heading(ui: &mut Ui, level: u8, text: &str, rctx: &BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let size = match level {
        1 => 25.0,
        2 => 19.5,
        3 => 16.0,
        4 => 14.5,
        _ => 13.5,
    };
    let top_space = match level {
        1 => 14.0,
        2 => 16.0,
        _ => 10.0,
    };
    ui.add_space(top_space);
    let base_color = ink(rctx.palette.text_normal, rctx.dimmed);
    let job = build_inline_layout_job(ui.ctx(), text, &InlineJobSpec::new(size, true, base_color, rctx.content_w, rctx.dimmed), rctx.palette);
    ui.add(egui::Label::new(job).wrap());
    emit_inline_link_bar(ui, text, rctx, events);
    if level <= 2 {
        ui.add_space(4.0);
        let r = ui.available_rect_before_wrap();
        ui.painter()
            .line_segment([Pos2::new(r.min.x, r.min.y), Pos2::new(r.min.x + rctx.content_w, r.min.y)], Stroke::new(1.0, rctx.palette.gutter_divider));
        ui.add_space(8.0);
    } else {
        ui.add_space(5.0);
    }
}

fn render_paragraph(ui: &mut Ui, text: &str, rctx: &BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let base_color = ink(rctx.palette.text_normal, rctx.dimmed);
    let job = build_inline_layout_job(ui.ctx(), text, &InlineJobSpec::new(14.0, false, base_color, rctx.content_w, rctx.dimmed), rctx.palette);
    ui.add(egui::Label::new(job).wrap());
    emit_inline_link_bar(ui, text, rctx, events);
    ui.add_space(10.0);
}

fn emit_inline_link_bar(ui: &mut Ui, text: &str, rctx: &BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let links: Vec<(String, String)> = parse_inlines(text)
        .into_iter()
        .filter_map(|s| match s {
            InlineSpan::Link { label, url } if !url.is_empty() => Some((label, url)),
            _ => None,
        })
        .collect();
    if links.is_empty() || rctx.click_to_edit {
        return;
    }
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 3.0);
        for (label, url) in links {
            let chip_text = format!("↗ {label}");
            let resp = ui.add(
                egui::Button::new(RichText::new(chip_text).size(11.0).color(rctx.palette.accent_text))
                    .fill(rctx.palette.accent_soft)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(UiRadius::SM as u8))
                    .min_size(Vec2::new(0.0, 20.0)),
            );
            if resp.clicked() {
                events.push(RenderEvent::OpenLink(url));
            }
        }
    });
}

fn render_image(ui: &mut Ui, alt: &str, src: &str, rctx: &mut BlockRenderCtx<'_>) {
    let p = rctx.palette;
    if let Some((tex_id, [w, h])) = rctx.images.resolve(ui.ctx(), rctx.base_dir, src) {
        let max_w = rctx.content_w.min(720.0);
        let scale = (max_w / (w.max(1) as f32)).min(1.0);
        let disp = Vec2::new((w as f32 * scale).round(), (h as f32 * scale).round());
        let (rect, _) = ui.allocate_exact_size(disp, Sense::hover());
        ui.painter().image(tex_id, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, p.card_border), egui::StrokeKind::Inside);
        if !alt.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(alt).font(md_italic_font(ui.ctx(), 11.5)).color(ink(p.text_muted, rctx.dimmed)));
        }
        ui.add_space(10.0);
    } else {
        let frame = Frame::NONE
            .fill(p.gutter_bg)
            .stroke(Stroke::new(1.0, p.card_border))
            .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
            .inner_margin(Margin::symmetric(10, 6));
        frame.show(ui, |ui| {
            let label = if alt.is_empty() { format!("Image: {src}") } else { format!("Image: {alt} ({src})") };
            ui.label(RichText::new(label).size(12.0).color(ink(p.text_muted, rctx.dimmed)));
        });
        ui.add_space(8.0);
    }
}

fn render_code_block(ui: &mut Ui, block_idx: usize, lang: &str, code: &str, rctx: &BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let box_w = rctx.content_w.max(140.0);
    let recently_copied = rctx.copied_block.is_some_and(|(idx, at)| idx == block_idx && at.elapsed().as_secs() < 2);

    let card = Frame::NONE
        .fill(p.gutter_bg)
        .stroke(Stroke::new(1.0, p.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::ZERO);
    card.show(ui, |ui| {
        ui.set_min_width(box_w);
        ui.set_max_width(box_w);

        // AGY-style subtle code card header bar with language tag and Copy button.
        let header_h = 28.0;
        let (header_rect, _) = ui.allocate_exact_size(Vec2::new(box_w, header_h), Sense::hover());
        ui.painter().rect_filled(header_rect, CornerRadius { nw: UiRadius::CONTROL as u8, ne: UiRadius::CONTROL as u8, sw: 0, se: 0 }, p.chrome_bg);
        ui.painter().line_segment(
            [Pos2::new(header_rect.min.x, header_rect.max.y), Pos2::new(header_rect.max.x, header_rect.max.y)],
            Stroke::new(1.0, p.card_border),
        );

        let inner_hdr = header_rect.shrink2(Vec2::new(10.0, 2.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner_hdr), |ui| {
            ui.horizontal_centered(|ui| {
                let lang_label = if lang.is_empty() { "text" } else { lang };
                ui.label(RichText::new(lang_label).font(FontId::monospace(11.0)).color(ink(p.text_muted, rctx.dimmed)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let copy_label = if recently_copied { tr("Copied") } else { tr("Copy") };
                    let copy_color = if recently_copied { p.accent_text } else { p.text_muted };
                    let (btn_rect, resp) = ui.allocate_exact_size(Vec2::new(56.0, 20.0), Sense::click());
                    if resp.hovered() {
                        paint_smooth_rounded_rect(ui.painter(), btn_rect, UiRadius::SM, p.card_row_hover_bg, Stroke::NONE);
                    }
                    let icon_c = Pos2::new(btn_rect.min.x + 9.0, btn_rect.center().y);
                    let st = Stroke::new(1.2, copy_color);
                    if recently_copied {
                        ui.painter().line_segment([Pos2::new(icon_c.x - 3.5, icon_c.y + 0.3), Pos2::new(icon_c.x - 0.8, icon_c.y + 3.0)], st);
                        ui.painter().line_segment([Pos2::new(icon_c.x - 0.8, icon_c.y + 3.0), Pos2::new(icon_c.x + 3.8, icon_c.y - 2.6)], st);
                    } else {
                        let back = Rect::from_center_size(Pos2::new(icon_c.x + 1.4, icon_c.y - 1.4), Vec2::splat(7.0));
                        let front = Rect::from_center_size(Pos2::new(icon_c.x - 1.2, icon_c.y + 1.2), Vec2::splat(7.0));
                        ui.painter().rect_stroke(back, CornerRadius::same(1), st, egui::StrokeKind::Inside);
                        ui.painter().rect_filled(front, CornerRadius::same(1), p.chrome_bg);
                        ui.painter().rect_stroke(front, CornerRadius::same(1), st, egui::StrokeKind::Inside);
                    }
                    ui.painter().text(
                        Pos2::new(btn_rect.min.x + 19.0, btn_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        copy_label,
                        FontId::proportional(11.0),
                        copy_color,
                    );
                    if resp.clicked() {
                        events.push(RenderEvent::CopyCode { block_idx, code: code.to_owned() });
                    }
                });
            });
        });

        // Syntax-highlighted code body powered by `textcraft-syntax` (`syntect`).
        Frame::NONE.inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
            let code_w = (box_w - 24.0).max(100.0);
            let job = build_highlighted_code_job(lang, code, code_w, p, rctx.dimmed);
            ui.add(egui::Label::new(job).wrap());
        });
    });
    ui.add_space(10.0);
}

fn build_highlighted_code_job(lang: &str, code: &str, max_w: f32, palette: &EditorPalette, dimmed: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = max_w;
    let font_id = FontId::monospace(12.5);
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

fn render_quote(ui: &mut Ui, lines: &[String], rctx: &BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let text = lines.join("\n");
    let box_w = (rctx.content_w - 22.0).max(120.0);
    let frame = Frame::NONE.fill(p.gutter_bg).corner_radius(CornerRadius::same(UiRadius::SM as u8)).inner_margin(Margin {
        left: 14,
        right: 12,
        top: 8,
        bottom: 8,
    });
    let resp = frame.show(ui, |ui| {
        ui.set_min_width(box_w);
        ui.set_max_width(box_w);
        let job = build_inline_layout_job(ui.ctx(), &text, &InlineJobSpec::new(13.5, false, ink(p.text_muted, rctx.dimmed), box_w, rctx.dimmed), p);
        ui.add(egui::Label::new(job).wrap());
        emit_inline_link_bar(ui, &text, rctx, events);
    });
    let bar = Rect::from_min_size(resp.response.rect.min, Vec2::new(3.0, resp.response.rect.height()));
    ui.painter().rect_filled(bar, 1.5, ink(p.accent_solid, rctx.dimmed));
    ui.add_space(10.0);
}

fn render_alert(ui: &mut Ui, kind: AlertKind, lines: &[String], rctx: &BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    let (accent, bg) = alert_colors(kind, p);
    let box_w = (rctx.content_w - 24.0).max(120.0);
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
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            paint_alert_vector_icon(ui.painter(), icon_rect, kind, ink(accent, rctx.dimmed));
            ui.label(RichText::new(kind.title()).font(md_bold_font(ui.ctx(), 12.0)).color(ink(accent, rctx.dimmed)));
        });
        if !lines.is_empty() {
            ui.add_space(4.0);
            let body = lines.join(" ");
            let job =
                build_inline_layout_job(ui.ctx(), &body, &InlineJobSpec::new(13.5, false, ink(p.text_normal, rctx.dimmed), box_w, rctx.dimmed), p);
            ui.add(egui::Label::new(job).wrap());
            emit_inline_link_bar(ui, &body, rctx, events);
        }
    });
    let bar = Rect::from_min_size(resp.response.rect.min, Vec2::new(3.5, resp.response.rect.height()));
    ui.painter().rect_filled(bar, 2.0, ink(accent, rctx.dimmed));
    ui.add_space(10.0);
}

fn paint_alert_vector_icon(painter: &egui::Painter, rect: Rect, kind: AlertKind, color: Color32) {
    let c = rect.center();
    let r = 6.0;
    let stroke = Stroke::new(1.4, color);
    match kind {
        AlertKind::Note => {
            painter.circle_stroke(c, r, stroke);
            painter.circle_filled(Pos2::new(c.x, c.y - 2.6), 1.0, color);
            painter.line_segment([Pos2::new(c.x, c.y - 0.5), Pos2::new(c.x, c.y + 3.2)], stroke);
        }
        AlertKind::Tip => {
            // Clean 4-point sparkle diamond drawn purely with vector strokes.
            let top = Pos2::new(c.x, c.y - r);
            let bot = Pos2::new(c.x, c.y + r);
            let left = Pos2::new(c.x - r, c.y);
            let right = Pos2::new(c.x + r, c.y);
            painter.line_segment([top, right], stroke);
            painter.line_segment([right, bot], stroke);
            painter.line_segment([bot, left], stroke);
            painter.line_segment([left, top], stroke);
            painter.circle_filled(c, 1.5, color);
        }
        AlertKind::Important => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::splat(11.0)), 2.5, stroke, egui::StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x, c.y - 3.0), Pos2::new(c.x, c.y + 0.8)], stroke);
            painter.circle_filled(Pos2::new(c.x, c.y + 3.0), 1.0, color);
        }
        AlertKind::Warning => {
            let p0 = Pos2::new(c.x, c.y - 5.6);
            let p1 = Pos2::new(c.x + 5.8, c.y + 4.8);
            let p2 = Pos2::new(c.x - 5.8, c.y + 4.8);
            painter.line_segment([p0, p1], stroke);
            painter.line_segment([p1, p2], stroke);
            painter.line_segment([p2, p0], stroke);
            painter.line_segment([Pos2::new(c.x, c.y - 1.8), Pos2::new(c.x, c.y + 1.2)], stroke);
            painter.circle_filled(Pos2::new(c.x, c.y + 3.1), 0.9, color);
        }
        AlertKind::Caution => {
            painter.circle_stroke(c, r, stroke);
            painter.line_segment([Pos2::new(c.x - 2.6, c.y - 2.6), Pos2::new(c.x + 2.6, c.y + 2.6)], stroke);
            painter.line_segment([Pos2::new(c.x + 2.6, c.y - 2.6), Pos2::new(c.x - 2.6, c.y + 2.6)], stroke);
        }
    }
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

fn render_list(ui: &mut Ui, entries: &[ListEntry], rctx: &BlockRenderCtx<'_>, events: &mut Vec<RenderEvent>) {
    let p = rctx.palette;
    for entry in entries {
        let indent_px = f32::from(entry.indent) * 18.0;
        ui.horizontal_top(|ui| {
            ui.add_space(indent_px);
            let marker_w = if let Some(is_checked) = entry.checked {
                let (box_rect, resp) = ui.allocate_exact_size(Vec2::new(16.0, 18.0), Sense::click());
                paint_task_checkbox(ui.painter(), box_rect, is_checked, p, rctx.dimmed);
                if resp.clicked() {
                    events.push(RenderEvent::ToggleCheckbox { line: entry.line });
                }
                24.0
            } else if let Some(prefix) = &entry.ordered_prefix {
                ui.label(RichText::new(prefix).size(13.5).color(ink(p.text_muted, rctx.dimmed)));
                24.0
            } else {
                ui.label(RichText::new("•").size(14.5).color(ink(p.accent_text, rctx.dimmed)));
                14.0
            };
            let item_w = (rctx.content_w - indent_px - marker_w - 8.0).max(100.0);
            let text_color = if entry.checked == Some(true) { ink(p.text_muted, rctx.dimmed) } else { ink(p.text_normal, rctx.dimmed) };
            let job = build_inline_layout_job(ui.ctx(), &entry.text, &InlineJobSpec::new(14.0, false, text_color, item_w, rctx.dimmed), p);
            ui.add(egui::Label::new(job).wrap());
        });
        ui.add_space(4.0);
    }
    ui.add_space(6.0);
}

fn paint_task_checkbox(painter: &egui::Painter, slot: Rect, checked: bool, p: &EditorPalette, dimmed: bool) {
    let sq = Rect::from_center_size(Pos2::new(slot.center().x, slot.min.y + 9.5), Vec2::splat(14.0));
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
    let cols = headers.len().max(1);
    let table_w = rctx.content_w.max(180.0);
    let col_widths = compute_table_column_widths(headers, rows, cols, table_w - 2.0);

    let outer = Frame::NONE
        .fill(p.card_bg)
        .stroke(Stroke::new(1.0, p.card_border))
        .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
        .inner_margin(Margin::ZERO);
    outer.show(ui, |ui| {
        ui.set_min_width(table_w);
        ui.set_max_width(table_w);

        // Header row with full-width subtle tinted background.
        let hdr_frame = Frame::NONE.fill(p.gutter_bg).inner_margin(Margin::symmetric(0, 6));
        hdr_frame.show(ui, |ui| {
            ui.set_min_width(table_w);
            render_table_row_cells(ui, headers, alignments, &col_widths, true, p, rctx.dimmed);
        });

        for (r_idx, row) in rows.iter().enumerate() {
            let line_r = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [Pos2::new(line_r.min.x, line_r.min.y), Pos2::new(line_r.min.x + table_w, line_r.min.y)],
                Stroke::new(1.0, p.card_divider),
            );
            let row_bg = if r_idx % 2 == 1 {
                Color32::from_rgba_unmultiplied(p.gutter_bg.r(), p.gutter_bg.g(), p.gutter_bg.b(), 110)
            } else {
                Color32::TRANSPARENT
            };
            Frame::NONE.fill(row_bg).inner_margin(Margin::symmetric(0, 6)).show(ui, |ui| {
                ui.set_min_width(table_w);
                render_table_row_cells(ui, row, alignments, &col_widths, false, p, rctx.dimmed);
            });
        }
    });
    ui.add_space(12.0);
}

fn render_table_row_cells(
    ui: &mut Ui,
    cells: &[String],
    alignments: &[TableAlign],
    col_widths: &[f32],
    is_header: bool,
    palette: &EditorPalette,
    dimmed: bool,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (col_idx, &w) in col_widths.iter().enumerate() {
            let cell = cells.get(col_idx).map_or("", String::as_str);
            let align = alignments.get(col_idx).copied().unwrap_or(TableAlign::Left);
            let inner_w = (w - 16.0).max(40.0);
            let layout = match align {
                TableAlign::Left => Layout::left_to_right(Align::Min),
                TableAlign::Center => Layout::centered_and_justified(egui::Direction::LeftToRight),
                TableAlign::Right => Layout::right_to_left(Align::Min),
            };
            ui.allocate_ui_with_layout(Vec2::new(w, 0.0), layout, |ui| {
                Frame::NONE.inner_margin(Margin::symmetric(8, 0)).show(ui, |ui| {
                    ui.set_max_width(inner_w);
                    let job = build_inline_layout_job(
                        ui.ctx(),
                        cell,
                        &InlineJobSpec::new(13.0, is_header, ink(palette.text_normal, dimmed), inner_w, dimmed),
                        palette,
                    );
                    ui.add(egui::Label::new(job).wrap());
                });
            });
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
            weights[idx] = weights[idx].max((c.chars().count() as f32).clamp(6.0, 36.0));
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

struct InlineJobSpec {
    font_size: f32,
    bold_base: bool,
    base_color: Color32,
    max_width: f32,
    dimmed: bool,
}

impl InlineJobSpec {
    const fn new(font_size: f32, bold_base: bool, base_color: Color32, max_width: f32, dimmed: bool) -> Self {
        Self { font_size, bold_base, base_color, max_width, dimmed }
    }
}

fn build_inline_layout_job(ctx: &egui::Context, text: &str, spec: &InlineJobSpec, palette: &EditorPalette) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = spec.max_width.max(60.0);
    append_inline_spans(&mut job, ctx, &parse_inlines(text), spec, palette);
    job
}

fn append_inline_spans(job: &mut LayoutJob, ctx: &egui::Context, spans: &[InlineSpan], a: &InlineJobSpec, p: &EditorPalette) {
    let base_font = if a.bold_base { md_bold_font(ctx, a.font_size) } else { UiType::proportional(a.font_size) };
    let bold_font = md_bold_font(ctx, a.font_size);
    let italic_font = md_italic_font(ctx, a.font_size);
    let code_font = FontId::monospace((a.font_size - 1.5).max(11.0));

    for span in spans {
        match span {
            InlineSpan::Text(s) => {
                job.append(s, 0.0, TextFormat::simple(base_font.clone(), a.base_color));
            }
            InlineSpan::Bold(s) | InlineSpan::BoldItalic(s) => {
                job.append(s, 0.0, TextFormat::simple(bold_font.clone(), ink(p.text_normal, a.dimmed)));
            }
            InlineSpan::Italic(s) => {
                job.append(s, 0.0, TextFormat::simple(italic_font.clone(), a.base_color));
            }
            InlineSpan::Strike(s) => {
                let mut fmt = TextFormat::simple(base_font.clone(), ink(p.text_muted, a.dimmed));
                fmt.strikethrough = Stroke::new(1.0, ink(p.text_muted, a.dimmed));
                job.append(s, 0.0, fmt);
            }
            InlineSpan::Code(s) => {
                let mut fmt = TextFormat::simple(code_font.clone(), ink(p.accent_text, a.dimmed));
                fmt.background = p.accent_soft;
                job.append(&format!(" {s} "), 0.0, fmt);
            }
            InlineSpan::Math(s) => {
                let mut fmt = TextFormat::simple(md_italic_font(ctx, a.font_size + 0.5), ink(p.text_normal, a.dimmed));
                fmt.background = p.gutter_bg;
                job.append(&format!(" {s} "), 0.0, fmt);
            }
            InlineSpan::Link { label, .. } => {
                let color = ink(p.accent_text, a.dimmed);
                let mut fmt = TextFormat::simple(base_font.clone(), color);
                fmt.underline = Stroke::new(1.0, color);
                job.append(label, 0.0, fmt);
            }
        }
    }
}
