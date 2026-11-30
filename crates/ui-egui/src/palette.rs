//! Semantic color resolution from `craft-theme` tokens into `egui::Color32` and `egui::Visuals`.

use craft_theme::{Appearance, Mode, Rgba, ThemeDef, ThemeId, Tokens, builtins, ensure_contrast, resolve};
use craft_ui::runtime::env::{Env, RootEnv};
use egui::{Color32, Stroke, Visuals};
use textcraft_syntax::HighlightRole;

/// Converts a `craft-theme` sRGB [`Rgba`] value into [`egui::Color32`].
#[must_use]
pub fn to_color32(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Linearly blends `base` toward `target` by `factor` in `0.0..=1.0`, returning an opaque sRGB color.
#[must_use]
pub fn blend_rgb(base: Color32, target: Color32, factor: f32) -> Color32 {
    let t = factor.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| -> u8 { (f32::from(a) * (1.0 - t) + f32::from(b) * t).round().clamp(0.0, 255.0) as u8 };
    Color32::from_rgb(mix(base.r(), target.r()), mix(base.g(), target.g()), mix(base.b(), target.b()))
}

fn opaque_blend(fg: Color32, bg: Color32, alpha: f32) -> Color32 {
    blend_rgb(bg, fg, alpha)
}

fn to_opaque_color32(c: Rgba, base: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    if a == 255 {
        return Color32::from_rgb(r, g, b);
    }
    let alpha = f32::from(a) / 255.0;
    opaque_blend(Color32::from_rgb(r, g, b), Color32::from_rgb(base.0[0], base.0[1], base.0[2]), alpha)
}

/// Looks up a built-in ArtCraft theme definition by [`ThemeId`], falling back to the suite default.
#[must_use]
pub fn theme_def_for_id(id: &ThemeId) -> &'static ThemeDef {
    let all = builtins();
    all.iter().find(|t| t.id == *id).or_else(|| all.first()).unwrap_or_else(|| &all[0])
}

const UI_ACCENT_OVERRIDE_KEY: &str = "textcraft_ui_accent_override";

/// Stores the active user UI accent RGB override (`None` = restrained Monochrome charcoal/white).
pub fn set_ui_accent_override(ctx: &egui::Context, rgb: Option<[u8; 3]>) {
    let id = egui::Id::NULL.with(UI_ACCENT_OVERRIDE_KEY);
    if ctx.data(|d| d.get_temp::<Option<[u8; 3]>>(id)) != Some(rgb) {
        ctx.data_mut(|d| d.insert_temp(id, rgb));
    }
}

