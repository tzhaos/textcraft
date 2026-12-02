//! Top-level minimal workbench rendering (Top Tab Bar in TitleBar, pure-white integrated MenuBar,
//! single full-width Editor / Markdown / Settings canvas, and minimal StatusBar).

use craft_theme::{ContrastChoice, Variant};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::Button;
use craft_ui::contract::{BodyCx, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::shell::TitleBar;
use egui::Ui;
use textcraft_buffer::{Position, Selection, SelectionSet};
use textcraft_encoding::TextEncoding;
use textcraft_engine::shell_integration::{ShellIntegrationStatus, query_shell_integration_status};
use textcraft_engine::{Command, DocumentId};
use textcraft_search::find_all;

use crate::context_menus::{EditorContextAction, TabBarContextAction, TabContextAction, reveal_in_file_explorer};
use crate::diagnostics::LogCategory;
use crate::diff_view::{DiffUiEvent, show_diff_viewer};
use crate::editor_view::EditorAction;
use crate::i18n::{tr, tr_fmt};
use crate::live_filter::{LiveFilterEvent, show_live_filter_bar};
use crate::markdown::parser::toggle_task_checkbox_in_line;
use crate::markdown::{MarkdownFormatAction, MarkdownViewMode, MarkdownWorkbench, MarkdownWorkbenchEvent, apply_format_to_selection};
use crate::menu_bar::{MenuAction, MenuBarSnapshot, TOP_MENU_TITLES, build_top_menu_items, show_unified_menu_bar_lazy};
use crate::multi_window::{
    WindowSlot, detached_window_size_from_source, handle_detached_window_resize_edges, paint_detached_caption_buttons,
    paint_detached_window_outer_border,
};
use crate::palette::EditorPalette;
use crate::panels::{FindInFilesEvent, FindReplaceEvent, apply_preserve_case};
use crate::settings_view::{SETTINGS_DOC_ID, SettingsSnapshot};
use crate::split::{SplitMarkdownHost, SplitRenderContext, SplitUiEvent, show_primary_tab_bar_in_titlebar, show_split_workspace};
use crate::status_bar::{StatusBarEvent, StatusBarSnapshot, show_status_bar};
use crate::toolbar::{WorkbenchViewControlEvent, WorkbenchViewControlsSnapshot, show_titlebar_workbench_controls};
use crate::workers::{ASYNC_SEARCH_THRESHOLD_BYTES, AsyncSearchRequest};
use crate::{MAX_UI_SEARCH_MATCHES, TextCraftApp, paint_connected_tab_seam};

/// Edge-to-edge native window layout (zero outer gray frame inside the OS window).
pub(crate) const SHEET_MARGIN_BOTTOM: f32 = 0.0;
const MENU_BAR_HEIGHT: f32 = 30.0;
pub(crate) const INTEGRATED_STATUS_HEIGHT: f32 = 30.0;

const DETACHED_TITLEBAR_HEIGHT: f32 = 36.0;

fn slot_active_doc_id(app: &TextCraftApp, slot: WindowSlot) -> Option<DocumentId> {
    app.workspace_for_slot(slot).and_then(crate::split::SplitWorkspace::active_doc_id)
}

fn slot_active_doc(app: &TextCraftApp, slot: WindowSlot) -> Option<&textcraft_engine::Document> {
    let id = slot_active_doc_id(app, slot)?;
    if id == SETTINGS_DOC_ID {
        return None;
    }
    app.engine.documents().iter().find(|d| d.id == id)
}

fn slot_has_markdown_controls(app: &TextCraftApp, slot: WindowSlot) -> bool {
    let Some(doc) = slot_active_doc(app, slot) else {
        return false;
    };
    app.markdown.as_deref().map_or_else(|| MarkdownWorkbench::is_markdown_doc(doc), |m| m.has_controls_for(doc))
}

fn slot_markdown_mode(app: &TextCraftApp, slot: WindowSlot) -> MarkdownViewMode {
    let Some(doc) = slot_active_doc(app, slot) else {
        return MarkdownViewMode::Source;
    };
    app.markdown.as_deref().map_or(MarkdownViewMode::Source, |m| m.mode_for_pane(slot.pane_id().0, doc.id))
}

fn build_menu_items(app: &TextCraftApp, slot: WindowSlot, menu_idx: usize) -> Vec<crate::menu_bar::MenuRow<MenuAction>> {
    let active_doc = slot_active_doc(app, slot).or_else(|| app.engine.active_document());
    let active_doc_id = active_doc.map(|d| d.id);
    let other_tabs: Vec<(DocumentId, String)> = if menu_idx == 3 {
        app.engine.documents().iter().filter(|d| Some(d.id) != active_doc_id).map(|d| (d.id, d.title.clone())).collect()
    } else {
        Vec::new()
    };
    let active_md_mode = slot_markdown_mode(app, slot);
    let snap = MenuBarSnapshot {
        read_only: active_doc.is_some_and(|d| d.read_only),
        follow_tail: active_doc.is_some_and(|d| d.follow_tail),
        active_has_path: active_doc.is_some_and(|d| d.path.is_some()),
        other_tabs,
        recent_files: &app.recent_files,
        diff_open: app.diff_session.is_some(),
        editor_config: app.editor_config,
        active_mode: app.env.mode,
        high_contrast: app.env.contrast == ContrastChoice::High,
        active_theme_id: app.env.theme_id(),
        macro_recording: app.macro_recorder.is_recording(),
        has_macro: app.macro_recorder.has_macro(),
        live_filter_open: app.live_filter.open,
        markdown_preview_open: active_md_mode == MarkdownViewMode::Split,
        markdown_live_open: active_md_mode == MarkdownViewMode::Live,
        markdown_style: app.prefs.markdown_style,
        rainbow_csv_enabled: app.prefs.rainbow_csv_enabled,
    };
    build_top_menu_items(menu_idx, &snap)
}

pub(crate) fn show_title_bar_slot(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let ctx = ui.ctx().clone();
    let managed_by = app.managed_by.clone();
    let palette = EditorPalette::resolve_from_ui(ui);

    let title_slot_rect = ui.available_rect_before_wrap();
    let screen = ctx.content_rect();
    let full_bar_rect = egui::Rect::from_min_max(
        egui::Pos2::new(screen.min.x, title_slot_rect.min.y - 2.0),
        egui::Pos2::new(screen.max.x, title_slot_rect.max.y + 2.0),
    );
    let title_inner = egui::Rect::from_min_max(
        egui::Pos2::new(screen.min.x + 4.0, title_slot_rect.min.y),
        egui::Pos2::new((screen.max.x - 4.0).max(screen.min.x + 4.0), title_slot_rect.max.y),
    );
    let trailing_reserve = if managed_by.is_some() { 260.0 } else { 156.0 };
    let max_tabs_w = (title_inner.width() - trailing_reserve).max(160.0);
    let active_doc_id = slot_active_doc_id(app, WindowSlot::Root);
    let has_other_windows = app.has_other_visible_windows(WindowSlot::Root);
    let active_drag = app.active_strip_drag_for_slot(&ctx, WindowSlot::Root);
    let mut tab_events: Vec<SplitUiEvent> = Vec::new();
    let mut measured_bar: Option<egui::Rect> = None;
    let mut measured_tabs: Vec<(DocumentId, egui::Rect)> = Vec::new();

    let out = ui
        .scope_builder(egui::UiBuilder::new().max_rect(title_inner).id_salt("textcraft_sheet_titlebar"), |ui| {
            TitleBar::new().show_fitted(
                ui,
                |ui, _| {
                    if !ui.is_sizing_pass() {
                        let bg_painter = ui.ctx().layer_painter(ui.layer_id());
                        bg_painter.rect_filled(full_bar_rect, 0.0, palette.stage_bg);
                    }
                    let tab_ctx = SplitRenderContext {
                        documents: app.engine.documents(),
                        palette: &palette,
                        config: app.editor_config,
                        search_matches: &[],
                        active_match: None,
                        search_doc_id: active_doc_id,
                        live_filter: None,
                        rainbow_csv_enabled: app.prefs.rainbow_csv_enabled,
                        settings: None,
                        git_diff: None,
                        git_blame: &[],
                    };
                    let bar_out = show_primary_tab_bar_in_titlebar(
                        ui,
                        max_tabs_w,
                        title_slot_rect.height().max(32.0),
                        &mut app.split,
                        &tab_ctx,
                        has_other_windows,
                        active_drag,
                    );
                    tab_events.extend(bar_out.events);
                    if !ui.is_sizing_pass() {
                        measured_bar = Some(bar_out.tab_bar_rect);
                        measured_tabs = bar_out.tab_rects;
                    }
                },
                |ui, _| {
                    if let Some(manager) = &managed_by {
                        let _ = Text::new(tr_fmt("Managed by {manager}", &[("manager", manager)])).shade(Shade::Faint).show(ui);
                    }
                },
            )
        })
        .inner;

    if let Some(local_bar) = measured_bar
        && let Some(root_rect) = app.root_screen_rect
        && !app.root_parked_capture
    {
        let origin = root_rect.min.to_vec2();
        let full_strip_screen = egui::Rect::from_min_max(
            egui::Pos2::new(root_rect.min.x, root_rect.min.y + local_bar.min.y),
            egui::Pos2::new(root_rect.max.x, root_rect.min.y + local_bar.max.y),
        );
        app.root_tab_bar_screen_rect = Some(full_strip_screen);
        app.root_tab_screen_rects = measured_tabs.into_iter().map(|(id, r)| (id, r.translate(origin))).collect();
    }

    apply_split_events(app, &ctx, WindowSlot::Root, tab_events);
    if out.close_requested && !app.close_root_and_promote_detached() {
        app.persist_state_now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn show_integrated_menu_bar(ui: &mut Ui, menu_rect: egui::Rect, app: &mut TextCraftApp, slot: WindowSlot, palette: &EditorPalette) {
    // Pure white Menu Bar seamlessly connected to the active tab above (Win11 Notepad style).
    ui.painter().rect_filled(menu_rect, 0.0, palette.card_bg);
    ui.painter().line_segment(
        [egui::Pos2::new(menu_rect.min.x, menu_rect.max.y - 0.5), egui::Pos2::new(menu_rect.max.x, menu_rect.max.y - 0.5)],
        egui::Stroke::new(1.0, palette.card_divider),
    );

    let ctx = ui.ctx().clone();
    let is_settings = slot_active_doc_id(app, slot) == Some(SETTINGS_DOC_ID);
    let md_controls =
        (!is_settings && app.diff_session.is_none() && slot_has_markdown_controls(app, slot)).then_some(WorkbenchViewControlsSnapshot {
            show_md_modes: true,
            md_mode: slot_markdown_mode(app, slot),
            focus_mode: app.markdown.as_deref().is_some_and(|m| m.focus_mode),
        });

    let center_y = menu_rect.center().y;
    let left_rect = egui::Rect::from_min_max(
        egui::Pos2::new(menu_rect.min.x + 8.0, menu_rect.min.y),
        egui::Pos2::new((menu_rect.max.x - 160.0).max(menu_rect.min.x + 120.0), menu_rect.max.y),
    );
    let right_rect = egui::Rect::from_min_max(
        egui::Pos2::new((menu_rect.max.x - 180.0).max(menu_rect.min.x), menu_rect.min.y),
        egui::Pos2::new((menu_rect.max.x - 8.0).max(menu_rect.min.x), menu_rect.max.y),
    );

    let mut chosen_action: Option<MenuAction> = None;
    let _ = ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center))
            .id_salt(("textcraft_sheet_menubar", slot.pane_id().0)),
        |ui| {
            if let Some(action) = show_unified_menu_bar_lazy(ui, &TOP_MENU_TITLES, center_y, palette, |idx| build_menu_items(app, slot, idx)) {
                chosen_action = Some(action);
            }
        },
    );

    let mut view_ctrl_event: Option<WorkbenchViewControlEvent> = None;
    if let Some(ctrl) = md_controls {
        let _ = ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(right_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center))
                .id_salt(("textcraft_sheet_menu_controls", slot.pane_id().0)),
            |ui| {
                if let Some(ev) = show_titlebar_workbench_controls(ui, center_y, &ctrl, palette) {
                    view_ctrl_event = Some(ev);
                }
            },
        );
    }

    if let Some(action) = chosen_action {
        app.focused_window = slot;
        if let Some(doc_id) = slot_active_doc_id(app, slot)
            && doc_id != SETTINGS_DOC_ID
        {
            app.sync_engine_to_doc(doc_id);
        }
        app.apply_menu_action(&ctx, action);
    }
    if let Some(ev) = view_ctrl_event {
        app.focused_window = slot;
        handle_workbench_view_control(app, slot, ev);
    }
}

