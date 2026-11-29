//! Suite theme synchronization (`craft-theme-store`), settings and session paths.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_theme::{AppDefaults, AppSizes, ComponentSet, ContrastChoice, ModeChoice, ShapeSeed, Size, ThemeDef, ThemeId, ThemePair, builtins};
use craft_theme_store::{SelectionChange, Store, StoreOptions, SuiteDir};
use craft_ui::runtime::env::RootEnv;
use serde::{Deserialize, Serialize};

use crate::editor_view::EditorConfig;

const SETTINGS_FILE: &str = "settings.json";
const SESSION_FILE: &str = "session.json";
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
/// Maximum number of recently opened/saved files retained in `settings.json`.
pub const MAX_RECENT_FILES: usize = 15;

/// Serializable subset of [`EditorConfig`] plus recent-files MRU history persisted across restarts.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedSettings {
    /// Monospace font size in points.
    pub font_size: f32,
    /// Show space and tab markers.
    pub show_whitespace: bool,
    /// Show line-number gutter.
    pub show_gutter: bool,
    /// Wrap long lines to the editor viewport width.
    pub word_wrap: bool,
    /// Soft-tab width.
    pub tab_width: usize,
    /// Insert spaces on Tab.
    pub expand_tabs: bool,
    /// Most-recently-used file paths (newest first).
    pub recent_files: Vec<PathBuf>,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self::from_config_and_recent(EditorConfig::default(), Vec::new())
    }
}

impl PersistedSettings {
    /// Combines editor config and recent files list into a serializable settings struct.
    #[must_use]
    pub fn from_config_and_recent(c: EditorConfig, recent_files: Vec<PathBuf>) -> Self {
        Self {
            font_size: c.font_size,
            show_whitespace: c.show_whitespace,
            show_gutter: c.show_gutter,
            word_wrap: c.word_wrap,
            tab_width: c.tab_width,
            expand_tabs: c.expand_tabs,
            recent_files,
        }
    }

    /// Converts persisted fields into a sanitized [`EditorConfig`].
    #[must_use]
    pub fn to_editor_config(&self) -> EditorConfig {
        EditorConfig {
            font_size: self.font_size.clamp(9.0, 32.0),
            line_height_scale: 1.48,
            font_revision: 0,
            show_whitespace: self.show_whitespace,
            show_gutter: self.show_gutter,
            word_wrap: self.word_wrap,
            tab_width: self.tab_width.clamp(1, 16),
            expand_tabs: self.expand_tabs,
        }
    }
}

/// Resolves TextCraft's per-user configuration directory (`<config_dir>/TextCraft`).
#[must_use]
pub fn app_config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|base| base.join("TextCraft"))
}

/// Returns the default path for TextCraft's crash-recovery session snapshot.
#[must_use]
pub fn default_session_path() -> Option<PathBuf> {
    app_config_dir().map(|dir| dir.join(SESSION_FILE))
}

/// Returns the default path for TextCraft's editor settings file.
#[must_use]
pub fn default_settings_path() -> Option<PathBuf> {
    app_config_dir().map(|dir| dir.join(SETTINGS_FILE))
}

/// Loads persisted editor settings and recent files if present and valid, falling back to defaults.
#[must_use]
pub fn load_persisted_settings(path: &Path) -> (EditorConfig, Vec<PathBuf>) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (EditorConfig::default(), Vec::new());
    };
    if meta.len() > MAX_SETTINGS_BYTES {
        return (EditorConfig::default(), Vec::new());
    }
    let Ok(bytes) = std::fs::read(path) else {
        return (EditorConfig::default(), Vec::new());
    };
    serde_json::from_slice::<PersistedSettings>(&bytes)
        .map_or_else(|_| (EditorConfig::default(), Vec::new()), |p| (p.to_editor_config(), p.recent_files))
}

/// Atomically persists editor settings and recent files to `path`.
pub fn save_persisted_settings(path: &Path, config: EditorConfig, recent_files: &[PathBuf]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let persisted = PersistedSettings::from_config_and_recent(config, recent_files.to_vec());
    let bytes = serde_json::to_vec_pretty(&persisted).map_err(std::io::Error::other)?;
    craft_atomic::atomic_write(path, &bytes)
}

/// Pushes `path` to the front of `recent` (deduplicated, bounded to [`MAX_RECENT_FILES`]).
pub fn record_recent_file(recent: &mut Vec<PathBuf>, path: PathBuf) {
    recent.retain(|p| p != &path);
    recent.insert(0, path);
    recent.truncate(MAX_RECENT_FILES);
}

const TEXTCRAFT_SIZES_JSON: &[u8] = br#"{
    "all": {
        "radius.button": 5.0,
        "radius.control": 5.0,
        "radius.pill": 5.0,
        "radius.surface": 6.0,
        "size.bar.status": 30.0,
        "space.pad.chip": 2.0,
        "space.gap.section": 12.0
    }
}"#;

