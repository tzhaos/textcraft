//! Pure declarative customizable global keyboard shortcut resolver for TextCraft.
//!
//! Maps `(egui::Key, egui::Modifiers, ShortcutContext)` onto [`MenuAction`] through
//! [`KeymapConfig`], supporting persisted user overrides, human-readable formatting,
//! and conflict detection while sharing a single execution path with the MenuBar
//! and Command Palette.

use std::collections::BTreeMap;

use egui::{Key, Modifiers};
use serde::{Deserialize, Serialize};
use textcraft_engine::Command;

use crate::menu_bar::MenuAction;
use crate::split::SplitDirection;

/// Minimal modal visibility context needed to disambiguate `Esc` and `F7`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ShortcutContext {
    /// Whether the floating Find/Replace overlay is currently open.
    pub find_open: bool,
    /// Whether the floating Go-to-Line overlay is currently open.
    pub goto_open: bool,
    /// Whether the built-in Diff viewer is currently open.
    pub diff_open: bool,
}

/// Grouping category displayed in the Settings -> Shortcuts editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutCategory {
    File,
    Edit,
    Search,
    View,
    Macro,
}

impl ShortcutCategory {
    /// All categories in Settings display order.
    pub const ALL: &'static [Self] = &[Self::File, Self::Edit, Self::Search, Self::View, Self::Macro];

    /// Untranslated English card heading (pass through `tr()`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Edit => "Edit",
            Self::Search => "Search",
            Self::View => "View",
            Self::Macro => "Macro",
        }
    }
}

/// Serializable subset of `egui::Key` supported for custom user keybindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum KeyCode {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Comma,
    Slash,
    Backslash,
    OpenBracket,
    CloseBracket,
    Plus,
    Minus,
    Equals,
    Space,
}

impl KeyCode {
    /// Converts an `egui::Key` into a serializable [`KeyCode`], if bindable.
    #[must_use]
    pub const fn from_egui(key: Key) -> Option<Self> {
        match key {
            Key::A => Some(Self::A),
            Key::B => Some(Self::B),
            Key::C => Some(Self::C),
            Key::D => Some(Self::D),
            Key::E => Some(Self::E),
            Key::F => Some(Self::F),
            Key::G => Some(Self::G),
            Key::H => Some(Self::H),
            Key::I => Some(Self::I),
            Key::J => Some(Self::J),
            Key::K => Some(Self::K),
            Key::L => Some(Self::L),
            Key::M => Some(Self::M),
            Key::N => Some(Self::N),
            Key::O => Some(Self::O),
            Key::P => Some(Self::P),
            Key::Q => Some(Self::Q),
            Key::R => Some(Self::R),
            Key::S => Some(Self::S),
            Key::T => Some(Self::T),
            Key::U => Some(Self::U),
            Key::V => Some(Self::V),
            Key::W => Some(Self::W),
            Key::X => Some(Self::X),
            Key::Y => Some(Self::Y),
            Key::Z => Some(Self::Z),
            Key::Num0 => Some(Self::Num0),
            Key::Num1 => Some(Self::Num1),
            Key::Num2 => Some(Self::Num2),
            Key::Num3 => Some(Self::Num3),
            Key::Num4 => Some(Self::Num4),
            Key::Num5 => Some(Self::Num5),
            Key::Num6 => Some(Self::Num6),
            Key::Num7 => Some(Self::Num7),
            Key::Num8 => Some(Self::Num8),
            Key::Num9 => Some(Self::Num9),
            Key::F1 => Some(Self::F1),
            Key::F2 => Some(Self::F2),
            Key::F3 => Some(Self::F3),
            Key::F4 => Some(Self::F4),
            Key::F5 => Some(Self::F5),
            Key::F6 => Some(Self::F6),
            Key::F7 => Some(Self::F7),
            Key::F8 => Some(Self::F8),
            Key::F9 => Some(Self::F9),
            Key::F10 => Some(Self::F10),
            Key::F11 => Some(Self::F11),
            Key::F12 => Some(Self::F12),
            Key::ArrowUp => Some(Self::ArrowUp),
            Key::ArrowDown => Some(Self::ArrowDown),
            Key::ArrowLeft => Some(Self::ArrowLeft),
            Key::ArrowRight => Some(Self::ArrowRight),
            Key::Comma => Some(Self::Comma),
            Key::Slash => Some(Self::Slash),
            Key::Backslash => Some(Self::Backslash),
            Key::OpenBracket => Some(Self::OpenBracket),
            Key::CloseBracket => Some(Self::CloseBracket),
            Key::Plus => Some(Self::Plus),
            Key::Minus => Some(Self::Minus),
            Key::Equals => Some(Self::Equals),
            Key::Space => Some(Self::Space),
            _ => None,
        }
    }

