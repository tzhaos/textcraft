//! Character encoding detection, decoding, encoding, binary sniffing and crash-safe atomic I/O.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::path::Path;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default maximum file size (512 MiB) accepted by convenience readers to guard against hostile inputs.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Number of leading bytes inspected by [`is_likely_binary`].
const BINARY_SNIFF_BYTES: usize = 8192;

/// Supported text encoding identifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextEncoding {
    /// UTF-8 without byte-order mark.
    #[default]
    Utf8,
    /// UTF-8 with byte-order mark (`EF BB BF`).
    Utf8Bom,
    /// UTF-16 Little Endian with BOM.
    Utf16Le,
    /// UTF-16 Big Endian with BOM.
    Utf16Be,
    /// GB18030 / GBK (Simplified Chinese).
    Gb18030,
    /// Big5 (Traditional Chinese).
    Big5,
    /// Shift_JIS (Japanese).
    ShiftJis,
    /// EUC-KR (Korean).
    EucKr,
    /// Windows-1250 (Central European).
    Windows1250,
    /// Windows-1251 (Cyrillic).
    Windows1251,
    /// Windows-1252 (Western European).
    Windows1252,
    /// Windows-1254 (Turkish).
    Windows1254,
    /// Windows-1256 (Arabic).
    Windows1256,
    /// ISO-8859-2 (Central European).
    Iso8859_2,
    /// KOI8-R (Russian).
    Koi8R,
    /// DOS / OEM 437 via `craft-codepage`.
    Oem437,
    /// Classic Mac OS Roman (code page 10000) via `craft-codepage`.
    MacRoman,
}

impl TextEncoding {
    /// Ordered catalog of all supported encodings for UI menus and tests.
    pub const ALL: &'static [Self] = &[
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Gb18030,
        Self::Big5,
        Self::ShiftJis,
        Self::EucKr,
        Self::Windows1250,
        Self::Windows1251,
        Self::Windows1252,
        Self::Windows1254,
        Self::Windows1256,
        Self::Iso8859_2,
        Self::Koi8R,
        Self::Oem437,
        Self::MacRoman,
    ];

    /// Returns a human-readable display label for status bars and menus.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Gb18030 => "GB18030",
            Self::Big5 => "Big5",
            Self::ShiftJis => "Shift_JIS",
            Self::EucKr => "EUC-KR",
            Self::Windows1250 => "Windows-1250",
            Self::Windows1251 => "Windows-1251",
            Self::Windows1252 => "Windows-1252",
            Self::Windows1254 => "Windows-1254",
            Self::Windows1256 => "Windows-1256",
            Self::Iso8859_2 => "ISO-8859-2",
            Self::Koi8R => "KOI8-R",
            Self::Oem437 => "OEM 437",
            Self::MacRoman => "Mac Roman",
        }
    }

    /// Parses a case-insensitive encoding name or alias (e.g., `utf-8`, `gbk`, `cp437`).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let normalized = name.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match normalized.as_str() {
            "utf8" | "utf-8" => Some(Self::Utf8),
            "utf8-bom" | "utf-8-bom" | "utf-8-with-bom" => Some(Self::Utf8Bom),
            "utf16le" | "utf-16le" | "utf-16-le" => Some(Self::Utf16Le),
            "utf16be" | "utf-16be" | "utf-16-be" => Some(Self::Utf16Be),
            "gb18030" | "gbk" | "gb2312" | "cp936" => Some(Self::Gb18030),
            "big5" | "cp950" => Some(Self::Big5),
            "shift-jis" | "shiftjis" | "sjis" | "cp932" => Some(Self::ShiftJis),
            "euc-kr" | "euckr" | "cp949" => Some(Self::EucKr),
            "windows-1250" | "cp1250" => Some(Self::Windows1250),
            "windows-1251" | "cp1251" => Some(Self::Windows1251),
            "windows-1252" | "cp1252" | "latin1" | "iso-8859-1" => Some(Self::Windows1252),
            "windows-1254" | "cp1254" => Some(Self::Windows1254),
            "windows-1256" | "cp1256" => Some(Self::Windows1256),
            "iso-8859-2" | "latin2" => Some(Self::Iso8859_2),
            "koi8-r" | "koi8r" => Some(Self::Koi8R),
            "oem-437" | "oem437" | "cp437" | "dos437" => Some(Self::Oem437),
            "mac-roman" | "macroman" | "cp10000" => Some(Self::MacRoman),
            _ => None,
        }
    }

    fn as_encoding_rs(self) -> Option<&'static Encoding> {
        Some(match self {
            Self::Utf8 | Self::Utf8Bom => UTF_8,
            Self::Utf16Le => UTF_16LE,
            Self::Utf16Be => UTF_16BE,
            Self::Gb18030 => encoding_rs::GB18030,
            Self::Big5 => encoding_rs::BIG5,
            Self::ShiftJis => encoding_rs::SHIFT_JIS,
            Self::EucKr => encoding_rs::EUC_KR,
            Self::Windows1250 => encoding_rs::WINDOWS_1250,
            Self::Windows1251 => encoding_rs::WINDOWS_1251,
            Self::Windows1252 => encoding_rs::WINDOWS_1252,
            Self::Windows1254 => encoding_rs::WINDOWS_1254,
            Self::Windows1256 => encoding_rs::WINDOWS_1256,
            Self::Iso8859_2 => encoding_rs::ISO_8859_2,
            Self::Koi8R => encoding_rs::KOI8_R,
            Self::Oem437 | Self::MacRoman => return None,
        })
    }
}

