use image::codecs::gif::GifDecoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::AnimationDecoder;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageFormat, ImageReader,
};
use std::io::{Cursor, Write};

pub const MAX_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_SIDE: u32 = 8192;
pub const MAX_PIXELS: u64 = 40_000_000;
pub const GIF_MAX_BYTES: usize = 3 * 1024 * 1024;
pub const GIF_MAX_SIDE: u32 = 1080;
const GIF_MAX_FRAMES: u32 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Jpeg,
    Png,
    Webp,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SanitizeError {
    #[error("unsupported image type")]
    UnsupportedType,
    #[error("image exceeds the byte limit")]
    TooLargeBytes,
    #[error("image exceeds the pixel limit")]
    TooLargePixels,
    #[error("image exceeds the side limit")]
    TooLargeSide,
    #[error("image could not be decoded")]
    DecodeFailed,
    #[error("preset is not in the allowlist")]
    UnknownPreset,
    #[error("crop is outside the unit square")]
    InvalidCrop,
    #[error("crop rounds to an empty image")]
    EmptyResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropPpm {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub const FULL_CROP: CropPpm = CropPpm {
    x: 0,
    y: 0,
    w: 1_000_000,
    h: 1_000_000,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Thumb,
    Content,
    Full,
}

impl Preset {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "thumb" => Some(Self::Thumb),
            "content" => Some(Self::Content),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Thumb => "thumb",
            Self::Content => "content",
            Self::Full => "full",
        }
    }

    fn limit(self) -> u32 {
        match self {
            Self::Thumb => 160,
            Self::Content => 1200,
            Self::Full => 2400,
        }
    }
}

pub fn canonical_crop(crop: Option<CropPpm>) -> Result<CropPpm, SanitizeError> {
    let crop = crop.unwrap_or(FULL_CROP);
    if crop.w == 0
        || crop.h == 0
        || crop.x > 1_000_000
        || crop.y > 1_000_000
        || crop.w > 1_000_000
        || crop.h > 1_000_000
        || crop.x.checked_add(crop.w).is_none_or(|sum| sum > 1_000_000)
        || crop.y.checked_add(crop.h).is_none_or(|sum| sum > 1_000_000)
    {
        return Err(SanitizeError::InvalidCrop);
    }
    Ok(crop)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sanitized {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
    /// 8×8 grid of the brightest relative luminance per cell (0..=255, row-major), for the
    /// journal legibility guard: what scrim white text needs over this picture. GIFs: `None`.
    pub luma: Option<[u8; 64]>,
}

pub const LUMA_GRID: u32 = 8;

fn linear(channel: u8) -> f32 {
    let c = f32::from(channel) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Max relative luminance per cell of an 8×8 grid, sampled on a 64×64 downscale so a bright
/// sky or a lamp counts even when the cell average is dark.
pub fn luma_grid(image: &DynamicImage) -> [u8; 64] {
    let side = LUMA_GRID * 8;
    let small = image
        .resize_exact(side, side, FilterType::Triangle)
        .to_rgba8();
    let mut grid = [0u8; 64];
    for (x, y, pixel) in small.enumerate_pixels() {
        let [r, g, b, a] = pixel.0;
        let alpha = f32::from(a) / 255.0;
        // Transparent pixels show the page behind, which is light: count them as white.
        let lum =
            (0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)) * alpha + (1.0 - alpha);
        let cell = ((y / 8) * LUMA_GRID + x / 8) as usize;
        let value = (lum * 255.0).round().clamp(0.0, 255.0) as u8;
        grid[cell] = grid[cell].max(value);
    }
    grid
}

pub fn accept_gif(bytes: &[u8]) -> Result<Sanitized, SanitizeError> {
    if bytes.len() > GIF_MAX_BYTES {
        return Err(SanitizeError::TooLargeBytes);
    }
    if !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Err(SanitizeError::UnsupportedType);
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_gif(bytes))) {
        Ok(result) => result,
        Err(_) => Err(SanitizeError::DecodeFailed),
    }
}

fn decode_gif(bytes: &[u8]) -> Result<Sanitized, SanitizeError> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|_| SanitizeError::DecodeFailed)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || width.max(height) > GIF_MAX_SIDE {
        return Err(SanitizeError::TooLargeSide);
    }
    let mut frames = 0u32;
    for frame in decoder.into_frames() {
        frame.map_err(|_| SanitizeError::DecodeFailed)?;
        frames += 1;
        if frames > GIF_MAX_FRAMES {
            return Err(SanitizeError::TooLargePixels);
        }
    }
    if frames == 0 {
        return Err(SanitizeError::DecodeFailed);
    }
    Ok(Sanitized {
        bytes: bytes.to_vec(),
        mime: "image/gif",
        width,
        height,
        luma: None,
    })
}

