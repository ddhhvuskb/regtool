//! Edit-dialog input validation. Errors are i18n keys so the UI can
//! localize them; core never produces user-facing sentences.
use super::model::ValueData;

/// Parse dialog text into the same type as `original`, strictly.
/// DWORD/QWORD accept decimal or 0x-hex and reject out-of-range input
/// instead of silently truncating.
pub fn parse_like(original: &ValueData, text: &str) -> Result<ValueData, &'static str> {
    Ok(match original {
        ValueData::Sz(_) => ValueData::Sz(check_string(text)?),
        ValueData::ExpandSz(_) => ValueData::ExpandSz(check_string(text)?),
        ValueData::MultiSz(_) => ValueData::MultiSz(parse_multi(text)?),
        ValueData::Dword(_) => ValueData::Dword(parse_dword(text)?),
        ValueData::Qword(_) => ValueData::Qword(parse_qword(text)?),
        ValueData::Binary(_) => ValueData::Binary(parse_binary(text)?),
        ValueData::None => ValueData::None,
    })
}

fn check_string(text: &str) -> Result<String, &'static str> {
    if text.contains('\0') {
        Err("err_nul")
    } else {
        Ok(text.to_string())
    }
}

/// One string per line; trailing blank lines are dropped, interior blank
/// lines are kept (they are legal REG_MULTI_SZ entries).
pub fn parse_multi(text: &str) -> Result<Vec<String>, &'static str> {
    if text.contains('\0') {
        return Err("err_nul");
    }
    let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    Ok(lines)
}

fn parse_unsigned(text: &str) -> Result<u64, &'static str> {
    let t = text.trim();
    if t.is_empty() {
        return Err("err_empty_number");
    }
    if t.starts_with('-') || t.starts_with('+') {
        return Err("err_number_range");
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("err_number_format");
        }
        u64::from_str_radix(hex, 16).map_err(|_| "err_number_range")
    } else {
        if !t.chars().all(|c| c.is_ascii_digit()) {
            return Err("err_number_format");
        }
        t.parse::<u64>().map_err(|_| "err_number_range")
    }
}

pub fn parse_dword(text: &str) -> Result<u32, &'static str> {
    let n = parse_unsigned(text)?;
    u32::try_from(n).map_err(|_| "err_dword_range")
}

pub fn parse_qword(text: &str) -> Result<u64, &'static str> {
    parse_unsigned(text)
}

/// Binary input: hex byte pairs separated by spaces or commas, or one
/// continuous hex string. Odd nibble counts are rejected.
pub fn parse_binary(text: &str) -> Result<Vec<u8>, &'static str> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("err_binary_format");
    }
    if !cleaned.len().is_multiple_of(2) {
        return Err("err_binary_odd");
    }
    let mut out = Vec::with_capacity(cleaned.len() / 2);
    let bytes = cleaned.as_bytes();
    for pair in bytes.as_chunks::<2>().0 {
        let s = std::str::from_utf8(pair).map_err(|_| "err_binary_format")?;
        out.push(u8::from_str_radix(s, 16).map_err(|_| "err_binary_format")?);
    }
    Ok(out)
}