    /// Concise display name shown on keycap badges and menu shortcut hints.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::E => "E",
            Self::F => "F",
            Self::G => "G",
            Self::H => "H",
            Self::I => "I",
            Self::J => "J",
            Self::K => "K",
            Self::L => "L",
            Self::M => "M",
            Self::N => "N",
            Self::O => "O",
            Self::P => "P",
            Self::Q => "Q",
            Self::R => "R",
            Self::S => "S",
            Self::T => "T",
            Self::U => "U",
            Self::V => "V",
            Self::W => "W",
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::Num0 => "0",
            Self::Num1 => "1",
            Self::Num2 => "2",
            Self::Num3 => "3",
            Self::Num4 => "4",
            Self::Num5 => "5",
            Self::Num6 => "6",
            Self::Num7 => "7",
            Self::Num8 => "8",
            Self::Num9 => "9",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
            Self::ArrowUp => "Up",
            Self::ArrowDown => "Down",
            Self::ArrowLeft => "Left",
            Self::ArrowRight => "Right",
            Self::Comma => ",",
            Self::Slash => "/",
            Self::Backslash => "\\",
            Self::OpenBracket => "[",
            Self::CloseBracket => "]",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Equals => "=",
            Self::Space => "Space",
        }
    }

    /// Returns `true` for function keys (`F1..=F12`) that may be bound without a modifier.
    #[must_use]
    pub const fn is_function_key(self) -> bool {
        matches!(
            self,
            Self::F1 | Self::F2 | Self::F3 | Self::F4 | Self::F5 | Self::F6 | Self::F7 | Self::F8 | Self::F9 | Self::F10 | Self::F11 | Self::F12
        )
    }
}

/// Concrete modifier + key combination bound to a [`ShortcutId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct KeyBinding {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: KeyCode,
}

impl KeyBinding {
    /// Convenience constructor.
    #[must_use]
    pub const fn new(ctrl: bool, shift: bool, alt: bool, key: KeyCode) -> Self {
        Self { ctrl, shift, alt, key }
    }

    /// Returns `true` if `self` is safe to bind globally (requires Ctrl/Alt or a Function key so
    /// normal text typing is never hijacked).
    #[must_use]
    pub const fn is_valid_global(self) -> bool {
        self.ctrl || self.alt || self.key.is_function_key()
    }

    /// Formats as a clean desktop shortcut label (e.g. `"Ctrl+Shift+P"`, `"Alt+Up"`).
    #[must_use]
    pub fn format_display(self) -> String {
        let mut parts: Vec<&'static str> = Vec::with_capacity(4);
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        parts.push(self.key.label());
        parts.join("+")
    }

    /// Checks whether an `egui` key press + modifiers matches this binding.
    #[must_use]
    pub fn matches(self, key: Key, mods: Modifiers) -> bool {
        let cmd = mods.command || mods.ctrl;
        if self.ctrl != cmd || self.alt != mods.alt || self.shift != mods.shift {
            return false;
        }
        match KeyCode::from_egui(key) {
            Some(code) if code == self.key => true,
            // Treat `Ctrl+=` as equivalent to `Ctrl++` so US keyboards zoom cleanly without Shift.
            Some(KeyCode::Equals) if self.key == KeyCode::Plus => true,
            _ => false,
        }
    }
}

