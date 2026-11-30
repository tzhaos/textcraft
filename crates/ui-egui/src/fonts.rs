//! Runtime OS font discovery for crisp monospace & CJK rendering.
//!
//! Reads fonts installed on the user's machine at runtime (compliant with Craft `standards/licences.md` #5:
//! no proprietary font files are embedded or committed into this repository).
//! Large CJK font collections (15–25 MiB) are loaded asynchronously on a background thread so
//! cold startup stays instant (<5ms font setup on the UI thread).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use egui::{Context, FontData, FontFamily, Id};

/// Descriptor for one OS-installed monospace font selectable in Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsFontChoice {
    /// Human-readable font name shown in Settings (e.g. `"Cascadia Mono"`, `"Consolas"`).
    pub label: String,
    /// Path to the font file on disk.
    pub path: PathBuf,
}

#[cfg(windows)]
const MONO_CANDIDATES: &[(&str, &str)] = &[
    ("Cascadia Mono", r"C:\Windows\Fonts\CascadiaMono.ttf"),
    ("Cascadia Code", r"C:\Windows\Fonts\CascadiaCode.ttf"),
    ("Consolas", r"C:\Windows\Fonts\consola.ttf"),
    ("JetBrains Mono", r"C:\Windows\Fonts\JetBrainsMono-Regular.ttf"),
    ("Fira Code", r"C:\Windows\Fonts\FiraCode-Regular.ttf"),
    ("Lucida Console", r"C:\Windows\Fonts\lucon.ttf"),
];

#[cfg(windows)]
const CJK_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\msyhl.ttc",
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\simsun.ttc",
];

#[cfg(target_os = "macos")]
const MONO_CANDIDATES: &[(&str, &str)] = &[
    ("SF Mono", "/System/Library/Fonts/SFNSMono.ttf"),
    ("Menlo", "/System/Library/Fonts/Menlo.ttc"),
    ("Monaco", "/System/Library/Fonts/Monaco.ttf"),
];

#[cfg(target_os = "macos")]
const CJK_CANDIDATES: &[&str] = &["/System/Library/Fonts/PingFang.ttc", "/System/Library/Fonts/STHeiti Medium.ttc"];

