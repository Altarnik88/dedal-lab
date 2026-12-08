use admin_media_sanitizer::{
    accept_gif, canonical_crop, derive_image, precheck, sanitize, CropPpm, ImageKind, Preset,
    SanitizeError, FULL_CROP, GIF_MAX_BYTES, MAX_BYTES,
};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage, Rgba, RgbaImage};
use std::io::Cursor;

fn tiny_jpeg() -> Vec<u8> {
    let image = RgbImage::from_pixel(2, 2, Rgb([12, 34, 56]));
    let mut buf = Cursor::new(Vec::new());
    let mut encoder = JpegEncoder::new_with_quality(&mut buf, 90);
    encoder
        .encode(image.as_raw(), 2, 2, ExtendedColorType::Rgb8)
        .unwrap();
    buf.into_inner()
}

fn tiny_png() -> Vec<u8> {
    let image = RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255]));
    let mut buf = Cursor::new(Vec::new());
    PngEncoder::new(&mut buf)
        .write_image(image.as_raw(), 2, 2, ExtendedColorType::Rgba8)
        .unwrap();
    buf.into_inner()
}

fn tiny_webp() -> Vec<u8> {
    let image = RgbaImage::from_pixel(2, 2, Rgba([9, 8, 7, 255]));
    let mut buf = Cursor::new(Vec::new());
    WebPEncoder::new_lossless(&mut buf)
        .encode(image.as_raw(), 2, 2, ExtendedColorType::Rgba8)
        .unwrap();
    buf.into_inner()
}

fn insert_jpeg_app1(jpeg: &[u8]) -> Vec<u8> {
    let payload = b"Exif\0\0GPSLatitude\0http://ns.adobe.com/xap/1.0/\0<x:xmpmeta>gps</x:xmpmeta>";
    let mut segment = vec![0xff, 0xe1];
    let len = (payload.len() + 2) as u16;
    segment.extend_from_slice(&len.to_be_bytes());
    segment.extend_from_slice(payload);
    let mut out = Vec::with_capacity(jpeg.len() + segment.len());
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(&segment);
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn insert_png_text(png: &[u8]) -> Vec<u8> {
    let data = b"Comment\0gps http://ns.adobe.com/xap/1.0/";
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(b"tEXt");
    chunk.extend_from_slice(data);
    let crc = crc32(&chunk[4..]);
    chunk.extend_from_slice(&crc.to_be_bytes());
    let iend = png.len() - 12;
    let mut out = Vec::with_capacity(png.len() + chunk.len());
    out.extend_from_slice(&png[..iend]);
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&png[iend..]);
    out
}

fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 2, 0, 0, 0]);
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes
}

#[test]
fn ua2_p01_jpeg_reencode_drops_app1() {
    let dirty = insert_jpeg_app1(&tiny_jpeg());
    assert!(dirty.windows(4).any(|window| window == b"Exif"));
    let clean = sanitize(&dirty).unwrap();
    assert_eq!(clean.mime, "image/jpeg");
    assert_eq!((clean.width, clean.height), (2, 2));
    assert!(clean.bytes.starts_with(&[0xff, 0xd8]));
    assert!(!clean.bytes.windows(4).any(|window| window == b"Exif"));
    assert!(!clean.bytes.windows(3).any(|window| window == b"GPS"));
    assert!(!clean.bytes.windows(10).any(|window| window == b"xmpmeta"));
}

#[test]
fn ua2_p02_png_and_webp_drop_text_metadata() {
    let mut png = insert_png_text(&tiny_png());
    png = insert_png_chunk(&png, b"iTXt", b"Comment\0\0\0\0\0gps-itxt");
    png = insert_png_chunk(&png, b"eXIf", b"Exif\0\0GPSLatitude");
    assert!(png.windows(4).any(|window| window == b"tEXt"));
    assert!(png.windows(4).any(|window| window == b"iTXt"));
    assert!(png.windows(4).any(|window| window == b"eXIf"));
    let clean = sanitize(&png).unwrap();
    assert_eq!(clean.mime, "image/png");
    assert_eq!((clean.width, clean.height), (2, 2));
    assert!(!clean.bytes.windows(4).any(|window| window == b"tEXt"));
    assert!(!clean.bytes.windows(4).any(|window| window == b"iTXt"));
    assert!(!clean.bytes.windows(4).any(|window| window == b"eXIf"));
    assert!(!clean
        .bytes
        .windows(11)
        .any(|window| window == b"GPSLatitude"));
    let mut webp = with_webp_exif(&tiny_webp());
    webp = with_webp_chunk(&webp, b"XMP ", b"<x:xmpmeta>gps</x:xmpmeta>");
    assert!(webp.windows(4).any(|window| window == b"EXIF"));
    assert!(webp.windows(8).any(|window| window == b"xmpmeta>"));
    let clean = sanitize(&webp).unwrap();
    assert_eq!(clean.mime, "image/webp");
    assert_eq!((clean.width, clean.height), (2, 2));
    assert!(!clean.bytes.windows(4).any(|window| window == b"EXIF"));
    assert!(!clean.bytes.windows(3).any(|window| window == b"GPS"));
    assert!(!clean.bytes.windows(7).any(|window| window == b"xmpmeta"));
}

