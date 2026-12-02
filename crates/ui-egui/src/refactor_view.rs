//! Project-Wide Multi-File Atomic Refactor & Diff Preview modal/workbench (`v2.0`).
//!
//! Aligned with FigCraft `F6 [v2.0]`: lets users preview every matching line across a
//! workspace directory with red/green before/after diffs, toggle individual files or hunks,
//! apply all checked changes atomically via `craft-atomic`, and roll back in one click.

use std::path::PathBuf;

use egui::{Align2, Area, Color32, CornerRadius, FontId, Frame, Id, Key, Margin, Order, Pos2, ScrollArea, Sense, Shadow, Stroke, TextEdit, Vec2};
use textcraft_engine::refactor::{
    RefactorFilePlan, RefactorQuery, RefactorRollbackEntry, apply_refactor_plan_atomic, build_refactor_plan, rollback_refactor_atomic,
};

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// Persistent UI state for the Multi-File Refactor Preview overlay.
#[derive(Clone, Debug, Default)]
pub struct MultiFileRefactorState {
    pub open: bool,
    pub root_dir: PathBuf,
    pub find: String,
    pub replace: String,
    pub include_glob: String,
    pub case_sensitive: bool,
    pub use_regex: bool,
    pub plans: Vec<RefactorFilePlan>,
    pub last_rollback: Vec<RefactorRollbackEntry>,
    pub status_msg: String,
    pub error_msg: Option<String>,
}

impl MultiFileRefactorState {
    /// Opens the refactor preview pre-seeded with directory and optional search pattern.
    pub fn open_with(&mut self, root_dir: PathBuf, find: String, replace: String) {
        self.open = true;
        self.root_dir = root_dir;
        if !find.is_empty() {
            self.find = find;
        }
        if !replace.is_empty() {
            self.replace = replace;
        }
        if self.include_glob.is_empty() {
            self.include_glob = "*".to_owned();
        }
        self.error_msg = None;
        if !self.find.is_empty() {
            self.refresh_preview();
        }
    }

    /// Re-scans `self.root_dir` to refresh before/after hunks.
    pub fn refresh_preview(&mut self) {
        self.error_msg = None;
        if self.find.is_empty() {
            self.plans.clear();
            self.status_msg.clear();
            return;
        }
        let query = RefactorQuery {
            root: self.root_dir.clone(),
            find: self.find.clone(),
            replace: self.replace.clone(),
            case_sensitive: self.case_sensitive,
            use_regex: self.use_regex,
            include_glob: self.include_glob.clone(),
        };
        match build_refactor_plan(&query) {
            Ok(plans) => {
                let total_hits: usize = plans.iter().map(RefactorFilePlan::selected_match_count).sum();
                self.status_msg = format!("{} matches across {} files", total_hits, plans.len());
                self.plans = plans;
            }
            Err(err) => {
                self.error_msg = Some(err);
                self.plans.clear();
            }
        }
    }
}

/// Event emitted when files on disk were modified or rolled back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefactorViewEvent {
    FilesUpdated { paths: Vec<PathBuf>, summary: String },
}

