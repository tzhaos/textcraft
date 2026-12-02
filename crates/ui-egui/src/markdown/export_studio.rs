//! Styled Markdown Export Studio modal (`v1.9`) matching FigCraft `F1 [v1.9]`.
//!
//! Lets the user choose between Pure-Rust PDF 1.7 (`craft-pdf`) and Zero-CDN Standalone
//! HTML5 export, pick a visual theme (`Antigravity` / `GitHub` / `Academic`), toggle TOC,
//! headers/footers, and code wrapping, preview document export stats, and export in 1 click.

use egui::{Align2, Area, Color32, CornerRadius, Frame, Id, Key, Margin, Order, Pos2, Rect, Sense, Shadow, Stroke, Ui, Vec2};
use textcraft_engine::export_html::{HtmlExportOptions, HtmlExportTheme};

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// Target format selected in the Export Studio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportFormatChoice {
    #[default]
    Pdf,
    Html,
}

/// Interactive state for the Markdown Export Studio dialog.
#[derive(Clone, Debug)]
pub struct MarkdownExportStudioState {
    pub open: bool,
    pub format: ExportFormatChoice,
    pub theme: HtmlExportTheme,
    pub include_toc: bool,
    pub include_header_footer: bool,
    pub wrap_code: bool,
}

impl Default for MarkdownExportStudioState {
    fn default() -> Self {
        Self {
            open: false,
            format: ExportFormatChoice::Html,
            theme: HtmlExportTheme::Antigravity,
            include_toc: true,
            include_header_footer: true,
            wrap_code: false,
        }
    }
}

/// Action emitted when the user clicks Export inside the studio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportStudioEvent {
    ExportPdf,
    ExportHtml(HtmlExportOptions),
}

/// Renders the FigCraft-aligned (`F1 [v1.9]`) two-pane Markdown Export Studio:
/// left cool-slate live A4 paper preview stage + right configuration panel & full-width Indigo CTA.
pub fn show_markdown_export_studio(
    ctx: &egui::Context,
    state: &mut MarkdownExportStudioState,
    doc_title: &str,
    word_count: usize,
    heading_count: usize,
    palette: &EditorPalette,
) -> Option<ExportStudioEvent> {
    if !state.open {
        return None;
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        state.open = false;
        return None;
    }

    let mut event: Option<ExportStudioEvent> = None;
    let screen = ctx.content_rect();
    let wide = screen.width() >= 760.0;
    let modal_w = if wide { (screen.width() - 80.0).clamp(700.0, 900.0) } else { (screen.width() - 32.0).max(360.0) };
    let modal_h = (screen.height() - 96.0).clamp(430.0, 560.0);
    let pos = Pos2::new(screen.center().x - modal_w * 0.5, screen.center().y - modal_h * 0.5);

    // Subtle dim backdrop
    let dim_area =
        Area::new(Id::NULL.with("textcraft_export_studio_dim")).order(Order::Middle).fade_in(false).fixed_pos(screen.min).show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(if palette.is_dark { 116 } else { 44 }));
            if resp.clicked() {
                state.open = false;
            }
        });
    ctx.move_to_top(dim_area.response.layer_id);

    let card_area = Area::new(Id::NULL.with("textcraft_export_studio_card")).order(Order::Foreground).fade_in(false).fixed_pos(pos).show(ctx, |ui| {
        Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.card_border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(0))
            .shadow(Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 140 } else { 48 }) })
            .show(ui, |ui| {
                let (full_rect, _) = ui.allocate_exact_size(Vec2::new(modal_w, modal_h), Sense::hover());
                let preview_w = if wide { (modal_w * 0.56).round() } else { 0.0 };
                let config_rect = Rect::from_min_max(Pos2::new(full_rect.min.x + preview_w, full_rect.min.y), full_rect.max);

                if wide {
                    let preview_rect = Rect::from_min_max(full_rect.min, Pos2::new(full_rect.min.x + preview_w, full_rect.max.y));
                    paint_live_paper_preview(ui, preview_rect, state, doc_title, word_count, heading_count, palette);
                    ui.painter().line_segment(
                        [Pos2::new(preview_rect.max.x - 0.5, preview_rect.min.y), Pos2::new(preview_rect.max.x - 0.5, preview_rect.max.y)],
                        Stroke::new(1.0, palette.card_divider),
                    );
                }

                let inner_cfg = config_rect.shrink2(Vec2::new(22.0, 20.0));
                let mut cfg_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner_cfg));
                event = render_export_config_pane(&mut cfg_ui, inner_cfg.width(), state, doc_title, word_count, heading_count, palette);
            });
    });
    ctx.move_to_top(card_area.response.layer_id);

    event
}