/// Output of decoding raw file bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedText {
    /// Decoded Unicode text.
    pub text: String,
    /// Detected or selected encoding.
    pub encoding: TextEncoding,
    /// `true` if invalid byte sequences were replaced during decoding.
    pub had_errors: bool,
    /// `true` if the raw bytes resemble binary data rather than plain text.
    pub is_binary: bool,
}

/// Errors returned by file reading or atomic writing.
#[derive(Debug, Error)]
pub enum EncodingIoError {
    /// Filesystem I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The file exceeds the configured safety size cap.
    #[error("file size {size} bytes exceeds maximum limit of {limit} bytes")]
    FileTooLarge { size: u64, limit: u64 },
}

/// Heuristic binary sniffer inspecting up to 8 KiB, aware of UTF-16 BOMs.
#[must_use]
pub fn is_likely_binary(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if matches!(Encoding::for_bom(bytes), Some((enc, _)) if enc == UTF_16LE || enc == UTF_16BE) {
        return false;
    }
    let sample = bytes.get(..bytes.len().min(BINARY_SNIFF_BYTES)).unwrap_or(bytes);
    if sample.contains(&0) {
        return true;
    }
    let suspicious = sample.iter().filter(|&&b| b < 0x09 || (0x0E..0x20).contains(&b) || b == 0x7F).count();
    suspicious.saturating_mul(10) > sample.len()
}

/// Decodes `bytes` using an explicit `encoding` (used by "Reopen with Encoding").
#[must_use]
pub fn decode_with(bytes: &[u8], encoding: TextEncoding) -> DecodedText {
    let is_binary = is_likely_binary(bytes);
    match encoding {
        TextEncoding::Oem437 => decode_single_byte_codepage(bytes, 437, encoding, is_binary),
        TextEncoding::MacRoman => decode_single_byte_codepage(bytes, craft_codepage::MAC_ROMAN_CODE_PAGE, encoding, is_binary),
        other => {
            let trimmed = strip_matching_bom(bytes, other);
            if let Some(enc) = other.as_encoding_rs() {
                let (cow, had_errors) = enc.decode_without_bom_handling(trimmed);
                DecodedText { text: cow.into_owned(), encoding: other, had_errors, is_binary }
            } else {
                DecodedText { text: String::from_utf8_lossy(trimmed).into_owned(), encoding: other, had_errors: true, is_binary }
            }
        }
    }
}

