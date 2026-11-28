//! Semantic color resolution from `craft-theme` tokens into `egui::Color32` for the editor canvas.

use craft_theme::{Appearance, Rgba, ThemeDef, ThemeId, builtins, ensure_contrast, resolve};
use craft_ui::runtime::env::RootEnv;
use egui::Color32;
use textcraft_syntax::HighlightRole;

/// Converts a `craft-theme` sRGB [`Rgba`] value into [`egui::Color32`].
#[must_use]
pub fn to_color32(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Looks up a built-in ArtCraft theme definition by [`ThemeId`], falling back to the suite default.
#[must_use]
pub fn theme_def_for_id(id: &ThemeId) -> &'static ThemeDef {
    let all = builtins();
    all.iter().find(|t| t.id == *id).or_else(|| all.first()).unwrap_or_else(|| &all[0])
}

/// Complete editor color palette derived exclusively from `craft-theme` semantic tokens.
#[derive(Clone, Copy, Debug)]
pub struct EditorPalette {
    /// Main text canvas background (`surface.sunken`).
    pub editor_bg: Color32,
    /// Line-number gutter background (`surface.panel`).
    pub gutter_bg: Color32,
    /// Vertical separator between gutter and text (`line.divider`).
    pub gutter_divider: Color32,
    /// Inactive line number ink (`text.faint`).
    pub gutter_text: Color32,
    /// Active line number ink (`text.normal`).
    pub gutter_active_text: Color32,
    /// Highlight band behind the active cursor line (`state.stripe`).
    pub current_line_bg: Color32,
    /// Selected text range background (`state.text_selection`).
    pub selection_bg: Color32,
    /// Non-active search match highlight (`state.match`).
    pub match_bg: Color32,
    /// Active search match highlight (`state.match_current`).
    pub match_current_bg: Color32,
    /// Caret bar ink (`accent.solid`).
    pub caret: Color32,
    /// Visible whitespace & IME preedit indicator (`text.faint`).
    pub whitespace_ink: Color32,
    /// Status/panel border (`line.border`).
    pub border: Color32,
    /// Surface chrome for bars (`surface.chrome`).
    pub chrome_bg: Color32,
    /// Primary text ink (`text.normal`).
    pub text_normal: Color32,
    /// Secondary text ink (`text.muted`).
    pub text_muted: Color32,
    /// Accent text ink (`accent.text`).
    pub accent_text: Color32,
    /// Accent soft fill (`accent.soft`).
    pub accent_soft: Color32,
    /// Resolved syntax highlight inks indexed by [`HighlightRole`].
    syntax_plain: Color32,
    syntax_comment: Color32,
    syntax_keyword: Color32,
    syntax_string: Color32,
    syntax_number: Color32,
    syntax_type: Color32,
    syntax_function: Color32,
    syntax_operator: Color32,
    syntax_heading: Color32,
}

impl EditorPalette {
    /// Resolves an [`EditorPalette`] from the current [`RootEnv`] and `egui::Context`.
    #[must_use]
    pub fn resolve_from_env(env: &RootEnv, ctx: &egui::Context) -> Self {
        let appearance: Appearance = env.appearance(ctx);
        let theme = theme_def_for_id(env.theme_id());
        let resolved = resolve(theme, appearance, None);
        let c = &resolved.tokens.color;
        let bg_rgba = c.surface.sunken;

        let ensure = |fg: Rgba| -> Color32 { to_color32(ensure_contrast(fg, bg_rgba, 4.5)) };

        Self {
            editor_bg: to_color32(bg_rgba),
            gutter_bg: to_color32(c.surface.panel),
            gutter_divider: to_color32(c.line.divider),
            gutter_text: to_color32(c.text.faint),
            gutter_active_text: to_color32(c.text.normal),
            current_line_bg: to_color32(c.state.stripe),
            selection_bg: to_color32(c.state.text_selection),
            match_bg: to_color32(c.state.r#match),
            match_current_bg: to_color32(c.state.match_current),
            caret: to_color32(c.accent.solid),
            whitespace_ink: to_color32(c.text.faint),
            border: to_color32(c.line.border),
            chrome_bg: to_color32(c.surface.chrome),
            text_normal: to_color32(c.text.normal),
            text_muted: to_color32(c.text.muted),
            accent_text: to_color32(c.accent.text),
            accent_soft: to_color32(c.accent.soft),
            syntax_plain: to_color32(c.text.normal),
            syntax_comment: to_color32(c.text.muted),
            syntax_keyword: ensure(c.accent.text),
            syntax_string: ensure(c.status.good.fg),
            syntax_number: ensure(c.status.warn.fg),
            syntax_type: ensure(c.status.info.fg),
            syntax_function: ensure(c.data.series[1]),
            syntax_operator: to_color32(c.text.muted),
            syntax_heading: ensure(c.accent.text),
        }
    }

    /// Maps a [`HighlightRole`] to its theme-resolved [`Color32`].
    #[must_use]
    pub const fn syntax_color(&self, role: HighlightRole) -> Color32 {
        match role {
            HighlightRole::Plain => self.syntax_plain,
            HighlightRole::Comment => self.syntax_comment,
            HighlightRole::Keyword => self.syntax_keyword,
            HighlightRole::String => self.syntax_string,
            HighlightRole::Number => self.syntax_number,
            HighlightRole::Type => self.syntax_type,
            HighlightRole::Function => self.syntax_function,
            HighlightRole::Operator => self.syntax_operator,
            HighlightRole::Heading => self.syntax_heading,
        }
    }
}