#[cfg(not(any(windows, target_os = "macos")))]
const MONO_CANDIDATES: &[(&str, &str)] = &[
    ("DejaVu Sans Mono", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
    ("JetBrains Mono", "/usr/share/fonts/TTF/JetBrainsMono-Regular.ttf"),
    ("Liberation Mono", "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
];

#[cfg(not(any(windows, target_os = "macos")))]
const CJK_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
];

static AVAILABLE_MONO: OnceLock<Vec<OsFontChoice>> = OnceLock::new();
static MONO_BYTES_CACHE: OnceLock<Mutex<HashMap<String, Arc<FontData>>>> = OnceLock::new();
static CJK_FONT_DATA: OnceLock<Option<Arc<FontData>>> = OnceLock::new();
static CJK_WARMUP_STARTED: AtomicBool = AtomicBool::new(false);

struct MdFontBundle {
    bold_latin: Option<Arc<FontData>>,
    bold_cjk: Option<Arc<FontData>>,
    italic_latin: Option<Arc<FontData>>,
}

static MD_FONT_DATA: OnceLock<MdFontBundle> = OnceLock::new();
static MD_WARMUP_STARTED: AtomicBool = AtomicBool::new(false);

/// Named `egui::FontFamily` registered lazily on first Markdown activation for true Bold text.
pub const MD_BOLD_FAMILY: &str = "md_bold";
/// Named `egui::FontFamily` registered lazily on first Markdown activation for true Italic text.
pub const MD_ITALIC_FAMILY: &str = "md_italic";

#[cfg(windows)]
const BOLD_LATIN_CANDIDATES: &[&str] = &[r"C:\Windows\Fonts\segoeuib.ttf", r"C:\Windows\Fonts\arialbd.ttf"];
#[cfg(windows)]
const BOLD_CJK_CANDIDATES: &[&str] = &[r"C:\Windows\Fonts\msyhbd.ttc", r"C:\Windows\Fonts\Dengb.ttf"];
#[cfg(windows)]
const ITALIC_LATIN_CANDIDATES: &[&str] = &[r"C:\Windows\Fonts\segoeuii.ttf", r"C:\Windows\Fonts\ariali.ttf"];

#[cfg(not(windows))]
const BOLD_LATIN_CANDIDATES: &[&str] = &["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "/System/Library/Fonts/SFNS.ttf"];
#[cfg(not(windows))]
const BOLD_CJK_CANDIDATES: &[&str] = &[];
#[cfg(not(windows))]
const ITALIC_LATIN_CANDIDATES: &[&str] = &["/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf"];

fn load_font_first(paths: &[&str], yahei_ui_index: bool) -> Option<Arc<FontData>> {
    for raw in paths {
        if let Ok(bytes) = std::fs::read(Path::new(raw)) {
            let mut data = FontData::from_owned(bytes);
            if yahei_ui_index && raw.to_ascii_lowercase().ends_with("msyhbd.ttc") {
                data.index = 1;
            }
            return Some(Arc::new(data));
        }
    }
    None
}

fn load_md_font_bundle() -> MdFontBundle {
    MdFontBundle {
        bold_latin: load_font_first(BOLD_LATIN_CANDIDATES, false),
        bold_cjk: load_font_first(BOLD_CJK_CANDIDATES, true),
        italic_latin: load_font_first(ITALIC_LATIN_CANDIDATES, false),
    }
}

/// Returns all OS-installed monospace fonts discovered on this machine (cached once).
#[must_use]
pub fn available_mono_fonts() -> &'static [OsFontChoice] {
    AVAILABLE_MONO.get_or_init(|| {
        let mut found = Vec::new();
        for &(label, raw_path) in MONO_CANDIDATES {
            let path = PathBuf::from(raw_path);
            if path.is_file() {
                found.push(OsFontChoice { label: label.to_owned(), path });
            }
        }
        // Also scan per-user Windows local fonts folder for developer fonts (JetBrains Mono / Fira Code / Maple Mono).
        #[cfg(windows)]
        if let Some(local_app) = dirs::data_local_dir() {
            let user_fonts = local_app.join("Microsoft").join("Windows").join("Fonts");
            for (label, file) in [
                ("JetBrains Mono", "JetBrainsMono-Regular.ttf"),
                ("Fira Code", "FiraCode-Regular.ttf"),
                ("Sarasa Mono SC", "sarasa-mono-sc-regular.ttf"),
                ("Cascadia Mono", "CascadiaMono.ttf"),
            ] {
                if !found.iter().any(|f| f.label == label) {
                    let path = user_fonts.join(file);
                    if path.is_file() {
                        found.push(OsFontChoice { label: label.to_owned(), path });
                    }
                }
            }
        }
        found
    })
}

fn load_mono_font_data(preferred_label: Option<&str>) -> Option<(String, Arc<FontData>)> {
    let choices = available_mono_fonts();
    let chosen = preferred_label
        .filter(|l| !l.is_empty() && *l != "System Default")
        .and_then(|label| choices.iter().find(|c| c.label == label))
        .or_else(|| choices.first())?;

    let cache = MONO_BYTES_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(existing) = guard.get(&chosen.label)
    {
        return Some((chosen.label.clone(), Arc::clone(existing)));
    }
    let bytes = std::fs::read(&chosen.path).ok()?;
    let data = Arc::new(FontData::from_owned(bytes));
    if let Ok(mut guard) = cache.lock() {
        guard.insert(chosen.label.clone(), Arc::clone(&data));
    }
    Some((chosen.label.clone(), data))
}

fn load_first_cjk() -> Option<Arc<FontData>> {
    for raw in CJK_CANDIDATES {
        let path = Path::new(raw);
        if let Ok(bytes) = std::fs::read(path) {
            let mut data = FontData::from_owned(bytes);
            // Windows `msyh.ttc` / `msyhl.ttc` bundles `Microsoft YaHei` at index 0 and
            // `Microsoft YaHei UI` (UI-tuned vertical metrics & optical alignment) at index 1.
            let lower = raw.to_ascii_lowercase();
            if lower.ends_with("msyh.ttc") || lower.ends_with("msyhl.ttc") {
                data.index = 1;
            }
            return Some(Arc::new(data));
        }
    }
    None
}

const FONT_SEQ_KEY: &str = "textcraft_font_atlas_seq";
const FONT_PASS_KEY: &str = "textcraft_font_atlas_pass";

fn record_font_mutation(ctx: &Context) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let next = d.get_temp::<u64>(Id::NULL.with(FONT_SEQ_KEY)).unwrap_or(0).saturating_add(1);
        d.insert_temp(Id::NULL.with(FONT_SEQ_KEY), next);
        d.insert_temp(Id::NULL.with(FONT_PASS_KEY), pass);
    });
    ctx.request_repaint();
}