/// Stable identifier for every user-configurable global shortcut in TextCraft.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ShortcutId {
    NewTab,
    OpenFile,
    Save,
    SaveAs,
    CloseTab,
    OpenSettings,
    DuplicateLines,
    DeleteLines,
    MoveLinesUp,
    MoveLinesDown,
    ToggleLineComment,
    SelectNextOccurrence,
    SelectAllOccurrences,
    Uppercase,
    Lowercase,
    AddCursorAbove,
    AddCursorBelow,
    JoinLines,
    Find,
    Replace,
    FindInFiles,
    ToggleLiveFilter,
    GoToLine,
    ToggleBookmark,
    NextBookmark,
    PrevBookmark,
    OpenCommandPalette,
    OpenQuickSwitcher,
    ToggleOutline,
    ToggleMarkdownPreview,
    ToggleWordWrap,
    SplitRight,
    SplitDown,
    FocusNextPane,
    FocusPrevPane,
    ToggleFold,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleMacroRecording,
    PlayMacro,
}

impl ShortcutId {
    /// Complete ordered list of configurable shortcuts displayed in Settings -> Shortcuts.
    pub const ALL: &'static [Self] = &[
        Self::NewTab,
        Self::OpenFile,
        Self::Save,
        Self::SaveAs,
        Self::CloseTab,
        Self::OpenSettings,
        Self::DuplicateLines,
        Self::DeleteLines,
        Self::MoveLinesUp,
        Self::MoveLinesDown,
        Self::ToggleLineComment,
        Self::SelectNextOccurrence,
        Self::SelectAllOccurrences,
        Self::Uppercase,
        Self::Lowercase,
        Self::AddCursorAbove,
        Self::AddCursorBelow,
        Self::JoinLines,
        Self::Find,
        Self::Replace,
        Self::FindInFiles,
        Self::ToggleLiveFilter,
        Self::GoToLine,
        Self::ToggleBookmark,
        Self::NextBookmark,
        Self::PrevBookmark,
        Self::OpenCommandPalette,
        Self::OpenQuickSwitcher,
        Self::ToggleOutline,
        Self::ToggleMarkdownPreview,
        Self::ToggleWordWrap,
        Self::SplitRight,
        Self::SplitDown,
        Self::FocusNextPane,
        Self::FocusPrevPane,
        Self::ToggleFold,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomReset,
        Self::ToggleMacroRecording,
        Self::PlayMacro,
    ];

    /// Category card in Settings -> Shortcuts.
    #[must_use]
    pub const fn category(self) -> ShortcutCategory {
        match self {
            Self::NewTab | Self::OpenFile | Self::Save | Self::SaveAs | Self::CloseTab | Self::OpenSettings => ShortcutCategory::File,
            Self::DuplicateLines
            | Self::DeleteLines
            | Self::MoveLinesUp
            | Self::MoveLinesDown
            | Self::ToggleLineComment
            | Self::SelectNextOccurrence
            | Self::SelectAllOccurrences
            | Self::Uppercase
            | Self::Lowercase
            | Self::AddCursorAbove
            | Self::AddCursorBelow
            | Self::JoinLines => ShortcutCategory::Edit,
            Self::Find
            | Self::Replace
            | Self::FindInFiles
            | Self::ToggleLiveFilter
            | Self::GoToLine
            | Self::ToggleBookmark
            | Self::NextBookmark
            | Self::PrevBookmark => ShortcutCategory::Search,
            Self::OpenCommandPalette
            | Self::OpenQuickSwitcher
            | Self::ToggleOutline
            | Self::ToggleMarkdownPreview
            | Self::ToggleWordWrap
            | Self::SplitRight
            | Self::SplitDown
            | Self::FocusNextPane
            | Self::FocusPrevPane
            | Self::ToggleFold
            | Self::ZoomIn
            | Self::ZoomOut
            | Self::ZoomReset => ShortcutCategory::View,
            Self::ToggleMacroRecording | Self::PlayMacro => ShortcutCategory::Macro,
        }
    }

    /// Untranslated English display name (pass through `tr()`).
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::NewTab => "New Tab",
            Self::OpenFile => "Open File…",
            Self::Save => "Save",
            Self::SaveAs => "Save As…",
            Self::CloseTab => "Close Active Tab",
            Self::OpenSettings => "Open Settings Tab",
            Self::DuplicateLines => "Duplicate Line / Selection",
            Self::DeleteLines => "Delete Line",
            Self::MoveLinesUp => "Move Line Up",
            Self::MoveLinesDown => "Move Line Down",
            Self::ToggleLineComment => "Toggle Line Comment",
            Self::SelectNextOccurrence => "Select Next Occurrence",
            Self::SelectAllOccurrences => "Select All Occurrences",
            Self::Uppercase => "Convert Selection to UPPERCASE",
            Self::Lowercase => "Convert Selection to lowercase",
            Self::AddCursorAbove => "Add Cursor Above",
            Self::AddCursorBelow => "Add Cursor Below",
            Self::JoinLines => "Join Lines",
            Self::Find => "Find in Document",
            Self::Replace => "Find and Replace",
            Self::FindInFiles => "Find in Files (Parallel)",
            Self::ToggleLiveFilter => "Live Line Filter…",
            Self::GoToLine => "Go to Line…",
            Self::ToggleBookmark => "Toggle Bookmark at Caret",
            Self::NextBookmark => "Next Bookmark",
            Self::PrevBookmark => "Previous Bookmark",
            Self::OpenCommandPalette => "Command Palette…",
            Self::OpenQuickSwitcher => "Quick Switch File / Tab…",
            Self::ToggleOutline => "Document Outline",
            Self::ToggleMarkdownPreview => "Markdown Live Preview",
            Self::ToggleWordWrap => "Toggle Word Wrap",
            Self::SplitRight => "Split Editor Right",
            Self::SplitDown => "Split Editor Down",
            Self::FocusNextPane => "Focus Next Split Pane",
            Self::FocusPrevPane => "Focus Previous Split Pane",
            Self::ToggleFold => "Toggle Fold at Caret",
            Self::ZoomIn => "Zoom In",
            Self::ZoomOut => "Zoom Out",
            Self::ZoomReset => "Reset Zoom (100%)",
            Self::ToggleMacroRecording => "Start / Stop Recording Macro",
            Self::PlayMacro => "Play Macro",
        }
    }

    /// Factory default binding for this shortcut.
    #[must_use]
    pub const fn default_binding(self) -> KeyBinding {
        match self {
            Self::NewTab => KeyBinding::new(true, false, false, KeyCode::N),
            Self::OpenFile => KeyBinding::new(true, false, false, KeyCode::O),
            Self::Save => KeyBinding::new(true, false, false, KeyCode::S),
            Self::SaveAs => KeyBinding::new(true, true, false, KeyCode::S),
            Self::CloseTab => KeyBinding::new(true, false, false, KeyCode::W),
            Self::OpenSettings => KeyBinding::new(true, false, false, KeyCode::Comma),
            Self::DuplicateLines => KeyBinding::new(true, false, false, KeyCode::D),
            Self::DeleteLines => KeyBinding::new(true, true, false, KeyCode::K),
            Self::MoveLinesUp => KeyBinding::new(false, false, true, KeyCode::ArrowUp),
            Self::MoveLinesDown => KeyBinding::new(false, false, true, KeyCode::ArrowDown),
            Self::ToggleLineComment => KeyBinding::new(true, false, false, KeyCode::Slash),
            Self::SelectNextOccurrence => KeyBinding::new(false, false, true, KeyCode::J),
            Self::SelectAllOccurrences => KeyBinding::new(true, true, false, KeyCode::L),
            Self::Uppercase => KeyBinding::new(true, true, false, KeyCode::U),
            Self::Lowercase => KeyBinding::new(true, false, false, KeyCode::U),
            Self::AddCursorAbove => KeyBinding::new(true, false, true, KeyCode::ArrowUp),
            Self::AddCursorBelow => KeyBinding::new(true, false, true, KeyCode::ArrowDown),
            Self::JoinLines => KeyBinding::new(true, false, false, KeyCode::J),
            Self::Find => KeyBinding::new(true, false, false, KeyCode::F),
            Self::Replace => KeyBinding::new(true, false, false, KeyCode::H),
            Self::FindInFiles => KeyBinding::new(true, true, false, KeyCode::F),
            Self::ToggleLiveFilter => KeyBinding::new(true, false, true, KeyCode::F),
            Self::GoToLine => KeyBinding::new(true, false, false, KeyCode::G),
            Self::ToggleBookmark => KeyBinding::new(true, false, false, KeyCode::F2),
            Self::NextBookmark => KeyBinding::new(false, false, false, KeyCode::F2),
            Self::PrevBookmark => KeyBinding::new(false, true, false, KeyCode::F2),
            Self::OpenCommandPalette => KeyBinding::new(true, true, false, KeyCode::P),
            Self::OpenQuickSwitcher => KeyBinding::new(true, false, false, KeyCode::P),
            Self::ToggleOutline => KeyBinding::new(true, true, false, KeyCode::O),
            Self::ToggleMarkdownPreview => KeyBinding::new(true, true, false, KeyCode::V),
            Self::ToggleWordWrap => KeyBinding::new(false, false, true, KeyCode::Z),
            Self::SplitRight => KeyBinding::new(true, false, false, KeyCode::Backslash),
            Self::SplitDown => KeyBinding::new(true, true, false, KeyCode::Backslash),
            Self::FocusNextPane => KeyBinding::new(false, false, false, KeyCode::F6),
            Self::FocusPrevPane => KeyBinding::new(false, true, false, KeyCode::F6),
            Self::ToggleFold => KeyBinding::new(true, true, false, KeyCode::OpenBracket),
            Self::ZoomIn => KeyBinding::new(true, false, false, KeyCode::Plus),
            Self::ZoomOut => KeyBinding::new(true, false, false, KeyCode::Minus),
            Self::ZoomReset => KeyBinding::new(true, false, false, KeyCode::Num0),
            Self::ToggleMacroRecording => KeyBinding::new(true, true, false, KeyCode::R),
            Self::PlayMacro => KeyBinding::new(true, true, false, KeyCode::M),
        }
    }

    /// Maps this shortcut identifier onto the workbench [`MenuAction`] it triggers.
    #[must_use]
    pub fn to_action(self) -> MenuAction {
        match self {
            Self::NewTab => MenuAction::Command(Command::NewTab),
            Self::OpenFile => MenuAction::OpenDialog,
            Self::Save => MenuAction::SaveSmart,
            Self::SaveAs => MenuAction::SaveAsDialog,
            Self::CloseTab => MenuAction::CloseActiveTab,
            Self::OpenSettings => MenuAction::OpenSettings,
            Self::DuplicateLines => MenuAction::Command(Command::DuplicateLines),
            Self::DeleteLines => MenuAction::Command(Command::DeleteLines),
            Self::MoveLinesUp => MenuAction::Command(Command::MoveLines { up: true }),
            Self::MoveLinesDown => MenuAction::Command(Command::MoveLines { up: false }),
            Self::ToggleLineComment => MenuAction::Command(Command::ToggleLineComment),
            Self::SelectNextOccurrence => MenuAction::Command(Command::SelectNextOccurrence),
            Self::SelectAllOccurrences => MenuAction::Command(Command::SelectAllOccurrences),
            Self::Uppercase => MenuAction::Command(Command::TransformCase { uppercase: true }),
            Self::Lowercase => MenuAction::Command(Command::TransformCase { uppercase: false }),
            Self::AddCursorAbove => MenuAction::Command(Command::AddCursorVertical { up: true }),
            Self::AddCursorBelow => MenuAction::Command(Command::AddCursorVertical { up: false }),
            Self::JoinLines => MenuAction::Command(Command::JoinLines { separator: " ".to_owned() }),
            Self::Find => MenuAction::OpenFind { replace: false },
            Self::Replace => MenuAction::OpenFind { replace: true },
            Self::FindInFiles => MenuAction::OpenFindInFiles,
            Self::ToggleLiveFilter => MenuAction::ToggleLiveFilter,
            Self::GoToLine => MenuAction::OpenGoToLine,
            Self::ToggleBookmark => MenuAction::ToggleBookmarkAtCaret,
            Self::NextBookmark => MenuAction::JumpBookmark { forward: true },
            Self::PrevBookmark => MenuAction::JumpBookmark { forward: false },
            Self::OpenCommandPalette => MenuAction::OpenCommandPalette,
            Self::OpenQuickSwitcher => MenuAction::OpenQuickSwitcher,
            Self::ToggleOutline => MenuAction::ToggleOutline,
            Self::ToggleMarkdownPreview => MenuAction::ToggleMarkdownPreview,
            Self::ToggleWordWrap => MenuAction::ToggleWordWrap,
            Self::SplitRight => MenuAction::SplitPane(SplitDirection::Right),
            Self::SplitDown => MenuAction::SplitPane(SplitDirection::Down),
            Self::FocusNextPane => MenuAction::FocusNextPane,
            Self::FocusPrevPane => MenuAction::FocusPrevPane,
            Self::ToggleFold => MenuAction::ToggleFoldAtCaret,
            Self::ZoomIn => MenuAction::ZoomIn,
            Self::ZoomOut => MenuAction::ZoomOut,
            Self::ZoomReset => MenuAction::ZoomReset,
            Self::ToggleMacroRecording => MenuAction::ToggleMacroRecording,
            Self::PlayMacro => MenuAction::PlayMacro { times: 1 },
        }
    }
}