fn show_integrated_status_bar(ui: &mut Ui, status_rect: egui::Rect, app: &mut TextCraftApp, slot: WindowSlot, palette: &EditorPalette) {
    let Some(doc) = slot_active_doc(app, slot) else {
        // Settings tab footer matching FigCraft `S2`: cool-slate bar + section summary + version.
        ui.painter().rect_filled(status_rect, 0.0, palette.stage_bg);
        ui.painter().line_segment(
            [egui::Pos2::new(status_rect.min.x, status_rect.min.y + 0.5), egui::Pos2::new(status_rect.max.x, status_rect.min.y + 0.5)],
            egui::Stroke::new(1.0, palette.card_divider),
        );
        let section_name = match app.settings_section {
            crate::settings_view::SettingsSection::Appearance => tr("Appearance"),
            crate::settings_view::SettingsSection::Editor => tr("Editor"),
            crate::settings_view::SettingsSection::Files => tr("Files & Saving"),
            crate::settings_view::SettingsSection::Shortcuts => tr("Shortcuts"),
            crate::settings_view::SettingsSection::System => tr("System & Updates"),
        };
        let left_text = format!("{} · {section_name}", tr("Settings"));
        let right_text = format!("TextCraft v{}", crate::updater::CURRENT_VERSION);
        ui.painter().text(
            egui::Pos2::new(status_rect.min.x + 14.0, status_rect.center().y),
            egui::Align2::LEFT_CENTER,
            left_text,
            crate::ui_kit::UiType::proportional(crate::ui_kit::UiType::STATUS),
            palette.text_muted,
        );
        ui.painter().text(
            egui::Pos2::new(status_rect.max.x - 14.0, status_rect.center().y),
            egui::Align2::RIGHT_CENTER,
            right_text,
            crate::ui_kit::UiType::proportional(crate::ui_kit::UiType::STATUS),
            palette.text_muted,
        );
        return;
    };
    let sel = doc.buffer.selections().primary();
    let markdown_stats = slot_has_markdown_controls(app, slot)
        .then(|| {
            app.markdown.as_deref().map(|m| {
                let s = m.stats_for(doc.id);
                (s.words, s.read_minutes)
            })
        })
        .flatten();
    let bookmarks: Vec<(usize, String)> = if doc.bookmarks.is_empty() {
        Vec::new()
    } else {
        doc.bookmarks.iter().map(|&line| (line, doc.buffer.line_without_eol(line).unwrap_or_default())).collect()
    };
    let snap = StatusBarSnapshot {
        caret: doc.buffer.char_to_position(sel.head).unwrap_or_default(),
        cursor_count: doc.buffer.selections().len(),
        selection_len: sel.len(),
        lines: doc.buffer.len_lines(),
        chars: doc.buffer.len_chars(),
        encoding: doc.encoding,
        line_ending: doc.buffer.line_ending(),
        language: &doc.syntax_name,
        has_path: doc.path.is_some(),
        read_only: doc.read_only,
        follow_tail: doc.follow_tail,
        large_file: app.editor_config.is_large_file_bytes(doc.buffer.len_bytes()),
        word_wrap: app.editor_config.word_wrap,
        zoom_pct: ((app.editor_config.font_size / 14.0) * 100.0).round() as u32,
        bookmarks: &bookmarks,
        macro_recording: app.macro_recorder.is_recording(),
        status_note: &app.status_note,
        unread_notifications: app.notifications.unread_count(),
        notification_drawer_open: app.notifications.is_drawer_open(),
        active_task_progress: app.notifications.active_progress(),
        markdown_stats,
        git_branch: if app.editor_config.show_git_gutter { app.git_cache.branch_summary(doc.id) } else { None },
    };

    let status_ev = ui
        .scope_builder(egui::UiBuilder::new().max_rect(status_rect).id_salt(("textcraft_sheet_statusbar", slot.pane_id().0)), |ui| {
            ui.set_clip_rect(status_rect);
            show_status_bar(ui, &snap, palette)
        })
        .inner;

    if let Some(event) = status_ev {
        app.focused_window = slot;
        if let Some(doc_id) = slot_active_doc_id(app, slot)
            && doc_id != SETTINGS_DOC_ID
        {
            app.sync_engine_to_doc(doc_id);
        }
        match event {
            StatusBarEvent::RunCommand(cmd) => app.run_command(cmd),
            StatusBarEvent::ToggleWordWrap => {
                app.editor_config.word_wrap = !app.editor_config.word_wrap;
                app.settings_dirty = true;
                app.diagnostics.record(LogCategory::UiAction, "view.word_wrap", format!("word_wrap={}", app.editor_config.word_wrap));
            }
            StatusBarEvent::ToggleFollowTail => {
                let ctx = ui.ctx().clone();
                app.apply_menu_action(&ctx, MenuAction::ToggleFollowTail);
            }
            StatusBarEvent::ToggleNotificationCenter => {
                app.notifications.toggle_drawer();
            }
            StatusBarEvent::JumpToLine(line) => {
                jump_to_line(app, line);
            }
        }
    }
}

