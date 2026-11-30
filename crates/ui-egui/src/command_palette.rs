//! Fuzzy-searchable Command Palette (`Ctrl+Shift+P` / `F1`) styled with ArtCraft theme tokens.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::display::{Shade, Text};
use craft_ui::text::TextField;
use egui::{Align2, Area, Color32, CornerRadius, FontId, Frame, Key, Margin, Order, Pos2, ScrollArea, Sense, Shadow, Stroke, Ui, Vec2};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::i18n::tr;
use crate::palette::EditorPalette;
use crate::split::SplitDirection;
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// High-level workbench command invokable from the Command Palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteCommand {
    NewTab,
    OpenFile,
    OpenFolder,
    OpenSettings,
    CustomizeToolbar,
    ModeMinimal,
    ModeStandard,
    ModeWorkspace,
    Save,
    SaveAs,
    SaveAll,
    ExportPdf,
    CloseTab,
    Find,
    Replace,
    FindInFiles,
    GoToLine,
    BookmarkAll,
    ExtractMatchingLines,
    ToggleBookmark,
    NextBookmark,
    PrevBookmark,
    ClearBookmarks,
    Split(SplitDirection),
    ToggleSyncScroll,
    FocusNextPane,
    CloseActivePane,
    ResetSinglePane,
    CompareWithDisk,
    CompareSplitPanes,
    CloseDiff,
    ToggleWordWrap,
    ToggleFollowTail,
    ExtractLogErrors,
    ExtractLogWarnErrors,
    ToggleLineNumbers,
    ToggleWhitespace,
    FoldAll,
    UnfoldAll,
    DuplicateLines,
    DeleteLines,
    SortLinesAsc,
    SortLinesDesc,
    SortLinesNumericAsc,
    SortLinesNumericDesc,
    DeduplicateLines,
    ReverseLines,
    JoinLines,
    NumberLines,
    TrimLeadingWhitespace,
    TrimTrailingWhitespace,
    RemoveEmptyLines,
    FormatJsonPretty,
    MinifyJson,
    FormatXmlPretty,
    MinifyXml,
    FormatToml,
    OpenQuickSwitcher,
    ToggleLiveFilter,
    ToggleOutline,
    ToggleMarkdownPreview,
    ToggleMarkdownLive,
    ToggleRainbowCsv,
    Base64Encode,
    Base64Decode,
    UrlEncode,
    UrlDecode,
    UnicodeEscape,
    UnicodeUnescape,
    AlignByEquals,
    AlignByColon,
    AlignColumnsComma,
    AlignColumnsTab,
    ToggleMacroRecording,
    PlayMacro,
    PlayMacro5x,
    PlayMacroUntilEof,
    ToggleLineComment,
    Uppercase,
    Lowercase,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ModeDark,
    ModeLight,
    ToggleHighContrast,
    RegisterShellContextMenu,
    UnregisterShellContextMenu,
    CheckForUpdates,
}

/// One searchable entry displayed in the Command Palette.
#[derive(Clone, Copy, Debug)]
pub struct PaletteEntry {
    /// Action executed when selected.
    pub command: PaletteCommand,
    /// Command category prefix (e.g., `"View"`, `"Split"`, `"Compare"`).
    pub category: &'static str,
    /// Human-readable command title.
    pub title: &'static str,
    /// Keyboard shortcut hint shown on the right.
    pub shortcut: &'static str,
}

