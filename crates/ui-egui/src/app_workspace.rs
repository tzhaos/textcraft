//! Top-level workbench rendering (TitleBar, StatusBar, 4-edge Visual Studio dock,
//! Markdown Split/Live views, and interactive workspace event handlers).

use std::path::PathBuf;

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
use crate::dock::{
    DockAction, DockPanelContainerSpec, compute_dock_rects, render_dock_rails, show_auto_hide_flyout, show_bookmarks_panel_body,
    show_dock_edge_splitter, show_dock_panel_container, show_dock_search_panel_body, show_floating_dock_windows, update_and_paint_dock_drag,
};
use crate::editor_view::EditorAction;
use crate::i18n::{tr, tr_fmt};
use crate::live_filter::{LiveFilterEvent, show_live_filter_bar};
use crate::markdown::parser::toggle_task_checkbox_in_line;
use crate::markdown::{MarkdownFormatAction, MarkdownViewMode, MarkdownWorkbench, MarkdownWorkbenchEvent, apply_format_to_selection};
use crate::menu_bar::{MenuAction, MenuBarSnapshot, TOP_MENU_TITLES, build_top_menu_items, show_unified_menu_bar_lazy};
use crate::outline_view::{OutlinePanelEvent, OutlinePanelState, show_outline_panel_body};
use crate::palette::EditorPalette;
use crate::panels::{FindInFilesEvent, FindReplaceEvent, apply_preserve_case};
use crate::settings_view::{SETTINGS_DOC_ID, SettingsSnapshot};
use crate::split::{SplitRenderContext, SplitUiEvent, show_active_editor_body_only, show_primary_tab_bar_in_titlebar, show_split_workspace};
use crate::status_bar::{StatusBarEvent, StatusBarSnapshot, show_status_bar};
use crate::storage::{DockEdge, DockPanelId, WorkbenchTier};
use crate::toolbar::{
    ToolbarEvent, ToolbarStateSnapshot, WorkbenchViewControlEvent, WorkbenchViewControlsSnapshot, should_show_toolbar, show_floating_toolbar,
    show_titlebar_workbench_controls,
};
use crate::ui_kit::UiRadius;
use crate::workers::{ASYNC_SEARCH_THRESHOLD_BYTES, AsyncSearchRequest};
use crate::workspace_tree::{WorkspaceTreeEvent, WorkspaceTreeState, show_workspace_tree_body};
use crate::{MAX_UI_SEARCH_MATCHES, TextCraftApp};

/// Calm outer stage margins framing the unified 12px rounded master workbench sheet.
pub(crate) const SHEET_MARGIN_X: f32 = 8.0;
pub(crate) const SHEET_MARGIN_TOP: f32 = 4.0;
pub(crate) const SHEET_MARGIN_BOTTOM: f32 = 8.0;
const MENU_BAR_HEIGHT: f32 = 30.0;
pub(crate) const INTEGRATED_STATUS_HEIGHT: f32 = 30.0;