/// Detects the encoding of `bytes` and decodes them into UTF-8 text.
#[must_use]
pub fn decode_auto(bytes: &[u8]) -> DecodedText {
    let is_binary = is_likely_binary(bytes);
    if let Some((enc, bom_len)) = Encoding::for_bom(bytes) {
        let rest = bytes.get(bom_len..).unwrap_or_default();
        let (cow, had_errors) = enc.decode_without_bom_handling(rest);
        let encoding = if enc == UTF_8 {
            TextEncoding::Utf8Bom
        } else if enc == UTF_16LE {
            TextEncoding::Utf16Le
        } else if enc == UTF_16BE {
            TextEncoding::Utf16Be
        } else {
            TextEncoding::Utf8
        };
        return DecodedText { text: cow.into_owned(), encoding, had_errors, is_binary };
    }

    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return DecodedText { text: utf8.to_owned(), encoding: TextEncoding::Utf8, had_errors: false, is_binary };
    }

    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let guessed = detector.guess(None, Utf8Detection::Allow);
    let encoding = map_encoding_rs(guessed);
    let (cow, had_errors) = guessed.decode_without_bom_handling(bytes);
    DecodedText { text: cow.into_owned(), encoding, had_errors, is_binary }
}

/// Encodes `text` into bytes using `encoding`. Returns `(bytes, had_unmappable)`.
#[must_use]
pub fn encode_text(text: &str, encoding: TextEncoding) -> (Vec<u8>, bool) {
    match encoding {
        TextEncoding::Utf8 => (text.as_bytes().to_vec(), false),
        TextEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(3 + text.len());
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(text.as_bytes());
            (out, false)
        }
        TextEncoding::Utf16Le => {
            let mut out = Vec::with_capacity(2 + text.len() * 2);
            out.extend_from_slice(&[0xFF, 0xFE]);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            (out, false)
        }
        TextEncoding::Utf16Be => {
            let mut out = Vec::with_capacity(2 + text.len() * 2);
            out.extend_from_slice(&[0xFE, 0xFF]);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            (out, false)
        }
        TextEncoding::Oem437 => encode_single_byte_codepage(text, 437),
        TextEncoding::MacRoman => encode_single_byte_codepage(text, craft_codepage::MAC_ROMAN_CODE_PAGE),
        other => match other.as_encoding_rs() {
            Some(enc) => {
                let (cow, _, had_unmappable) = enc.encode(text);
                (cow.into_owned(), had_unmappable)
            }
            None => (text.as_bytes().to_vec(), true),
        },
    }
}

/// Reads a file up to `max_bytes` and auto-decodes its encoding.
pub fn read_file_capped(path: &Path, max_bytes: u64) -> Result<DecodedText, EncodingIoError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > max_bytes {
        return Err(EncodingIoError::FileTooLarge { size: meta.len(), limit: max_bytes });
    }
    let bytes = std::fs::read(path)?;
    Ok(decode_auto(&bytes))
}

/// Reads and auto-decodes a text file from disk using [`DEFAULT_MAX_FILE_BYTES`].
pub fn read_file_auto(path: &Path) -> Result<DecodedText, EncodingIoError> {
    read_file_capped(path, DEFAULT_MAX_FILE_BYTES)
}

/// Reads a file from disk and decodes it using an explicit `encoding`.
pub fn read_file_with(path: &Path, encoding: TextEncoding) -> Result<DecodedText, EncodingIoError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > DEFAULT_MAX_FILE_BYTES {
        return Err(EncodingIoError::FileTooLarge { size: meta.len(), limit: DEFAULT_MAX_FILE_BYTES });
    }
    let bytes = std::fs::read(path)?;
    Ok(decode_with(&bytes, encoding))
}

/// Atomically writes encoded text bytes to `path` via `craft-atomic`.
pub fn write_file_atomic(path: &Path, text: &str, encoding: TextEncoding) -> Result<bool, EncodingIoError> {
    let (bytes, had_unmappable) = encode_text(text, encoding);
    craft_atomic::atomic_write(path, &bytes)?;
    Ok(had_unmappable)
}

fn strip_matching_bom(bytes: &[u8], encoding: TextEncoding) -> &[u8] {
    match encoding {
        TextEncoding::Utf8 | TextEncoding::Utf8Bom if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) => bytes.get(3..).unwrap_or_default(),
        TextEncoding::Utf16Le if bytes.starts_with(&[0xFF, 0xFE]) => bytes.get(2..).unwrap_or_default(),
        TextEncoding::Utf16Be if bytes.starts_with(&[0xFE, 0xFF]) => bytes.get(2..).unwrap_or_default(),
        _ => bytes,
    }
}

