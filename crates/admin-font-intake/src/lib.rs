use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use sha2::{Digest, Sha256};
use ttf_parser::{Face, Style};

mod sfnt;
mod woff;
mod woff2;
pub use woff2::woff2_tool;

pub const MAX_BYTES: usize = 5 * 1024 * 1024;
pub const PRODUCTION_CPU_SECS: u64 = 5;
/// CPU limit the intake binary applies to itself: the production 5 s in release builds; an
/// unoptimised debug build needs about 10x the time for the same file (Liberation Serif: 5.03 s
/// debug, 0.57 s release, acceptance R6 n-1), so debug stands get 30 s.
pub const CPU_SECS: u64 = if cfg!(debug_assertions) {
    30
} else {
    PRODUCTION_CPU_SECS
};
pub const PRODUCTION_ADDRESS_BYTES: u64 = 256 * 1024 * 1024;
pub const PRODUCTION_NOFILE: u64 = 64;

const DROP_TAGS: &[&str] = &[
    "DSIG", "meta", "STAT", "FFTM", "fvar", "gvar", "cvar", "avar", "HVAR", "MVAR", "MERG",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    Woff2,
    Woff,
    Ttf,
    Otf,
}

impl SourceFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Woff2 => "woff2",
            Self::Woff => "woff",
            Self::Ttf => "ttf",
            Self::Otf => "otf",
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FontError {
    #[error("the file is empty")]
    Empty,
    #[error("file is larger than 5 MB")]
    TooLarge,
    #[error("the file is not a font")]
    NotAFont,
    #[error("could not read the font")]
    Unreadable,
}

impl FontError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::TooLarge => "too_large",
            Self::NotAFont => "not_font",
            Self::Unreadable => "unreadable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontIntake {
    pub woff2: Vec<u8>,
    pub bytes_before: usize,
    pub bytes_after: usize,
    pub family: String,
    pub weight: u16,
    pub style: &'static str,
    pub unicode_range: String,
    pub original_format: SourceFormat,
    pub sha256: String,
    pub has_latin: bool,
    pub has_cyrillic: bool,
    pub has_ruble: bool,
    pub axes: Vec<FontAxis>,
    pub weights: Vec<u16>,
    /// The license the file itself declares (name IDs 13 and 14), e.g. "OFL-1.1"; shown to the
    /// owner, never taken as the site's license decision (R6 n-3).
    pub declared_license: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontAxis {
    pub tag: String,
    pub min: i32,
    pub default: i32,
    pub max: i32,
}

pub fn intake(bytes: &[u8]) -> Result<FontIntake, FontError> {
    if bytes.is_empty() {
        return Err(FontError::Empty);
    }
    if bytes.len() > MAX_BYTES {
        return Err(FontError::TooLarge);
    }
    let format = sniff(bytes)?;
    let sfnt = to_sfnt(bytes, format)?;
    let before = Face::parse(&sfnt, 0).map_err(|_| FontError::NotAFont)?;
    let latin_before = has_char(&before, 'A') || has_char(&before, 'a');
    let cyrillic_before = has_char(&before, '\u{0410}') || has_char(&before, '\u{0430}');
    let (flavor, tables) = sfnt::directory(&sfnt).ok_or(FontError::NotAFont)?;
    if !sfnt::accepted_flavor(flavor) {
        return Err(FontError::NotAFont);
    }
    let kept: Vec<_> = tables
        .into_iter()
        .filter(|(name, _)| !DROP_TAGS.iter().any(|drop| sfnt::tag(drop) == *name))
        .collect();
    if kept.iter().all(|(name, _)| *name != sfnt::tag("head")) {
        return Err(FontError::NotAFont);
    }
    let rebuilt = sfnt::rebuild(flavor, &kept).ok_or(FontError::Unreadable)?;
    let after = Face::parse(&rebuilt, 0).map_err(|_| FontError::Unreadable)?;
    let has_latin = has_char(&after, 'A') || has_char(&after, 'a');
    let has_cyrillic = has_char(&after, '\u{0410}') || has_char(&after, '\u{0430}');
    let has_ruble = has_char(&before, '\u{20BD}');
    let axes = axes_of(&before);
    let weights = weights_of(&before, &axes);
    if (latin_before && !has_latin) || (cyrillic_before && !has_cyrillic) {
        return Err(FontError::Unreadable);
    }
    let (packed_flavor, packed) = sfnt::directory(&rebuilt).ok_or(FontError::Unreadable)?;
    let woff2 = woff2::encode(
        packed_flavor,
        &packed,
        u32::try_from(rebuilt.len()).map_err(|_| FontError::Unreadable)?,
    )
    .ok_or(FontError::Unreadable)?;
    let sha = Sha256::digest(&woff2);
    Ok(FontIntake {
        bytes_after: woff2.len(),
        woff2,
        bytes_before: bytes.len(),
        family: family_name(&after),
        weight: after.weight().to_number(),
        style: match after.style() {
            Style::Italic | Style::Oblique => "italic",
            Style::Normal => "normal",
        },
        unicode_range: coverage(&after),
        original_format: format,
        sha256: hex_encode(&sha),
        has_latin,
        has_cyrillic,
        has_ruble,
        axes,
        weights,
        declared_license: declared_license(&before),
    })
}