/// Returns a monotonic epoch that changes both when a font mutation is queued AND on the exact
/// subsequent pass when `egui` actually activates the rebuilt GPU font atlas.
#[must_use]
pub fn font_atlas_epoch(ctx: &Context) -> u64 {
    let (seq, pass) =
        ctx.data(|d| (d.get_temp::<u64>(Id::NULL.with(FONT_SEQ_KEY)).unwrap_or(0), d.get_temp::<u64>(Id::NULL.with(FONT_PASS_KEY)).unwrap_or(0)));
    seq.saturating_mul(2).saturating_add(u64::from(ctx.cumulative_pass_nr() > pass))
}

/// Ensures the requested OS monospace font is installed immediately (<2ms) and loads the large CJK
/// fallback font asynchronously on a background thread so cold startup never stalls.
/// Returns `true` once both the requested monospace font and CJK fallback have settled.
pub fn ensure_os_fonts_installed(ctx: &Context, preferred_mono: &str) -> bool {
    let mono_key = Id::NULL.with("textcraft_installed_mono_label");
    let current_mono = ctx.data(|d| d.get_temp::<String>(mono_key));
    if current_mono.as_deref() != Some(preferred_mono) {
        ctx.data_mut(|d| d.insert_temp(mono_key, preferred_mono.to_owned()));
        if let Some((label, data)) = load_mono_font_data(Some(preferred_mono)) {
            let tag = format!("os_mono_{}", label.to_ascii_lowercase().replace(' ', "_"));
            ctx.add_font(FontInsert::new(
                &tag,
                (*data).clone(),
                vec![InsertFontFamily { family: FontFamily::Monospace, priority: FontPriority::Highest }],
            ));
            record_font_mutation(ctx);
        }
    }

    let cjk_flag = Id::NULL.with("textcraft_os_cjk_installed");
    let cjk_installed = ctx.data(|d| d.get_temp::<bool>(cjk_flag).unwrap_or(false));
    if cjk_installed {
        return true;
    }

    // If background loader has finished, attach the CJK fallback now.
    if let Some(maybe_cjk) = CJK_FONT_DATA.get() {
        ctx.data_mut(|d| d.insert_temp(cjk_flag, true));
        if let Some(data) = maybe_cjk {
            ctx.add_font(FontInsert::new(
                "os_cjk",
                (**data).clone(),
                vec![
                    InsertFontFamily { family: FontFamily::Monospace, priority: FontPriority::Lowest },
                    InsertFontFamily { family: FontFamily::Proportional, priority: FontPriority::Lowest },
                ],
            ));
            record_font_mutation(ctx);
        }
        return true;
    }

    // Kick off background CJK font read once without blocking the UI thread.
    if !CJK_WARMUP_STARTED.swap(true, Ordering::AcqRel) {
        let repaint_ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("textcraft-cjk-font".to_owned()).spawn(move || {
            let _ = CJK_FONT_DATA.get_or_init(load_first_cjk);
            repaint_ctx.request_repaint();
        });
    }
    false
}

/// Synchronously preloads the CJK fallback font into the static cache (used only by headless
/// screenshot/snapshot tests so deterministic first-frame CJK captures never race the background loader).
#[cfg(feature = "snapshot")]
pub fn preload_cjk_sync() {
    let _ = CJK_FONT_DATA.get_or_init(load_first_cjk);
    let _ = MD_FONT_DATA.get_or_init(load_md_font_bundle);
}

const MD_BOLD_READY_KEY: &str = "textcraft_md_bold_ready";
const MD_ITALIC_READY_KEY: &str = "textcraft_md_italic_ready";