fn paint_live_paper_preview(
    ui: &Ui,
    stage: Rect,
    state: &MarkdownExportStudioState,
    doc_title: &str,
    word_count: usize,
    heading_count: usize,
    palette: &EditorPalette,
) {
    ui.painter().rect_filled(stage, CornerRadius { nw: 12, sw: 12, ne: 0, se: 0 }, palette.stage_bg);
    let pad = 28.0;
    let paper_w = (stage.width() - pad * 2.0).min(340.0);
    let paper_h = (stage.height() - pad * 2.0 - 24.0).min(450.0);
    let paper = Rect::from_center_size(Pos2::new(stage.center().x, stage.center().y - 8.0), Vec2::new(paper_w, paper_h));
    paint_smooth_rounded_rect(
        ui.painter(),
        paper.translate(Vec2::new(0.0, 6.0)),
        10.0,
        Color32::from_black_alpha(if palette.is_dark { 72 } else { 22 }),
        Stroke::NONE,
    );
    let sheet_bg = Color32::WHITE;
    let ink_primary = Color32::from_rgb(0x18, 0x1D, 0x27);
    let ink_muted = Color32::from_rgb(0x5A, 0x64, 0x78);
    let ink_faint = Color32::from_rgb(0x91, 0x9B, 0xB0);
    let accent = match state.theme {
        HtmlExportTheme::Antigravity => Color32::from_rgb(0x2B, 0x45, 0x8F),
        HtmlExportTheme::GitHub => Color32::from_rgb(0x09, 0x69, 0xDA),
        HtmlExportTheme::Academic => Color32::from_rgb(0x1F, 0x29, 0x37),
    };
    paint_smooth_rounded_rect(ui.painter(), paper, 10.0, sheet_bg, Stroke::new(1.0, Color32::from_rgb(0xD2, 0xD8, 0xE4)));

    let mut y = paper.min.y + 18.0;
    let lx = paper.min.x + 22.0;
    let rx = paper.max.x - 22.0;
    let cw = rx - lx;

    if state.include_header_footer {
        ui.painter().text(Pos2::new(lx, y), Align2::LEFT_TOP, doc_title, UiType::proportional(9.5), ink_faint);
        ui.painter().text(Pos2::new(rx, y), Align2::RIGHT_TOP, "1 / 4", UiType::proportional(9.5), ink_faint);
        y += 16.0;
        ui.painter().line_segment([Pos2::new(lx, y), Pos2::new(rx, y)], Stroke::new(1.0, Color32::from_rgb(0xE6, 0xEA, 0xF2)));
        y += 14.0;
    }

    let short_title: String = doc_title.chars().take(28).collect();
    ui.painter().text(Pos2::new(lx, y), Align2::LEFT_TOP, short_title, UiType::proportional(15.5), ink_primary);
    y += 24.0;

    // Theme subtitle lines
    ui.painter().rect_filled(
        Rect::from_min_size(Pos2::new(lx, y), Vec2::new(cw * 0.92, 6.0)),
        CornerRadius::same(3),
        Color32::from_rgb(0xD5, 0xDC, 0xE8),
    );
    y += 11.0;
    ui.painter().rect_filled(
        Rect::from_min_size(Pos2::new(lx, y), Vec2::new(cw * 0.72, 6.0)),
        CornerRadius::same(3),
        Color32::from_rgb(0xE2, 0xE7, 0xF0),
    );
    y += 18.0;

    if state.include_toc {
        let toc_r = Rect::from_min_size(Pos2::new(lx, y), Vec2::new(cw, 44.0));
        paint_smooth_rounded_rect(
            ui.painter(),
            toc_r,
            6.0,
            Color32::from_rgb(0xF6, 0xF8, 0xFC),
            Stroke::new(1.0, Color32::from_rgb(0xE2, 0xE7, 0xF2)),
        );
        ui.painter().rect_filled(Rect::from_min_size(Pos2::new(toc_r.min.x, toc_r.min.y + 6.0), Vec2::new(3.0, 32.0)), CornerRadius::same(2), accent);
        ui.painter().text(
            Pos2::new(toc_r.min.x + 12.0, toc_r.min.y + 8.0),
            Align2::LEFT_TOP,
            format!("TOC · {heading_count} sections"),
            UiType::proportional(10.0),
            accent,
        );
        ui.painter().rect_filled(
            Rect::from_min_size(Pos2::new(toc_r.min.x + 12.0, toc_r.min.y + 26.0), Vec2::new(cw * 0.56, 5.5)),
            CornerRadius::same(3),
            Color32::from_rgb(0xC5, 0xCE, 0xDE),
        );
        y += 56.0;
    }

    // Code block specimen
    let code_r = Rect::from_min_size(Pos2::new(lx, y), Vec2::new(cw, if state.wrap_code { 68.0 } else { 54.0 }));
    paint_smooth_rounded_rect(ui.painter(), code_r, 6.0, Color32::from_rgb(0xF4, 0xF6, 0xFB), Stroke::new(1.0, Color32::from_rgb(0xE2, 0xE7, 0xF2)));
    ui.painter().text(
        Pos2::new(code_r.min.x + 10.0, code_r.min.y + 10.0),
        Align2::LEFT_TOP,
        "textcraft-cli export-pdf",
        egui::FontId::monospace(9.5),
        accent,
    );
    ui.painter().text(
        Pos2::new(code_r.min.x + 10.0, code_r.min.y + 26.0),
        Align2::LEFT_TOP,
        "// Pure Rust · zero WebView",
        egui::FontId::monospace(9.0),
        ink_muted,
    );
    if state.wrap_code {
        ui.painter().text(
            Pos2::new(code_r.min.x + 10.0, code_r.min.y + 42.0),
            Align2::LEFT_TOP,
            "// soft-wrapped code line",
            egui::FontId::monospace(9.0),
            ink_faint,
        );
    }
    y = code_r.max.y + 14.0;

    // Pure-Rust Mermaid vector flowchart miniature inside paper
    if y + 48.0 < paper.max.y - 24.0 {
        let diag_r = Rect::from_min_size(Pos2::new(lx, y), Vec2::new(cw, 48.0));
        paint_smooth_rounded_rect(
            ui.painter(),
            diag_r,
            6.0,
            Color32::from_rgb(0xFA, 0xFB, 0xFD),
            Stroke::new(1.0, Color32::from_rgb(0xE4, 0xE9, 0xF2)),
        );
        let node_w = (cw - 48.0) / 3.0;
        for (idx, lbl) in ["AST", "Layout", if state.format == ExportFormatChoice::Pdf { "PDF 1.7" } else { "HTML5" }].into_iter().enumerate() {
            let nx = diag_r.min.x + 10.0 + (idx as f32) * (node_w + 14.0);
            let nr = Rect::from_min_size(Pos2::new(nx, diag_r.center().y - 12.0), Vec2::new(node_w, 24.0));
            let fill = if idx == 2 { Color32::from_rgb(0xE8, 0xEE, 0xF9) } else { Color32::WHITE };
            let st = if idx == 2 { Stroke::new(1.0, accent) } else { Stroke::new(1.0, Color32::from_rgb(0xCF, 0xD6, 0xE4)) };
            paint_smooth_rounded_rect(ui.painter(), nr, 5.0, fill, st);
            ui.painter().text(nr.center(), Align2::CENTER_CENTER, lbl, UiType::proportional(9.5), if idx == 2 { accent } else { ink_primary });
            if idx < 2 {
                ui.painter()
                    .line_segment([Pos2::new(nr.max.x + 2.0, nr.center().y), Pos2::new(nr.max.x + 12.0, nr.center().y)], Stroke::new(1.0, ink_faint));
            }
        }
    }

    // Bottom caption below paper
    let fmt_tag = match state.format {
        ExportFormatChoice::Pdf => "A4 · craft-pdf 1.7",
        ExportFormatChoice::Html => "Standalone HTML5 · Zero CDN",
    };
    ui.painter().text(
        Pos2::new(stage.center().x, stage.max.y - 18.0),
        Align2::CENTER_CENTER,
        format!("{} · {fmt_tag} · {word_count} words", tr("Live Paper Preview")),
        UiType::proportional(11.0),
        palette.text_muted,
    );
}