fn axes_of(face: &Face<'_>) -> Vec<FontAxis> {
    face.variation_axes()
        .into_iter()
        .map(|axis| FontAxis {
            tag: tag_name(axis.tag),
            min: axis.min_value.round() as i32,
            default: axis.def_value.round() as i32,
            max: axis.max_value.round() as i32,
        })
        .filter(|axis| !axis.tag.is_empty())
        .collect()
}

fn weights_of(face: &Face<'_>, axes: &[FontAxis]) -> Vec<u16> {
    let mut weights = vec![face.weight().to_number()];
    if let Some(axis) = axes.iter().find(|axis| axis.tag == "wght") {
        for value in [axis.min, axis.default, axis.max] {
            let weight = u16::try_from(value.clamp(1, 1000)).unwrap_or(400);
            if !weights.contains(&weight) {
                weights.push(weight);
            }
        }
    }
    weights.sort_unstable();
    weights
}

fn tag_name(tag: ttf_parser::Tag) -> String {
    String::from_utf8_lossy(&tag.to_bytes())
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

pub fn encode_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = (payload.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(payload);
    out
}

pub fn decode_frame(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 4 {
        return None;
    }
    let len = u32::from_be_bytes(bytes[0..4].try_into().ok()?) as usize;
    if bytes.len() < 4 + len || len > MAX_BYTES {
        return None;
    }
    Some(&bytes[4..4 + len])
}

#[allow(unsafe_code)]
pub fn apply_rlimits(cpu_secs: u64, address_bytes: u64, nofile: u64) -> std::io::Result<()> {
    unsafe {
        let cpu = libc::rlimit {
            rlim_cur: cpu_secs,
            rlim_max: cpu_secs,
        };
        let memory = libc::rlimit {
            rlim_cur: address_bytes,
            rlim_max: address_bytes,
        };
        let files = libc::rlimit {
            rlim_cur: nofile,
            rlim_max: nofile,
        };
        if libc::setrlimit(libc::RLIMIT_CPU, &cpu) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if libc::setrlimit(libc::RLIMIT_AS, &memory) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if libc::setrlimit(libc::RLIMIT_NOFILE, &files) != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

fn sniff(bytes: &[u8]) -> Result<SourceFormat, FontError> {
    let sig = bytes
        .get(0..4)
        .and_then(|chunk| chunk.try_into().ok())
        .map(u32::from_be_bytes)
        .ok_or(FontError::NotAFont)?;
    match sig {
        0x774F_4632 => Ok(SourceFormat::Woff2),
        0x774F_4646 => Ok(SourceFormat::Woff),
        0x0001_0000 | 0x7472_7565 => Ok(SourceFormat::Ttf),
        0x4F54_544F => Ok(SourceFormat::Otf),
        _ => Err(FontError::NotAFont),
    }
}

fn to_sfnt(bytes: &[u8], format: SourceFormat) -> Result<Vec<u8>, FontError> {
    match format {
        SourceFormat::Ttf | SourceFormat::Otf => Ok(bytes.to_vec()),
        SourceFormat::Woff => {
            let (flavor, tables) = woff::decode(bytes).ok_or(FontError::NotAFont)?;
            sfnt::rebuild(flavor, &tables).ok_or(FontError::Unreadable)
        }
        SourceFormat::Woff2 => {
            if let Some((flavor, tables)) = woff2::decode_plain(bytes) {
                return sfnt::rebuild(flavor, &tables).ok_or(FontError::Unreadable);
            }
            let (flavor, tables) = woff2::decode_with_tool(bytes).ok_or(FontError::Unreadable)?;
            sfnt::rebuild(flavor, &tables).ok_or(FontError::Unreadable)
        }
    }
}

fn has_char(face: &Face<'_>, ch: char) -> bool {
    face.glyph_index(ch).is_some()
}

/// Short name of the license in name ID 13 (description) or 14 (URL): "OFL-1.1", "Apache-2.0",
/// else the first 60 characters of the description.
pub fn declared_license(face: &Face<'_>) -> Option<String> {
    let mut text = String::new();
    let mut url = String::new();
    for name in face.names() {
        if name.name_id == 13 && text.is_empty() {
            text = name.to_string().unwrap_or_default().trim().to_owned();
        }
        if name.name_id == 14 && url.is_empty() {
            url = name.to_string().unwrap_or_default().trim().to_owned();
        }
    }
    let both = format!("{text} {url}").to_lowercase();
    if both.contains("open font license") || both.contains("/ofl") || both.contains("ofl-1.1") {
        return Some(if both.contains("1.1") {
            "OFL-1.1".into()
        } else {
            "OFL".into()
        });
    }
    if both.contains("apache license") || both.contains("apache.org/licenses") {
        return Some("Apache-2.0".into());
    }
    let clean: String = text
        .chars()
        .filter(|ch| !ch.is_control())
        .take(60)
        .collect();
    (!clean.trim().is_empty()).then(|| clean.trim().to_owned())
}

fn family_name(face: &Face<'_>) -> String {
    let mut fallback = None;
    for name in face.names() {
        if name.name_id == 16 {
            if let Some(value) = name.to_string() {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_owned();
                }
            }
        }
        if name.name_id == 1 && fallback.is_none() {
            fallback = name.to_string();
        }
    }
    fallback
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "Unnamed".to_owned())
}

fn coverage(face: &Face<'_>) -> String {
    let mut parts = Vec::new();
    if has_char(face, 'A') || has_char(face, 'a') {
        parts.push("U+0000-007F");
    }
    if has_char(face, 'é') {
        parts.push("U+0080-00FF");
    }
    if has_char(face, '\u{0410}') || has_char(face, '\u{0430}') {
        parts.push("U+0400-04FF");
    }
    if parts.is_empty() {
        "U+0000-007F".to_owned()
    } else {
        parts.join(", ")
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0F) as usize] as char);
    }
    out
}

pub fn run_limited(bin: &std::path::Path, frame: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut child = Command::new(bin)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(frame)?;
    }
    let started = std::time::Instant::now();
    let output = loop {
        if let Some(status) = child.try_wait()? {
            let mut stdout = Vec::new();
            if let Some(mut pipe) = child.stdout.take() {
                pipe.read_to_end(&mut stdout)?;
            }
            if !status.success() && stdout.is_empty() {
                return Err(std::io::Error::other("font intake crashed"));
            }
            break stdout;
        }
        if started.elapsed() > Duration::from_secs(6) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("font intake timed out"));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok(output)
}