/// Renders the centered Multi-File Refactor Preview overlay aligned with FigCraft `F6 [v2.0]`.
pub fn show_refactor_preview_overlay(ctx: &egui::Context, state: &mut MultiFileRefactorState, palette: &EditorPalette) -> Option<RefactorViewEvent> {
    if !state.open {
        return None;
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        state.open = false;
        return None;
    }

    let mut event: Option<RefactorViewEvent> = None;
    let screen = ctx.content_rect();
    let modal_w = (screen.width() - 80.0).clamp(560.0, 960.0);
    let modal_h = (screen.height() - 100.0).clamp(380.0, 660.0);
    let pos = Pos2::new(screen.center().x - modal_w * 0.5, screen.center().y - modal_h * 0.5);

    let dim_area = Area::new(Id::NULL.with("textcraft_refactor_dim")).order(Order::Middle).fade_in(false).fixed_pos(screen.min).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(if palette.is_dark { 110 } else { 42 }));
        if resp.clicked() {
            state.open = false;
        }
    });
    ctx.move_to_top(dim_area.response.layer_id);

    let card_area = Area::new(Id::NULL.with("textcraft_refactor_card")).order(Order::Foreground).fade_in(false).fixed_pos(pos).show(ctx, |ui| {
        Frame::new()
            .fill(palette.card_bg)
            .stroke(Stroke::new(1.0, palette.card_border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(20, 18))
            .shadow(Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(if palette.is_dark { 130 } else { 46 }) })
            .show(ui, |ui| {
                let inner_w = modal_w - 40.0;
                ui.set_width(inner_w);
                ui.set_min_height(modal_h - 36.0);

                // Title row
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tr("Multi-File Refactor Preview")).font(UiType::proportional(16.0)).color(palette.text_normal).strong(),
                    );
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new(state.root_dir.to_string_lossy().as_ref()).font(FontId::monospace(11.0)).color(palette.gutter_text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (cr, cresp) = ui.allocate_exact_size(Vec2::new(26.0, 26.0), Sense::click());
                        paint_smooth_rounded_rect(
                            ui.painter(),
                            cr,
                            5.0,
                            if cresp.hovered() { palette.hover_bg } else { palette.stage_bg },
                            Stroke::NONE,
                        );
                        ui.painter().text(cr.center(), Align2::CENTER_CENTER, "×", UiType::proportional(15.0), palette.text_muted);
                        if cresp.clicked() {
                            state.open = false;
                        }
                    });
                });
                ui.add_space(12.0);

                // Find -> Replace + Glob + Toggle pills + Preview (FigCraft F6)
                let mut trigger_scan = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let f_enter = paint_styled_refactor_input(ui, "rf_find", &mut state.find, tr("Find…"), 200.0, palette.diff_del_fg, palette);
                    ui.label(egui::RichText::new("→").font(UiType::proportional(13.0)).color(palette.text_muted));
                    let r_enter =
                        paint_styled_refactor_input(ui, "rf_replace", &mut state.replace, tr("Replace with…"), 200.0, palette.diff_add_fg, palette);
                    let g_enter = paint_styled_refactor_input(ui, "rf_glob", &mut state.include_glob, "*.rs", 96.0, palette.text_normal, palette);
                    if f_enter || r_enter || g_enter {
                        trigger_scan = true;
                    }
                    if paint_refactor_toggle_pill(ui, "Aa", state.case_sensitive, palette) {
                        state.case_sensitive = !state.case_sensitive;
                        trigger_scan = true;
                    }
                    if paint_refactor_toggle_pill(ui, ".*", state.use_regex, palette) {
                        state.use_regex = !state.use_regex;
                        trigger_scan = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new(tr("Preview")).size(12.0).color(palette.text_normal))
                                .fill(palette.control_fill)
                                .stroke(Stroke::new(1.0, palette.control_border))
                                .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
                                .min_size(Vec2::new(66.0, 28.0)),
                        )
                        .clicked()
                    {
                        trigger_scan = true;
                    }
                });
                if trigger_scan {
                    state.refresh_preview();
                }

                ui.add_space(8.0);
                let total_selected: usize = state.plans.iter().map(RefactorFilePlan::selected_match_count).sum();
                let files_selected: usize = state.plans.iter().filter(|p| p.selected_match_count() > 0).count();

                ui.horizontal(|ui| {
                    if let Some(err) = state.error_msg.as_deref() {
                        ui.label(egui::RichText::new(err).font(UiType::proportional(11.5)).color(palette.diff_del_fg));
                    } else if !state.status_msg.is_empty() {
                        ui.label(egui::RichText::new(&state.status_msg).font(UiType::proportional(11.5)).color(palette.text_muted));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Atomic Apply button
                        let apply_lbl = format!("{} ({total_selected})", tr("Apply Atomically"));
                        let (ar, aresp) = ui.allocate_exact_size(Vec2::new(168.0, 28.0), Sense::click());
                        let enabled = total_selected > 0;
                        let bg = if enabled { if aresp.hovered() { palette.accent_text } else { palette.accent_solid } } else { palette.stage_bg };
                        paint_smooth_rounded_rect(ui.painter(), ar, UiRadius::CONTROL, bg, Stroke::NONE);
                        ui.painter().text(
                            ar.center(),
                            Align2::CENTER_CENTER,
                            apply_lbl,
                            UiType::proportional(11.5),
                            if enabled { palette.accent_on_solid } else { palette.gutter_text },
                        );
                        if enabled && aresp.clicked() {
                            match apply_refactor_plan_atomic(&state.plans) {
                                Ok(report) => {
                                    let paths: Vec<PathBuf> = report.rollback.iter().map(|r| r.path.clone()).collect();
                                    let summary = format!(
                                        "Refactored {} matches across {} files (rollback ready)",
                                        report.replacements_applied, report.files_modified
                                    );
                                    state.last_rollback = report.rollback;
                                    state.status_msg = summary.clone();
                                    state.plans.clear();
                                    event = Some(RefactorViewEvent::FilesUpdated { paths, summary });
                                }
                                Err(err) => state.error_msg = Some(err),
                            }
                        }

                        if !state.last_rollback.is_empty() {
                            ui.add_space(8.0);
                            let (rr, rresp) = ui.allocate_exact_size(Vec2::new(124.0, 28.0), Sense::click());
                            paint_smooth_rounded_rect(ui.painter(), rr, UiRadius::CONTROL, palette.diff_del_bg, Stroke::NONE);
                            ui.painter().text(
                                rr.center(),
                                Align2::CENTER_CENTER,
                                tr("Rollback Last"),
                                UiType::proportional(11.5),
                                palette.diff_del_fg,
                            );
                            if rresp.clicked() {
                                match rollback_refactor_atomic(&state.last_rollback) {
                                    Ok(n) => {
                                        let paths: Vec<PathBuf> = state.last_rollback.iter().map(|r| r.path.clone()).collect();
                                        let summary = format!("Rolled back {n} refactored files cleanly");
                                        state.last_rollback.clear();
                                        state.status_msg = summary.clone();
                                        event = Some(RefactorViewEvent::FilesUpdated { paths, summary });
                                    }
                                    Err(err) => state.error_msg = Some(err),
                                }
                            }
                        }
                        let _ = files_selected;
                    });
                });

                ui.add_space(10.0);
                ScrollArea::vertical().max_height(modal_h - 172.0).auto_shrink([false, false]).show(ui, |ui| {
                    if state.plans.is_empty() {
                        ui.add_space(36.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new(tr("Enter search & replacement text and click Preview to review multi-file diffs."))
                                    .font(UiType::proportional(12.5))
                                    .color(palette.gutter_text),
                            );
                        });
                        return;
                    }
                    for plan in &mut state.plans {
                        Frame::new()
                            .fill(palette.editor_bg)
                            .stroke(Stroke::new(1.0, palette.card_divider))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_width(inner_w - 28.0);
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut plan.selected, "");
                                    ui.label(
                                        egui::RichText::new(&plan.rel_display).font(FontId::monospace(12.0)).color(palette.text_normal).strong(),
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let count = plan.selected_match_count();
                                        let lbl = format!("{count}");
                                        let galley = ui.fonts_mut(|f| f.layout_no_wrap(lbl, FontId::monospace(11.0), palette.accent_text));
                                        let (badge_r, _) =
                                            ui.allocate_exact_size(Vec2::new((galley.size().x + 14.0).max(28.0), 20.0), Sense::hover());
                                        paint_smooth_rounded_rect(ui.painter(), badge_r, UiRadius::PILL, palette.accent_soft, Stroke::NONE);
                                        ui.painter().galley(
                                            Pos2::new(badge_r.center().x - galley.size().x * 0.5, badge_r.center().y - galley.size().y * 0.5),
                                            galley,
                                            palette.accent_text,
                                        );
                                    });
                                });
                                if plan.selected {
                                    ui.add_space(4.0);
                                    for hunk in plan.hunks.iter_mut().take(12) {
                                        ui.horizontal(|ui| {
                                            ui.checkbox(&mut hunk.selected, format!("L{}", hunk.line_idx + 1));
                                            ui.vertical(|ui| {
                                                let w = (inner_w - 110.0).max(160.0);
                                                let (r1, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
                                                ui.painter().rect_filled(r1, 3.0, palette.diff_del_bg);
                                                ui.painter().text(
                                                    Pos2::new(r1.min.x + 8.0, r1.center().y),
                                                    Align2::LEFT_CENTER,
                                                    format!("- {}", hunk.before),
                                                    FontId::monospace(11.5),
                                                    palette.diff_del_fg,
                                                );
                                                ui.add_space(2.0);
                                                let (r2, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
                                                ui.painter().rect_filled(r2, 3.0, palette.diff_add_bg);
                                                ui.painter().text(
                                                    Pos2::new(r2.min.x + 8.0, r2.center().y),
                                                    Align2::LEFT_CENTER,
                                                    format!("+ {}", hunk.after),
                                                    FontId::monospace(11.5),
                                                    palette.diff_add_fg,
                                                );
                                            });
                                        });
                                        ui.add_space(4.0);
                                    }
                                }
                            });
                        ui.add_space(8.0);
                    }
                });
            });
    });
    ctx.move_to_top(card_area.response.layer_id);

    event
}

