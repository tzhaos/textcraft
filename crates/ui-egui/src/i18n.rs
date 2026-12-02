//! Internationalization (English `en` & Simplified Chinese `zh`) powered directly by
//! ArtCraft's official `craft-i18n` crate and embedded TSV catalogs.

use std::borrow::Cow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use craft_i18n::{Embedded, I18n, Lang};

static EMBEDDED: &Embedded = &[("zh", "", include_str!("../i18n/zh.tsv"))];
static CATALOG: OnceLock<I18n> = OnceLock::new();
static ACTIVE_PREF: AtomicU8 = AtomicU8::new(0);

/// User-selected interface language preference persisted in `settings.json`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguagePref {
    /// Follow the operating system's preferred locale (`zh` on Chinese OS, else `en`).
    #[default]
    System,
    /// Force English (`en`).
    En,
    /// Force Simplified Chinese (`zh`).
    Zh,
}

impl LanguagePref {
    /// Persisted lowercase code (`"system"`, `"en"`, `"zh"`).
    #[must_use]
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::En => "en",
            Self::Zh => "zh",
        }
    }

    /// Parses a persisted language preference string (defaults to [`Self::System`]).
    #[must_use]
    pub fn from_code(code: &str) -> Self {
        match code.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en-gb" | "english" => Self::En,
            "zh" | "zh-cn" | "zh-hans" | "chinese" => Self::Zh,
            _ => Self::System,
        }
    }

    const fn to_u8(self) -> u8 {
        match self {
            Self::System => 0,
            Self::En => 1,
            Self::Zh => 2,
        }
    }

    const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::En,
            2 => Self::Zh,
            _ => Self::System,
        }
    }
}

/// Returns the lazily-initialized global `craft_i18n::I18n` catalog supporting `en` and `zh`.
#[must_use]
pub fn catalog() -> &'static I18n {
    CATALOG.get_or_init(|| {
        let (i18n, _problems) = I18n::new(EMBEDDED, &["zh"]);
        i18n
    })
}

/// Updates the active UI language preference immediately (takes effect on the very next frame).
pub fn set_language_pref(pref: LanguagePref) {
    ACTIVE_PREF.store(pref.to_u8(), Ordering::Relaxed);
}

/// Returns the currently selected [`LanguagePref`].
#[must_use]
pub fn language_pref() -> LanguagePref {
    LanguagePref::from_u8(ACTIVE_PREF.load(Ordering::Relaxed))
}

/// Resolves the active [`craft_i18n::Lang`] (`Lang::EN` or `zh`) from [`language_pref`].
#[must_use]
pub fn active_lang() -> Lang {
    let i18n = catalog();
    match language_pref() {
        LanguagePref::System => i18n.system_lang(),
        LanguagePref::En => Lang::EN,
        LanguagePref::Zh => i18n.from_code("zh").unwrap_or(Lang::EN),
    }
}

/// Returns the active BCP-47 language code (`"en"` or `"zh"`).
#[must_use]
pub fn active_code() -> &'static str {
    catalog().code(active_lang())
}