pub(crate) fn show_title_bar_slot(ui: &mut Ui, _: &mut BodyCx<'_>, app: &mut TextCraftApp) {
    let ctx = ui.ctx().clone();
    let managed_by = app.managed_by.clone();
    let palette = EditorPalette::resolve_from_ui(ui);

    let title_slot_rect = ui.available_rect_before_wrap();
    let screen = ctx.content_rect();
    let sheet_min_x = screen.min.x + SHEET_MARGIN_X;
    let sheet_max_x = (screen.max.x - SHEET_MARGIN_X).max(sheet_min_x + 120.0);
    let top_cap = egui::Rect::from_min_max(
        egui::Pos2::new(sheet_min_x, title_slot_rect.min.y + SHEET_MARGIN_TOP),
        egui::Pos2::new(sheet_max_x, title_slot_rect.max.y + 2.0),
    );
    let full_bar_rect = egui::Rect::from_min_max(
        egui::Pos2::new(screen.min.x, title_slot_rect.min.y - 2.0),
        egui::Pos2::new(screen.max.x, title_slot_rect.max.y + 2.0),
    );

    let title_inner = egui::Rect::from_min_max(
        egui::Pos2::new(sheet_min_x + 4.0, (title_slot_rect.min.y + SHEET_MARGIN_TOP).min(title_slot_rect.max.y)),
        egui::Pos2::new((sheet_max_x - 4.0).max(sheet_min_x + 4.0), title_slot_rect.max.y),
    );
    let trailing_reserve = if managed_by.is_some() { 260.0 } else { 156.0 };
    let max_tabs_w = (title_inner.width() - trailing_reserve).max(160.0);
    let active_doc_id = app.engine.active_document().map(|d| d.id);
    let mut tab_events: Vec<SplitUiEvent> = Vec::new();

    let out = ui
        .scope_builder(egui::UiBuilder::new().max_rect(title_inner).id_salt("textcraft_sheet_titlebar"), |ui| {
            TitleBar::new().show_fitted(
                ui,
                |ui, _| {
                    // Paint AFTER TitleBar's built-in square `SurfaceKind::Chrome` fill (and BEFORE
                    // tabs, trailing items, and window captions) so zero gray inner box or double
                    // corner layer ever appears inside the 12px rounded top cap.
                    if !ui.is_sizing_pass() {
                        let bg_painter = ui.ctx().layer_painter(ui.layer_id());
                        bg_painter.rect_filled(full_bar_rect, 0.0, palette.stage_bg);
                        let top_rounding = egui::CornerRadius { nw: UiRadius::CARD as u8, ne: UiRadius::CARD as u8, sw: 0, se: 0 };
                        let shadow_col = egui::Color32::from_black_alpha(if palette.is_dark { 34 } else { 10 });
                        bg_painter.rect_filled(top_cap.translate(egui::Vec2::new(0.0, 1.5)), top_rounding, shadow_col);
                        bg_painter.rect_filled(top_cap, top_rounding, palette.island_header_bg);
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
                    };
                    let evs = show_primary_tab_bar_in_titlebar(ui, max_tabs_w, title_inner.height().max(28.0), &mut app.split, &tab_ctx);
                    tab_events.extend(evs);
                },
                |ui, _| {
                    if let Some(manager) = &managed_by {
                        let _ = Text::new(tr_fmt("Managed by {manager}", &[("manager", manager)])).shade(Shade::Faint).show(ui);
                    }
                },
            )
        })
        .inner;

    apply_split_events(app, &ctx, tab_events);
    if out.close_requested {
        app.persist_state_now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn show_integrated_menu_bar(ui: &mut Ui, menu_rect: egui::Rect, app: &mut TextCraftApp, palette: &EditorPalette) {
    ui.painter().rect_filled(menu_rect, 0.0, palette.island_header_bg);
    ui.painter().line_segment(
        [egui::Pos2::new(menu_rect.min.x, menu_rect.max.y - 0.5), egui::Pos2::new(menu_rect.max.x, menu_rect.max.y - 0.5)],
        egui::Stroke::new(1.0, palette.card_divider),
    );

    let ctx = ui.ctx().clone();
    let is_settings = app.split.active_doc_id() == Some(SETTINGS_DOC_ID);
    let is_minimal = app.prefs.workbench_tier == WorkbenchTier::Minimal;
    let active_md_mode = app.active_markdown_mode();
    let show_md_modes = app.active_has_markdown_controls();
    let outline_visible = app.is_dock_panel_visible(DockPanelId::Outline);
    let workbench_controls = (!is_settings && app.diff_session.is_none()).then_some(WorkbenchViewControlsSnapshot {
        is_minimal,
        show_md_modes,
        md_mode: active_md_mode,
        focus_mode: app.markdown.as_deref().is_some_and(|m| m.focus_mode),
        show_outline_btn: !is_minimal,
        outline_open: outline_visible,
        show_new_tab_btn: false,
    });

    let center_y = menu_rect.center().y;
    let left_rect = egui::Rect::from_min_max(
        egui::Pos2::new(menu_rect.min.x + 8.0, menu_rect.min.y),
        egui::Pos2::new((menu_rect.max.x - 160.0).max(menu_rect.min.x + 120.0), menu_rect.max.y),
    );
    let right_rect = egui::Rect::from_min_max(
        egui::Pos2::new((menu_rect.max.x - 220.0).max(menu_rect.min.x), menu_rect.min.y),
        egui::Pos2::new((menu_rect.max.x - 8.0).max(menu_rect.min.x), menu_rect.max.y),
    );

    let mut chosen_action: Option<MenuAction> = None;
    let _ = ui.scope_builder(
        egui::UiBuilder::new().max_rect(left_rect).layout(egui::Layout::left_to_right(egui::Align::Center)).id_salt("textcraft_sheet_menubar"),
        |ui| {
            if let Some(action) = show_unified_menu_bar_lazy(ui, &TOP_MENU_TITLES, center_y, palette, |menu_idx| {
                let active_doc = app.engine.active_document();
                let active_doc_id = active_doc.map(|d| d.id);
                let other_tabs: Vec<(DocumentId, String)> = if menu_idx == 3 {
                    app.engine.documents().iter().filter(|d| Some(d.id) != active_doc_id).map(|d| (d.id, d.title.clone())).collect()
                } else {
                    Vec::new()
                };
                let snap = MenuBarSnapshot {
                    read_only: active_doc.is_some_and(|d| d.read_only),
                    follow_tail: active_doc.is_some_and(|d| d.follow_tail),
                    active_has_path: active_doc.is_some_and(|d| d.path.is_some()),
                    other_tabs,
                    recent_files: &app.recent_files,
                    diff_open: app.diff_session.is_some(),
                    editor_config: app.editor_config,
                    is_split: app.split.is_split(),
                    sync_scroll: app.split.sync_scroll,
                    active_mode: app.env.mode,
                    high_contrast: app.env.contrast == ContrastChoice::High,
                    active_theme_id: app.env.theme_id(),
                    macro_recording: app.macro_recorder.is_recording(),
                    has_macro: app.macro_recorder.has_macro(),
                    live_filter_open: app.live_filter.open,
                    outline_open: outline_visible,
                    markdown_preview_open: active_md_mode == MarkdownViewMode::Split,
                    markdown_live_open: active_md_mode == MarkdownViewMode::Live,
                    markdown_style: app.prefs.markdown_style,
                    rainbow_csv_enabled: app.prefs.rainbow_csv_enabled,
                    workbench_tier: app.prefs.workbench_tier,
                };
                build_top_menu_items(menu_idx, &snap)
            }) {
                chosen_action = Some(action);
            }
        },
    );

    let mut view_ctrl_event: Option<WorkbenchViewControlEvent> = None;
    if let Some(ctrl) = workbench_controls {
        let _ = ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(right_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center))
                .id_salt("textcraft_sheet_menu_controls"),
            |ui| {
                if let Some(ev) = show_titlebar_workbench_controls(ui, center_y, &ctrl, palette) {
                    view_ctrl_event = Some(ev);
                }
            },
        );
    }

    if let Some(action) = chosen_action {
        app.apply_menu_action(&ctx, action);
    }
    if let Some(ev) = view_ctrl_event {
        handle_workbench_view_control(app, ev);
    }
}