/// Persisted table of user-customized shortcut overrides (empty = 100% factory defaults).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeymapConfig {
    /// Sparse map of overridden shortcuts. Removing an entry restores its factory default.
    pub overrides: BTreeMap<ShortcutId, KeyBinding>,
}

impl KeymapConfig {
    /// Returns the active [`KeyBinding`] for `id` (override if set, otherwise factory default).
    #[must_use]
    pub fn effective_binding(&self, id: ShortcutId) -> KeyBinding {
        self.overrides.get(&id).copied().unwrap_or_else(|| id.default_binding())
    }

    /// Returns `true` if `id` differs from its factory default.
    #[must_use]
    pub fn is_customized(&self, id: ShortcutId) -> bool {
        self.overrides.contains_key(&id)
    }

    /// Sets a custom binding for `id` (or removes the override if equal to default).
    pub fn set_override(&mut self, id: ShortcutId, binding: KeyBinding) {
        if binding == id.default_binding() {
            let _ = self.overrides.remove(&id);
        } else {
            let _ = self.overrides.insert(id, binding);
        }
    }

    /// Restores a single shortcut to its factory default.
    pub fn reset(&mut self, id: ShortcutId) {
        let _ = self.overrides.remove(&id);
    }

    /// Clears all custom overrides.
    pub fn reset_all(&mut self) {
        self.overrides.clear();
    }

