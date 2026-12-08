use admin_media_sanitizer::{
    apply_rlimits, decode_frame, encode_frame, sanitize, SanitizeError, PRODUCTION_ADDRESS_BYTES,
    PRODUCTION_CPU_SECS, PRODUCTION_NOFILE,
};
use std::io::{Read, Write};

fn main() {
    if apply_rlimits(
        PRODUCTION_CPU_SECS,
        PRODUCTION_ADDRESS_BYTES,
        PRODUCTION_NOFILE,
    )
    .is_err()
    {
        let _ = std::io::stdout().write_all(&encode_frame(b"err crash"));
        std::process::exit(1);
    }
    let mut input = Vec::new();
    if std::io::stdin().read_to_end(&mut input).is_err() {
        let _ = std::io::stdout().write_all(&encode_frame(b"err crash"));
        std::process::exit(1);
    }
    let Some(payload) = decode_frame(&input) else {
        let _ = std::io::stdout().write_all(&encode_frame(b"err crash"));
        std::process::exit(1);
    };
    let frame = match run(payload) {
        Ok(image) => {
            let mut body = Vec::new();
            body.extend_from_slice(b"ok ");
            body.extend_from_slice(image.mime.as_bytes());
            if let Some(grid) = image.luma {
                // `;l=` + 128 hex digits: the luma grid rides in the mime field, old readers ignore it.
                body.extend_from_slice(b";l=");
                for value in grid {
                    body.extend_from_slice(format!("{value:02x}").as_bytes());
                }
            }
            body.push(b' ');
            body.extend_from_slice(&image.width.to_be_bytes());
            body.extend_from_slice(&image.height.to_be_bytes());
            body.extend_from_slice(&image.bytes);
            encode_frame(&body)
        }
        Err(err) => encode_frame(error_token(err).as_bytes()),
    };
    let _ = std::io::stdout().write_all(&frame);
}

fn run(payload: &[u8]) -> Result<admin_media_sanitizer::Sanitized, SanitizeError> {
    if let Some(rest) = payload.strip_prefix(b"derv ") {
        let Some(split) = rest.iter().position(|byte| *byte == b'\n') else {
            return Err(SanitizeError::UnknownPreset);
        };
        let header =
            std::str::from_utf8(&rest[..split]).map_err(|_| SanitizeError::UnknownPreset)?;
        let mut parts = header.split_whitespace();
        let preset = admin_media_sanitizer::Preset::parse(parts.next().unwrap_or(""))
            .ok_or(SanitizeError::UnknownPreset)?;
        let numbers: Vec<u32> = parts
            .map(|part| part.parse().map_err(|_| SanitizeError::InvalidCrop))
            .collect::<Result<_, _>>()?;
        if numbers.len() != 4 {
            return Err(SanitizeError::InvalidCrop);
        }
        let crop = admin_media_sanitizer::CropPpm {
            x: numbers[0],
            y: numbers[1],
            w: numbers[2],
            h: numbers[3],
        };
        return admin_media_sanitizer::derive_image(&rest[split + 1..], preset, crop);
    }
    if payload.starts_with(b"GIF87a") || payload.starts_with(b"GIF89a") {
        return admin_media_sanitizer::accept_gif(payload);
    }
    sanitize(payload)
}

fn error_token(err: SanitizeError) -> String {
    match err {
        SanitizeError::UnsupportedType => "err unsupported".into(),
        SanitizeError::TooLargeBytes => "err bytes".into(),
        SanitizeError::TooLargePixels => "err pixels".into(),
        SanitizeError::TooLargeSide => "err side".into(),
        SanitizeError::DecodeFailed => "err decode".into(),
        SanitizeError::UnknownPreset => "err preset".into(),
        SanitizeError::InvalidCrop => "err crop".into(),
        SanitizeError::EmptyResult => "err empty".into(),
    }
}
