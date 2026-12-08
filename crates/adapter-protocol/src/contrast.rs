//! WCAG 2 contrast. Brass `#C89B3C` is rejected as text on white.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContrastError {
    NotAColor,
    BrassAsText,
    TooLow { tenths: u64 },
}

impl ContrastError {
    pub fn detail(&self) -> String {
        match self {
            Self::NotAColor => "a #RRGGBB colour is required".to_owned(),
            Self::BrassAsText => "accent #C89B3C cannot be used as text on white".to_owned(),
            Self::TooLow { tenths } => {
                format!(
                    "contrast {whole}.{frac}:1, at least 4.5:1 is required",
                    whole = tenths / 10,
                    frac = tenths % 10
                )
            }
        }
    }
}

pub fn parse_hex(value: &str) -> Option<Rgb> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    Some(Rgb {
        r: u8::from_str_radix(&hex[0..2], 16).ok()?,
        g: u8::from_str_radix(&hex[2..4], 16).ok()?,
        b: u8::from_str_radix(&hex[4..6], 16).ok()?,
    })
}

pub fn is_brass(color: Rgb) -> bool {
    color
        == Rgb {
            r: 0xC8,
            g: 0x9B,
            b: 0x3C,
        }
}

pub fn contrast_ratio(fg: Rgb, bg: Rgb) -> f64 {
    let lighter = luminance(fg).max(luminance(bg));
    let darker = luminance(fg).min(luminance(bg));
    (lighter + 0.05) / (darker + 0.05)
}

pub fn ratio_tenths(fg: Rgb, bg: Rgb) -> u64 {
    let scaled = contrast_ratio(fg, bg) * 100.0;
    (scaled + 0.5).floor() as u64 / 10
}

/// Text on white must be at least 4.5 : 1. Brass on white is always rejected.
pub fn check_text_on_white(value: &str) -> Result<u64, ContrastError> {
    let color = parse_hex(value).ok_or(ContrastError::NotAColor)?;
    if is_brass(color) {
        return Err(ContrastError::BrassAsText);
    }
    let tenths = ratio_tenths(
        color,
        Rgb {
            r: 255,
            g: 255,
            b: 255,
        },
    );
    if tenths < 45 {
        return Err(ContrastError::TooLow { tenths });
    }
    Ok(tenths)
}

fn luminance(color: Rgb) -> f64 {
    fn channel(value: u8) -> f64 {
        let s = f64::from(value) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_pairs_match_the_design_vector() {
        let vector: serde_json::Value =
            serde_json::from_str(include_str!("../../../protocol/vectors/design-1.7.json"))
                .unwrap();
        let contrast = &vector["contrast"];
        assert_close(&contrast["muted_on_white"]);
        assert_close(&contrast["ink_on_white"]);
        assert_close(&contrast["brass_on_white"]);
        assert_close(&contrast["ink_on_brass"]);
        assert!(check_text_on_white("#666666").is_ok());
        assert!(matches!(
            check_text_on_white("#C89B3C"),
            Err(ContrastError::BrassAsText)
        ));
        assert!(check_text_on_white("#141413").is_ok());
        assert!(matches!(
            check_text_on_white("#EFEFEF"),
            Err(ContrastError::TooLow { .. })
        ));
    }

    fn assert_close(pair: &serde_json::Value) {
        let fg = parse_hex(pair["fg"].as_str().unwrap()).unwrap();
        let bg = parse_hex(pair["bg"].as_str().unwrap()).unwrap();
        let expected = pair["ratio"].as_f64().unwrap();
        let got = contrast_ratio(fg, bg);
        assert!((got - expected).abs() < 0.05, "{got} vs {expected}");
    }
}