fn render_export_config_pane(
    ui: &mut Ui,
    w: f32,
    state: &mut MarkdownExportStudioState,
    doc_title: &str,
    word_count: usize,
    heading_count: usize,
    palette: &EditorPalette,
) -> Option<ExportStudioEvent> {
    let mut event: Option<ExportStudioEvent> = None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(tr("Markdown Export Studio")).font(UiType::proportional(16.0)).color(palette.text_normal).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (cr, cresp) = ui.allocate_exact_size(Vec2::new(26.0, 26.0), Sense::click());
            paint_smooth_rounded_rect(ui.painter(), cr, 6.0, if cresp.hovered() { palette.hover_bg } else { palette.stage_bg }, Stroke::NONE);
            ui.painter().text(cr.center(), Align2::CENTER_CENTER, "×", UiType::proportional(15.0), palette.text_muted);
            if cresp.clicked() {
                state.open = false;
            }
        });
    });
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(format!("{doc_title}  ·  {word_count} words  ·  {heading_count} headings"))
            .font(UiType::proportional(11.5))
            .color(palette.text_muted),
    );
    ui.add_space(16.0);

    // Format Segmented Switcher
    ui.label(egui::RichText::new(tr("Output Format")).font(UiType::proportional(11.5)).color(palette.text_muted).strong());
    ui.add_space(6.0);
    let (seg_r, _) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::hover());
    paint_smooth_rounded_rect(ui.painter(), seg_r, 7.0, palette.stage_bg, Stroke::NONE);
    let half_w = (w - 6.0) * 0.5;
    for (idx, (fmt, lbl)) in
        [(ExportFormatChoice::Pdf, tr("Vector PDF 1.7")), (ExportFormatChoice::Html, tr("Standalone HTML"))].into_iter().enumerate()
    {
        let br = Rect::from_min_size(Pos2::new(seg_r.min.x + 3.0 + (idx as f32) * half_w, seg_r.min.y + 3.0), Vec2::new(half_w, 28.0));
        let bresp = ui.interact(br, ui.make_persistent_id(("exp_fmt", idx)), Sense::click());
        let is_sel = state.format == fmt;
        if is_sel {
            paint_smooth_rounded_rect(ui.painter(), br, 5.0, palette.card_bg, Stroke::new(1.0, palette.card_border));
        }
        ui.painter().text(
            br.center(),
            Align2::CENTER_CENTER,
            lbl,
            UiType::proportional(12.0),
            if is_sel { palette.accent_text } else { palette.text_muted },
        );
        if bresp.clicked() {
            state.format = fmt;
        }
    }

    ui.add_space(16.0);
    // Typography Theme Preset Cards
    ui.label(egui::RichText::new(tr("Typography Theme")).font(UiType::proportional(11.5)).color(palette.text_muted).strong());
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let card_w = (w - 12.0) / 3.0;
        for (idx, (th, lbl)) in
            [(HtmlExportTheme::Antigravity, "Antigravity"), (HtmlExportTheme::GitHub, "GitHub"), (HtmlExportTheme::Academic, tr("Academic"))]
                .into_iter()
                .enumerate()
        {
            let (tr_rect, tresp) = ui.allocate_exact_size(Vec2::new(card_w, 32.0), Sense::click());
            let sel = state.theme == th;
            paint_smooth_rounded_rect(
                ui.painter(),
                tr_rect,
                6.0,
                if sel { palette.accent_soft } else { palette.stage_bg },
                Stroke::new(1.0, if sel { palette.accent_solid } else { palette.card_divider }),
            );
            ui.painter().text(
                tr_rect.center(),
                Align2::CENTER_CENTER,
                lbl,
                UiType::proportional(11.5),
                if sel { palette.accent_text } else { palette.text_muted },
            );
            if tresp.clicked() {
                state.theme = th;
            }
            if idx < 2 {
                ui.add_space(6.0);
            }
        }
    });

    ui.add_space(16.0);
    draw_toggle_row(ui, w, tr("Include Table of Contents"), &mut state.include_toc, palette);
    draw_toggle_row(ui, w, tr("Include Document Header & Footer"), &mut state.include_header_footer, palette);
    draw_toggle_row(ui, w, tr("Soft-Wrap Long Code Lines"), &mut state.wrap_code, palette);

    ui.add_space(20.0);
    let (btn_r, bresp) = ui.allocate_exact_size(Vec2::new(w, 38.0), Sense::click());
    let bg = if bresp.hovered() { palette.accent_text } else { palette.accent_solid };
    paint_smooth_rounded_rect(ui.painter(), btn_r, UiRadius::CONTROL, bg, Stroke::NONE);
    let btn_lbl = match state.format {
        ExportFormatChoice::Html => tr("Export Styled HTML…"),
        ExportFormatChoice::Pdf => tr("Export PDF 1.7…"),
    };
    ui.painter().text(btn_r.center(), Align2::CENTER_CENTER, btn_lbl, UiType::proportional(13.0), palette.accent_on_solid);
    if bresp.clicked() {
        event = Some(match state.format {
            ExportFormatChoice::Pdf => ExportStudioEvent::ExportPdf,
            ExportFormatChoice::Html => ExportStudioEvent::ExportHtml(HtmlExportOptions {
                title: doc_title.to_owned(),
                theme: state.theme,
                include_toc: state.include_toc,
                include_header_footer: state.include_header_footer,
                wrap_code: state.wrap_code,
            }),
        });
        state.open = false;
    }
    event
}

fn draw_toggle_row(ui: &mut Ui, w: f32, label: &str, value: &mut bool, palette: &EditorPalette) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    ui.painter().text(Pos2::new(r.min.x, r.center().y), Align2::LEFT_CENTER, label, UiType::proportional(12.5), palette.text_normal);
    let tr_rect = Rect::from_min_size(Pos2::new(r.max.x - 38.0, r.center().y - 10.0), Vec2::new(38.0, 20.0));
    let track_col = if *value { palette.accent_solid } else { palette.card_border };
    ui.painter().rect_filled(tr_rect, CornerRadius::same(10), track_col);
    let knob_x = if *value { tr_rect.max.x - 10.0 } else { tr_rect.min.x + 10.0 };
    ui.painter().circle_filled(Pos2::new(knob_x, tr_rect.center().y), 7.5, Color32::WHITE);
    if resp.clicked() {
        *value = !*value;
    }
}