fn show_external_change_banner(ui: &mut Ui, app: &mut TextCraftApp) {
    if app.externally_changed.is_empty() {
        return;
    }
    let Some(canon) = app.active_doc_canonical_path() else {
        return;
    };
    if !app.externally_changed.contains(&canon) {
        return;
    }
    let encoding = app.engine.active_document().map_or(TextEncoding::Utf8, |d| d.encoding);
    let mut reload = false;
    let mut keep = false;
    let _ = Bar::new("External File Change", BarKind::Options).show(ui, |ui, _| {
        let _ = Text::new("This file was modified outside TextCraft.").show(ui);
        if Button::new("Reload from Disk").variant(Variant::PRIMARY).show(ui).clicked() {
            reload = true;
        }
        if Button::new("Keep Current").show(ui).clicked() {
            keep = true;
        }
    });
    if reload {
        app.run_command(Command::ReopenWithEncoding { encoding });
        let _ = app.externally_changed.remove(&canon);
    } else if keep {
        let _ = app.externally_changed.remove(&canon);
    }
}

pub(crate) fn workbench_body(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let palette = EditorPalette::resolve_from_ui(ui);
    palette.apply_egui_visuals(ui.ctx());

    let total_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() {
        let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
        return;
    }

    let egui_ctx = ui.ctx().clone();
    let body_sheet_rect = total_rect;
    ui.painter().rect_filled(body_sheet_rect, 0.0, palette.card_bg);

    // Row 2: Pure-white Menu Bar seamlessly connected to the Top Tab Bar above (`MENU_BAR_HEIGHT`).
    let menu_rect = egui::Rect::from_min_max(
        body_sheet_rect.min,
        egui::Pos2::new(body_sheet_rect.max.x, (body_sheet_rect.min.y + MENU_BAR_HEIGHT).min(body_sheet_rect.max.y)),
    );
    show_integrated_menu_bar(ui, menu_rect, app, WindowSlot::Root, &palette);

    // Row 4 (optional): Minimal bottom Status Bar.
    let status_h = if app.prefs.show_status_bar { INTEGRATED_STATUS_HEIGHT } else { 0.0 };
    let middle_bottom = (body_sheet_rect.max.y - status_h).max(menu_rect.max.y);
    let status_rect = (status_h > 0.0).then(|| egui::Rect::from_min_max(egui::Pos2::new(body_sheet_rect.min.x, middle_bottom), body_sheet_rect.max));
    let middle_rect =
        egui::Rect::from_min_max(egui::Pos2::new(body_sheet_rect.min.x, menu_rect.max.y), egui::Pos2::new(body_sheet_rect.max.x, middle_bottom));

    // Row 3: Middle content area (Diff viewer, or flush editor/Markdown/Settings).
    let _ = ui.scope_builder(egui::UiBuilder::new().max_rect(middle_rect).id_salt("textcraft_sheet_middle"), |ui| {
        ui.set_clip_rect(middle_rect);
        if let Some(session) = app.diff_session.as_mut() {
            if let Some(ev) = show_diff_viewer(ui, session, app.editor_config.font_size, &palette) {
                match ev {
                    DiffUiEvent::Close => {
                        app.diff_session = None;
                        app.status_note = String::from("Closed diff viewer");
                    }
                    DiffUiEvent::CopyPatch(patch) => {
                        ui.ctx().copy_text(patch);
                        app.status_note = tr("Copied unified patch to clipboard").to_owned();
                        app.notifications.push_success(tr("Copied patch"), tr("Unified diff patch copied to clipboard."));
                    }
                    DiffUiEvent::ApplyMergedRight(merged) => {
                        app.run_command(Command::ReplaceAllText { text: merged });
                        app.notifications.push_success(tr("Merged hunk"), tr("Applied diff hunk to active document (Ctrl+Z to undo)."));
                    }
                }
            }
            return;
        }

        show_external_change_banner(ui, app);
        sync_markdown_cache_for_slot(app, &egui_ctx, WindowSlot::Root);

        if let Some(doc_id) = slot_active_doc_id(app, WindowSlot::Root)
            && doc_id != SETTINGS_DOC_ID
            && let Some(doc) = app.engine.documents().iter().find(|d| d.id == doc_id)
        {
            let total_lines = doc.buffer.len_lines();
            app.live_filter.sync_for_document(doc_id, &doc.buffer);
            if let Some(ev) = show_live_filter_bar(ui, &mut app.live_filter, total_lines, &palette) {
                match ev {
                    LiveFilterEvent::ExtractToNewTab => {
                        let query = app.live_filter.query.clone();
                        let options = app.live_filter.search_options();
                        app.run_command(Command::ExtractMatchingLines { query, options, include_line_numbers: true });
                    }
                    LiveFilterEvent::Close => {
                        app.live_filter.open = false;
                    }
                }
            }
        }

        let search_doc_id = slot_active_doc_id(app, WindowSlot::Root);
        if search_doc_id == Some(SETTINGS_DOC_ID) && app.shell_status.is_none() {
            app.shell_status = Some(query_shell_integration_status());
        }
        let shell_status = app.shell_status.clone().unwrap_or(ShellIntegrationStatus::NotRegistered);
        let events = render_viewport_for_slot(ui, app, WindowSlot::Root, &palette, search_doc_id, shell_status);
        apply_split_events(app, &egui_ctx, WindowSlot::Root, events);
    });

    if let Some(sr) = status_rect {
        show_integrated_status_bar(ui, sr, app, WindowSlot::Root, &palette);
    }

    let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
}

fn sync_markdown_cache_for_slot(app: &mut TextCraftApp, ctx: &egui::Context, slot: WindowSlot) {
    let active_has_md = slot_has_markdown_controls(app, slot);
    let any_md_doc = app
        .engine
        .documents()
        .iter()
        .any(|d| app.markdown.as_deref().map_or_else(|| MarkdownWorkbench::is_markdown_doc(d), |m| m.has_controls_for(d)));
    if !any_md_doc {
        if let Some(mut md) = app.markdown.take() {
            md.evict_caches();
        }
    } else if active_has_md {
        let _ = app.ensure_markdown_workbench();
        let active_id = slot_active_doc_id(app, slot);
        if let Some(doc_id) = active_id
            && let Some(doc) = app.engine.documents().iter().find(|d| d.id == doc_id)
            && let Some(md) = app.markdown.as_mut()
        {
            md.ensure_synced(ctx, doc);
        }
    }
}