/// Translates a static English UI string into the active language with zero allocation.
#[must_use]
pub fn tr(source: &'static str) -> &'static str {
    catalog().t(active_lang(), source)
}

/// Translates a borrowed English UI string into the active language.
#[must_use]
pub fn tr_str(source: &str) -> &str {
    catalog().t(active_lang(), source)
}

/// Translates an English template string and fills `{name}` placeholders via `craft_i18n::fmt`.
#[must_use]
pub fn tr_fmt(source: &str, args: &[(&str, &str)]) -> String {
    let template = catalog().t(active_lang(), source);
    craft_i18n::fmt(template, args)
}

/// Translates any engine or UI operation status note (static or parameterized) into the active UI language.
#[must_use]
pub fn translate_status_note(note: &str) -> Cow<'_, str> {
    if note.is_empty() {
        return Cow::Borrowed(note);
    }
    let direct = tr_str(note);
    if direct != note {
        return Cow::Borrowed(direct);
    }
    if let Some(count) = note.strip_prefix("Replaced ").and_then(|s| s.strip_suffix(" occurrence(s)")) {
        return Cow::Owned(tr_fmt("Replaced {count} occurrence(s)", &[("count", count)]));
    }
    if let Some(count) = note.strip_prefix("Removed ").and_then(|s| s.strip_suffix(" duplicate line(s)")) {
        return Cow::Owned(tr_fmt("Removed {count} duplicate line(s)", &[("count", count)]));
    }
    if let Some(count) = note.strip_prefix("Bookmarked ").and_then(|s| s.strip_suffix(" matching line(s)")) {
        return Cow::Owned(tr_fmt("Bookmarked {count} matching line(s)", &[("count", count)]));
    }
    if let Some(count) = note.strip_prefix("Extracted ").and_then(|s| s.strip_suffix(" matching line(s) into new tab")) {
        return Cow::Owned(tr_fmt("Extracted {count} matching line(s) into new tab", &[("count", count)]));
    }
    if let Some(steps) = note.strip_prefix("Recorded macro (").and_then(|s| s.strip_suffix(" step(s))")) {
        return Cow::Owned(tr_fmt("Recorded macro ({steps} step(s))", &[("steps", steps)]));
    }
    if let Some(count) = note.strip_prefix("Played macro ").and_then(|s| s.strip_suffix("x to EOF")) {
        return Cow::Owned(tr_fmt("Played macro {count}x to EOF", &[("count", count)]));
    }
    if let Some(count) = note.strip_prefix("Played macro ").and_then(|s| s.strip_suffix('x')) {
        return Cow::Owned(tr_fmt("Played macro {count}x", &[("count", count)]));
    }
    if let Some(rest) = note.strip_prefix("Diff: +").and_then(|s| s.strip_suffix(" lines"))
        && let Some((add, del)) = rest.split_once(" -")
    {
        return Cow::Owned(tr_fmt("Diff: +{add} -{del} lines", &[("add", add), ("del", del)]));
    }
    if let Some(err) = note.strip_prefix("Compare failed: ") {
        return Cow::Owned(tr_fmt("Compare failed: {err}", &[("err", err)]));
    }
    if let Some(err) = note.strip_prefix("Could not open file: ") {
        return Cow::Owned(tr_fmt("Could not open file: {err}", &[("err", err)]));
    }
    if let Some(err) = note.strip_prefix("PDF export failed: ") {
        return Cow::Owned(tr_fmt("PDF export failed: {err}", &[("err", err)]));
    }
    Cow::Borrowed(note)
}

/// Formats a top-level menu bar title with TextCraft's uniform horizontal padding.
#[must_use]
pub fn menu_title(source: &'static str) -> String {
    format!("  {}  ", tr(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zh_catalog_passes_craft_i18n_strict_audit_with_zero_problems() {
        let i18n = catalog();
        let problems = i18n.check_all();
        assert!(problems.is_empty(), "craft-i18n zh.tsv has catalog issues: {problems:#?}");
        let zh = i18n.from_code("zh").expect("zh locale must be offered");
        assert_eq!(i18n.name(zh), "简体中文");
        assert_eq!(i18n.name(Lang::EN), "English");
        assert_eq!(i18n.languages().len(), 2);
    }

    #[test]
    fn translations_and_templates_resolve_for_en_and_zh() {
        let i18n = catalog();
        let zh = i18n.from_code("zh").expect("zh locale");
        assert_eq!(i18n.t(Lang::EN, "&File"), "&File");
        assert_eq!(i18n.t(zh, "&File"), "文件");
        assert_eq!(i18n.t(zh, "Settings"), "设置");
        assert_eq!(i18n.match_tag("zh-CN"), Some(zh));
        assert_eq!(i18n.match_tag("zh-Hans-SG"), Some(zh));
        assert_eq!(i18n.match_tag("en-US"), Some(Lang::EN));

        let formatted = craft_i18n::fmt(i18n.t(zh, "Ln {line}, Col {col}"), &[("line", "12"), ("col", "4")]);
        assert_eq!(formatted, "第 12 行，第 4 列");
    }
}
