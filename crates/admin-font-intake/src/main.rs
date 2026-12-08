use std::io::{self, Read, Write};

use admin_font_intake::{decode_frame, encode_frame, intake, FontError};

fn main() {
    if admin_font_intake::apply_rlimits(
        admin_font_intake::CPU_SECS,
        admin_font_intake::PRODUCTION_ADDRESS_BYTES,
        admin_font_intake::PRODUCTION_NOFILE,
    )
    .is_err()
    {
        let _ = write_out(b"err crash");
        std::process::exit(1);
    }
    let mut input = Vec::new();
    if io::stdin().read_to_end(&mut input).is_err() {
        let _ = write_out(b"err crash");
        std::process::exit(1);
    }
    let Some(payload) = decode_frame(&input) else {
        let _ = write_out(b"err crash");
        std::process::exit(1);
    };
    match intake(payload) {
        Ok(font) => {
            let header = serde_json::json!({
                "family": font.family,
                "weight": font.weight,
                "style": font.style,
                "unicode_range": font.unicode_range,
                "original_format": font.original_format.as_str(),
                "bytes_before": font.bytes_before,
                "bytes_after": font.bytes_after,
                "sha256": font.sha256,
                "has_latin": font.has_latin,
                "has_cyrillic": font.has_cyrillic,
                "has_ruble": font.has_ruble,
                "axes": font.axes.iter().map(|axis| serde_json::json!({
                    "tag": axis.tag,
                    "min": axis.min,
                    "default": axis.default,
                    "max": axis.max,
                })).collect::<Vec<_>>(),
                "weights": font.weights,
                "declared_license": font.declared_license,
            });
            let mut body = header.to_string().into_bytes();
            body.push(b'\n');
            body.extend(font.woff2);
            let _ = write_out(&body);
        }
        Err(error) => {
            let token = match error {
                FontError::Empty => "err empty",
                FontError::TooLarge => "err too_large",
                FontError::NotAFont => "err not_font",
                FontError::Unreadable => "err unreadable",
            };
            let _ = write_out(token.as_bytes());
            std::process::exit(1);
        }
    }
}

fn write_out(payload: &[u8]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(&encode_frame(payload))?;
    stdout.flush()
}