/// Renders one live secondary in-process OS window with the exact same Windows 11 Notepad
/// minimal chrome (Top Tab Bar + concave fillet fusion + Menu Bar + Editor/Markdown + Status Bar).
pub(crate) fn render_detached_window_ui(ui: &mut Ui, app: &mut TextCraftApp, det_id: u64) {
    let ctx = ui.ctx().clone();
    let (is_focused, primary_down, vp_rect, maximized, os_close) = ctx.input(|i| {
        (
            i.focused,
            i.pointer.primary_down(),
            i.viewport().inner_rect.or(i.viewport().outer_rect),
            i.viewport().maximized.unwrap_or(false),
            i.viewport().close_requested(),
        )
    });

    let Some(det_idx) = app.detached_windows.iter().position(|w| w.id == det_id) else {
        return;
    };
    app.detached_windows[det_idx].last_primary_down = primary_down;
    if !app.detached_windows[det_idx].opened {
        app.detached_windows[det_idx].opened = true;
        ctx.request_repaint_of(app.detached_windows[det_idx].viewport_id);
    }
    if app.detached_windows[det_idx].hidden_capture_holder {
        return;
    }
    app.detached_windows[det_idx].maximized = maximized;
    if let Some(r) = vp_rect {
        app.detached_windows[det_idx].last_screen_rect = Some(r);
    }
    if os_close {
        app.detached_windows[det_idx].close_requested = true;
        return;
    }
    if app.detached_windows[det_idx].pending_focus {
        app.detached_windows[det_idx].pending_focus = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    let slot = WindowSlot::Detached(det_id);
    if is_focused {
        app.focused_window = slot;
        if let Some(doc_id) = slot_active_doc_id(app, slot)
            && doc_id != SETTINGS_DOC_ID
        {
            app.sync_engine_to_doc(doc_id);
        }
        app.handle_dropped_files(&ctx);
        app.handle_global_shortcuts(&ctx);
    }

    let palette = EditorPalette::resolve_from_env(&app.env, &ctx);
    palette.apply_egui_visuals(&ctx);

    let mut tab_events: Vec<SplitUiEvent> = Vec::new();
    let _ = egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
        let screen = ui.max_rect();
        ui.painter().rect_filled(screen, 0.0, palette.card_bg);

        // Row 1: Cool-gray TitleBar hosting the Top Tab Bar, draggable empty strip, and Win11 caption buttons.
        let title_rect =
            egui::Rect::from_min_max(screen.min, egui::Pos2::new(screen.max.x, (screen.min.y + DETACHED_TITLEBAR_HEIGHT).min(screen.max.y)));
        tab_events.extend(render_detached_titlebar(ui, app, det_id, title_rect, maximized, &palette));

        // Row 2: Pure-white Menu Bar seamlessly connected to the active tab above.
        let menu_rect = egui::Rect::from_min_max(
            egui::Pos2::new(screen.min.x, title_rect.max.y),
            egui::Pos2::new(screen.max.x, (title_rect.max.y + MENU_BAR_HEIGHT).min(screen.max.y)),
        );
        show_integrated_menu_bar(ui, menu_rect, app, slot, &palette);

        // Row 1↔2 seamless 7px concave fillet fusion.
        paint_connected_tab_seam(ui.painter(), screen, menu_rect.min.y, crate::split::active_primary_tab_bridge(&ctx), &palette);

        // Row 4 (optional): Minimal bottom Status Bar.
        let status_h = if app.prefs.show_status_bar { INTEGRATED_STATUS_HEIGHT } else { 0.0 };
        let middle_bottom = (screen.max.y - status_h).max(menu_rect.max.y);
        let status_rect = (status_h > 0.0).then(|| egui::Rect::from_min_max(egui::Pos2::new(screen.min.x, middle_bottom), screen.max));
        let middle_rect = egui::Rect::from_min_max(egui::Pos2::new(screen.min.x, menu_rect.max.y), egui::Pos2::new(screen.max.x, middle_bottom));

        // Row 3: Editor / Markdown / Settings canvas.
        sync_markdown_cache_for_slot(app, &ctx, slot);
        let search_doc_id = slot_active_doc_id(app, slot);
        if search_doc_id == Some(SETTINGS_DOC_ID) && app.shell_status.is_none() {
            app.shell_status = Some(query_shell_integration_status());
        }
        let shell_status = app.shell_status.clone().unwrap_or(ShellIntegrationStatus::NotRegistered);
        let body_events = ui
            .scope_builder(egui::UiBuilder::new().max_rect(middle_rect).id_salt(("detached_middle", det_id)), |ui| {
                ui.set_clip_rect(middle_rect);
                render_viewport_for_slot(ui, app, slot, &palette, search_doc_id, shell_status)
            })
            .inner;
        tab_events.extend(body_events);

        if let Some(sr) = status_rect {
            show_integrated_status_bar(ui, sr, app, slot, &palette);
        }

        handle_detached_window_resize_edges(ui, screen, maximized);
        paint_detached_window_outer_border(ui.painter(), screen, maximized, &palette);
    });
    apply_split_events(app, &ctx, slot, tab_events);
}