fn insert_png_chunk(png: &[u8], kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    let crc = crc32(&chunk[4..]);
    chunk.extend_from_slice(&crc.to_be_bytes());
    let iend = png.len() - 12;
    let mut out = Vec::with_capacity(png.len() + chunk.len());
    out.extend_from_slice(&png[..iend]);
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&png[iend..]);
    out
}

fn with_webp_chunk(webp: &[u8], kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut chunk = kind.to_vec();
    chunk.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    chunk.extend_from_slice(payload);
    if chunk.len() % 2 == 1 {
        chunk.push(0);
    }
    let mut out = webp.to_vec();
    let new_size = (out.len() - 8 + chunk.len()) as u32;
    out[4..8].copy_from_slice(&new_size.to_le_bytes());
    out.extend_from_slice(&chunk);
    out
}

fn with_webp_exif(webp: &[u8]) -> Vec<u8> {
    let payload = b"Exif\0\0GPS http://ns.adobe.com/xap/1.0/";
    let mut chunk = b"EXIF".to_vec();
    chunk.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    chunk.extend_from_slice(payload);
    if chunk.len() % 2 == 1 {
        chunk.push(0);
    }
    let mut out = webp.to_vec();
    let new_size = (out.len() - 8 + chunk.len()) as u32;
    out[4..8].copy_from_slice(&new_size.to_le_bytes());
    out.extend_from_slice(&chunk);
    out
}