fn show_integrated_status_bar(ui: &mut Ui, status_rect: egui::Rect, app: &mut TextCraftApp, palette: &EditorPalette) {
    let Some(doc) = app.engine.active_document() else {
        return;
    };
    let sel = doc.buffer.selections().primary();
    let markdown_stats = app
        .active_has_markdown_controls()
        .then(|| {
            app.markdown.as_deref().map(|m| {
                let s = m.stats();
                (s.words, s.read_minutes)
            })
        })
        .flatten();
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
        bookmark_count: doc.bookmarks.len(),
        macro_recording: app.macro_recorder.is_recording(),
        status_note: &app.status_note,
        unread_notifications: app.notifications.unread_count(),
        notification_drawer_open: app.notifications.is_drawer_open(),
        active_task_progress: app.notifications.active_progress(),
        workbench_tier: app.prefs.workbench_tier,
        markdown_stats,
    };

    let status_ev = ui
        .scope_builder(egui::UiBuilder::new().max_rect(status_rect).id_salt("textcraft_sheet_statusbar"), |ui| {
            ui.set_clip_rect(status_rect);
            show_status_bar(ui, &snap, palette)
        })
        .inner;

    if let Some(event) = status_ev {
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
            StatusBarEvent::SetWorkbenchTier(tier) => {
                app.set_workbench_tier(tier);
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
    let screen = egui_ctx.content_rect();
    ui.painter().rect_filled(total_rect, 0.0, palette.stage_bg);

    let sheet_min_x = screen.min.x + SHEET_MARGIN_X;
    let sheet_max_x = (screen.max.x - SHEET_MARGIN_X).max(sheet_min_x + 120.0);
    let body_sheet_rect = egui::Rect::from_min_max(
        egui::Pos2::new(sheet_min_x, total_rect.min.y),
        egui::Pos2::new(sheet_max_x, (total_rect.max.y - SHEET_MARGIN_BOTTOM).max(total_rect.min.y + 40.0)),
    );
    let bottom_rounding = egui::CornerRadius { nw: 0, ne: 0, sw: UiRadius::CARD as u8, se: UiRadius::CARD as u8 };
    let shadow_col = egui::Color32::from_black_alpha(if palette.is_dark { 34 } else { 10 });
    ui.painter().rect_filled(body_sheet_rect.translate(egui::Vec2::new(0.0, 1.5)), bottom_rounding, shadow_col);
    ui.painter().rect_filled(body_sheet_rect, bottom_rounding, palette.card_bg);

    // Row 2: Lightweight Menu Bar directly below the Top Tab Bar (`MENU_BAR_HEIGHT`).
    let menu_rect = egui::Rect::from_min_max(
        body_sheet_rect.min,
        egui::Pos2::new(body_sheet_rect.max.x, (body_sheet_rect.min.y + MENU_BAR_HEIGHT).min(body_sheet_rect.max.y)),
    );
    show_integrated_menu_bar(ui, menu_rect, app, &palette);

    // Row 4 (optional): Integrated Status Bar tucked cleanly inside the bottom of the rounded sheet.
    let status_h = if app.prefs.show_status_bar { INTEGRATED_STATUS_HEIGHT } else { 0.0 };
    let middle_bottom = (body_sheet_rect.max.y - status_h).max(menu_rect.max.y);
    let status_rect = (status_h > 0.0).then(|| egui::Rect::from_min_max(egui::Pos2::new(body_sheet_rect.min.x, middle_bottom), body_sheet_rect.max));
    let middle_rect =
        egui::Rect::from_min_max(egui::Pos2::new(body_sheet_rect.min.x, menu_rect.max.y), egui::Pos2::new(body_sheet_rect.max.x, middle_bottom));

    // Row 3: Middle content area (Diff viewer, or flush extended sidebars + editor/Markdown/Settings).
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

        let active_has_md = app.active_has_markdown_controls();
        let any_md_doc = app
            .engine
            .documents()
            .iter()
            .any(|d| app.markdown.as_deref().map_or_else(|| MarkdownWorkbench::is_markdown_doc(d), |m| m.has_controls_for(d)));

        // On-demand lazy activation & automatic reclamation: zero Markdown RAM when no `.md` tabs exist.
        if !any_md_doc {
            if let Some(mut md) = app.markdown.take() {
                md.evict_caches();
            }
        } else if active_has_md && let Some(doc) = app.engine.active_document() {
            let md = app.markdown.get_or_insert_with(|| Box::new(MarkdownWorkbench::default()));
            md.ensure_synced(&egui_ctx, doc);
        }

        if let Some(doc) = app.engine.active_document() {
            let doc_id = doc.id;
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

        let search_doc_id = app.engine.active_document().map(|d| d.id);
        if app.split.doc_view_count(SETTINGS_DOC_ID) > 0 && app.shell_status.is_none() {
            app.shell_status = Some(query_shell_integration_status());
        }
        let shell_status = app.shell_status.clone().unwrap_or(ShellIntegrationStatus::NotRegistered);
        let events = render_workspace_with_side_panes(ui, app, &palette, search_doc_id, shell_status);
        apply_split_events(app, &egui_ctx, events);
    });

    if let Some(sr) = status_rect {
        show_integrated_status_bar(ui, sr, app, &palette);
    }

    let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
}