fn render_detached_titlebar(
    ui: &mut Ui,
    app: &mut TextCraftApp,
    det_id: u64,
    title_rect: egui::Rect,
    maximized: bool,
    palette: &EditorPalette,
) -> Vec<SplitUiEvent> {
    let ctx = ui.ctx().clone();
    let slot = WindowSlot::Detached(det_id);
    ui.painter().rect_filled(title_rect, 0.0, palette.stage_bg);

    let caption_w = 138.0_f32;
    let tabs_max_w = (title_rect.width() - caption_w - 16.0).max(160.0);
    let has_other_windows = app.has_other_visible_windows(slot);
    let active_doc_id = slot_active_doc_id(app, slot);
    let active_drag = app.active_strip_drag_for_slot(&ctx, slot);

    let Some(det_idx) = app.detached_windows.iter().position(|w| w.id == det_id) else {
        return Vec::new();
    };
    let tabs_area = egui::Rect::from_min_max(
        egui::Pos2::new(title_rect.min.x + 4.0, title_rect.min.y),
        egui::Pos2::new((title_rect.max.x - caption_w).max(title_rect.min.x + 120.0), title_rect.max.y),
    );
    let bar_out = ui
        .scope_builder(egui::UiBuilder::new().max_rect(tabs_area).id_salt(("detached_tabbar", det_id)), |ui| {
            let tab_ctx = SplitRenderContext {
                documents: app.engine.documents(),
                palette,
                config: app.editor_config,
                search_matches: &[],
                active_match: None,
                search_doc_id: active_doc_id,
                live_filter: None,
                rainbow_csv_enabled: app.prefs.rainbow_csv_enabled,
                settings: None,
                git_diff: None,
                git_blame: &[],
            };
            show_primary_tab_bar_in_titlebar(
                ui,
                tabs_max_w,
                title_rect.height(),
                &mut app.detached_windows[det_idx].split,
                &tab_ctx,
                has_other_windows,
                active_drag,
            )
        })
        .inner;

    // Record screen-space tab bar & individual tab rects for 1:1 live magnetic re-attach.
    if let Some(win_rect) = app.detached_windows[det_idx].last_screen_rect {
        let origin = win_rect.min.to_vec2();
        let full_strip_screen = egui::Rect::from_min_max(
            egui::Pos2::new(win_rect.min.x, win_rect.min.y + title_rect.min.y),
            egui::Pos2::new(win_rect.max.x, win_rect.min.y + title_rect.max.y),
        );
        app.detached_windows[det_idx].last_tab_bar_screen_rect = Some(full_strip_screen);
        app.detached_windows[det_idx].last_tab_screen_rects = bar_out.tab_rects.into_iter().map(|(id, r)| (id, r.translate(origin))).collect();
    }

    // Empty draggable titlebar strip right of tabs (OS drag + double-click maximize/restore).
    let drag_left = bar_out.tab_bar_rect.max.x.min(title_rect.max.x - caption_w);
    let drag_rect = egui::Rect::from_min_max(
        egui::Pos2::new(drag_left, title_rect.min.y),
        egui::Pos2::new((title_rect.max.x - caption_w).max(drag_left), title_rect.max.y),
    );
    if drag_rect.width() > 4.0 {
        let drag_resp = ui.interact(drag_rect, ui.make_persistent_id(("detached_drag_band", det_id)), egui::Sense::click_and_drag());
        if drag_resp.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        } else if drag_resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    let cap = paint_detached_caption_buttons(ui, title_rect, maximized, palette);
    if cap.minimize {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
    if cap.toggle_maximize {
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
    if cap.close {
        app.detached_windows[det_idx].close_requested = true;
    }

    bar_out.events
}

fn apply_split_events(app: &mut TextCraftApp, ctx: &egui::Context, slot: WindowSlot, events: Vec<SplitUiEvent>) {
    for event in events {
        match event {
            SplitUiEvent::SelectTab { pane, doc_id } => {
                app.focused_window = slot;
                if let Some(ws) = app.workspace_for_slot_mut(slot) {
                    ws.select_doc_in_pane(pane, doc_id);
                }
                if doc_id != SETTINGS_DOC_ID {
                    app.sync_engine_to_doc(doc_id);
                }
            }
            SplitUiEvent::CloseTab { pane, doc_id } => {
                app.focused_window = slot;
                app.request_close_tab(pane, doc_id);
            }
            SplitUiEvent::TogglePinTab(doc_id) => {
                if let Some(ws) = app.workspace_for_slot_mut(slot) {
                    let _ = ws.toggle_pin(doc_id);
                }
            }
            SplitUiEvent::BeginLiveTabDrag { pane, doc_id, grab_offset_x } => {
                let drag_slot = app.slot_for_pane(pane);
                app.begin_live_tab_drag(ctx, drag_slot, doc_id, grab_offset_x);
            }
            SplitUiEvent::NewTabInPane(_) => {
                app.focused_window = slot;
                app.run_command(Command::NewTab);
            }
            SplitUiEvent::TabContext { action, .. } => {
                app.focused_window = slot;
                apply_tab_context_action(app, ctx, slot, action);
            }
            SplitUiEvent::TabBarContext { action, .. } => {
                app.focused_window = slot;
                apply_tab_bar_context_action(app, ctx, slot, action);
            }
            SplitUiEvent::Editor { doc_id, action, .. } => {
                app.focused_window = slot;
                app.sync_engine_to_doc(doc_id);
                apply_editor_action(app, ctx, action);
            }
            SplitUiEvent::Settings(action) => app.apply_settings_action(ctx, action),
            SplitUiEvent::Markdown { doc_id, event, .. } => {
                app.focused_window = slot;
                app.sync_engine_to_doc(doc_id);
                handle_markdown_event(app, ctx, event);
            }
            SplitUiEvent::MdSplitRatioChanged(ratio) => {
                app.md_split_ratio = ratio.clamp(0.22, 0.78);
                let next_permille = (app.md_split_ratio * 1000.0).round().clamp(220.0, 780.0) as u16;
                if app.prefs.md_split_ratio_permille != next_permille {
                    app.prefs.md_split_ratio_permille = next_permille;
                    app.settings_dirty = true;
                }
            }
        }
    }
}

fn apply_editor_action(app: &mut TextCraftApp, ctx: &egui::Context, action: EditorAction) {
    match action {
        EditorAction::ReplaceRange { start, end, text } => app.run_command(Command::ReplaceRange { start, end, text }),
        EditorAction::EditSelections(text) => app.run_command(Command::EditSelections { text }),
        EditorAction::EditSelectionsPerCursor(texts) => app.run_command(Command::EditSelectionsPerCursor { texts }),
        EditorAction::DeleteSelections { backward } => app.run_command(Command::DeleteSelections { backward }),
        EditorAction::IndentLines { outdent } => {
            app.run_command(Command::IndentLines { tab_width: app.editor_config.tab_width, expand_tabs: app.editor_config.expand_tabs, outdent })
        }
        EditorAction::SetSelection(selection) => {
            let cmd = Command::SetSelection { selection };
            if app.macro_recorder.is_recording() {
                app.macro_recorder.record_command(&cmd, app.engine.active_document());
            }
            let _ = app.engine.execute(cmd);
        }
        EditorAction::SetSelections(selections) => app.run_command(Command::SetSelections { selections }),
        EditorAction::ToggleBookmark(line) => app.run_command(Command::ToggleBookmark { line }),
        EditorAction::ToggleFold(line) => app.run_command(Command::ToggleFold { line }),
        EditorAction::Undo => app.run_command(Command::Undo),
        EditorAction::Redo => app.run_command(Command::Redo),
        EditorAction::Context(ctx_action) => match ctx_action {
            EditorContextAction::MarkdownFormat(action) => app.apply_markdown_format(action),
            EditorContextAction::Undo => app.run_command(Command::Undo),
            EditorContextAction::Redo => app.run_command(Command::Redo),
            EditorContextAction::Cut | EditorContextAction::Copy | EditorContextAction::SelectAll => {}
            EditorContextAction::Find => app.open_find_with_selection(false),
            EditorContextAction::Replace => app.open_find_with_selection(true),
            EditorContextAction::DuplicateLines => app.run_command(Command::DuplicateLines),
            EditorContextAction::DeleteLines => app.run_command(Command::DeleteLines),
            EditorContextAction::ToggleComment => app.run_command(Command::ToggleLineComment),
            EditorContextAction::Uppercase => app.run_command(Command::TransformCase { uppercase: true }),
            EditorContextAction::Lowercase => app.run_command(Command::TransformCase { uppercase: false }),
            EditorContextAction::ToggleBookmark => app.apply_menu_action(ctx, MenuAction::ToggleBookmarkAtCaret),
            EditorContextAction::ToggleFold => app.apply_menu_action(ctx, MenuAction::ToggleFoldAtCaret),
            EditorContextAction::ToggleWordWrap => app.apply_menu_action(ctx, MenuAction::ToggleWordWrap),
            EditorContextAction::ToggleReadOnly => {
                let next = !app.engine.active_document().is_some_and(|d| d.read_only);
                app.run_command(Command::SetReadOnly { read_only: next });
            }
        },
    }
}

fn apply_tab_context_action(app: &mut TextCraftApp, ctx: &egui::Context, slot: WindowSlot, action: TabContextAction) {
    match action {
        TabContextAction::TogglePin(id) => {
            if let Some(ws) = app.workspace_for_slot_mut(slot) {
                let _ = ws.toggle_pin(id);
            }
        }
        TabContextAction::MoveToNewWindow(id) => {
            let source_rect = match slot {
                WindowSlot::Root => app.root_screen_rect,
                WindowSlot::Detached(det_id) => app.detached_windows.iter().find(|w| w.id == det_id).and_then(|w| w.last_screen_rect),
            };
            let maximized = match slot {
                WindowSlot::Root => ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
                WindowSlot::Detached(det_id) => app.detached_windows.iter().find(|w| w.id == det_id).is_some_and(|w| w.maximized),
            };
            let pos = source_rect.map_or(egui::Pos2::new(140.0, 96.0), |r| egui::Pos2::new(r.min.x + 36.0, r.min.y + 32.0));
            let size = detached_window_size_from_source(source_rect, maximized);
            let _ = app.spawn_detached_window(slot, id, pos, size, false);
        }
        TabContextAction::MergeIntoPeerWindow(id) => {
            merge_tab_via_context_menu(app, ctx, slot, id);
        }
        TabContextAction::Close(id) => {
            app.request_close_tab(slot.pane_id(), id);
        }
        TabContextAction::CloseOthers(keep_id) => {
            let to_close: Vec<DocumentId> = app
                .workspace_for_slot(slot)
                .map(|ws| ws.tabs().iter().copied().filter(|&id| id != keep_id && !ws.is_pinned(id)).collect())
                .unwrap_or_default();
            for id in to_close {
                app.request_close_tab(slot.pane_id(), id);
            }
        }
        TabContextAction::CloseToRight(pivot_id) => {
            let to_close: Vec<DocumentId> = app
                .workspace_for_slot(slot)
                .and_then(|ws| {
                    let pos = ws.tabs().iter().position(|&id| id == pivot_id)?;
                    Some(ws.tabs().iter().skip(pos + 1).copied().filter(|&id| !ws.is_pinned(id)).collect())
                })
                .unwrap_or_default();
            for id in to_close {
                app.request_close_tab(slot.pane_id(), id);
            }
        }
        TabContextAction::CloseAll => {
            let to_close: Vec<DocumentId> = app.workspace_for_slot(slot).map(|ws| ws.tabs().to_vec()).unwrap_or_default();
            for id in to_close {
                app.request_close_tab(slot.pane_id(), id);
            }
        }
        TabContextAction::Save(id) => {
            app.sync_engine_to_doc(id);
            app.apply_menu_action(ctx, MenuAction::SaveSmart);
        }
        TabContextAction::SaveAs(id) => {
            app.sync_engine_to_doc(id);
            app.apply_menu_action(ctx, MenuAction::SaveAsDialog);
        }
        TabContextAction::CompareWithActive(id) => app.compare_active_with_tab(id),
        TabContextAction::CompareWithDisk(id) => {
            app.sync_engine_to_doc(id);
            app.compare_active_with_disk();
        }
        TabContextAction::CopyPath(id) => {
            if let Some(path) = app.engine.documents().iter().find(|d| d.id == id).and_then(|d| d.path.as_ref()) {
                ctx.copy_text(path.display().to_string());
                app.status_note = String::from("Copied full file path");
            }
        }
        TabContextAction::CopyFileName(id) => {
            if let Some(title) = app.engine.documents().iter().find(|d| d.id == id).map(|d| d.title.clone()) {
                ctx.copy_text(title);
                app.status_note = String::from("Copied file name");
            }
        }
        TabContextAction::RevealInExplorer(id) => {
            if let Some(path) = app.engine.documents().iter().find(|d| d.id == id).and_then(|d| d.path.as_ref()) {
                reveal_in_file_explorer(path);
            }
        }
        TabContextAction::ToggleReadOnly(id) => {
            app.sync_engine_to_doc(id);
            let next = !app.engine.active_document().is_some_and(|d| d.read_only);
            app.run_command(Command::SetReadOnly { read_only: next });
        }
    }
}

fn merge_tab_via_context_menu(app: &mut TextCraftApp, ctx: &egui::Context, slot: WindowSlot, doc_id: DocumentId) {
    let target = match slot {
        WindowSlot::Root => app.detached_windows.iter().find(|w| !w.hidden_capture_holder).map(|w| WindowSlot::Detached(w.id)),
        WindowSlot::Detached(_) => Some(WindowSlot::Root),
    };
    let Some(target_slot) = target else {
        return;
    };
    if !app.transfer_tab_between_windows(slot, target_slot, doc_id, None) {
        return;
    }
    match slot {
        WindowSlot::Detached(det_id) => {
            if app.detached_windows.iter().any(|w| w.id == det_id && w.split.tab_count() == 0) {
                app.detached_windows.retain(|w| w.id != det_id);
            }
        }
        WindowSlot::Root => {
            if app.split.tab_count() == 0
                && let Some(idx) = app.detached_windows.iter().position(|w| !w.hidden_capture_holder)
            {
                let _ = app.promote_detached_to_root(idx);
            }
        }
    }
    app.focused_window = target_slot;
    ctx.send_viewport_cmd_to(target_slot.viewport_id(), egui::ViewportCommand::Focus);
}

fn apply_tab_bar_context_action(app: &mut TextCraftApp, ctx: &egui::Context, slot: WindowSlot, action: TabBarContextAction) {
    match action {
        TabBarContextAction::NewTab => app.run_command(Command::NewTab),
        TabBarContextAction::OpenFile => app.spawn_open_dialog(ctx),
        TabBarContextAction::OpenSettings => app.apply_menu_action(ctx, MenuAction::OpenSettings),
        TabBarContextAction::CloseAllTabs => apply_tab_context_action(app, ctx, slot, TabContextAction::CloseAll),
    }
}

fn handle_workbench_view_control(app: &mut TextCraftApp, slot: WindowSlot, ev: WorkbenchViewControlEvent) {
    match ev {
        WorkbenchViewControlEvent::SetMarkdownMode(mode) => {
            if let Some(doc_id) = slot_active_doc_id(app, slot)
                && doc_id != SETTINGS_DOC_ID
            {
                let pane_id = slot.pane_id().0;
                let md = app.ensure_markdown_workbench();
                md.set_mode_for_pane(pane_id, doc_id, mode);
            }
        }
        WorkbenchViewControlEvent::ToggleFocusMode => {
            if let Some(md) = app.markdown.as_mut() {
                md.focus_mode = !md.focus_mode;
            }
        }
    }
}

fn render_viewport_for_slot(
    ui: &mut Ui,
    app: &mut TextCraftApp,
    slot: WindowSlot,
    palette: &EditorPalette,
    search_doc_id: Option<DocumentId>,
    shell_status: ShellIntegrationStatus,
) -> Vec<SplitUiEvent> {
    let total_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() {
        let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
        return Vec::new();
    }

    ui.painter().rect_filled(total_rect, 0.0, palette.editor_bg);
    let md_style = app.prefs.markdown_style;

    let is_settings = slot_active_doc_id(app, slot) == Some(SETTINGS_DOC_ID);
    let settings_snap = is_settings.then(|| SettingsSnapshot {
        active_section: app.settings_section,
        language: crate::i18n::language_pref(),
        theme_id: app.env.theme_id().clone(),
        mode: app.env.mode,
        contrast: app.env.contrast,
        accent_preset: app.accent_preset.clone(),
        density: app.env.density,
        font_family: app.font_family.clone(),
        editor: app.editor_config,
        prefs: app.prefs.clone(),
        display: app.display.snapshot(),
        keymap: app.keymap.clone(),
        recent_files_count: app.recent_files.len(),
        shell_status,
        shell_feedback: app.shell_feedback.clone(),
    });

    // Refresh non-blocking v2.0 Git baseline & revision-cached line diff for the active slot doc.
    if (app.editor_config.show_git_gutter || app.editor_config.show_git_blame)
        && let Some(active_id) = slot_active_doc_id(app, slot)
        && active_id != SETTINGS_DOC_ID
        && let Some(doc) = app.engine.documents().iter().find(|d| d.id == active_id)
        && let Some(path) = doc.path.as_deref()
    {
        let rev = doc.buffer.revision();
        app.git_cache.ensure_loaded(ui.ctx(), active_id, path, app.editor_config.show_git_blame);
        let _ = app.git_cache.diff_for(active_id, rev, || doc.buffer.text());
    }
    let active_git_id = slot_active_doc_id(app, slot).filter(|&id| id != SETTINGS_DOC_ID);
    let git_diff_ref = active_git_id.and_then(|id| {
        if !app.editor_config.show_git_gutter {
            return None;
        }
        let doc = app.engine.documents().iter().find(|d| d.id == id)?;
        let rev = doc.buffer.revision();
        app.git_cache.diff_for(id, rev, || doc.buffer.text()).cloned()
    });
    let git_blame_slice = active_git_id.filter(|_| app.editor_config.show_git_blame).map_or(&[][..], |id| app.git_cache.blame_for(id));

    let live_filter = search_doc_id.and_then(|id| app.live_filter.active_lines_for(id).map(|lines| (id, lines)));
    let split_ctx = SplitRenderContext {
        documents: app.engine.documents(),
        palette,
        config: app.editor_config,
        search_matches: &app.find_replace.matches,
        active_match: app.find_replace.active_match,
        search_doc_id,
        live_filter,
        rainbow_csv_enabled: app.prefs.rainbow_csv_enabled,
        settings: settings_snap,
        git_diff: git_diff_ref.as_ref(),
        git_blame: git_blame_slice,
    };

    let mut md_host =
        app.markdown.as_deref_mut().map(|workbench| SplitMarkdownHost { workbench, style: md_style, md_split_ratio: &mut app.md_split_ratio });
    let events = match slot {
        WindowSlot::Root => {
            ui.scope_builder(egui::UiBuilder::new().max_rect(total_rect).id_salt("textcraft_main_split_pane"), |ui| {
                ui.set_clip_rect(total_rect);
                show_split_workspace(ui, &mut app.split, &split_ctx, md_host.as_mut())
            })
            .inner
        }
        WindowSlot::Detached(det_id) => {
            if let Some(det_idx) = app.detached_windows.iter().position(|w| w.id == det_id) {
                ui.scope_builder(egui::UiBuilder::new().max_rect(total_rect).id_salt(("textcraft_detached_split_pane", det_id)), |ui| {
                    ui.set_clip_rect(total_rect);
                    show_split_workspace(ui, &mut app.detached_windows[det_idx].split, &split_ctx, md_host.as_mut())
                })
                .inner
            } else {
                Vec::new()
            }
        }
    };

    let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
    events
}

pub(crate) const MIN_FONT_SIZE: f32 = 10.0;
pub(crate) const MAX_FONT_SIZE: f32 = 48.0;
pub(crate) const DEFAULT_FONT_SIZE: f32 = 14.0;
pub(crate) const FONT_ZOOM_STEP: f32 = 0.5;
/// Accumulated `ln(zoom_delta)` threshold matching one discrete mouse wheel detent (`0.5 pt`).
const ZOOM_WHEEL_NOTCH_LN: f32 = 0.22;

/// Smoothly accumulates `egui`'s per-frame `zoom_delta()` (which is animated across multiple frames
/// per wheel tick) and emits clean `0.5 pt` steps strictly within `10.0..=48.0 pt`.
pub(crate) fn accumulate_zoom_wheel_step(current_pt: f32, accum: &mut f32, zoom_delta: f32) -> Option<f32> {
    if !zoom_delta.is_finite() || (zoom_delta - 1.0).abs() <= 1e-4 {
        *accum *= 0.5;
        if accum.abs() < 0.01 {
            *accum = 0.0;
        }
        return None;
    }
    let ln_delta = zoom_delta.max(0.01).ln();
    if *accum != 0.0 && accum.signum() != ln_delta.signum() {
        *accum = 0.0;
    }
    *accum += ln_delta;
    if accum.abs() < ZOOM_WHEEL_NOTCH_LN {
        return None;
    }
    let raw_steps = (*accum / ZOOM_WHEEL_NOTCH_LN).trunc();
    let clamped_steps = raw_steps.clamp(-2.0, 2.0);
    *accum -= clamped_steps * ZOOM_WHEEL_NOTCH_LN;
    let next = (((current_pt + clamped_steps * FONT_ZOOM_STEP) * 2.0).round() / 2.0).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
    ((next - current_pt).abs() > 0.01).then_some(next)
}

impl TextCraftApp {
    pub(crate) fn apply_markdown_format(&mut self, action: MarkdownFormatAction) {
        let pane_id = self.focused_workspace().active_pane().0;
        let live_event = if let Some(doc) = self.engine.active_document()
            && let Some(md) = self.markdown.as_mut()
            && md.mode_for_pane(pane_id, doc.id) == MarkdownViewMode::Live
        {
            md.apply_live_format(pane_id, doc, action)
        } else {
            None
        };
        if let Some(ev) = live_event {
            apply_markdown_buffer_event(self, ev);
            return;
        }
        let Some(doc) = self.engine.active_document() else {
            return;
        };
        let sel = doc.buffer.selections().primary();
        let selected = if sel.is_empty() { String::new() } else { doc.buffer.slice(sel.start(), sel.end()).unwrap_or_default() };
        let replacement = apply_format_to_selection(action, &selected);
        self.run_command(Command::EditSelections { text: replacement });
    }
}

fn apply_markdown_buffer_event(app: &mut TextCraftApp, event: MarkdownWorkbenchEvent) {
    match event {
        MarkdownWorkbenchEvent::ToggleCheckbox { line } => {
            if let Some(doc) = app.engine.active_document()
                && let Some(raw_line) = doc.buffer.line_without_eol(line)
                && let Some(updated) = toggle_task_checkbox_in_line(&raw_line)
                && let Ok(start) = doc.buffer.line_to_char(line)
            {
                let end = start + raw_line.chars().count();
                app.run_command(Command::ReplaceRange { start, end, text: updated });
            }
        }
        MarkdownWorkbenchEvent::ReplaceLineRange { start_line, end_line, new_text } => {
            if let Some(doc) = app.engine.active_document() {
                let total_lines = doc.buffer.len_lines().max(1);
                let clamped_start = start_line.min(total_lines.saturating_sub(1));
                if let Ok(start) = doc.buffer.line_to_char(clamped_start) {
                    let clamped_end_line = end_line.min(total_lines.saturating_sub(1));
                    let end_line_start = doc.buffer.line_to_char(clamped_end_line).unwrap_or(start);
                    let end_line_len = doc.buffer.line_len_chars_without_eol(clamped_end_line).unwrap_or(0);
                    let end = end_line_start.saturating_add(end_line_len).min(doc.buffer.len_chars());
                    let eol = doc.buffer.line_ending().as_str();
                    let normalized = if eol == "\n" { new_text } else { new_text.replace('\n', eol) };
                    app.run_command(Command::ReplaceRange { start, end, text: normalized });
                }
            }
        }
        MarkdownWorkbenchEvent::DeleteLineRange { start_line, end_line } => {
            if let Some(doc) = app.engine.active_document() {
                let total_lines = doc.buffer.len_lines();
                if total_lines > 0 && start_line < total_lines {
                    let clamped_end = end_line.min(total_lines.saturating_sub(1));
                    let mut start = doc.buffer.line_to_char(start_line).unwrap_or(0);
                    let end = if clamped_end + 1 < total_lines {
                        doc.buffer.line_to_char(clamped_end + 1).unwrap_or(doc.buffer.len_chars())
                    } else {
                        if start_line > 0 {
                            let prev_end = doc.buffer.line_to_char(start_line - 1).unwrap_or(0)
                                + doc.buffer.line_len_chars_without_eol(start_line - 1).unwrap_or(0);
                            start = prev_end.min(start);
                        }
                        doc.buffer.len_chars()
                    };
                    if start < end {
                        app.run_command(Command::ReplaceRange { start, end, text: String::new() });
                    }
                }
            }
        }
        MarkdownWorkbenchEvent::AppendBlankParagraph => {
            if let Some(doc) = app.engine.active_document() {
                let len = doc.buffer.len_chars();
                let eol = doc.buffer.line_ending().as_str();
                let prefix = if len == 0 { "" } else { eol };
                let insertion = format!("{prefix}{eol}");
                app.run_command(Command::InsertText { char_idx: len, text: insertion });
            }
        }
        _ => {}
    }
}

fn handle_markdown_event(app: &mut TextCraftApp, ctx: &egui::Context, event: MarkdownWorkbenchEvent) {
    match event {
        ev @ (MarkdownWorkbenchEvent::ToggleCheckbox { .. }
        | MarkdownWorkbenchEvent::ReplaceLineRange { .. }
        | MarkdownWorkbenchEvent::DeleteLineRange { .. }
        | MarkdownWorkbenchEvent::AppendBlankParagraph) => apply_markdown_buffer_event(app, ev),
        MarkdownWorkbenchEvent::Format(action) => app.apply_markdown_format(action),
        MarkdownWorkbenchEvent::OpenLink(url) => {
            if let Some(slug) = url.strip_prefix('#') {
                if let Some(target_line) = resolve_markdown_anchor_line(app, slug) {
                    jump_to_line(app, target_line);
                }
            } else if url.starts_with("http://") || url.starts_with("https://") {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            } else if let Some(base) = app.engine.active_document().and_then(|d| d.path.as_deref()).and_then(std::path::Path::parent) {
                let target = base.join(&url);
                if target.is_file() {
                    app.open_file_smart(ctx, target);
                }
            }
        }
        MarkdownWorkbenchEvent::CopiedCode => {
            app.status_note = tr("Copied code block").to_owned();
        }
        MarkdownWorkbenchEvent::JumpToSourceLine(line) => {
            if let Some(doc) = app.engine.active_document() {
                let total = doc.buffer.len_lines().max(1);
                let clamped = line.min(total.saturating_sub(1));
                if let Ok(char_idx) = doc.buffer.line_to_char(clamped) {
                    app.run_command(Command::SetSelections { selections: SelectionSet::single(Selection::caret(char_idx)) });
                }
                if let Some(ed) = app.focused_workspace_mut().active_editor_mut() {
                    ed.pending_scroll_line = Some(clamped);
                }
            }
        }
        MarkdownWorkbenchEvent::Undo => app.run_command(Command::Undo),
        MarkdownWorkbenchEvent::Redo => app.run_command(Command::Redo),
        MarkdownWorkbenchEvent::SwitchToSource => {
            if let Some(doc_id) = app.engine.active_document().map(|d| d.id) {
                let pane_id = app.focused_workspace().active_pane().0;
                if let Some(md) = app.markdown.as_mut() {
                    md.set_mode_for_pane(pane_id, doc_id, MarkdownViewMode::Source);
                }
            }
        }
        MarkdownWorkbenchEvent::TocPrefsChanged { side_right, collapsed } => {
            app.prefs.md_toc_side_right = side_right;
            app.prefs.md_toc_collapsed = collapsed;
            app.settings_dirty = true;
        }
    }
}

fn resolve_markdown_anchor_line(app: &TextCraftApp, raw_slug: &str) -> Option<usize> {
    let target = github_heading_slug(raw_slug);
    if target.is_empty() {
        return None;
    }
    let doc = app.engine.active_document()?;
    if let Some(md) = app.markdown.as_deref()
        && let Some(headings) = md.cached_headings(doc.id, doc.buffer.revision())
        && let Some((line, _, _)) = headings.into_iter().find(|(_, _, title)| github_heading_slug(title) == target)
    {
        return Some(line);
    }
    let total = doc.buffer.len_lines();
    for line in 0..total {
        let raw = doc.buffer.line_without_eol(line).unwrap_or_default();
        let trimmed = raw.trim_start();
        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim();
            if github_heading_slug(heading) == target {
                return Some(line);
            }
        }
    }
    None
}

fn github_heading_slug(input: &str) -> String {
    let mut slug = String::with_capacity(input.len());
    for ch in input.trim().chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            for lc in ch.to_lowercase() {
                slug.push(lc);
            }
        } else if ch.is_whitespace() {
            slug.push('-');
        }
    }
    slug
}

