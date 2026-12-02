//! Pure-Rust SVG -> multi-resolution PNG + Windows `.ico` generator (`cargo run -p xtask -- icon`).

use std::fs;
use std::path::Path;

use resvg::usvg;
use tiny_skia::{Pixmap, Transform};

const SVG_SOURCE: &str = "assets/app-icon/textcraft.svg";
const HICOLOR_SVG: &str = "assets/app-icon/hicolor/scalable/apps/io.github.textcraft.textcraft.svg";
const ICO_OUTPUT: &str = "assets/app-icon/textcraft.ico";
const PNG_64_OUTPUT: &str = "assets/app-icon/textcraft-64.png";
const PNG_256_OUTPUT: &str = "assets/app-icon/textcraft-256.png";
const PREVIEW_OUTPUT: &str = "target/icon_preview.png";

const ICO_SIZES: &[u32] = &[16, 24, 32, 48, 64, 128, 256];

/// Renders `assets/app-icon/textcraft.svg` into PNG assets, hicolor SVG copy, multi-res `.ico`, and preview sheet.
pub fn run_icon_build() -> bool {
    match build_icons() {
        Ok(()) => {
            eprintln!("Generated {ICO_OUTPUT}, {PNG_64_OUTPUT}, {PNG_256_OUTPUT}, {HICOLOR_SVG}, and {PREVIEW_OUTPUT}");
            true
        }
        Err(error) => {
            eprintln!("icon build error: {error}");
            false
        }
    }
}

/// Renders an arbitrary SVG into a 256×256 PNG and a multi-resolution Dark/Light preview sheet
/// without modifying the repository's committed icon assets.
pub fn run_icon_preview(svg_path: &str, out_png: &str, out_sheet: &str) -> bool {
    let run = || -> Result<(), String> {
        let svg_bytes = fs::read(svg_path).map_err(|e| format!("failed to read {svg_path}: {e}"))?;
        let options = usvg::Options::default();
        let tree = usvg::Tree::from_data(&svg_bytes, &options).map_err(|e| format!("invalid SVG {svg_path}: {e}"))?;
        if let Some(parent) = Path::new(out_png).parent() {
            fs::create_dir_all(parent).map_err(|e| format!("failed to create dir: {e}"))?;
        }
        let png_bytes = render_svg_png(&tree, 256)?;
        fs::write(out_png, png_bytes).map_err(|e| format!("failed to write {out_png}: {e}"))?;
        write_preview_sheet_to(&tree, out_sheet)?;
        Ok(())
    };
    match run() {
        Ok(()) => true,
        Err(error) => {
            eprintln!("icon preview error: {error}");
            false
        }
    }
}

fn build_icons() -> Result<(), String> {
    let svg_bytes = fs::read(SVG_SOURCE).map_err(|e| format!("failed to read {SVG_SOURCE}: {e}"))?;
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_data(&svg_bytes, &options).map_err(|e| format!("invalid SVG {SVG_SOURCE}: {e}"))?;

    if let Some(parent) = Path::new(HICOLOR_SVG).parent() {
        fs::create_dir_all(parent).map_err(|e| format!("failed to create hicolor dir: {e}"))?;
    }
    fs::write(HICOLOR_SVG, &svg_bytes).map_err(|e| format!("failed to write {HICOLOR_SVG}: {e}"))?;

    let mut ico_entries: Vec<(u32, Vec<u8>)> = Vec::with_capacity(ICO_SIZES.len());
    for &size in ICO_SIZES {
        let png_bytes = render_svg_png(&tree, size)?;
        if size == 64 {
            fs::write(PNG_64_OUTPUT, &png_bytes).map_err(|e| format!("failed to write {PNG_64_OUTPUT}: {e}"))?;
        }
        if size == 256 {
            fs::write(PNG_256_OUTPUT, &png_bytes).map_err(|e| format!("failed to write {PNG_256_OUTPUT}: {e}"))?;
        }
        ico_entries.push((size, png_bytes));
    }

    let ico_bytes = encode_ico_png_entries(&ico_entries)?;
    fs::write(ICO_OUTPUT, ico_bytes).map_err(|e| format!("failed to write {ICO_OUTPUT}: {e}"))?;

    write_preview_sheet(&tree)?;
    Ok(())
}

