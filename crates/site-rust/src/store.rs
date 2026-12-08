//! Store identity and money formatting for the demo adapter.
//! `FIXTURE_STORE_NAME` and `FIXTURE_CURRENCY` (ISO 4217, default `USD`) configure it.

pub fn name() -> String {
    std::env::var("FIXTURE_STORE_NAME")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "Acme Store".to_owned())
}

pub fn currency() -> String {
    std::env::var("FIXTURE_CURRENCY")
        .ok()
        .map(|value| value.trim().to_ascii_uppercase())
        .filter(|value| value.len() == 3)
        .unwrap_or_else(|| "USD".to_owned())
}

/// Whole-unit amount in the store currency: `$1,250`, `€1,250`, `1 250 ₽`.
pub fn format_money(amount: i64) -> String {
    format_in(&currency(), amount)
}

fn format_in(currency: &str, amount: i64) -> String {
    let negative = amount < 0;
    let digits = amount.unsigned_abs().to_string();
    let separator = if currency == "RUB" { ' ' } else { ',' };
    let mut grouped = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(separator);
        }
        grouped.push(ch);
    }
    let sign = if negative { "-" } else { "" };
    match currency {
        "USD" => format!("{sign}${grouped}"),
        "EUR" => format!("{sign}\u{20ac}{grouped}"),
        "GBP" => format!("{sign}\u{a3}{grouped}"),
        "RUB" => format!("{sign}{grouped}\u{a0}\u{20bd}"),
        other => format!("{sign}{grouped} {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::format_in;

    #[test]
    fn formats_by_currency() {
        assert_eq!(format_in("USD", 1250), "$1,250");
        assert_eq!(format_in("USD", 39), "$39");
        assert_eq!(format_in("EUR", 1_000_000), "\u{20ac}1,000,000");
        assert_eq!(format_in("RUB", 12_500), "12 500\u{a0}\u{20bd}");
        assert_eq!(format_in("CHF", -2500), "-2,500 CHF");
    }
}