pub(crate) fn jump_to_line(app: &mut TextCraftApp, target_line: usize) {
    if let Some(doc) = app.engine.active_document() {
        let pane_id = app.focused_workspace().active_pane().0;
        if let Some(md) = app.markdown.as_mut() {
            match md.mode_for_pane(pane_id, doc.id) {
                MarkdownViewMode::Live => md.focus_line(pane_id, doc, target_line),
                MarkdownViewMode::Split => md.scroll_to_line(doc.id, target_line),
                MarkdownViewMode::Source => {}
            }
        }
        if let Ok(offset) = doc.buffer.position_to_char(Position::new(target_line, 0)) {
            if let Some(editor) = app.focused_workspace_mut().active_editor_mut() {
                editor.pending_scroll_line = Some(target_line);
            }
            let _ = app.engine.execute(Command::SetSelection { selection: Selection::caret(offset) });
        }
    }
}

pub(crate) fn handle_find_replace_event(app: &mut TextCraftApp, ctx: &egui::Context, event: FindReplaceEvent) {
    match event {
        FindReplaceEvent::Recompute => {
            if let Some(doc) = app.engine.active_document()
                && doc.buffer.len_bytes() >= ASYNC_SEARCH_THRESHOLD_BYTES
                && !app.find_replace.query.is_empty()
            {
                let req = AsyncSearchRequest {
                    doc_id: doc.id,
                    revision: doc.buffer.revision(),
                    rope: doc.buffer.clone_rope(),
                    query: app.find_replace.query.clone(),
                    options: app.find_replace.options.clone(),
                    max_matches: MAX_UI_SEARCH_MATCHES,
                    selection_scope: if app.find_replace.in_selection { app.find_replace.selection_scope } else { None },
                };
                app.workers.spawn_search(ctx, req);
            } else {
                app.recompute_search_matches();
            }
        }
        FindReplaceEvent::Next => {
            app.find_replace.record_history();
            app.jump_to_match(true);
        }
        FindReplaceEvent::Prev => {
            app.find_replace.record_history();
            app.jump_to_match(false);
        }
        FindReplaceEvent::SelectAllMatches => select_all_matches_as_cursors(app),
        FindReplaceEvent::CopyAllMatches => copy_all_search_matches(app, ctx),
        FindReplaceEvent::ReplaceOne => {
            app.find_replace.record_history();
            app.replace_current_match();
        }
        FindReplaceEvent::ReplaceAll => replace_all_in_active_doc(app),
        FindReplaceEvent::ReplaceAllInOpenTabs => replace_all_in_open_tabs(app),
        FindReplaceEvent::BookmarkAll => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::BookmarkAllMatches { query, options });
        }
        FindReplaceEvent::ClearBookmarks => app.run_command(Command::ClearBookmarks),
        FindReplaceEvent::ExtractLines => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            let include_line_numbers = app.find_replace.extract_include_line_numbers;
            app.run_command(Command::ExtractMatchingLines { query, options, include_line_numbers });
        }
        FindReplaceEvent::CopyMatchingLines => copy_matching_lines(app, ctx),
        FindReplaceEvent::FilterKeepMatching => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::FilterLines { query, options, keep_matching: true });
        }
        FindReplaceEvent::FilterDeleteMatching => {
            let query = app.find_replace.query.clone();
            let options = app.find_replace.options.clone();
            app.run_command(Command::FilterLines { query, options, keep_matching: false });
        }
        FindReplaceEvent::CompareWithDisk => {
            app.find_replace.open = false;
            app.compare_active_with_disk();
        }
        FindReplaceEvent::CompareWithTab(other_id) => {
            app.find_replace.open = false;
            app.compare_active_with_tab(other_id);
        }
        FindReplaceEvent::CompareWithFileDialog => {
            app.find_replace.open = false;
            app.spawn_compare_file_dialog(ctx);
        }
        FindReplaceEvent::InFiles(ev) => handle_find_in_files_event(app, ctx, ev),
        FindReplaceEvent::Close => {
            app.find_replace.open = false;
            app.find_replace.matches.clear();
            app.find_replace.active_match = None;
        }
    }
}

