//! Schematic value text → SI number.
//!
//! Schematic and SPICE suffixes disagree: on a schematic `1M` is a megohm, in
//! SPICE it is milli. Values are therefore parsed here with schematic rules and
//! written to the netlist as plain exponent numbers, so SPICE never applies its
//! own suffix rules to schematic text.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantity {
    Resistance,
    Capacitance,
    Inductance,
}

impl Quantity {
    fn unit_names(self) -> &'static [&'static str] {
        match self {
            Quantity::Resistance => &["ohm", "ohms", "Ω", "Ω", "r"],
            Quantity::Capacitance => &["F"],
            Quantity::Inductance => &["H", "h"],
        }
    }
}

fn multiplier(suffix: &str) -> Option<(f64, usize)> {
    let lower = suffix.to_ascii_lowercase();
    if lower.starts_with("meg") {
        return Some((1e6, 3));
    }
    let first = suffix.chars().next()?;
    let factor = match first {
        'f' => 1e-15,
        'p' => 1e-12,
        'n' => 1e-9,
        'u' | 'µ' | 'μ' => 1e-6,
        'm' => 1e-3,
        'k' | 'K' => 1e3,
        'M' => 1e6,
        'G' | 'g' => 1e9,
        'T' => 1e12,
        'R' | 'r' => 1.0,
        _ => return None,
    };
    Some((factor, first.len_utf8()))
}

/// Leading decimal number, with an exponent only when digits follow the `e`
/// (so `1e3` is 1000 but the `e` of a word is left alone).
fn leading_number(text: &str) -> Option<(f64, usize, bool)> {
    let bytes = text.as_bytes();
    let mut end = 0;
    let mut saw_digit = false;
    let mut saw_dot = false;
    while end < bytes.len() {
        match bytes[end] {
            b'0'..=b'9' => saw_digit = true,
            b'.' if !saw_dot => saw_dot = true,
            _ => break,
        }
        end += 1;
    }
    if !saw_digit {
        return None;
    }
    if end < bytes.len() && (bytes[end] == b'e' || bytes[end] == b'E') {
        let mut probe = end + 1;
        if probe < bytes.len() && (bytes[probe] == b'+' || bytes[probe] == b'-') {
            probe += 1;
        }
        let digits_start = probe;
        while probe < bytes.len() && bytes[probe].is_ascii_digit() {
            probe += 1;
        }
        if probe > digits_start {
            end = probe;
        }
    }
    text[..end].parse().ok().map(|value| (value, end, saw_dot))
}

/// Parse a schematic value such as `10k`, `4k7`, `2R2`, `100nF`, `1MEG`,
/// `10uH 20%` or `4.7µF/16V`. Tolerances and ratings after a space or `/`
/// are ignored. Returns the value in ohms, farads or henries.
pub fn parse_value(text: &str, quantity: Quantity) -> Result<f64, String> {
    let token = text
        .split(|c: char| c.is_whitespace() || c == '/' || c == ',' || c == '@')
        .find(|part| !part.is_empty())
        .ok_or_else(|| "value is empty".to_string())?;
    let (number, consumed, had_dot) = leading_number(token)
        .ok_or_else(|| format!("value \"{}\" is not a number", text.trim()))?;
    let mut rest = &token[consumed..];
    let mut value = number;

    // A bare unit (`1F`, `10H`, `100Ω`) is a unit, not a multiplier.
    let is_unit = |suffix: &str| quantity.unit_names().iter().any(|unit| suffix == *unit);
    if !rest.is_empty() && !is_unit(rest) {
        if let Some((factor, width)) = multiplier(rest) {
            rest = &rest[width..];
            // RKM notation: the multiplier is also the decimal point (`4k7`).
            let fraction_len = rest.bytes().take_while(u8::is_ascii_digit).count();
            if fraction_len > 0 {
                if had_dot {
                    return Err(format!("value \"{}\" is not a number", text.trim()));
                }
                let fraction: f64 = format!("0.{}", &rest[..fraction_len])
                    .parse()
                    .map_err(|_| format!("value \"{}\" is not a number", text.trim()))?;
                value += fraction;
                rest = &rest[fraction_len..];
            }
            value *= factor;
        }
    }
    let unit_ok = rest.is_empty()
        || is_unit(rest)
        || rest.eq_ignore_ascii_case("ohm")
        || rest.eq_ignore_ascii_case("ohms");
    if !unit_ok {
        return Err(format!(
            "value \"{}\" has an unrecognised suffix \"{rest}\"",
            text.trim()
        ));
    }
    if !value.is_finite() {
        return Err(format!("value \"{}\" is not finite", text.trim()));
    }
    Ok(value)
}

/// Exponent form, which every SPICE reads identically (`4.7e3`, `1e-7`).
pub fn spice_number(value: f64) -> String {
    format!("{value:e}")
}