    /// Returns other [`ShortcutId`]s that currently share the exact same effective [`KeyBinding`].
    #[must_use]
    pub fn conflicts_for(&self, id: ShortcutId) -> Vec<ShortcutId> {
        let mine = self.effective_binding(id);
        ShortcutId::ALL.iter().copied().filter(|&other| other != id && self.effective_binding(other) == mine).collect()
    }

    /// Resolves an `egui` key press against custom overrides, factory defaults, and contextual shortcuts.
    #[must_use]
    pub fn resolve(&self, key: Key, m: Modifiers, ctx: ShortcutContext) -> Option<MenuAction> {
        let cmd = m.command || m.ctrl;
        let shift = m.shift;
        let alt = m.alt;

        // Contextual shortcuts (F1 alias for Command Palette, Ctrl+Tab MRU tab cycle, Diff navigation & Esc).
        if key == Key::F1 && !cmd && !alt && !shift {
            return Some(MenuAction::OpenCommandPalette);
        }
        if key == Key::Tab && cmd && !alt {
            return Some(MenuAction::CycleMruTab);
        }
        if key == Key::F7 && !cmd && !alt {
            return ctx.diff_open.then_some(MenuAction::JumpDiffHunk { forward: !shift });
        }
        if key == Key::Escape && !cmd && !alt && !shift && !ctx.find_open && !ctx.goto_open && ctx.diff_open {
            return Some(MenuAction::CloseDiff);
        }
        // Keep Alt+Shift+Arrow* free for rectangular column/block selection in `editor_view`.
        if alt && shift && !cmd && matches!(key, Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight) {
            return None;
        }

        // Check user overrides first so rebinding wins cleanly over default slots.
        for (&id, &binding) in &self.overrides {
            if binding.matches(key, m) {
                return Some(id.to_action());
            }
        }
        for &id in ShortcutId::ALL {
            if !self.overrides.contains_key(&id) && id.default_binding().matches(key, m) {
                return Some(id.to_action());
            }
        }
        None
    }
}