fn select_all_matches_as_cursors(app: &mut TextCraftApp) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let mut sels = Vec::with_capacity(app.find_replace.matches.len().min(2000));
    for span in app.find_replace.matches.iter().take(2000) {
        if let (Ok(sc), Ok(ec)) = (doc.buffer.byte_to_char(span.start), doc.buffer.byte_to_char(span.end)) {
            sels.push(Selection::new(sc, ec));
        }
    }
    if !sels.is_empty() {
        let count_s = sels.len().to_string();
        let selections = SelectionSet::from_selections(sels, 0);
        app.run_command(Command::SetSelections { selections });
        let msg = tr_fmt("Selected {count} match(es) as cursors", &[("count", &count_s)]);
        app.status_note = msg.clone();
        app.notifications.push_info(tr("Multi-cursor selection"), msg);
    }
}

fn copy_all_search_matches(app: &mut TextCraftApp, ctx: &egui::Context) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let mut out = Vec::with_capacity(app.find_replace.matches.len());
    for span in &app.find_replace.matches {
        if let (Ok(sc), Ok(ec)) = (doc.buffer.byte_to_char(span.start), doc.buffer.byte_to_char(span.end))
            && let Ok(s) = doc.buffer.slice(sc, ec)
        {
            out.push(s);
        }
    }
    if !out.is_empty() {
        let count_s = out.len().to_string();
        ctx.copy_text(out.join("\n"));
        let msg = tr_fmt("Copied {count} match(es) to clipboard", &[("count", &count_s)]);
        app.status_note = msg.clone();
        app.notifications.push_success(tr("Copied matches"), msg);
    }
}

