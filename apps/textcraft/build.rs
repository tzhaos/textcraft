//! Pure-Rust Windows `.ico` -> `.res` resource embedder for `textcraft.exe` (zero external `rc.exe` or build deps).

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const ICO_REL_PATH: &str = "../../assets/app-icon/textcraft.ico";
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn main() {
    println!("cargo:rerun-if-changed={ICO_REL_PATH}");

    if env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }

    let manifest_dir = match env::var("CARGO_MANIFEST_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => return,
    };
    let ico_path = manifest_dir.join(ICO_REL_PATH);
    let Ok(ico_bytes) = fs::read(&ico_path) else {
        println!("cargo:warning=TextCraft icon not found at {}; skipping Windows icon embed", ico_path.display());
        return;
    };

    let Ok(out_dir) = env::var("OUT_DIR") else {
        return;
    };
    let res_path = Path::new(&out_dir).join("textcraft.res");
    match build_win32_res_from_ico(&ico_bytes) {
        Ok(res_bytes) => {
            if let Err(error) = fs::write(&res_path, res_bytes) {
                println!("cargo:warning=failed to write Windows icon resource: {error}");
                return;
            }
            println!("cargo:rustc-link-arg-bin=textcraft={}", res_path.display());
        }
        Err(error) => {
            println!("cargo:warning=failed to parse textcraft.ico: {error}");
        }
    }
}

fn build_win32_res_from_ico(ico: &[u8]) -> Result<Vec<u8>, &'static str> {
    if ico.len() < 6 {
        return Err("ICO header truncated");
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    if reserved != 0 || ico_type != 1 || count == 0 {
        return Err("invalid ICO header");
    }

    let dir_end = 6usize + usize::from(count) * 16usize;
    if ico.len() < dir_end {
        return Err("ICO directory truncated");
    }

    let mut res = Vec::with_capacity(ico.len() + 512);
    // Standard 32-byte Win32 .res file empty marker header.
    write_resource_entry(&mut res, 0, 0, &[], 0, 0);

    let mut group_dir = Vec::with_capacity(6 + usize::from(count) * 14);
    group_dir.extend_from_slice(&0u16.to_le_bytes());
    group_dir.extend_from_slice(&1u16.to_le_bytes());
    group_dir.extend_from_slice(&count.to_le_bytes());

    for index in 0..usize::from(count) {
        let entry = &ico[6 + index * 16..6 + (index + 1) * 16];
        let bytes_in_res = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let image_offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let Some(image_end) = image_offset.checked_add(bytes_in_res) else {
            return Err("ICO entry offset overflow");
        };
        if image_end > ico.len() {
            return Err("ICO entry data out of bounds");
        }

        let icon_id = u16::try_from(index + 1).map_err(|_| "too many ICO images")?;
        write_resource_entry(&mut res, RT_ICON, icon_id, &ico[image_offset..image_end], 0x1030, 0x0409);

        // GRPICONDIRENTRY: first 12 bytes match ICONDIRENTRY, followed by 2-byte resource ID.
        group_dir.extend_from_slice(&entry[..12]);
        group_dir.extend_from_slice(&icon_id.to_le_bytes());
    }

    write_resource_entry(&mut res, RT_GROUP_ICON, 1, &group_dir, 0x1030, 0x0409);
    Ok(res)
}

fn write_resource_entry(out: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8], mem_flags: u16, lang_id: u16) {
    let data_size = u32::try_from(data.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&mem_flags.to_le_bytes());
    out.extend_from_slice(&lang_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}