/// Lazily loads OS Bold & Italic fonts on a background thread ONLY when the user opens a Markdown
/// document — keeping cold startup and plain-text `.txt`/`.log` memory footprint strictly zero-cost.
pub fn ensure_markdown_typography_installed(ctx: &Context) {
    let done_flag = Id::NULL.with("textcraft_md_typography_installed");
    if ctx.data(|d| d.get_temp::<bool>(done_flag).unwrap_or(false)) {
        return;
    }

    if let Some(bundle) = MD_FONT_DATA.get() {
        ctx.data_mut(|d| d.insert_temp(done_flag, true));
        let mut mutated = false;
        let bold_family = FontFamily::Name(Arc::from(MD_BOLD_FAMILY));
        let italic_family = FontFamily::Name(Arc::from(MD_ITALIC_FAMILY));

        if let Some(bold_latin) = &bundle.bold_latin {
            ctx.add_font(FontInsert::new(
                "os_md_bold_latin",
                (**bold_latin).clone(),
                vec![InsertFontFamily { family: bold_family.clone(), priority: FontPriority::Highest }],
            ));
            if let Some(bold_cjk) = &bundle.bold_cjk {
                ctx.add_font(FontInsert::new(
                    "os_md_bold_cjk",
                    (**bold_cjk).clone(),
                    vec![InsertFontFamily { family: bold_family.clone(), priority: FontPriority::Lowest }],
                ));
            } else if let Some(Some(cjk)) = CJK_FONT_DATA.get() {
                ctx.add_font(FontInsert::new(
                    "os_md_bold_cjk_fallback",
                    (**cjk).clone(),
                    vec![InsertFontFamily { family: bold_family.clone(), priority: FontPriority::Lowest }],
                ));
            }
            ctx.data_mut(|d| d.insert_temp(Id::NULL.with(MD_BOLD_READY_KEY), true));
            mutated = true;
        }

        if let Some(italic_latin) = &bundle.italic_latin {
            ctx.add_font(FontInsert::new(
                "os_md_italic_latin",
                (**italic_latin).clone(),
                vec![InsertFontFamily { family: italic_family.clone(), priority: FontPriority::Highest }],
            ));
            if let Some(Some(cjk)) = CJK_FONT_DATA.get() {
                ctx.add_font(FontInsert::new(
                    "os_md_italic_cjk_fallback",
                    (**cjk).clone(),
                    vec![InsertFontFamily { family: italic_family, priority: FontPriority::Lowest }],
                ));
            }
            ctx.data_mut(|d| d.insert_temp(Id::NULL.with(MD_ITALIC_READY_KEY), true));
            mutated = true;
        }

        if mutated {
            record_font_mutation(ctx);
        }
        return;
    }

    if !MD_WARMUP_STARTED.swap(true, Ordering::AcqRel) {
        let repaint_ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("textcraft-md-fonts".to_owned()).spawn(move || {
            let _ = MD_FONT_DATA.get_or_init(load_md_font_bundle);
            repaint_ctx.request_repaint();
        });
    }
}

/// Returns the true Bold [`egui::FontId`] when Markdown typography has finished lazy loading,
/// falling back safely to proportional font before load completes.
#[must_use]
pub fn md_bold_font(ctx: &Context, size: f32) -> egui::FontId {
    if ctx.data(|d| d.get_temp::<bool>(Id::NULL.with(MD_BOLD_READY_KEY)).unwrap_or(false)) {
        egui::FontId::new(size, FontFamily::Name(Arc::from(MD_BOLD_FAMILY)))
    } else {
        egui::FontId::proportional(size)
    }
}

/// Returns the true Italic [`egui::FontId`] when Markdown typography has finished lazy loading,
/// falling back safely to proportional font before load completes.
#[must_use]
pub fn md_italic_font(ctx: &Context, size: f32) -> egui::FontId {
    if ctx.data(|d| d.get_temp::<bool>(Id::NULL.with(MD_ITALIC_READY_KEY)).unwrap_or(false)) {
        egui::FontId::new(size, FontFamily::Name(Arc::from(MD_ITALIC_FAMILY)))
    } else {
        egui::FontId::proportional(size)
    }
}