fn copy_matching_lines(app: &mut TextCraftApp, ctx: &egui::Context) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let mut seen_lines = std::collections::BTreeSet::new();
    for span in &app.find_replace.matches {
        if let Ok(sc) = doc.buffer.byte_to_char(span.start)
            && let Ok(line_idx) = doc.buffer.char_to_line(sc)
        {
            seen_lines.insert(line_idx);
        }
    }
    let mut lines_out = Vec::with_capacity(seen_lines.len());
    for line_idx in seen_lines {
        if let Ok(line_start) = doc.buffer.line_to_char(line_idx)
            && let Some(line_len) = doc.buffer.line_len_chars_without_eol(line_idx)
            && let Ok(line_text) = doc.buffer.slice(line_start, line_start + line_len)
        {
            if app.find_replace.extract_include_line_numbers {
                lines_out.push(format!("{}: {line_text}", line_idx + 1));
            } else {
                lines_out.push(line_text);
            }
        }
    }
    if !lines_out.is_empty() {
        let count_s = lines_out.len().to_string();
        ctx.copy_text(lines_out.join("\n"));
        let msg = tr_fmt("Copied {count} matching line(s) to clipboard", &[("count", &count_s)]);
        app.status_note = msg.clone();
        app.notifications.push_success(tr("Copied matching lines"), msg);
    }
}

fn replace_with_preserve_case(
    haystack: &str,
    query: &str,
    replacement: &str,
    options: &textcraft_search::SearchOptions,
) -> Result<(String, usize), String> {
    let matches = find_all(haystack, query, options).map_err(|e| e.to_string())?;
    if matches.is_empty() {
        return Ok((haystack.to_owned(), 0));
    }
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    for span in &matches {
        if span.start >= cursor && span.end <= haystack.len() {
            out.push_str(&haystack[cursor..span.start]);
            out.push_str(&apply_preserve_case(&haystack[span.start..span.end], replacement));
            cursor = span.end;
        }
    }
    out.push_str(&haystack[cursor..]);
    Ok((out, matches.len()))
}

fn replace_all_in_active_doc(app: &mut TextCraftApp) {
    app.find_replace.record_history();
    let query = app.find_replace.query.clone();
    let replacement = app.find_replace.replacement.clone();
    let options = app.find_replace.options.clone();
    let preserve = app.find_replace.preserve_case;

    if app.find_replace.in_selection
        && let Some((sb, eb)) = app.find_replace.selection_scope
        && let Some(doc) = app.engine.active_document()
        && let (Ok(sc), Ok(ec)) = (doc.buffer.byte_to_char(sb), doc.buffer.byte_to_char(eb))
        && let Ok(slice) = doc.buffer.slice(sc, ec)
    {
        let result = if preserve {
            replace_with_preserve_case(&slice, &query, &replacement, &options)
        } else {
            textcraft_search::replace_all(&slice, &query, &replacement, &options).map(|r| (r.text, r.replacements)).map_err(|e| e.to_string())
        };
        if let Ok((new_text, count)) = result
            && count > 0
        {
            app.run_command(Command::ReplaceRange { start: sc, end: ec, text: new_text });
            let cnt_s = count.to_string();
            app.status_note = tr_fmt("Replaced {count} match(es) in selection", &[("count", &cnt_s)]);
        }
        return;
    }

    if preserve {
        let Some(doc) = app.engine.active_document() else {
            return;
        };
        let len_chars = doc.buffer.len_chars();
        let text = doc.buffer.text();
        if let Ok((new_text, count)) = replace_with_preserve_case(&text, &query, &replacement, &options)
            && count > 0
        {
            app.run_command(Command::ReplaceRange { start: 0, end: len_chars, text: new_text });
            let cnt_s = count.to_string();
            app.status_note = tr_fmt("Replaced {count} match(es)", &[("count", &cnt_s)]);
        }
    } else {
        app.run_command(Command::ReplaceAll { query, replacement, options });
    }
}

fn replace_all_in_open_tabs(app: &mut TextCraftApp) {
    app.find_replace.record_history();
    let query = app.find_replace.query.clone();
    let replacement = app.find_replace.replacement.clone();
    let options = app.find_replace.options.clone();
    let preserve = app.find_replace.preserve_case;
    let prev_idx = app.engine.active_index();
    let total_tabs = app.engine.documents().len();
    let mut total_replacements = 0usize;
    let mut touched_tabs = 0usize;

    for idx in 0..total_tabs {
        if app.engine.documents().get(idx).is_none_or(|d| d.read_only) {
            continue;
        }
        let _ = app.engine.execute(Command::SwitchTab { index: idx });
        let Some(doc) = app.engine.active_document() else {
            continue;
        };
        if preserve {
            let len_chars = doc.buffer.len_chars();
            let text = doc.buffer.text();
            if let Ok((new_text, count)) = replace_with_preserve_case(&text, &query, &replacement, &options)
                && count > 0
            {
                let _ = app.engine.execute(Command::ReplaceRange { start: 0, end: len_chars, text: new_text });
                total_replacements += count;
                touched_tabs += 1;
            }
        } else if let Ok(outcome) =
            app.engine.execute(Command::ReplaceAll { query: query.clone(), replacement: replacement.clone(), options: options.clone() })
            && let Some(count) = outcome.replacements
            && count > 0
        {
            total_replacements += count;
            touched_tabs += 1;
        }
    }
    if let Some(prev) = prev_idx {
        let _ = app.engine.execute(Command::SwitchTab { index: prev });
    }
    if total_replacements > 0 {
        app.session_dirty = true;
        app.recompute_search_matches();
        let rep_s = total_replacements.to_string();
        let tab_s = touched_tabs.to_string();
        let msg = tr_fmt("Replaced {count} match(es) across {tabs} open tab(s)", &[("count", &rep_s), ("tabs", &tab_s)]);
        app.status_note = msg.clone();
        app.notifications.push_success(tr("Replace in all tabs"), msg);
    } else {
        app.notifications.push_info(tr("Replace in all tabs"), tr("No matching occurrences found across open tabs."));
    }
}

pub(crate) fn handle_find_in_files_event(app: &mut TextCraftApp, ctx: &egui::Context, event: FindInFilesEvent) {
    match event {
        FindInFilesEvent::BrowseDirectory => app.spawn_pick_folder_dialog(ctx),
        FindInFilesEvent::RunSearch => app.start_background_find_in_files(ctx),
        FindInFilesEvent::CancelSearch => app.cancel_background_find_in_files(),
        FindInFilesEvent::OpenMatch { path, line_number } => {
            app.run_command(Command::OpenFile { path });
            jump_to_line(app, line_number.saturating_sub(1));
        }
    }
}