/// TextCraft size overrides: unified 5px rounded-rectangle geometry across buttons, chips, and controls,
/// plus a roomier 30px status bar so rounded-rectangle hover chips have clean top/bottom breathing room.
#[must_use]
pub fn textcraft_app_sizes() -> Arc<AppSizes> {
    Arc::new(AppSizes::parse_or_default(TEXTCRAFT_SIZES_JSON))
}

/// Applies `theme_id` (or `theme_def`) onto `env` while normalizing button corners to TextCraft's
/// uniform 5px rounded-rectangle shape so every button, menu title, and status chip shares one geometry.
fn apply_rounded_theme(env: &mut RootEnv, theme_id: &ThemeId) {
    let all = builtins();
    let base = all.iter().find(|t| t.id == *theme_id).or_else(|| all.iter().find(|t| t.id.as_str() == "craft.pro")).unwrap_or(&all[0]);
    let mut customized = base.clone();
    let mut shape = customized.shape.unwrap_or(ShapeSeed {
        radius: None,
        radius_offset: None,
        button_radius: None,
        edge: None,
        knob: None,
        wells: None,
        grip: None,
        locator: None,
    });
    shape.button_radius = Some(5.0);
    customized.shape = Some(shape);
    *env = env.clone().library_theme(Arc::new(customized));
}

/// Bridges TextCraft's [`RootEnv`] with ArtCraft's shared `ArtCraft/themes/selection.json`.
pub struct SuiteThemeBridge {
    store: Store,
    defaults: AppDefaults,
    last_revision: u64,
}

impl SuiteThemeBridge {
    /// Opens the shared ArtCraft suite theme store (or an in-memory fallback when isolated).
    #[must_use]
    pub fn open(isolated: bool) -> Self {
        let dir = if isolated { SuiteDir::memory() } else { SuiteDir::resolve(false) };
        let mut store = Store::open(&dir, StoreOptions::new(format!("textcraft {}", env!("CARGO_PKG_VERSION"))));
        let _ = store.load_selection();
        let default_theme = ThemeId::parse("craft.pro").unwrap_or_else(|_| ThemeId::suite_default());
        let defaults = AppDefaults {
            theme: ThemePair::same(default_theme),
            mode: ModeChoice::Dark,
            size: Size::Compact,
            sizes: Default::default(),
            set: ComponentSet::Productivity,
        };
        let last_revision = store.accepted().revision;
        Self { store, defaults, last_revision }
    }

    /// Applies the currently accepted suite selection onto `env`.
    pub fn apply_to_env(&self, env: &mut RootEnv) {
        let shown = self.store.accepted().suite.with_defaults(&self.defaults);
        env.mode = shown.mode;
        env.contrast = shown.contrast;
        env.density = shown.size;
        let theme_id = match shown.mode {
            ModeChoice::Light => shown.theme.light,
            ModeChoice::Dark | ModeChoice::System => shown.theme.dark,
        };
        apply_rounded_theme(env, &theme_id);
    }

    /// Checks `selection.json` for changes made by other Craft apps; applies them if revision advanced.
    pub fn sync_from_suite(&mut self, env: &mut RootEnv) -> bool {
        let _ = self.store.load_selection();
        let rev = self.store.accepted().revision;
        if rev != self.last_revision {
            self.last_revision = rev;
            self.apply_to_env(env);
            true
        } else {
            false
        }
    }

    /// Publishes a user theme choice to the shared suite store.
    pub fn pick_theme(&mut self, theme: &ThemeDef, env: &mut RootEnv) {
        apply_rounded_theme(env, &theme.id);
        let base = self.store.accepted().clone();
        if let Ok(accepted) = self.store.update(&base, SelectionChange::pick_theme(theme)) {
            self.last_revision = accepted.revision;
        }
    }

    /// Publishes a light/dark/system mode choice to the shared suite store.
    pub fn set_mode(&mut self, mode: ModeChoice, env: &mut RootEnv) {
        env.mode = mode;
        let base = self.store.accepted().clone();
        if let Ok(accepted) = self.store.update(&base, SelectionChange::mode(mode)) {
            self.last_revision = accepted.revision;
        }
    }

    /// Publishes a standard/high contrast choice to the shared suite store.
    pub fn set_contrast(&mut self, contrast: ContrastChoice, env: &mut RootEnv) {
        env.contrast = contrast;
        let base = self.store.accepted().clone();
        if let Ok(accepted) = self.store.update(&base, SelectionChange::contrast(contrast)) {
            self.last_revision = accepted.revision;
        }
    }
}

#[cfg(test)]
mod tests {
    use craft_theme::AppSizes;

    use super::TEXTCRAFT_SIZES_JSON;

    #[test]
    fn textcraft_app_sizes_json_is_valid() {
        let parsed = AppSizes::parse(TEXTCRAFT_SIZES_JSON);
        assert!(parsed.is_ok(), "invalid TextCraft AppSizes JSON: {parsed:?}");
    }
}