/// Resolves a single key-press event using the default [`KeymapConfig`].
#[must_use]
pub fn resolve_global_shortcut(key: Key, m: Modifiers, ctx: ShortcutContext) -> Option<MenuAction> {
    KeymapConfig::default().resolve(key, m, ctx)
}

#[cfg(test)]
mod tests {
    use egui::{Key, Modifiers};
    use textcraft_engine::Command;

    use super::{KeyBinding, KeyCode, KeymapConfig, ShortcutContext, ShortcutId, resolve_global_shortcut};
    use crate::menu_bar::MenuAction;

    #[test]
    fn alt_shift_arrows_remain_free_for_column_selection() {
        let alt_shift = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
        assert!(resolve_global_shortcut(Key::ArrowDown, alt_shift, ShortcutContext::default()).is_none());
        assert!(resolve_global_shortcut(Key::ArrowUp, alt_shift, ShortcutContext::default()).is_none());
        assert!(resolve_global_shortcut(Key::ArrowRight, alt_shift, ShortcutContext::default()).is_none());
    }

    #[test]
    fn core_editing_macro_and_navigation_shortcuts_resolve_cleanly() {
        let ctrl = Modifiers { ctrl: true, ..Modifiers::NONE };
        let ctrl_shift = Modifiers { ctrl: true, shift: true, ..Modifiers::NONE };
        let alt = Modifiers { alt: true, ..Modifiers::NONE };
        let ctrl_alt = Modifiers { ctrl: true, alt: true, ..Modifiers::NONE };

        assert!(matches!(resolve_global_shortcut(Key::Z, alt, ShortcutContext::default()), Some(MenuAction::ToggleWordWrap)));
        assert!(matches!(
            resolve_global_shortcut(Key::ArrowUp, alt, ShortcutContext::default()),
            Some(MenuAction::Command(Command::MoveLines { up: true }))
        ));
        assert!(matches!(
            resolve_global_shortcut(Key::ArrowDown, ctrl_alt, ShortcutContext::default()),
            Some(MenuAction::Command(Command::AddCursorVertical { up: false }))
        ));
        assert!(matches!(resolve_global_shortcut(Key::R, ctrl_shift, ShortcutContext::default()), Some(MenuAction::ToggleMacroRecording)));
        assert!(matches!(resolve_global_shortcut(Key::M, ctrl_shift, ShortcutContext::default()), Some(MenuAction::PlayMacro { times: 1 })));
        assert!(matches!(resolve_global_shortcut(Key::P, ctrl_shift, ShortcutContext::default()), Some(MenuAction::OpenCommandPalette)));
        assert!(matches!(resolve_global_shortcut(Key::S, ctrl, ShortcutContext::default()), Some(MenuAction::SaveSmart)));
    }

