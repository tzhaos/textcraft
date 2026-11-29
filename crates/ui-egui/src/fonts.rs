//! Runtime OS font discovery for crisp monospace & CJK rendering.
//!
//! Reads fonts installed on the user's machine at runtime (compliant with Craft `standards/licences.md` #5:
//! no proprietary font files are embedded or committed into this repository).

use std::path::Path;
use std::sync::{Arc, OnceLock};

use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use egui::{Context, FontData, FontFamily, Id};

struct CachedOsFonts {
    mono: Option<(String, Arc<FontData>)>,
    cjk: Option<(String, Arc<FontData>)>,
}

static OS_FONTS: OnceLock<CachedOsFonts> = OnceLock::new();

#[cfg(windows)]
const MONO_CANDIDATES: &[&str] = &[r"C:\Windows\Fonts\CascadiaMono.ttf", r"C:\Windows\Fonts\consola.ttf", r"C:\Windows\Fonts\lucon.ttf"];

#[cfg(windows)]
const CJK_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\msyhl.ttc",
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\simsun.ttc",
];

#[cfg(target_os = "macos")]
const MONO_CANDIDATES: &[&str] = &["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc"];

#[cfg(target_os = "macos")]
const CJK_CANDIDATES: &[&str] = &["/System/Library/Fonts/PingFang.ttc", "/System/Library/Fonts/STHeiti Medium.ttc"];

#[cfg(not(any(windows, target_os = "macos")))]
const MONO_CANDIDATES: &[&str] = &["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", "/usr/share/fonts/TTF/JetBrainsMono-Regular.ttf"];

#[cfg(not(any(windows, target_os = "macos")))]
const CJK_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
];

fn load_first(candidates: &[&str], tag: &str) -> Option<(String, Arc<FontData>)> {
    for raw in candidates {
        let path = Path::new(raw);
        if let Ok(bytes) = std::fs::read(path) {
            return Some((tag.to_owned(), Arc::new(FontData::from_owned(bytes))));
        }
    }
    None
}

fn os_fonts() -> &'static CachedOsFonts {
    OS_FONTS.get_or_init(|| CachedOsFonts { mono: load_first(MONO_CANDIDATES, "os_mono"), cjk: load_first(CJK_CANDIDATES, "os_cjk") })
}

/// Installs OS monospace & CJK fallback fonts once onto `ctx` without replacing Craft's primary UI fonts.
pub fn ensure_os_fonts_installed(ctx: &Context) {
    let flag_id = Id::NULL.with("textcraft_os_fonts_installed");
    let already = ctx.data(|d| d.get_temp::<bool>(flag_id).unwrap_or(false));
    if already {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(flag_id, true));

    let cached = os_fonts();
    if let Some((name, data)) = &cached.mono {
        ctx.add_font(FontInsert::new(
            name,
            (**data).clone(),
            vec![InsertFontFamily { family: FontFamily::Monospace, priority: FontPriority::Highest }],
        ));
    }
    if let Some((name, data)) = &cached.cjk {
        ctx.add_font(FontInsert::new(
            name,
            (**data).clone(),
            vec![
                InsertFontFamily { family: FontFamily::Monospace, priority: FontPriority::Lowest },
                InsertFontFamily { family: FontFamily::Proportional, priority: FontPriority::Lowest },
            ],
        ));
    }
}