fn decode_single_byte_codepage(bytes: &[u8], code_page: u16, encoding: TextEncoding, is_binary: bool) -> DecodedText {
    let mut text = String::with_capacity(bytes.len());
    let mut had_errors = false;
    for &b in bytes {
        let ch = craft_codepage::code_page_byte(code_page, b);
        if ch == '\u{FFFD}' {
            had_errors = true;
        }
        text.push(ch);
    }
    DecodedText { text, encoding, had_errors, is_binary }
}

fn encode_single_byte_codepage(text: &str, code_page: u16) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(text.len());
    let mut had_unmappable = false;
    for ch in text.chars() {
        if ch.is_ascii() {
            out.push(ch as u8);
            continue;
        }
        let mut found = None;
        for b in 0x80u8..=0xFF {
            if craft_codepage::code_page_byte(code_page, b) == ch {
                found = Some(b);
                break;
            }
        }
        if let Some(byte) = found {
            out.push(byte);
        } else {
            out.push(b'?');
            had_unmappable = true;
        }
    }
    (out, had_unmappable)
}

fn map_encoding_rs(enc: &'static Encoding) -> TextEncoding {
    if enc == encoding_rs::GB18030 || enc == encoding_rs::GBK {
        TextEncoding::Gb18030
    } else if enc == encoding_rs::BIG5 {
        TextEncoding::Big5
    } else if enc == encoding_rs::SHIFT_JIS {
        TextEncoding::ShiftJis
    } else if enc == encoding_rs::EUC_KR {
        TextEncoding::EucKr
    } else if enc == encoding_rs::WINDOWS_1250 {
        TextEncoding::Windows1250
    } else if enc == encoding_rs::WINDOWS_1251 {
        TextEncoding::Windows1251
    } else if enc == encoding_rs::WINDOWS_1252 {
        TextEncoding::Windows1252
    } else if enc == encoding_rs::WINDOWS_1254 {
        TextEncoding::Windows1254
    } else if enc == encoding_rs::WINDOWS_1256 {
        TextEncoding::Windows1256
    } else if enc == encoding_rs::ISO_8859_2 {
        TextEncoding::Iso8859_2
    } else if enc == encoding_rs::KOI8_R {
        TextEncoding::Koi8R
    } else {
        TextEncoding::Utf8
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{TextEncoding, decode_auto, decode_with, encode_text, is_likely_binary};

    #[test]
    fn roundtrip_unicode_and_cjk_and_legacy() {
        let sample = "Hello TextCraft 你好世界";
        for enc in [TextEncoding::Utf8, TextEncoding::Utf8Bom, TextEncoding::Utf16Le, TextEncoding::Utf16Be, TextEncoding::Gb18030] {
            let (bytes, unmappable) = encode_text(sample, enc);
            assert!(!unmappable);
            let decoded = decode_with(&bytes, enc);
            assert_eq!(decoded.text, sample);
            assert!(!decoded.had_errors);
            assert!(!decoded.is_binary);
        }

        let (oem_bytes, unmappable) = encode_text("Café 100%", TextEncoding::Oem437);
        assert!(!unmappable);
        assert_eq!(decode_with(&oem_bytes, TextEncoding::Oem437).text, "Café 100%");
    }

    #[test]
    fn binary_sniffer_distinguishes_nul_from_utf16() {
        assert!(is_likely_binary(b"PNG\x00\x01\x02\x03"));
        let (utf16, _) = encode_text("Hello UTF-16", TextEncoding::Utf16Le);
        assert!(!is_likely_binary(&utf16));
    }

    #[test]
    fn parses_encoding_aliases() {
        assert_eq!(TextEncoding::from_name("gbk"), Some(TextEncoding::Gb18030));
        assert_eq!(TextEncoding::from_name("UTF-8 with BOM"), Some(TextEncoding::Utf8Bom));
        assert_eq!(TextEncoding::from_name("cp437"), Some(TextEncoding::Oem437));
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic_on_decode(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
            let auto = decode_auto(&bytes);
            prop_assert!(auto.text.len() <= bytes.len().saturating_mul(4) + 16);
            for &enc in TextEncoding::ALL {
                let _ = decode_with(&bytes, enc);
            }
        }
    }
}