const CATALOG: &[PaletteEntry] = &[
    PaletteEntry { command: PaletteCommand::NewTab, category: "File", title: "New Tab", shortcut: "Ctrl+N" },
    PaletteEntry { command: PaletteCommand::OpenFile, category: "File", title: "Open File…", shortcut: "Ctrl+O" },
    PaletteEntry { command: PaletteCommand::OpenFolder, category: "File", title: "Open Folder (Workspace Mode)…", shortcut: "" },
    PaletteEntry { command: PaletteCommand::OpenSettings, category: "Preferences", title: "Open Settings Tab", shortcut: "Ctrl+," },
    PaletteEntry { command: PaletteCommand::CustomizeToolbar, category: "Preferences", title: "Customize Toolbar…", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ModeMinimal, category: "View", title: "Switch to Minimal Mode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ModeStandard, category: "View", title: "Switch to Standard Mode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ModeWorkspace, category: "View", title: "Switch to Workspace Mode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::CheckForUpdates, category: "Help", title: "Check for Updates…", shortcut: "" },
    PaletteEntry {
        command: PaletteCommand::RegisterShellContextMenu,
        category: "Windows",
        title: "Register Explorer Context Menu (以 TextCraft 编辑)",
        shortcut: "",
    },
    PaletteEntry {
        command: PaletteCommand::UnregisterShellContextMenu,
        category: "Windows",
        title: "Unregister Explorer Context Menu",
        shortcut: "",
    },
    PaletteEntry { command: PaletteCommand::Save, category: "File", title: "Save", shortcut: "Ctrl+S" },
    PaletteEntry { command: PaletteCommand::SaveAs, category: "File", title: "Save As…", shortcut: "Ctrl+Shift+S" },
    PaletteEntry { command: PaletteCommand::SaveAll, category: "File", title: "Save All", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ExportPdf, category: "File", title: "Export as PDF…", shortcut: "" },
    PaletteEntry { command: PaletteCommand::CloseTab, category: "File", title: "Close Active Tab", shortcut: "Ctrl+W" },
    PaletteEntry { command: PaletteCommand::Split(SplitDirection::Right), category: "Split", title: "Split Editor Right", shortcut: "Ctrl+\\" },
    PaletteEntry { command: PaletteCommand::Split(SplitDirection::Down), category: "Split", title: "Split Editor Down", shortcut: "Ctrl+Shift+\\" },
    PaletteEntry { command: PaletteCommand::Split(SplitDirection::Left), category: "Split", title: "Split Editor Left", shortcut: "" },
    PaletteEntry { command: PaletteCommand::Split(SplitDirection::Up), category: "Split", title: "Split Editor Up", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ToggleSyncScroll, category: "Split", title: "Toggle Sync Scroll Across Panes", shortcut: "" },
    PaletteEntry { command: PaletteCommand::FocusNextPane, category: "Split", title: "Focus Next Split Pane", shortcut: "F6" },
    PaletteEntry { command: PaletteCommand::CloseActivePane, category: "Split", title: "Close Active Split Pane", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ResetSinglePane, category: "Split", title: "Reset to Single Pane", shortcut: "" },
    PaletteEntry { command: PaletteCommand::CompareWithDisk, category: "Compare", title: "Compare Active Tab with Disk", shortcut: "" },
    PaletteEntry { command: PaletteCommand::CompareSplitPanes, category: "Compare", title: "Compare Split Panes (Diff)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::CloseDiff, category: "Compare", title: "Close Diff Viewer", shortcut: "Esc" },
    PaletteEntry { command: PaletteCommand::Find, category: "Search", title: "Find in Document", shortcut: "Ctrl+F" },
    PaletteEntry { command: PaletteCommand::Replace, category: "Search", title: "Find and Replace", shortcut: "Ctrl+H" },
    PaletteEntry { command: PaletteCommand::FindInFiles, category: "Search", title: "Find in Files (Parallel)", shortcut: "Ctrl+Shift+F" },
    PaletteEntry { command: PaletteCommand::GoToLine, category: "Search", title: "Go to Line…", shortcut: "Ctrl+G" },
    PaletteEntry { command: PaletteCommand::BookmarkAll, category: "Search", title: "Bookmark All Matching Lines", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ExtractMatchingLines, category: "Search", title: "Extract Matching Lines to New Tab", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ToggleBookmark, category: "Search", title: "Toggle Bookmark at Caret", shortcut: "Ctrl+F2" },
    PaletteEntry { command: PaletteCommand::NextBookmark, category: "Search", title: "Next Bookmark", shortcut: "F2" },
    PaletteEntry { command: PaletteCommand::PrevBookmark, category: "Search", title: "Previous Bookmark", shortcut: "Shift+F2" },
    PaletteEntry { command: PaletteCommand::ClearBookmarks, category: "Search", title: "Clear All Bookmarks", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ToggleWordWrap, category: "View", title: "Toggle Word Wrap", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ToggleFollowTail, category: "View", title: "Follow Tail (Live Log)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ExtractLogErrors, category: "Search", title: "Extract Log Errors (ERROR / FATAL)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ExtractLogWarnErrors, category: "Search", title: "Extract Log Warnings & Errors", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ToggleLineNumbers, category: "View", title: "Toggle Line Numbers", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ToggleWhitespace, category: "View", title: "Toggle Visible Whitespace", shortcut: "" },
    PaletteEntry { command: PaletteCommand::FoldAll, category: "View", title: "Fold All Code Blocks", shortcut: "" },
    PaletteEntry { command: PaletteCommand::UnfoldAll, category: "View", title: "Unfold All Code Blocks", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ZoomIn, category: "View", title: "Zoom In", shortcut: "Ctrl++" },
    PaletteEntry { command: PaletteCommand::ZoomOut, category: "View", title: "Zoom Out", shortcut: "Ctrl+-" },
    PaletteEntry { command: PaletteCommand::ZoomReset, category: "View", title: "Reset Zoom (100%)", shortcut: "Ctrl+0" },
    PaletteEntry { command: PaletteCommand::DuplicateLines, category: "Edit", title: "Duplicate Line / Selection", shortcut: "Ctrl+D" },
    PaletteEntry { command: PaletteCommand::DeleteLines, category: "Edit", title: "Delete Line", shortcut: "Ctrl+Shift+K" },
    PaletteEntry { command: PaletteCommand::ToggleLineComment, category: "Edit", title: "Toggle Line Comment", shortcut: "Ctrl+/" },
    PaletteEntry { command: PaletteCommand::SortLinesAsc, category: "Edit", title: "Sort Lines Ascending", shortcut: "" },
    PaletteEntry { command: PaletteCommand::SortLinesDesc, category: "Edit", title: "Sort Lines Descending", shortcut: "" },
    PaletteEntry { command: PaletteCommand::SortLinesNumericAsc, category: "Edit", title: "Sort Lines Numerically (Asc)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::SortLinesNumericDesc, category: "Edit", title: "Sort Lines Numerically (Desc)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::DeduplicateLines, category: "Edit", title: "Remove Duplicate Lines", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ReverseLines, category: "Edit", title: "Reverse Line Order", shortcut: "" },
    PaletteEntry { command: PaletteCommand::JoinLines, category: "Edit", title: "Join Lines", shortcut: "Ctrl+J" },
    PaletteEntry { command: PaletteCommand::NumberLines, category: "Edit", title: "Number Lines (1. )", shortcut: "" },
    PaletteEntry { command: PaletteCommand::TrimLeadingWhitespace, category: "Edit", title: "Trim Leading Whitespace", shortcut: "" },
    PaletteEntry { command: PaletteCommand::TrimTrailingWhitespace, category: "Edit", title: "Trim Trailing Whitespace", shortcut: "" },
    PaletteEntry { command: PaletteCommand::RemoveEmptyLines, category: "Edit", title: "Remove Empty Lines", shortcut: "" },
    PaletteEntry { command: PaletteCommand::FormatJsonPretty, category: "Format", title: "Format JSON (Pretty)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::MinifyJson, category: "Format", title: "Minify JSON", shortcut: "" },
    PaletteEntry { command: PaletteCommand::FormatXmlPretty, category: "Format", title: "Format XML (Pretty)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::MinifyXml, category: "Format", title: "Minify XML", shortcut: "" },
    PaletteEntry { command: PaletteCommand::FormatToml, category: "Format", title: "Format TOML (Pretty)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::OpenQuickSwitcher, category: "View", title: "Quick Switch File / Tab…", shortcut: "Ctrl+P" },
    PaletteEntry { command: PaletteCommand::ToggleLiveFilter, category: "Search", title: "Live Line Filter…", shortcut: "Ctrl+Alt+F" },
    PaletteEntry { command: PaletteCommand::ToggleOutline, category: "View", title: "Document Outline", shortcut: "Ctrl+Shift+O" },
    PaletteEntry { command: PaletteCommand::ToggleMarkdownPreview, category: "View", title: "Markdown Live Preview", shortcut: "Ctrl+Shift+V" },
    PaletteEntry { command: PaletteCommand::ToggleMarkdownLive, category: "View", title: "Markdown Live WYSIWYG", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ToggleRainbowCsv, category: "View", title: "Rainbow CSV Columns", shortcut: "" },
    PaletteEntry { command: PaletteCommand::Base64Encode, category: "Format", title: "Base64 Encode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::Base64Decode, category: "Format", title: "Base64 Decode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::UrlEncode, category: "Format", title: "URL Encode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::UrlDecode, category: "Format", title: "URL Decode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::UnicodeEscape, category: "Format", title: "Unicode Escape (\\uXXXX)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::UnicodeUnescape, category: "Format", title: "Unicode Unescape", shortcut: "" },
    PaletteEntry { command: PaletteCommand::AlignByEquals, category: "Format", title: "Align by '='", shortcut: "" },
    PaletteEntry { command: PaletteCommand::AlignByColon, category: "Format", title: "Align by ':'", shortcut: "" },
    PaletteEntry { command: PaletteCommand::AlignColumnsComma, category: "Format", title: "Align Columns (Comma)", shortcut: "" },
    PaletteEntry { command: PaletteCommand::AlignColumnsTab, category: "Format", title: "Align Columns (Tab)", shortcut: "" },
    PaletteEntry {
        command: PaletteCommand::ToggleMacroRecording,
        category: "Macro",
        title: "Start / Stop Recording Macro",
        shortcut: "Ctrl+Shift+R",
    },
    PaletteEntry { command: PaletteCommand::PlayMacro, category: "Macro", title: "Play Macro", shortcut: "Ctrl+Shift+M" },
    PaletteEntry { command: PaletteCommand::PlayMacro5x, category: "Macro", title: "Play Macro 5 Times", shortcut: "" },
    PaletteEntry { command: PaletteCommand::PlayMacroUntilEof, category: "Macro", title: "Play Macro Until End of File", shortcut: "" },
    PaletteEntry { command: PaletteCommand::Uppercase, category: "Edit", title: "Convert Selection to UPPERCASE", shortcut: "Ctrl+Shift+U" },
    PaletteEntry { command: PaletteCommand::Lowercase, category: "Edit", title: "Convert Selection to lowercase", shortcut: "Ctrl+U" },
    PaletteEntry { command: PaletteCommand::ModeDark, category: "Theme", title: "Switch to Dark Mode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ModeLight, category: "Theme", title: "Switch to Light Mode", shortcut: "" },
    PaletteEntry { command: PaletteCommand::ToggleHighContrast, category: "Theme", title: "Toggle High Contrast", shortcut: "" },
];

/// Persistent UI state for the Command Palette modal overlay.
#[derive(Default)]
pub struct CommandPaletteState {
    /// Whether the palette overlay is currently open.
    pub open: bool,
    /// Current filter query typed by the user.
    pub query: String,
    /// Highlighted row index within the filtered results.
    pub selected: usize,
    /// Focus the query input box on the next frame.
    pub focus_input: bool,
}

impl CommandPaletteState {
    /// Opens the command palette with an empty query and focuses the input.
    pub fn open_fresh(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.focus_input = true;
    }
}

/// Reusable `nucleo-matcher` (Helix/Smith-Waterman) fuzzy scorer avoiding per-candidate pattern parsing.
pub struct FuzzyScorer {
    matcher: Matcher,
    pattern: Pattern,
    buf: Vec<char>,
    empty: bool,
}

impl FuzzyScorer {
    /// Compiles a case-insensitive, Unicode-normalized fuzzy query pattern once for batch scoring.
    #[must_use]
    pub fn new(query: &str) -> Self {
        let trimmed = query.trim();
        let empty = trimmed.is_empty();
        let pattern = Pattern::parse(trimmed, CaseMatching::Ignore, Normalization::Smart);
        Self { matcher: Matcher::new(Config::DEFAULT), pattern, buf: Vec::with_capacity(128), empty }
    }

    /// Scores `haystack` against this compiled pattern; higher scores indicate stronger matches.
    #[must_use]
    pub fn score(&mut self, haystack: &str) -> Option<i32> {
        if self.empty {
            return Some(0);
        }
        self.buf.clear();
        let utf32 = Utf32Str::new(haystack, &mut self.buf);
        self.pattern.score(utf32, &mut self.matcher).map(|s| s.min(i32::MAX as u32) as i32)
    }
}

/// Scores `query` against `haystack` using `nucleo-matcher` Smith-Waterman fuzzy matching.
/// Higher scores indicate stronger prefix/word-boundary/consecutive matches.
#[must_use]
pub fn fuzzy_score(query: &str, haystack: &str) -> Option<i32> {
    FuzzyScorer::new(query).score(haystack)
}

/// Returns catalog entries matching `query` (matching both English and active translated labels),
/// sorted by descending fuzzy match score.
#[must_use]
pub fn filter_catalog(query: &str) -> Vec<&'static PaletteEntry> {
    let mut scorer = FuzzyScorer::new(query);
    let mut scored: Vec<(i32, usize, &'static PaletteEntry)> = CATALOG
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            let en_full = format!("{}: {}", entry.category, entry.title);
            let loc_full = format!("{}: {}", tr(entry.category), tr(entry.title));
            let score_en = scorer.score(&en_full);
            let score_loc = scorer.score(&loc_full);
            let best = match (score_en, score_loc) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            };
            best.map(|s| (s, idx, entry))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, entry)| entry).collect()
}

/// Renders the floating Command Palette overlay and returns the chosen [`PaletteCommand`] if executed.
pub fn show_command_palette(ctx: &egui::Context, state: &mut CommandPaletteState, palette: &EditorPalette) -> Option<PaletteCommand> {
    if !state.open {
        return None;
    }

    let matches = filter_catalog(&state.query);
    if matches.is_empty() {
        state.selected = 0;
    } else {
        state.selected = state.selected.min(matches.len() - 1);
    }

    let mut executed: Option<PaletteCommand> = None;
    let mut close_now = false;

    let (pressed_esc, pressed_down, pressed_up, pressed_enter) =
        ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::ArrowUp), i.key_pressed(Key::Enter)));
    if pressed_esc {
        close_now = true;
    } else if pressed_down && !matches.is_empty() {
        state.selected = (state.selected + 1) % matches.len();
    } else if pressed_up && !matches.is_empty() {
        state.selected = (state.selected + matches.len() - 1) % matches.len();
    } else if pressed_enter && let Some(entry) = matches.get(state.selected) {
        executed = Some(entry.command);
        close_now = true;
    }

    // Translucent click-outside backdrop placed above AppShell layers and strictly below the modal.
    let screen = ctx.content_rect();
    let _ =
        Area::new(egui::Id::NULL.with("textcraft_palette_backdrop")).order(Order::Foreground).fade_in(false).fixed_pos(screen.min).show(ctx, |ui| {
            let resp = ui.allocate_rect(screen, Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Dialog, true, "Dismiss Command Palette"));
            let veil = Color32::from_rgba_unmultiplied(0, 0, 0, if palette.is_dark { 130 } else { 72 });
            ui.painter().rect_filled(screen, 0.0, veil);
            if resp.clicked() {
                close_now = true;
            }
        });

    let opaque_bg = palette.card_bg;
    let modal_w = 540.0f32.min((screen.width() - 32.0).max(320.0));
    let modal_pos = Pos2::new((screen.min.x + (screen.width() - modal_w) * 0.5).round(), screen.min.y + 58.0);
    let modal =
        Area::new(egui::Id::NULL.with("textcraft_command_palette")).order(Order::Tooltip).fade_in(false).fixed_pos(modal_pos).show(ctx, |ui| {
            let frame = Frame::NONE
                .fill(opaque_bg)
                .stroke(Stroke::new(1.0, palette.card_border))
                .corner_radius(CornerRadius::same(12))
                .shadow(Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) })
                .inner_margin(Margin::same(10));
            frame.show(ui, |ui| {
                ui.set_width(modal_w - 20.0);
                let input = TextField::search("Command Palette", Bind::bound(&mut state.query))
                    .placeholder(tr("Type a command (e.g. split, diff, wrap, fold)…"))
                    .width_chars(56)
                    .keeps_on_escape()
                    .show(ui);
                if state.focus_input {
                    input.response.request_focus();
                    state.focus_input = false;
                }
                if !input.events.is_empty() {
                    state.selected = 0;
                }

                ui.add_space(8.0);
                if matches.is_empty() {
                    let _ = Text::new(tr("No matching commands")).shade(Shade::Muted).show(ui);
                } else {
                    render_palette_list(ui, &matches, state.selected, palette, &mut executed, &mut close_now);
                }
            });
        });
    ctx.move_to_top(modal.response.layer_id);

    if close_now {
        state.open = false;
    }
    executed
}