fn apply_split_events(app: &mut TextCraftApp, ctx: &egui::Context, events: Vec<SplitUiEvent>) {
    for event in events {
        match event {
            SplitUiEvent::FocusPane { pane, doc_id } => {
                let _ = app.split.focus_pane(pane);
                app.sync_engine_to_doc(doc_id);
            }
            SplitUiEvent::SelectTab { pane, doc_id } => {
                app.split.select_doc_in_pane(pane, doc_id);
                app.sync_engine_to_doc(doc_id);
            }
            SplitUiEvent::CloseTab { pane, doc_id } => {
                app.request_close_tab(pane, doc_id);
            }
            SplitUiEvent::TogglePinTab(doc_id) => {
                let _ = app.split.toggle_pin(doc_id);
            }
            SplitUiEvent::NewTabInPane(pane) => {
                let _ = app.split.focus_pane(pane);
                app.run_command(Command::NewTab);
            }
            SplitUiEvent::TabContext { pane, action } => {
                let _ = app.split.focus_pane(pane);
                apply_tab_context_action(app, ctx, action);
            }
            SplitUiEvent::TabBarContext { pane, action } => {
                let _ = app.split.focus_pane(pane);
                apply_tab_bar_context_action(app, ctx, action);
            }
            SplitUiEvent::Editor { pane, doc_id, action } => {
                if app.split.active_pane() != pane {
                    let _ = app.split.focus_pane(pane);
                }
                app.sync_engine_to_doc(doc_id);
                apply_editor_action(app, ctx, action);
            }
            SplitUiEvent::Settings(action) => app.apply_settings_action(ctx, action),
            SplitUiEvent::Toolbar(ev) => handle_toolbar_event(app, ctx, ev),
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

fn apply_tab_context_action(app: &mut TextCraftApp, ctx: &egui::Context, action: TabContextAction) {
    match action {
        TabContextAction::TogglePin(id) => {
            let _ = app.split.toggle_pin(id);
        }
        TabContextAction::Close(id) => {
            if let Some(index) = app.doc_index(id) {
                app.run_command(Command::CloseTab { index });
            }
        }
        TabContextAction::CloseOthers(keep_id) => {
            let to_close: Vec<DocumentId> =
                app.engine.documents().iter().map(|d| d.id).filter(|&id| id != keep_id && !app.split.is_pinned(id)).collect();
            for id in to_close {
                if let Some(index) = app.doc_index(id) {
                    app.run_command(Command::CloseTab { index });
                }
            }
        }
        TabContextAction::CloseToRight(pivot_id) => {
            if let Some(pivot_idx) = app.doc_index(pivot_id) {
                let to_close: Vec<DocumentId> =
                    app.engine.documents().iter().skip(pivot_idx + 1).map(|d| d.id).filter(|&id| !app.split.is_pinned(id)).collect();
                for id in to_close {
                    if let Some(index) = app.doc_index(id) {
                        app.run_command(Command::CloseTab { index });
                    }
                }
            }
        }
        TabContextAction::CloseAll => {
            let count = app.engine.documents().len();
            for _ in 0..count {
                app.run_command(Command::CloseTab { index: 0 });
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
        TabContextAction::CloneToSplit(id, dir) => {
            app.sync_engine_to_doc(id);
            let _ = app.split.split_pane(app.split.active_pane(), dir, id);
            app.status_note = format!("Opened in split view ({} panes)", app.split.pane_count());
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

fn apply_tab_bar_context_action(app: &mut TextCraftApp, ctx: &egui::Context, action: TabBarContextAction) {
    match action {
        TabBarContextAction::NewTab => app.run_command(Command::NewTab),
        TabBarContextAction::OpenFile => app.spawn_open_dialog(ctx),
        TabBarContextAction::OpenSettings => app.apply_menu_action(ctx, MenuAction::OpenSettings),
        TabBarContextAction::CloseAllTabs => apply_tab_context_action(app, ctx, TabContextAction::CloseAll),
    }
}

fn handle_toolbar_event(app: &mut TextCraftApp, ctx: &egui::Context, ev: ToolbarEvent) {
    match ev {
        ToolbarEvent::MarkdownFormat(act) => app.apply_markdown_format(act),
        ToolbarEvent::MoveToolbar { position, floating_anchor } => {
            app.prefs.toolbar.position = position;
            app.prefs.toolbar.floating_anchor = floating_anchor;
            app.settings_dirty = true;
            ctx.request_repaint();
        }
    }
}

fn handle_workbench_view_control(app: &mut TextCraftApp, ev: WorkbenchViewControlEvent) {
    match ev {
        WorkbenchViewControlEvent::SetMarkdownMode(mode) => {
            if let Some(doc_id) = app.engine.active_document().map(|d| d.id) {
                let effective =
                    if app.prefs.workbench_tier == WorkbenchTier::Minimal && mode == MarkdownViewMode::Split { MarkdownViewMode::Live } else { mode };
                let md = app.markdown.get_or_insert_with(|| Box::new(MarkdownWorkbench::default()));
                md.set_mode_for(doc_id, effective);
            }
        }
        WorkbenchViewControlEvent::ToggleFocusMode => {
            if let Some(md) = app.markdown.as_mut() {
                md.focus_mode = !md.focus_mode;
            }
        }
        WorkbenchViewControlEvent::ToggleOutline => app.toggle_outline(),
        WorkbenchViewControlEvent::NewTab => app.run_command(Command::NewTab),
    }
}

#[derive(Clone, Copy, Debug)]
enum VerticalSplitterEvent {
    Drag(f32),
    Reset,
}

/// Interactive vertical column splitter: crisp 1px hairline at rest, 2px accent bar on hover/drag,
/// generous 8px hit target, horizontal resize cursor, and double-click to reset width/ratio.
fn show_vertical_splitter(ui: &mut Ui, id_salt: &str, x: f32, top_y: f32, bottom_y: f32, palette: &EditorPalette) -> Option<VerticalSplitterEvent> {
    let hit = egui::Rect::from_min_max(egui::pos2(x - 4.0, top_y), egui::pos2(x + 4.0, bottom_y));
    let resp = ui.interact(hit, ui.make_persistent_id(id_salt), egui::Sense::click_and_drag());
    let active = resp.hovered() || resp.dragged();
    if active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let stroke = if active { egui::Stroke::new(2.0, palette.accent_solid) } else { egui::Stroke::new(1.0, palette.border) };
    ui.painter().line_segment([egui::pos2(x, top_y), egui::pos2(x, bottom_y)], stroke);
    if resp.double_clicked() {
        return Some(VerticalSplitterEvent::Reset);
    }
    if resp.dragged() {
        let dx = resp.drag_delta().x;
        if dx.abs() > 0.01 {
            return Some(VerticalSplitterEvent::Drag(dx));
        }
    }
    None
}

fn render_live_wysiwyg_body(
    ui: &mut Ui,
    body_rect: egui::Rect,
    app: &mut TextCraftApp,
    toolbar_snap: Option<ToolbarStateSnapshot>,
    palette: &EditorPalette,
    events: &mut Vec<SplitUiEvent>,
    md_events: &mut Vec<MarkdownWorkbenchEvent>,
) {
    let toolbar_dock = toolbar_snap.and_then(|s| s.config.floating_anchor.is_none().then_some(s.config.position));
    let md_style = app.prefs.markdown_style;
    if let Some(doc) = app.engine.active_document()
        && let Some(md) = app.markdown.as_mut()
    {
        let evs = ui
            .scope_builder(egui::UiBuilder::new().max_rect(body_rect).id_salt("textcraft_markdown_live_pane"), |ui| {
                ui.set_clip_rect(body_rect);
                md.show_live_wysiwyg(ui, doc, app.editor_config.font_size, md_style, toolbar_dock, palette)
            })
            .inner;
        md_events.extend(evs);
    }
    if let Some(tb_snap) = toolbar_snap
        && let Some(ev) = show_floating_toolbar(ui, body_rect, &tb_snap, palette)
    {
        events.push(SplitUiEvent::Toolbar(ev));
    }
}

fn render_dock_panel_body(
    ui: &mut Ui,
    panel: DockPanelId,
    app: &mut TextCraftApp,
    palette: &EditorPalette,
    tree_event: &mut Option<WorkspaceTreeEvent>,
    dock_actions: &mut Vec<DockAction>,
) {
    match panel {
        DockPanelId::Explorer => {
            let active_path = app.engine.active_document().and_then(|d| d.path.clone());
            let tree = app.workspace_tree.get_or_insert_with(|| Box::new(WorkspaceTreeState::default()));
            if tree.root.is_none()
                && let Some(seed) = app
                    .prefs
                    .last_workspace_root
                    .clone()
                    .filter(|p| p.is_dir())
                    .or_else(|| active_path.as_deref().and_then(std::path::Path::parent).map(PathBuf::from))
            {
                tree.set_root(seed);
            }
            if let Some(ev) = show_workspace_tree_body(ui, tree, active_path.as_deref(), palette) {
                *tree_event = Some(ev);
            }
        }
        DockPanelId::Outline => {
            if let Some(doc) = app.engine.active_document() {
                let outline = app.outline.get_or_insert_with(|| Box::new(OutlinePanelState::default()));
                outline.open = true;
                if let Some(md) = app.markdown.as_deref()
                    && let Some(headings) = md.cached_headings(doc.id, doc.buffer.revision())
                {
                    outline.sync_from_markdown_headings(doc, &headings);
                }
                let active_line = doc.buffer.char_to_position(doc.buffer.selections().primary().head).map_or(0, |p| p.line);
                if let Some(OutlinePanelEvent::JumpToLine(line)) = show_outline_panel_body(ui, outline, doc, active_line, palette) {
                    dock_actions.push(DockAction::JumpToLine(line));
                }
            }
        }
        DockPanelId::Bookmarks => {
            if let Some(doc) = app.engine.active_document()
                && let Some(act) = show_bookmarks_panel_body(ui, doc, palette)
            {
                dock_actions.push(act);
            }
        }
        DockPanelId::Search => {
            if app.find_in_files.directory.trim().is_empty()
                && let Some(dir) = app
                    .workspace_tree
                    .as_deref()
                    .and_then(|t| t.root.clone())
                    .or_else(|| app.engine.active_document().and_then(|d| d.path.as_deref()).and_then(std::path::Path::parent).map(PathBuf::from))
            {
                app.find_in_files.directory = dir.display().to_string();
            }
            if let Some(act) = show_dock_search_panel_body(ui, &mut app.find_in_files, palette) {
                dock_actions.push(act);
            }
        }
    }
}

fn render_workspace_with_side_panes(
    ui: &mut Ui,
    app: &mut TextCraftApp,
    palette: &EditorPalette,
    search_doc_id: Option<DocumentId>,
    shell_status: ShellIntegrationStatus,
) -> Vec<SplitUiEvent> {
    let egui_ctx = ui.ctx().clone();
    let mut md_events: Vec<MarkdownWorkbenchEvent> = Vec::new();
    let mut tree_event: Option<WorkspaceTreeEvent> = None;
    let mut dock_actions: Vec<DockAction> = Vec::new();
    let total_rect = ui.available_rect_before_wrap();
    if ui.is_sizing_pass() {
        let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
        return Vec::new();
    }

    let is_settings = app.split.active_doc_id() == Some(SETTINGS_DOC_ID);
    let is_minimal = app.prefs.workbench_tier == WorkbenchTier::Minimal;
    let active_read_only = app.engine.active_document().is_some_and(|d| d.read_only);
    let md_mode = app.active_markdown_mode();
    let md_style = app.prefs.markdown_style;
    let show_live = md_mode == MarkdownViewMode::Live && !is_settings;
    let show_split_preview = md_mode == MarkdownViewMode::Split && !is_settings && !is_minimal;

    let toolbar_snap = (!is_minimal && show_live && !active_read_only && should_show_toolbar(app.prefs.toolbar, show_live))
        .then_some(ToolbarStateSnapshot { config: app.prefs.toolbar });

    let settings_snap = (app.split.doc_view_count(SETTINGS_DOC_ID) > 0).then(|| SettingsSnapshot {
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

    // In Minimal mode, ALL edge rails and side panels disappear completely.
    // In Standard / Workspace modes, rails & docked panels extend the unified rounded sheet flush.
    let rails_visible = !is_minimal;
    ui.painter().rect_filled(total_rect, 0.0, palette.editor_bg);
    let mut dock_layout = std::mem::take(&mut app.prefs.dock);
    let mut dock_runtime = std::mem::take(&mut app.dock_runtime);
    let mut dock_dirty = false;

    let dock_rects = compute_dock_rects(total_rect, &dock_layout, rails_visible);
    if rails_visible && render_dock_rails(ui, &dock_rects, &mut dock_layout, &mut dock_runtime, palette) {
        dock_dirty = true;
    }

    let center_rect = dock_rects.center_rect;
    let center_w = center_rect.width().max(1.0);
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
    };

    let mut md_split_ev: Option<VerticalSplitterEvent> = None;
    let mut events = if show_live {
        Vec::new()
    } else if show_split_preview && !app.split.is_split() {
        let left_w = (center_rect.width() * app.md_split_ratio.clamp(0.22, 0.78)).round().clamp(160.0, (center_rect.width() - 180.0).max(160.0));
        let left_rect = egui::Rect::from_min_size(center_rect.min, egui::Vec2::new(left_w, center_rect.height()));
        let preview_rect = egui::Rect::from_min_max(egui::pos2(left_rect.max.x, center_rect.min.y), center_rect.max);

        let evs = show_active_editor_body_only(ui, left_rect, &mut app.split, &split_ctx);
        let source_top_line = app.split.active_editor().map(|e| e.top_visible_line);
        if let Some(doc) = app.engine.active_document()
            && let Some(md) = app.markdown.as_mut()
        {
            let prev_evs = ui
                .scope_builder(egui::UiBuilder::new().max_rect(preview_rect).id_salt("textcraft_markdown_preview_pane"), |ui| {
                    ui.set_clip_rect(preview_rect);
                    md.show_split_preview(ui, doc, app.editor_config.font_size, md_style, source_top_line, palette)
                })
                .inner;
            md_events.extend(prev_evs);
        }
        md_split_ev = show_vertical_splitter(ui, "textcraft_md_split_divider", left_rect.max.x, center_rect.min.y, center_rect.max.y, palette);
        evs
    } else if show_split_preview {
        let left_w = (center_rect.width() * app.md_split_ratio.clamp(0.22, 0.78)).round().clamp(180.0, (center_rect.width() - 200.0).max(180.0));
        let left_rect = egui::Rect::from_min_size(center_rect.min, egui::Vec2::new(left_w, center_rect.height()));
        let preview_rect = egui::Rect::from_min_max(egui::pos2(left_rect.max.x, center_rect.min.y), center_rect.max);
        let evs = ui
            .scope_builder(egui::UiBuilder::new().max_rect(left_rect).id_salt("textcraft_main_split_pane"), |ui| {
                ui.set_clip_rect(left_rect);
                show_split_workspace(ui, &mut app.split, &split_ctx)
            })
            .inner;
        let source_top_line = app.split.active_editor().map(|e| e.top_visible_line);
        if let Some(doc) = app.engine.active_document()
            && let Some(md) = app.markdown.as_mut()
        {
            let prev_evs = ui
                .scope_builder(egui::UiBuilder::new().max_rect(preview_rect).id_salt("textcraft_markdown_preview_pane"), |ui| {
                    ui.set_clip_rect(preview_rect);
                    md.show_split_preview(ui, doc, app.editor_config.font_size, md_style, source_top_line, palette)
                })
                .inner;
            md_events.extend(prev_evs);
        }
        md_split_ev = show_vertical_splitter(ui, "textcraft_md_split_divider", left_rect.max.x, center_rect.min.y, center_rect.max.y, palette);
        evs
    } else {
        ui.scope_builder(egui::UiBuilder::new().max_rect(center_rect).id_salt("textcraft_main_split_pane"), |ui| {
            ui.set_clip_rect(center_rect);
            show_split_workspace(ui, &mut app.split, &split_ctx)
        })
        .inner
    };

    if let Some(ev) = md_split_ev {
        match ev {
            VerticalSplitterEvent::Drag(dx) => {
                app.md_split_ratio = (app.md_split_ratio + dx / center_w).clamp(0.22, 0.78);
            }
            VerticalSplitterEvent::Reset => app.md_split_ratio = 0.50,
        }
        let next_permille = (app.md_split_ratio * 1000.0).round().clamp(220.0, 780.0) as u16;
        if app.prefs.md_split_ratio_permille != next_permille {
            app.prefs.md_split_ratio_permille = next_permille;
            app.settings_dirty = true;
        }
    }

    if show_live {
        render_live_wysiwyg_body(ui, center_rect, app, toolbar_snap, palette, &mut events, &mut md_events);
    }

    // Render pinned flush extended panels on Left, Right, Top, and Bottom + interactive splitters.
    for (edge, maybe_panel) in [
        (DockEdge::Left, dock_rects.left_panel),
        (DockEdge::Right, dock_rects.right_panel),
        (DockEdge::Top, dock_rects.top_panel),
        (DockEdge::Bottom, dock_rects.bottom_panel),
    ] {
        if let Some((panel_rect, panel_id)) = maybe_panel {
            if show_dock_panel_container(
                ui,
                DockPanelContainerSpec { rect: panel_rect, edge: Some(edge), active_panel: panel_id, floating_card: false },
                &mut dock_layout,
                &mut dock_runtime,
                palette,
                |ui, _| render_dock_panel_body(ui, panel_id, app, palette, &mut tree_event, &mut dock_actions),
            ) {
                dock_dirty = true;
            }
            if show_dock_edge_splitter(ui, edge, panel_rect, &mut dock_layout, palette) {
                dock_dirty = true;
            }
        }
    }

    // Render Auto-Hide overlay flyout and Floating tool windows, plus Visual Studio 4-edge drag guides.
    if rails_visible {
        if show_auto_hide_flyout(&egui_ctx, &dock_rects, &mut dock_layout, &mut dock_runtime, palette, |ui, panel_id, _| {
            render_dock_panel_body(ui, panel_id, app, palette, &mut tree_event, &mut dock_actions);
        }) {
            dock_dirty = true;
        }
        if show_floating_dock_windows(&egui_ctx, total_rect, &mut dock_layout, &mut dock_runtime, palette, |ui, panel_id, _| {
            render_dock_panel_body(ui, panel_id, app, palette, &mut tree_event, &mut dock_actions);
        }) {
            dock_dirty = true;
        }
        if update_and_paint_dock_drag(&egui_ctx, total_rect, &mut dock_layout, &mut dock_runtime, palette) {
            dock_dirty = true;
        }
    }

    app.dock_runtime = dock_runtime;
    app.prefs.dock = dock_layout;
    if dock_dirty {
        app.settings_dirty = true;
    }

    let _ = ui.allocate_rect(total_rect, egui::Sense::hover());
    if let Some(ev) = tree_event {
        handle_workspace_tree_event(app, &egui_ctx, ev);
    }
    for ev in md_events {
        handle_markdown_event(app, &egui_ctx, ev);
    }
    for act in dock_actions {
        match act {
            DockAction::LayoutChanged => app.settings_dirty = true,
            DockAction::JumpToLine(line) => jump_to_line(app, line),
            DockAction::ClearAllBookmarks => app.run_command(Command::ClearBookmarks),
            DockAction::ToggleBookmarkAtCaret => app.apply_menu_action(&egui_ctx, MenuAction::ToggleBookmarkAtCaret),
            DockAction::FindInFiles(ev) => handle_find_in_files_event(app, &egui_ctx, ev),
            DockAction::OpenFileAtLine { path, line } => {
                app.open_file_smart(&egui_ctx, path);
                jump_to_line(app, line);
            }
        }
    }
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

fn handle_workspace_tree_event(app: &mut TextCraftApp, ctx: &egui::Context, event: WorkspaceTreeEvent) {
    match event {
        WorkspaceTreeEvent::OpenFile(path) => {
            let target_canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if let Some(existing_id) = app
                .engine
                .documents()
                .iter()
                .find(|d| d.path.as_ref().is_some_and(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()) == target_canon))
                .map(|d| d.id)
            {
                app.split.open_doc_in_active_pane(existing_id, true);
                app.sync_engine_to_doc(existing_id);
            } else {
                app.open_file_smart(ctx, path);
            }
        }
        WorkspaceTreeEvent::PickRootFolder => app.spawn_open_folder_dialog(ctx),
        WorkspaceTreeEvent::Refresh => {
            if let Some(tree) = app.workspace_tree.as_mut() {
                tree.refresh_expanded();
            }
        }
    }
}

impl TextCraftApp {
    pub(crate) fn apply_markdown_format(&mut self, action: MarkdownFormatAction) {
        let live_event = if let Some(doc) = self.engine.active_document()
            && let Some(md) = self.markdown.as_mut()
            && md.mode_for(doc.id) == MarkdownViewMode::Live
        {
            md.apply_live_format(doc, action)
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
        MarkdownWorkbenchEvent::ToggleOutline => {
            app.toggle_outline();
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
                if let Some(ed) = app.split.active_editor_mut() {
                    ed.pending_scroll_line = Some(clamped);
                }
            }
        }
        MarkdownWorkbenchEvent::Undo => app.run_command(Command::Undo),
        MarkdownWorkbenchEvent::Redo => app.run_command(Command::Redo),
        MarkdownWorkbenchEvent::SwitchToSource => {
            if let Some(doc_id) = app.engine.active_document().map(|d| d.id)
                && let Some(md) = app.markdown.as_mut()
            {
                md.set_mode_for(doc_id, MarkdownViewMode::Source);
            }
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
        if let Some(md) = app.markdown.as_mut() {
            match md.mode_for(doc.id) {
                MarkdownViewMode::Live => md.focus_line(doc, target_line),
                MarkdownViewMode::Split => md.scroll_to_line(target_line),
                MarkdownViewMode::Source => {}
            }
        }
        if let Ok(offset) = doc.buffer.position_to_char(Position::new(target_line, 0)) {
            if let Some(editor) = app.split.active_editor_mut() {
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
        FindReplaceEvent::CompareSplitPanes => {
            app.find_replace.open = false;
            app.compare_split_panes();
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