fn paint_styled_refactor_input(
    ui: &mut egui::Ui,
    id_salt: &str,
    value: &mut String,
    hint: &str,
    width: f32,
    text_color: Color32,
    palette: &EditorPalette,
) -> bool {
    let input_id = ui.make_persistent_id(id_salt);
    let focused = ui.ctx().memory(|m| m.has_focus(input_id));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::hover());
    let stroke = if focused { Stroke::new(1.25, palette.accent_solid) } else { Stroke::new(1.0, palette.control_border) };
    paint_smooth_rounded_rect(ui.painter(), rect, UiRadius::CONTROL, palette.editor_bg, stroke);
    let inner = rect.shrink2(Vec2::new(8.0, 4.0));
    let resp = ui
        .scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            ui.add(
                TextEdit::singleline(value)
                    .id(input_id)
                    .frame(Frame::NONE)
                    .desired_width(inner.width())
                    .font(FontId::monospace(12.0))
                    .text_color(text_color)
                    .hint_text(egui::RichText::new(hint).color(palette.gutter_text)),
            )
        })
        .inner;
    resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

fn paint_refactor_toggle_pill(ui: &mut egui::Ui, label: &str, active: bool, palette: &EditorPalette) -> bool {
    let fill = if active { palette.accent_soft } else { palette.control_fill };
    let stroke = if active { palette.accent_solid } else { palette.control_border };
    let ink = if active { palette.accent_text } else { palette.text_muted };
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(11.5).color(ink))
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(CornerRadius::same(UiRadius::CONTROL as u8))
            .min_size(Vec2::new(30.0, 28.0)),
    )
    .clicked()
}
