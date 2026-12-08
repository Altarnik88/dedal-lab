//! Page-weight estimate shared by the admin and the fixture adapter.
//!
//! `kb` is the measured part total. File lengths become KB with
//! [`bytes_to_kb`] (1 KB = 1024 bytes). The time estimate is the owner's
//! shorthand `kb × 8 / 1.6 Mbit/s` turned into seconds by dividing by 1000,
//! which is `kb × 1000 bytes × 8 / 10^6 bits` on a 1.6 Mbit/s link.
//! 649 KB is 3.245 s, shown as 3.2 s. A 1024-byte KB on the same link would
//! be 3.323 s; the vector locks the 3.2 s figure.

pub const BYTES_PER_KB: u64 = 1024;
pub const BITS_PER_MBIT: u64 = 1_000_000;
pub const SLOW_4G_MBIT: f64 = 1.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeedParts {
    pub scripts_kb: u64,
    pub fonts_kb: u64,
    pub images_kb: u64,
    pub css_kb: u64,
    pub document_kb: u64,
    pub data_kb: u64,
}

impl SpeedParts {
    pub fn total_kb(self) -> u64 {
        self.scripts_kb
            + self.fonts_kb
            + self.images_kb
            + self.css_kb
            + self.document_kb
            + self.data_kb
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeedBudget {
    pub page_kb: u64,
    pub font_kb: u64,
    pub css_kb: u64,
    pub lcp_ms: u64,
    /// At or under this weight the page is "good".
    /// 350 KB is about 1.8 s on the 1.6 Mbit/s link, inside a 2 s comfortable load.
    pub good_kb: u64,
    /// At or under this weight, and over `good_kb`, the page is "heavy".
    /// 700 KB is 3.5 s on the same link. The approved gauge keeps 649 KB in this band.
    /// Above it the page is "over". The 500 KB `page_kb` line stays the publish budget.
    pub heavy_kb: u64,
}

impl SpeedBudget {
    pub const DEFAULT: Self = Self {
        page_kb: 500,
        font_kb: 200,
        css_kb: 60,
        lcp_ms: 2500,
        good_kb: 350,
        heavy_kb: 700,
    };
}

pub fn speed_zone(total_kb: u64, budget: SpeedBudget) -> &'static str {
    if total_kb <= budget.good_kb {
        "good"
    } else if total_kb <= budget.heavy_kb {
        "heavy"
    } else {
        "over"
    }
}

pub fn bytes_to_kb(bytes: u64) -> u64 {
    bytes / BYTES_PER_KB
}

/// Tenths of a second, rounded half up. 649 KB → 32 → 3.2 s.
pub fn estimate_tenths(total_kb: u64) -> u64 {
    total_kb.saturating_add(10) / 20
}

pub fn estimate_seconds(total_kb: u64) -> f64 {
    f64::from(u32::try_from(estimate_tenths(total_kb)).unwrap_or(u32::MAX)) / 10.0
}

pub fn over_kb(total_kb: u64, budget_kb: u64) -> u64 {
    total_kb.saturating_sub(budget_kb)
}

pub fn lighten_hint(parts: SpeedParts) -> String {
    let images = parts.images_kb;
    let fonts = parts.fonts_kb;
    let css = parts.css_kb;
    let heaviest = images.max(fonts).max(css);
    let (label, amount) = if images + 20 >= heaviest {
        ("images", images)
    } else if fonts >= css {
        ("fonts", fonts)
    } else {
        ("CSS", css)
    };
    format!("The quickest win is to reduce {label} ({amount} KB).")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_card_is_649_kb_3_2_s_and_149_over() {
        let vector: serde_json::Value =
            serde_json::from_str(include_str!("../../../protocol/vectors/speed-1.7.json"))
                .expect("speed vector");
        let card = &vector["demo_card"];
        let parts = SpeedParts {
            scripts_kb: card["scripts_kb"].as_u64().unwrap(),
            fonts_kb: card["fonts_kb"].as_u64().unwrap(),
            images_kb: card["images_kb"].as_u64().unwrap(),
            css_kb: card["css_kb"].as_u64().unwrap(),
            document_kb: card["document_kb"].as_u64().unwrap(),
            data_kb: card["data_kb"].as_u64().unwrap(),
        };
        assert_eq!(parts.scripts_kb, 190);
        assert_eq!(parts.fonts_kb, 188);
        assert_eq!(parts.images_kb, 172);
        assert_eq!(parts.css_kb, 57);
        assert_eq!(parts.document_kb, 28);
        assert_eq!(parts.data_kb, 13);
        // Rounded parts sum to 648. The measured total on 21.11.2026 is 649 KB.
        assert_eq!(parts.total_kb(), 648);
        assert_eq!(card["total_kb"].as_u64().unwrap(), 649);
        assert_eq!(estimate_tenths(649), 32);
        assert!((SLOW_4G_MBIT - vector["link_mbit_s"].as_f64().unwrap()).abs() < 0.001);
        assert!((estimate_seconds(649) - 3.2).abs() < 0.05);
        assert_eq!(over_kb(649, SpeedBudget::DEFAULT.page_kb), 149);
        assert_eq!(speed_zone(300, SpeedBudget::DEFAULT), "good");
        assert_eq!(speed_zone(350, SpeedBudget::DEFAULT), "good");
        assert_eq!(speed_zone(360, SpeedBudget::DEFAULT), "heavy");
        assert_eq!(speed_zone(450, SpeedBudget::DEFAULT), "heavy");
        assert_eq!(speed_zone(649, SpeedBudget::DEFAULT), "heavy");
        assert_eq!(speed_zone(700, SpeedBudget::DEFAULT), "heavy");
        assert_eq!(speed_zone(767, SpeedBudget::DEFAULT), "over");
        assert_eq!(SpeedBudget::DEFAULT.good_kb, 350);
        assert_eq!(SpeedBudget::DEFAULT.heavy_kb, 700);
        assert_eq!(BYTES_PER_KB, vector["bytes_per_kb"].as_u64().unwrap());
        assert_eq!(BITS_PER_MBIT, vector["bits_per_mbit"].as_u64().unwrap());
        assert_eq!(bytes_to_kb(2048), 2);
    }
}