    #[test]
    fn custom_keymap_overrides_and_detects_conflicts() {
        let mut map = KeymapConfig::default();
        let alt_w = KeyBinding::new(false, false, true, KeyCode::W);
        map.set_override(ShortcutId::ToggleWordWrap, alt_w);
        assert!(map.is_customized(ShortcutId::ToggleWordWrap));
        assert_eq!(map.effective_binding(ShortcutId::ToggleWordWrap).format_display(), "Alt+W");
        assert!(map.conflicts_for(ShortcutId::ToggleWordWrap).is_empty());

        let alt = Modifiers { alt: true, ..Modifiers::NONE };
        assert!(matches!(map.resolve(Key::W, alt, ShortcutContext::default()), Some(MenuAction::ToggleWordWrap)));
        assert!(map.resolve(Key::Z, alt, ShortcutContext::default()).is_none());

        // Creating a deliberate conflict with Ctrl+S reports Save as conflicting.
        map.set_override(ShortcutId::ToggleWordWrap, ShortcutId::Save.default_binding());
        assert_eq!(map.conflicts_for(ShortcutId::ToggleWordWrap), vec![ShortcutId::Save]);

        map.reset(ShortcutId::ToggleWordWrap);
        assert!(!map.is_customized(ShortcutId::ToggleWordWrap));
    }
}