fn render_palette_list(
    ui: &mut Ui,
    matches: &[&'static PaletteEntry],
    selected: usize,
    palette: &EditorPalette,
    executed: &mut Option<PaletteCommand>,
    close_now: &mut bool,
) {
    if ui.is_sizing_pass() {
        return;
    }
    let row_font = UiType::proportional(UiType::BODY);
    let key_font = FontId::monospace(11.5);
    let row_height = 28.0;

    let list_height = ((matches.len() as f32) * row_height + 8.0).min(320.0);
    ScrollArea::vertical().id_salt("textcraft_palette_list").min_scrolled_height(list_height).max_height(320.0).show(ui, |ui| {
        let width = ui.available_width().max(480.0);
        for (idx, entry) in matches.iter().enumerate() {
            let is_sel = idx == selected;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_height), Sense::click());
            let label = format!("{}: {}", entry.category, entry.title);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));

            let painter = ui.painter_at(rect);
            let highlighted = is_sel || resp.hovered();
            if highlighted {
                paint_smooth_rounded_rect(&painter, rect, UiRadius::CONTROL, palette.menu_hover_bg, Stroke::NONE);
            }

            let mid_y = rect.center().y;
            let cat_color = palette.text_muted;
            let cat_text = format!("{}: ", tr(entry.category));
            let cat_galley = ui.fonts_mut(|f| f.layout_no_wrap(cat_text, row_font.clone(), cat_color));
            let cat_w = cat_galley.size().x;
            painter.galley(Pos2::new(rect.min.x + 12.0, mid_y - cat_galley.size().y * 0.5), cat_galley, cat_color);

            let title_color = palette.text_normal;
            let title_galley = ui.fonts_mut(|f| f.layout_no_wrap(tr(entry.title).to_owned(), row_font.clone(), title_color));
            painter.galley(Pos2::new(rect.min.x + 12.0 + cat_w, mid_y - title_galley.size().y * 0.5), title_galley, title_color);

            if !entry.shortcut.is_empty() {
                painter.text(Pos2::new(rect.max.x - 12.0, mid_y), Align2::RIGHT_CENTER, entry.shortcut, key_font.clone(), cat_color);
            }

            if is_sel {
                resp.scroll_to_me(Some(egui::Align::Center));
            }
            if resp.clicked() {
                *executed = Some(entry.command);
                *close_now = true;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_score_ranks_prefix_and_subsequence_matches() {
        let split_hits = filter_catalog("split right");
        assert!(!split_hits.is_empty());
        assert_eq!(split_hits[0].command, PaletteCommand::Split(SplitDirection::Right));

        let diff_hits = filter_catalog("diff");
        assert!(diff_hits.iter().any(|e| matches!(e.command, PaletteCommand::CompareSplitPanes | PaletteCommand::CloseDiff)));

        assert!(fuzzy_score("zzz_nonexistent_cmd", "File: Save").is_none());
    }
}