#[test]
fn ua2_n02_signature_not_extension() {
    assert!(matches!(
        sanitize(b"GIF89a").unwrap_err(),
        SanitizeError::UnsupportedType
    ));
    assert!(matches!(
        sanitize(b"<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap_err(),
        SanitizeError::UnsupportedType
    ));
    assert!(matches!(
        sanitize(b"\0\0\0\x18ftypheic").unwrap_err(),
        SanitizeError::UnsupportedType
    ));
    let mut poly = tiny_jpeg();
    poly.extend_from_slice(b"<html>tail</html>");
    poly.extend_from_slice(b"PK\x03\x04ua2.zip");
    assert!(poly.windows(4).any(|window| window == b"PK\x03\x04"));
    match sanitize(&poly) {
        Ok(clean) => {
            assert!(!clean.bytes.windows(5).any(|window| window == b"<html"));
            assert!(!clean.bytes.windows(4).any(|window| window == b"PK\x03\x04"));
        }
        Err(SanitizeError::DecodeFailed) => {}
        Err(err) => panic!("{err:?}"),
    }
    let png = tiny_png();
    let clean = sanitize(&png).unwrap();
    assert_eq!(clean.mime, "image/png");
}

#[test]
fn ua2_n03_dimensions_and_bytes_rejected_before_decode() {
    let bomb = png_header(50_000, 50_000);
    assert!(matches!(
        precheck(&bomb).unwrap_err(),
        SanitizeError::TooLargeSide | SanitizeError::TooLargePixels
    ));
    let wide = png_header(9_000, 2);
    assert_eq!(precheck(&wide).unwrap_err(), SanitizeError::TooLargeSide);
    let mut huge = tiny_jpeg();
    huge.resize(MAX_BYTES + 1, 0);
    assert_eq!(precheck(&huge).unwrap_err(), SanitizeError::TooLargeBytes);
    assert_eq!(precheck(&tiny_png()).unwrap(), ImageKind::Png);
}

#[test]
fn ua2_child_rlimits_are_cpu_address_and_nofile() {
    let bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_admin-media-sanitizer"));
    let mut child = std::process::Command::new(&bin)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let path = format!("/proc/{}/limits", child.id());
    let mut text = String::new();
    for _ in 0..50 {
        text = std::fs::read_to_string(&path).unwrap_or_default();
        if text.split_whitespace().any(|field| field == "268435456") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
    let cpu = text
        .lines()
        .find(|line| line.starts_with("Max cpu time"))
        .unwrap();
    let address = text
        .lines()
        .find(|line| line.starts_with("Max address space"))
        .unwrap();
    let files = text
        .lines()
        .find(|line| line.starts_with("Max open files"))
        .unwrap();
    assert!(cpu.split_whitespace().any(|field| field == "5"), "{cpu}");
    assert!(
        address.split_whitespace().any(|field| field == "268435456"),
        "{address}"
    );
    assert!(
        files.split_whitespace().any(|field| field == "3"),
        "{files}"
    );
}

#[test]
fn ua2b_p01_presets_fit_and_drop_metadata() {
    let wide = RgbImage::from_fn(400, 100, |x, _| {
        Rgb([if x < 200 { 255 } else { 0 }, 10, 20])
    });
    let mut raw = Vec::new();
    JpegEncoder::new_with_quality(&mut Cursor::new(&mut raw), 90)
        .write_image(wide.as_raw(), 400, 100, ExtendedColorType::Rgb8)
        .unwrap();
    let dirty = insert_jpeg_app1(&raw);
    let thumb = derive_image(&dirty, Preset::Thumb, FULL_CROP).unwrap();
    assert_eq!(thumb.width, 100);
    assert_eq!(thumb.height, 100);
    assert!(!thumb.bytes.windows(4).any(|window| window == b"Exif"));
    let big = RgbImage::from_pixel(2000, 1000, Rgb([1, 2, 3]));
    let mut big_raw = Vec::new();
    JpegEncoder::new_with_quality(&mut Cursor::new(&mut big_raw), 90)
        .write_image(big.as_raw(), 2000, 1000, ExtendedColorType::Rgb8)
        .unwrap();
    let content = derive_image(&big_raw, Preset::Content, FULL_CROP).unwrap();
    assert!(content.width <= 1200 && content.height <= 1200);
    assert_eq!(content.width, 1200);
    let small = derive_image(&tiny_jpeg(), Preset::Full, FULL_CROP).unwrap();
    assert_eq!((small.width, small.height), (2, 2));
    let again = derive_image(&dirty, Preset::Thumb, FULL_CROP).unwrap();
    assert_eq!(thumb.bytes, again.bytes);
}

#[test]
fn ua2b_n02_crop_range_and_empty_result() {
    assert!(matches!(
        canonical_crop(Some(CropPpm {
            x: 0,
            y: 0,
            w: 0,
            h: 1
        })),
        Err(SanitizeError::InvalidCrop)
    ));
    assert!(matches!(
        derive_image(b"GIF89a", Preset::Thumb, FULL_CROP).unwrap_err(),
        SanitizeError::UnsupportedType
    ));
    let tiny = tiny_jpeg();
    assert!(matches!(
        canonical_crop(Some(CropPpm {
            x: 900_000,
            y: 0,
            w: 200_000,
            h: 1_000_000
        })),
        Err(SanitizeError::InvalidCrop)
    ));
    let full = derive_image(&tiny, Preset::Content, FULL_CROP).unwrap();
    let cropped = derive_image(
        &tiny,
        Preset::Content,
        CropPpm {
            x: 0,
            y: 0,
            w: 500_000,
            h: 1_000_000,
        },
    )
    .unwrap();
    assert_ne!(full.bytes, cropped.bytes);
}

#[test]
fn art_n04_gif_is_checked_before_it_is_stored() {
    let tiny = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00!\xf9\x04\x00\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
    let ok = accept_gif(tiny).unwrap();
    assert_eq!(ok.mime, "image/gif");
    assert_eq!(ok.bytes, tiny);
    assert_eq!((ok.width, ok.height), (1, 1));
    assert!(matches!(
        accept_gif(b"\x89PNG\r\n\x1a\n"),
        Err(SanitizeError::UnsupportedType)
    ));
    assert!(accept_gif(b"GIF89anot-a-gif").is_err());
    let mut wide = tiny.to_vec();
    wide[6] = 0x39;
    wide[7] = 0x04;
    assert!(accept_gif(&wide).is_err());
    let mut huge = tiny.to_vec();
    huge.resize(GIF_MAX_BYTES + 1, 0);
    assert!(matches!(
        accept_gif(&huge),
        Err(SanitizeError::TooLargeBytes)
    ));
}