fn render_svg_rgba(tree: &usvg::Tree, size: u32) -> Result<Vec<u8>, String> {
    let mut pixmap = Pixmap::new(size, size).ok_or_else(|| format!("invalid pixmap size {size}"))?;
    let svg_size = tree.size();
    let sx = size as f32 / svg_size.width().max(1.0);
    let sy = size as f32 / svg_size.height().max(1.0);
    resvg::render(tree, Transform::from_scale(sx, sy), &mut pixmap.as_mut());

    // Convert premultiplied RGBA from tiny-skia to straight RGBA for PNG / egui IconData.
    let mut rgba = Vec::with_capacity(pixmap.data().len());
    for chunk in pixmap.data().as_chunks::<4>().0 {
        let a = chunk[3];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(chunk);
        } else {
            let af = f32::from(a) / 255.0;
            let unpremul = |c: u8| -> u8 { (f32::from(c) / af).round().clamp(0.0, 255.0) as u8 };
            rgba.push(unpremul(chunk[0]));
            rgba.push(unpremul(chunk[1]));
            rgba.push(unpremul(chunk[2]));
            rgba.push(a);
        }
    }
    Ok(rgba)
}

fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| format!("PNG header error: {e}"))?;
        writer.write_image_data(rgba).map_err(|e| format!("PNG write error: {e}"))?;
    }
    Ok(out)
}

fn render_svg_png(tree: &usvg::Tree, size: u32) -> Result<Vec<u8>, String> {
    let rgba = render_svg_rgba(tree, size)?;
    encode_rgba_png(&rgba, size, size)
}

/// Packs PNG-compressed frames into a standard multi-resolution Windows `.ico` container.
fn encode_ico_png_entries(entries: &[(u32, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let count = u16::try_from(entries.len()).map_err(|_| "too many ICO entries".to_owned())?;
    let header_size = 6usize + usize::from(count) * 16usize;
    let payload_size: usize = entries.iter().map(|(_, data)| data.len()).sum();
    let mut out = Vec::with_capacity(header_size + payload_size);

    // ICONDIR header: reserved=0, type=1 (ICO), count
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = u32::try_from(header_size).map_err(|_| "ICO header overflow".to_owned())?;
    for (size, data) in entries {
        let dim_byte = if *size >= 256 { 0u8 } else { *size as u8 };
        let byte_len = u32::try_from(data.len()).map_err(|_| "ICO entry too large".to_owned())?;
        out.push(dim_byte);
        out.push(dim_byte);
        out.push(0); // color palette count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // color planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&byte_len.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset = offset.checked_add(byte_len).ok_or_else(|| "ICO offset overflow".to_owned())?;
    }

    for (_, data) in entries {
        out.extend_from_slice(data);
    }
    Ok(out)
}

fn write_preview_sheet(tree: &usvg::Tree) -> Result<(), String> {
    write_preview_sheet_to(tree, PREVIEW_OUTPUT)
}

fn write_preview_sheet_to(tree: &usvg::Tree, out_path: &str) -> Result<(), String> {
    const W: u32 = 760;
    const H: u32 = 620;
    let mut canvas = vec![0u8; (W * H * 4) as usize];

    // Top half dark (#1C1D20), bottom half light (#F4F4F6) to verify icon contrast on both themes.
    for y in 0..H {
        let bg = if y < H / 2 { [28u8, 29, 32, 255] } else { [244u8, 244, 246, 255] };
        for x in 0..W {
            let idx = ((y * W + x) * 4) as usize;
            canvas[idx..idx + 4].copy_from_slice(&bg);
        }
    }

    let sizes = [256u32, 128, 64, 48, 32, 16];
    let mut x_cursor = 28u32;
    for &size in &sizes {
        let icon = render_svg_rgba(tree, size)?;
        let top_y = (H / 2 - size) / 2;
        let bot_y = H / 2 + (H / 2 - size) / 2;
        blit_rgba(&mut canvas, W, H, &icon, size, x_cursor, top_y);
        blit_rgba(&mut canvas, W, H, &icon, size, x_cursor, bot_y);
        x_cursor += size + 30;
    }

    if let Some(parent) = Path::new(out_path).parent() {
        fs::create_dir_all(parent).map_err(|e| format!("failed to create preview dir: {e}"))?;
    }
    let png_bytes = encode_rgba_png(&canvas, W, H)?;
    fs::write(out_path, png_bytes).map_err(|e| format!("failed to write {out_path}: {e}"))?;
    Ok(())
}

fn blit_rgba(dst: &mut [u8], dst_w: u32, dst_h: u32, src: &[u8], size: u32, ox: u32, oy: u32) {
    for y in 0..size {
        let dy = oy + y;
        if dy >= dst_h {
            continue;
        }
        for x in 0..size {
            let dx = ox + x;
            if dx >= dst_w {
                continue;
            }
            let si = ((y * size + x) * 4) as usize;
            let di = ((dy * dst_w + dx) * 4) as usize;
            let sa = f32::from(src[si + 3]) / 255.0;
            let inv = 1.0 - sa;
            for c in 0..3 {
                let blended = f32::from(src[si + c]) * sa + f32::from(dst[di + c]) * inv;
                dst[di + c] = blended.round().clamp(0.0, 255.0) as u8;
            }
            dst[di + 3] = 255;
        }
    }
}
