//! Embedded TextCraft deep-indigo curled paper & goose-quill runtime window icon.

use std::sync::Arc;

use egui::{Context, IconData, ViewportCommand};

/// Embedded 256×256 PNG application icon shared by the desktop window and `craft-update` dialogs.
pub const APP_ICON_PNG_256: &[u8] = include_bytes!("../../../assets/app-icon/textcraft-256.png");
const ICON_INSTALLED_KEY: &str = "textcraft_window_icon_installed";

/// Decodes the embedded 256x256 RGBA app icon once and applies it to the host viewport.
pub fn ensure_window_icon_installed(ctx: &Context) {
    let id = egui::Id::NULL.with(ICON_INSTALLED_KEY);
    let already_installed = ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    if already_installed {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, true));

    if let Some(icon) = decode_embedded_icon() {
        ctx.send_viewport_cmd(ViewportCommand::Icon(Some(Arc::new(icon))));
    }
}

/// Decodes the bundled 256x256 PNG icon into straight RGBA [`IconData`] for both `ViewportBuilder::with_icon`
/// (which triggers Win32 `WM_SETICON` `ICON_BIG` for the Windows Taskbar & Alt+Tab) and runtime window icons.
#[must_use]
pub fn decode_embedded_icon() -> Option<IconData> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(APP_ICON_PNG_256));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let buffer_size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buffer_size];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in bytes.as_chunks::<3>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        _ => return None,
    };
    Some(IconData { rgba, width: info.width, height: info.height })
}

#[cfg(test)]
mod tests {
    use super::decode_embedded_icon;

    #[test]
    fn embedded_app_icon_decodes_to_256x256_rgba() {
        let icon = decode_embedded_icon().expect("bundled 256x256 PNG icon should decode");
        assert_eq!(icon.width, 256);
        assert_eq!(icon.height, 256);
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