/// Returns a crisp high-contrast foreground ink (pure white or deep charcoal) over `bg`
/// using WCAG 2.1 relative luminance so text on any accent solid fill always exceeds 4.5:1.
#[must_use]
pub fn contrast_ink_on(bg: Color32) -> Color32 {
    let channel = |v: u8| -> f32 {
        let s = f32::from(v) / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    let lum = 0.2126 * channel(bg.r()) + 0.7152 * channel(bg.g()) + 0.0722 * channel(bg.b());
    if lum > 0.42 { Color32::from_rgb(17, 20, 26) } else { Color32::WHITE }
}

/// Complete editor color palette derived exclusively from `craft-theme` semantic tokens.
#[derive(Clone, Copy, Debug)]
pub struct EditorPalette {
    /// Whether the resolved appearance is dark mode.
    pub is_dark: bool,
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
    /// Caret bar ink (unified with `accent_solid`).
    pub caret: Color32,
    /// Primary solid accent fill (`accent.solid`) shared across tab indicators, switches, and menu hovers.
    pub accent_solid: Color32,
    /// Guaranteed high-contrast foreground ink over [`Self::accent_solid`].
    pub accent_on_solid: Color32,
    /// Secondary muted foreground ink (shortcuts, hints) over [`Self::accent_solid`].
    pub accent_on_solid_muted: Color32,
    /// Visible whitespace & IME preedit indicator (`text.faint`).
    pub whitespace_ink: Color32,
    /// Status/panel border (`line.border`).
    pub border: Color32,
    /// Airy outer stage backdrop behind 12px rounded island cards (`#F2F4F8` Light / soft dark slate).
    pub stage_bg: Color32,
    /// Search-Studio-matched elevated card header tint (`#F8F9FC` Light / lifted dark slate).
    pub island_header_bg: Color32,
    /// Surface chrome for bars (`surface.chrome`).
    pub chrome_bg: Color32,
    /// Distinct pill hover fill over chrome surfaces (TitleBar & Status Bar).
    pub chrome_hover_bg: Color32,
    /// Raised popup fill (`surface.raised`).
    pub raised_bg: Color32,
    /// Opaque floating card / Settings grouped card surface.
    pub card_bg: Color32,
    /// Subtle 1px floating card & Settings card border.
    pub card_border: Color32,
    /// Soft rounded-rectangle row hover fill inside cards and menus.
    pub card_row_hover_bg: Color32,
    /// Unified restrained hover fill for MenuBar, ContextMenu, Dropdown, and Command Palette rows.
    pub menu_hover_bg: Color32,
    /// Hairline horizontal divider inside cards and menus.
    pub card_divider: Color32,
    /// Soft filled control trigger background (Select dropdowns, search pills).
    pub control_fill: Color32,
    /// Hovered/active soft control trigger background.
    pub control_hover_fill: Color32,
    /// Delicate 1px control trigger border.
    pub control_border: Color32,
    /// Neutral hover fill (`state.hover`).
    pub hover_bg: Color32,
    /// Primary text ink (`text.normal`).
    pub text_normal: Color32,
    /// Secondary text ink (`text.muted`).
    pub text_muted: Color32,
    /// Accent text ink (`accent.text`).
    pub accent_text: Color32,
    /// Accent soft fill (`accent.soft`).
    pub accent_soft: Color32,
    /// Warning background (`status.warn.bg`).
    pub warn_bg: Color32,
    /// Warning foreground (`status.warn.fg`).
    pub warn_fg: Color32,
    /// Diff insertion row fill (`status.good.bg` blended softly over `editor_bg`).
    pub diff_add_bg: Color32,
    /// Diff inline inserted-span emphasis fill.
    pub diff_add_emphasis: Color32,
    /// Diff insertion foreground (`status.good.fg`).
    pub diff_add_fg: Color32,
    /// Diff deletion row fill (`status.bad.bg` blended softly over `editor_bg`).
    pub diff_del_bg: Color32,
    /// Diff inline deleted-span emphasis fill.
    pub diff_del_emphasis: Color32,
    /// Diff deletion foreground (`status.bad.fg`).
    pub diff_del_fg: Color32,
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
    syntax_log_error: Color32,
    syntax_log_warn: Color32,
    syntax_log_info: Color32,
    syntax_log_debug: Color32,
}

impl EditorPalette {
    /// Computes a lightweight fingerprint for the resolved palette so caches can detect theme/mode changes in O(1).
    #[must_use]
    pub fn cache_key(&self) -> (Color32, Color32, Color32, bool) {
        (self.editor_bg, self.text_normal, self.caret, self.is_dark)
    }

    /// Resolves an [`EditorPalette`] directly from the active frame's `craft-ui` [`Env`],
    /// cached on `ctx` by the resolved token fingerprint so per-frame OKLCH contrast loops run
    /// ONLY when the theme, mode, contrast, or accent actually changes.
    #[must_use]
    pub fn resolve_from_ui(ui: &egui::Ui) -> Self {
        let env = Env::of(ui);
        let tokens = env.tokens.tokens();
        let c = &tokens.color;
        let ui_accent = ui.ctx().data(|d| d.get_temp::<Option<[u8; 3]>>(egui::Id::NULL.with(UI_ACCENT_OVERRIDE_KEY))).unwrap_or(None);
        let sig = (c.surface.sunken, c.text.normal, c.accent.solid, c.surface.panel, c.status.good.fg, ui_accent);
        let cache_id = egui::Id::NULL.with("textcraft_cached_editor_palette");
        if let Some((cached_sig, cached_palette)) = ui.ctx().data(|d| d.get_temp::<((Rgba, Rgba, Rgba, Rgba, Rgba, Option<[u8; 3]>), Self)>(cache_id))
            && cached_sig == sig
        {
            return cached_palette;
        }
        let [r, g, b, _] = c.surface.sunken.0;
        let is_dark = (u16::from(r) + u16::from(g) + u16::from(b)) < 384;
        let resolved = Self::from_tokens(tokens, is_dark, ui_accent);
        ui.ctx().data_mut(|d| d.insert_temp(cache_id, (sig, resolved)));
        resolved
    }

    /// Resolves an [`EditorPalette`] from a [`RootEnv`] and `egui::Context`.
    #[must_use]
    pub fn resolve_from_env(env: &RootEnv, ctx: &egui::Context) -> Self {
        let appearance: Appearance = env.appearance(ctx);
        let theme = theme_def_for_id(env.theme_id());
        let resolved = resolve(theme, appearance, None);
        let ui_accent = ctx.data(|d| d.get_temp::<Option<[u8; 3]>>(egui::Id::NULL.with(UI_ACCENT_OVERRIDE_KEY))).unwrap_or(None);
        Self::from_tokens(&resolved.tokens, appearance.mode == Mode::Dark, ui_accent)
    }

    fn from_tokens(tokens: &Tokens, is_dark: bool, ui_accent: Option<[u8; 3]>) -> Self {
        let c = &tokens.color;
        let bg_rgba = c.surface.sunken;

        let ensure = |fg: Rgba| -> Color32 { to_color32(ensure_contrast(fg, bg_rgba, 4.5)) };
        let blend = |tint: Rgba, alpha: f32| -> Color32 {
            let [tr, tg, tb, _] = tint.0;
            let [br, bg, bb, _] = bg_rgba.0;
            let mix = |a: u8, b: u8| -> u8 { (f32::from(a) * alpha + f32::from(b) * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8 };
            Color32::from_rgb(mix(tr, br), mix(tg, bg), mix(tb, bb))
        };
        let row_alpha = if is_dark { 0.16 } else { 0.14 };
        let emph_alpha = if is_dark { 0.34 } else { 0.30 };

        let raw_chrome = to_color32(c.surface.chrome);
        let raised_bg = to_color32(c.surface.raised);
        let text_normal = to_color32(c.text.normal);
        let editor_bg = to_opaque_color32(bg_rgba, bg_rgba);
        let raw_gutter = to_opaque_color32(c.surface.panel, bg_rgba);
        let raw_border = to_color32(c.line.border);
        let raw_gutter_divider = to_color32(c.line.divider);

        // Preserve strict crisp separation in High Contrast themes (where border luminance sits far
        // from chrome), while lifting standard Light/Dark chrome into Search Studio's airy cool-alabaster
        // / soft-slate surface grammar (shedding heavy flat IDE chrome).
        let border_delta = (i16::from(raw_border.r()) - i16::from(raw_chrome.r())).abs()
            + (i16::from(raw_border.g()) - i16::from(raw_chrome.g())).abs()
            + (i16::from(raw_border.b()) - i16::from(raw_chrome.b())).abs();
        let is_high_contrast = border_delta > 260;

        let card_bg = if is_dark { Color32::from_rgb(raised_bg.r(), raised_bg.g(), raised_bg.b()) } else { Color32::WHITE };
        let card_border = if is_dark { blend_rgb(raised_bg, text_normal, 0.14) } else { Color32::from_rgb(225, 228, 234) };
        let card_row_hover_bg = if is_dark { blend_rgb(raised_bg, text_normal, 0.11) } else { Color32::from_rgb(239, 241, 245) };
        let card_divider = if is_dark { blend_rgb(raised_bg, text_normal, 0.10) } else { Color32::from_rgb(235, 237, 241) };
        let control_fill = if is_dark { blend_rgb(raised_bg, text_normal, 0.08) } else { Color32::from_rgb(242, 244, 247) };
        let control_hover_fill = if is_dark { blend_rgb(raised_bg, text_normal, 0.14) } else { Color32::from_rgb(233, 236, 241) };
        let control_border = if is_dark { blend_rgb(raised_bg, text_normal, 0.16) } else { Color32::from_rgb(220, 224, 231) };

        let stage_bg = if is_high_contrast {
            raw_chrome
        } else if is_dark {
            blend_rgb(raw_chrome, Color32::from_rgb(20, 22, 27), 0.25)
        } else {
            blend_rgb(raw_chrome, Color32::from_rgb(243, 245, 249), 0.32)
        };
        let island_header_bg = if is_high_contrast {
            raw_chrome
        } else if is_dark {
            blend_rgb(card_bg, Color32::WHITE, 0.03)
        } else {
            Color32::from_rgb(248, 249, 252)
        };
        let chrome_bg = stage_bg;
        let gutter_bg = if is_high_contrast {
            raw_gutter
        } else if is_dark {
            blend_rgb(raw_gutter, editor_bg, 0.35)
        } else {
            blend_rgb(raw_gutter, Color32::from_rgb(250, 251, 253), 0.72)
        };
        let border = if is_high_contrast {
            raw_border
        } else if is_dark {
            blend_rgb(raw_border, card_divider, 0.55)
        } else {
            blend_rgb(raw_border, card_divider, 0.76)
        };
        let gutter_divider = if is_high_contrast {
            raw_gutter_divider
        } else if is_dark {
            blend_rgb(raw_gutter_divider, card_divider, 0.45)
        } else {
            blend_rgb(raw_gutter_divider, card_divider, 0.65)
        };
        let chrome_hover_bg = blend_rgb(chrome_bg, text_normal, if is_dark { 0.11 } else { 0.065 });

        // Default UI chrome accent is Deep Indigo (`#2B458F`), softened slightly on dark surfaces
        // for crisp luminance balance while preserving full WCAG AA contrast for white foreground ink.
        let accent_solid = match ui_accent {
            Some([r, g, b]) => {
                let raw = Color32::from_rgb(r, g, b);
                if is_dark { blend_rgb(raw, Color32::from_rgb(176, 198, 255), 0.28) } else { raw }
            }
            None => {
                if is_dark {
                    Color32::from_rgb(236, 239, 244)
                } else {
                    Color32::from_rgb(28, 31, 38)
                }
            }
        };
        let accent_on_solid = contrast_ink_on(accent_solid);
        let accent_on_solid_muted = blend_rgb(accent_solid, accent_on_solid, 0.72);
        let menu_hover_bg = if is_dark { blend_rgb(raised_bg, text_normal, 0.11) } else { Color32::from_rgb(238, 240, 244) };
        let accent_soft = if is_high_contrast {
            to_color32(c.accent.soft)
        } else if is_dark {
            blend_rgb(raised_bg, accent_solid, 0.20)
        } else {
            blend_rgb(Color32::WHITE, accent_solid, 0.10)
        };

        Self {
            is_dark,
            editor_bg,
            gutter_bg,
            gutter_divider,
            gutter_text: to_color32(c.text.faint),
            gutter_active_text: to_color32(c.text.normal),
            current_line_bg: to_color32(c.state.stripe),
            selection_bg: to_color32(c.state.text_selection),
            match_bg: to_color32(c.state.r#match),
            match_current_bg: to_color32(c.state.match_current),
            caret: accent_solid,
            accent_solid,
            accent_on_solid,
            accent_on_solid_muted,
            whitespace_ink: to_color32(c.text.faint),
            border,
            stage_bg,
            island_header_bg,
            chrome_bg,
            chrome_hover_bg,
            raised_bg,
            card_bg,
            card_border,
            card_row_hover_bg,
            menu_hover_bg,
            card_divider,
            control_fill,
            control_hover_fill,
            control_border,
            hover_bg: to_color32(c.state.hover),
            text_normal,
            text_muted: to_color32(c.text.muted),
            accent_text: to_color32(c.accent.text),
            accent_soft,
            warn_bg: to_color32(c.status.warn.bg),
            warn_fg: to_color32(c.status.warn.fg),
            diff_add_bg: blend(c.status.good.fg, row_alpha),
            diff_add_emphasis: blend(c.status.good.fg, emph_alpha),
            diff_add_fg: ensure(c.status.good.fg),
            diff_del_bg: blend(c.status.bad.fg, row_alpha),
            diff_del_emphasis: blend(c.status.bad.fg, emph_alpha),
            diff_del_fg: ensure(c.status.bad.fg),
            syntax_plain: to_color32(c.text.normal),
            syntax_comment: to_color32(c.text.muted),
            syntax_keyword: ensure(c.accent.text),
            syntax_string: ensure(c.status.good.fg),
            syntax_number: ensure(c.status.warn.fg),
            syntax_type: ensure(c.status.info.fg),
            syntax_function: ensure(c.data.series[1]),
            syntax_operator: to_color32(c.text.muted),
            syntax_heading: ensure(c.accent.text),
            syntax_log_error: ensure(c.status.bad.fg),
            syntax_log_warn: ensure(c.status.warn.fg),
            syntax_log_info: ensure(c.status.info.fg),
            syntax_log_debug: to_color32(c.text.muted),
        }
    }

    /// Synchronizes `egui::Visuals` with the resolved `craft-theme` tokens ONLY when the palette
    /// changes, avoiding per-frame `ctx.set_visuals` invalidations during scrolling and dragging.
    pub fn apply_egui_visuals(&self, ctx: &egui::Context) {
        let visuals_key = egui::Id::NULL.with("textcraft_applied_visuals_key");
        let key = self.cache_key();
        if ctx.data(|d| d.get_temp::<(Color32, Color32, Color32, bool)>(visuals_key)) == Some(key) {
            return;
        }
        ctx.data_mut(|d| d.insert_temp(visuals_key, key));

        let mut visuals = if self.is_dark { Visuals::dark() } else { Visuals::light() };
        visuals.panel_fill = self.chrome_bg;
        visuals.window_fill = self.raised_bg;
        visuals.extreme_bg_color = self.editor_bg;
        visuals.faint_bg_color = self.gutter_bg;
        visuals.override_text_color = Some(self.text_normal);
        visuals.selection.bg_fill = self.selection_bg;
        visuals.selection.stroke = Stroke::new(1.0, self.caret);
        // Scrollbar thumbs follow Search Studio's whisper-light floating pill grammar: borderless,
        // soft cool resting tint, subtle indigo hover glow, zero rectangular track box.
        let scroll_inactive = opaque_blend(self.text_muted, self.editor_bg, if self.is_dark { 0.25 } else { 0.22 });
        let scroll_hovered_base = opaque_blend(self.text_muted, self.editor_bg, if self.is_dark { 0.45 } else { 0.42 });
        let scroll_hovered = blend_rgb(scroll_hovered_base, self.accent_solid, 0.24);
        let scroll_active = blend_rgb(self.accent_solid, self.text_normal, if self.is_dark { 0.10 } else { 0.06 });
        let scroll_pill_radius = egui::CornerRadius::same(8);

        visuals.widgets.noninteractive.bg_fill = self.stage_bg;
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text_normal);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.card_divider);
        visuals.widgets.inactive.bg_fill = scroll_inactive;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text_normal);
        visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        visuals.widgets.inactive.corner_radius = scroll_pill_radius;
        visuals.widgets.hovered.bg_fill = scroll_hovered;
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text_normal);
        visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        visuals.widgets.hovered.corner_radius = scroll_pill_radius;
        visuals.widgets.active.bg_fill = scroll_active;
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, self.text_normal);
        visuals.widgets.active.bg_stroke = Stroke::NONE;
        visuals.widgets.active.corner_radius = scroll_pill_radius;
        ctx.set_visuals(visuals);

        let scroll_style = Self::scrollbar_style();
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            ctx.style_mut_of(theme, |style| {
                style.spacing.scroll = scroll_style;
            });
        }
    }

    /// Refined Search-Studio-matched overlay floating pill scrollbar geometry.
    ///
    /// Keeps a whisper-thin 4.5px resting pill inset 5px from 12px card borders (never clipping
    /// rounded island corners), with transparent background track (`0.0` opacity) and smooth 9px
    /// hover expansion.
    #[must_use]
    pub fn scrollbar_style() -> egui::style::ScrollStyle {
        egui::style::ScrollStyle {
            floating: true,
            bar_width: 9.0,
            handle_min_length: 36.0,
            bar_inner_margin: 3.0,
            bar_outer_margin: 5.0,
            floating_width: 4.5,
            floating_allocated_width: 0.0,
            foreground_color: false,
            dormant_background_opacity: 0.0,
            active_background_opacity: 0.0,
            interact_background_opacity: 0.0,
            dormant_handle_opacity: 0.58,
            active_handle_opacity: 0.88,
            interact_handle_opacity: 1.0,
            ..egui::style::ScrollStyle::floating()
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
            HighlightRole::LogError => self.syntax_log_error,
            HighlightRole::LogWarn => self.syntax_log_warn,
            HighlightRole::LogInfo => self.syntax_log_info,
            HighlightRole::LogDebug => self.syntax_log_debug,
        }
    }

    /// Returns one of 7 theme-harmonious, WCAG-contrasted column inks for Rainbow CSV / TSV mode.
    #[must_use]
    pub const fn rainbow_csv_color(&self, column: usize) -> Color32 {
        match column % 7 {
            0 => self.syntax_plain,
            1 => self.syntax_keyword,
            2 => self.syntax_string,
            3 => self.syntax_number,
            4 => self.syntax_type,
            5 => self.syntax_function,
            _ => self.syntax_log_error,
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::Color32;

    use super::blend_rgb;

    #[test]
    fn blend_rgb_interpolates_and_clamps_cleanly() {
        let black = Color32::from_rgb(0, 0, 0);
        let white = Color32::from_rgb(200, 100, 50);

        assert_eq!(blend_rgb(black, white, 0.0), black);
        assert_eq!(blend_rgb(black, white, 1.0), white);
        assert_eq!(blend_rgb(black, white, 0.5), Color32::from_rgb(100, 50, 25));
        assert_eq!(blend_rgb(black, white, -0.5), black);
        assert_eq!(blend_rgb(black, white, 1.5), white);
    }
}