pub fn sanitize(bytes: &[u8]) -> Result<Sanitized, SanitizeError> {
    let kind = precheck(bytes)?;
    let image = decode(kind, bytes)?;
    check_dims(image.width(), image.height())?;
    let encoded = encode(kind, &image)?;
    Ok(Sanitized {
        bytes: encoded,
        mime: mime_of(kind),
        width: image.width(),
        height: image.height(),
        luma: Some(luma_grid(&image)),
    })
}

pub fn precheck(bytes: &[u8]) -> Result<ImageKind, SanitizeError> {
    if bytes.len() > MAX_BYTES {
        return Err(SanitizeError::TooLargeBytes);
    }
    let kind = sniff(bytes).ok_or(SanitizeError::UnsupportedType)?;
    if let Some((width, height)) = declared_size(kind, bytes) {
        check_dims(width, height)?;
    }
    Ok(kind)
}

pub fn check_dims(width: u32, height: u32) -> Result<(), SanitizeError> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(SanitizeError::TooLargeSide);
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or(SanitizeError::TooLargePixels)?;
    if pixels > MAX_PIXELS {
        return Err(SanitizeError::TooLargePixels);
    }
    Ok(())
}

pub fn sniff(bytes: &[u8]) -> Option<ImageKind> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageKind::Jpeg);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(ImageKind::Png);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageKind::Webp);
    }
    None
}

fn declared_size(kind: ImageKind, bytes: &[u8]) -> Option<(u32, u32)> {
    match kind {
        ImageKind::Png => png_size(bytes),
        ImageKind::Jpeg => jpeg_size(bytes),
        ImageKind::Webp => webp_size(bytes),
    }
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut index = 2usize;
    while index + 9 < bytes.len() {
        if bytes[index] != 0xff {
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        if marker == 0xd8 || marker == 0xd9 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            index += 2;
            continue;
        }
        if index + 4 > bytes.len() {
            return None;
        }
        let len = u16::from_be_bytes([bytes[index + 2], bytes[index + 3]]) as usize;
        if len < 2 || index + 2 + len > bytes.len() {
            return None;
        }
        if marker == 0xc0 || marker == 0xc1 || marker == 0xc2 {
            let height = u16::from_be_bytes([bytes[index + 5], bytes[index + 6]]) as u32;
            let width = u16::from_be_bytes([bytes[index + 7], bytes[index + 8]]) as u32;
            return Some((width, height));
        }
        index += 2 + len;
    }
    None
}

fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut index = 12usize;
    while index + 8 <= bytes.len() {
        let tag = &bytes[index..index + 4];
        let size = u32::from_le_bytes(bytes[index + 4..index + 8].try_into().ok()?) as usize;
        let data = index + 8;
        if tag == b"VP8X" && data + 10 <= bytes.len() {
            let width = 1
                + u32::from(bytes[data + 4])
                + (u32::from(bytes[data + 5]) << 8)
                + (u32::from(bytes[data + 6]) << 16);
            let height = 1
                + u32::from(bytes[data + 7])
                + (u32::from(bytes[data + 8]) << 8)
                + (u32::from(bytes[data + 9]) << 16);
            return Some((width, height));
        }
        let padded = size + (size % 2);
        index = index.checked_add(8)?.checked_add(padded)?;
    }
    None
}

fn decode(kind: ImageKind, bytes: &[u8]) -> Result<DynamicImage, SanitizeError> {
    let format = match kind {
        ImageKind::Jpeg => ImageFormat::Jpeg,
        ImageKind::Png => ImageFormat::Png,
        ImageKind::Webp => ImageFormat::WebP,
    };
    let reader = ImageReader::with_format(Cursor::new(bytes), format);
    let decoder = reader
        .into_decoder()
        .map_err(|_| SanitizeError::DecodeFailed)?;
    let (width, height) = decoder.dimensions();
    check_dims(width, height)?;
    DynamicImage::from_decoder(decoder).map_err(|_| SanitizeError::DecodeFailed)
}

fn encode(kind: ImageKind, image: &DynamicImage) -> Result<Vec<u8>, SanitizeError> {
    let mut buf = Cursor::new(Vec::new());
    match kind {
        ImageKind::Jpeg => {
            let rgb = image.to_rgb8();
            let mut encoder = JpegEncoder::new_with_quality(&mut buf, 90);
            encoder
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    ExtendedColorType::Rgb8,
                )
                .map_err(|_| SanitizeError::DecodeFailed)?;
        }
        ImageKind::Png => {
            let rgba = image.to_rgba8();
            let encoder = PngEncoder::new(&mut buf);
            encoder
                .write_image(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|_| SanitizeError::DecodeFailed)?;
        }
        ImageKind::Webp => {
            let rgba = image.to_rgba8();
            let encoder = WebPEncoder::new_lossless(&mut buf);
            encoder
                .encode(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|_| SanitizeError::DecodeFailed)?;
        }
    }
    buf.flush().map_err(|_| SanitizeError::DecodeFailed)?;
    Ok(buf.into_inner())
}

fn mime_of(kind: ImageKind) -> &'static str {
    match kind {
        ImageKind::Jpeg => "image/jpeg",
        ImageKind::Png => "image/png",
        ImageKind::Webp => "image/webp",
    }
}

