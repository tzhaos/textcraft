//! Pure declarative global keyboard shortcut resolver for TextCraft.
//!
//! Maps `(egui::Key, egui::Modifiers, ShortcutContext)` onto [`MenuAction`] so
//! global shortcuts share a single execution path with the top MenuBar and Command Palette
//! and can be exhaustively unit-tested without spinning up a GUI window.

use egui::{Key, Modifiers};
use textcraft_engine::Command;

use crate::menu_bar::MenuAction;
use crate::split::SplitDirection;

/// Minimal modal visibility context needed to disambiguate `Esc`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ShortcutContext {
    /// Whether the floating Find/Replace overlay is currently open.
    pub find_open: bool,
    /// Whether the floating Go-to-Line overlay is currently open.
    pub goto_open: bool,
    /// Whether the built-in Diff viewer is currently open.
    pub diff_open: bool,
}

/// Resolves a single key-press event into a workbench [`MenuAction`], if bound globally.
#[must_use]
pub fn resolve_global_shortcut(key: Key, m: Modifiers, ctx: ShortcutContext) -> Option<MenuAction> {
    let cmd = m.command || m.ctrl;
    let shift = m.shift;
    let alt = m.alt;

    if key == Key::F1 && !cmd && !alt && !shift {
        return Some(MenuAction::OpenCommandPalette);
    }
    if key == Key::F7 {
        return ctx.diff_open.then_some(MenuAction::JumpDiffHunk { forward: !shift });
    }
    if key == Key::Escape && !cmd && !alt && !shift && !ctx.find_open && !ctx.goto_open && ctx.diff_open {
        return Some(MenuAction::CloseDiff);
    }
    if key == Key::F6 {
        return Some(if shift { MenuAction::FocusPrevPane } else { MenuAction::FocusNextPane });
    }
    if key == Key::F2 {
        return Some(if cmd { MenuAction::ToggleBookmarkAtCaret } else { MenuAction::JumpBookmark { forward: !shift } });
    }
    if alt && cmd {
        return match key {
            Key::ArrowUp => Some(MenuAction::Command(Command::AddCursorVertical { up: true })),
            Key::ArrowDown => Some(MenuAction::Command(Command::AddCursorVertical { up: false })),
            _ => None,
        };
    }
    // Note: Alt+Shift+Arrow* is deliberately left unbound here so `editor_view` owns
    // rectangular column/block selection.
    if alt && !cmd && !shift {
        return match key {
            Key::ArrowUp => Some(MenuAction::Command(Command::MoveLines { up: true })),
            Key::ArrowDown => Some(MenuAction::Command(Command::MoveLines { up: false })),
            Key::J => Some(MenuAction::Command(Command::SelectNextOccurrence)),
            Key::Z => Some(MenuAction::ToggleWordWrap),
            _ => None,
        };
    }
    if !cmd {
        return None;
    }

    match key {
        Key::Comma => Some(MenuAction::OpenSettings),
        Key::P if shift => Some(MenuAction::OpenCommandPalette),
        Key::R if shift => Some(MenuAction::ToggleMacroRecording),
        Key::M if shift => Some(MenuAction::PlayMacro { times: 1 }),
        Key::N => Some(MenuAction::Command(Command::NewTab)),
        Key::O => Some(MenuAction::OpenDialog),
        Key::S if shift => Some(MenuAction::SaveAsDialog),
        Key::S => Some(MenuAction::SaveSmart),
        Key::W => Some(MenuAction::CloseActiveTab),
        Key::D => Some(MenuAction::Command(Command::DuplicateLines)),
        Key::K if shift => Some(MenuAction::Command(Command::DeleteLines)),
        Key::L if shift => Some(MenuAction::Command(Command::SelectAllOccurrences)),
        Key::Slash => Some(MenuAction::Command(Command::ToggleLineComment)),
        Key::U => Some(MenuAction::Command(Command::TransformCase { uppercase: shift })),
        Key::OpenBracket if shift => Some(MenuAction::ToggleFoldAtCaret),
        Key::F if shift => Some(MenuAction::OpenFindInFiles),
        Key::F => Some(MenuAction::OpenFind { replace: false }),
        Key::H => Some(MenuAction::OpenFind { replace: true }),
        Key::G => Some(MenuAction::OpenGoToLine),
        Key::Backslash => Some(MenuAction::SplitPane(if shift { SplitDirection::Down } else { SplitDirection::Right })),
        Key::Plus | Key::Equals => Some(MenuAction::ZoomIn),
        Key::Minus => Some(MenuAction::ZoomOut),
        Key::Num0 => Some(MenuAction::ZoomReset),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use egui::{Key, Modifiers};
    use textcraft_engine::Command;

    use super::{ShortcutContext, resolve_global_shortcut};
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
}