pub fn derive_image(
    bytes: &[u8],
    preset: Preset,
    crop: CropPpm,
) -> Result<Sanitized, SanitizeError> {
    let crop = canonical_crop(Some(crop))?;
    let kind = precheck(bytes)?;
    let image = decode(kind, bytes)?;
    let (left, top, width, height) = pixel_rect(image.width(), image.height(), crop)?;
    let cropped = image.crop_imm(left, top, width, height);
    let (source, out_w, out_h) = fit(preset, &cropped);
    let encoded = encode(kind, &source)?;
    Ok(Sanitized {
        bytes: encoded,
        mime: mime_of(kind),
        width: out_w,
        height: out_h,
        luma: Some(luma_grid(&source)),
    })
}

fn pixel_rect(
    width: u32,
    height: u32,
    crop: CropPpm,
) -> Result<(u32, u32, u32, u32), SanitizeError> {
    let right = ceil_ppm(crop.x.saturating_add(crop.w), width);
    let bottom = ceil_ppm(crop.y.saturating_add(crop.h), height);
    let left = floor_ppm(crop.x, width);
    let top = floor_ppm(crop.y, height);
    if right <= left || bottom <= top || right > width || bottom > height {
        return Err(SanitizeError::EmptyResult);
    }
    Ok((left, top, right - left, bottom - top))
}

fn floor_ppm(ppm: u32, side: u32) -> u32 {
    ((u64::from(ppm) * u64::from(side)) / 1_000_000) as u32
}

fn ceil_ppm(ppm: u32, side: u32) -> u32 {
    (u64::from(ppm) * u64::from(side)).div_ceil(1_000_000) as u32
}

pub fn transcode_width(
    bytes: &[u8],
    width: u32,
    kind: ImageKind,
) -> Result<Sanitized, SanitizeError> {
    if width == 0 || width > MAX_SIDE {
        return Err(SanitizeError::TooLargeSide);
    }
    let source = precheck(bytes)?;
    let image = decode(source, bytes)?;
    let (scaled, out_w, out_h) = fit_width(&image, width);
    let encoded = encode(kind, &scaled)?;
    Ok(Sanitized {
        bytes: encoded,
        mime: mime_of(kind),
        width: out_w,
        height: out_h,
        luma: Some(luma_grid(&scaled)),
    })
}

fn fit_width(image: &DynamicImage, width: u32) -> (DynamicImage, u32, u32) {
    let (current, height) = (image.width(), image.height());
    if current == 0 || height == 0 || current <= width {
        return (image.clone(), current, height);
    }
    let out_h = ((u64::from(height) * u64::from(width)) / u64::from(current)).max(1) as u32;
    let scaled = image.resize_exact(width, out_h, FilterType::Triangle);
    (scaled, width, out_h)
}

fn fit(preset: Preset, image: &DynamicImage) -> (DynamicImage, u32, u32) {
    let (width, height) = (image.width(), image.height());
    if preset == Preset::Thumb {
        let side = width.min(height);
        let left = (width - side) / 2;
        let top = (height - side) / 2;
        let square = image.crop_imm(left, top, side, side);
        let out = side.min(preset.limit());
        if out == side {
            return (square, out, out);
        }
        let scaled = square.resize_exact(out, out, FilterType::Triangle);
        return (scaled, out, out);
    }
    let limit = preset.limit();
    let longest = width.max(height);
    if longest <= limit {
        return (image.clone(), width, height);
    }
    let out_w = ((u64::from(width) * u64::from(limit)) / u64::from(longest)).max(1) as u32;
    let out_h = ((u64::from(height) * u64::from(limit)) / u64::from(longest)).max(1) as u32;
    let out_w = out_w.min(limit);
    let out_h = out_h.min(limit);
    let scaled = image.resize_exact(out_w, out_h, FilterType::Triangle);
    (scaled, out_w, out_h)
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

pub const PRODUCTION_CPU_SECS: u64 = 5;
pub const PRODUCTION_ADDRESS_BYTES: u64 = 256 * 1024 * 1024;
pub const PRODUCTION_NOFILE: u64 = 3;

#[cfg(test)]
mod luma_tests {
    use super::*;

    #[test]
    fn luma_grid_sees_a_bright_sky_over_a_dark_ground() {
        let mut image = image::RgbImage::new(320, 200);
        for (_, y, pixel) in image.enumerate_pixels_mut() {
            *pixel = if y < 100 {
                image::Rgb([250, 246, 236])
            } else {
                image::Rgb([24, 26, 30])
            };
        }
        let grid = luma_grid(&DynamicImage::ImageRgb8(image));
        assert!(
            grid[..24].iter().all(|v| *v > 220),
            "sky rows are bright: {:?}",
            &grid[..8]
        );
        assert!(
            grid[40..].iter().all(|v| *v < 10),
            "ground rows are dark: {:?}",
            &grid[56..]
        );
    }
}
