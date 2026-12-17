//! .reg file export / parse / import preview.
//! Supports the Windows Registry Editor 5.00 format incl. delete markers
//! (`[-key]`, `"name"=-`), hex(0/2/7/b) families and line continuations.
use super::model::*;

#[derive(Clone, Debug, PartialEq)]
pub enum RegEntry {
    SetKey {
        path: String,
        values: Vec<RegValue>,
        /// Value names deleted by `"name"=-` markers.
        delete_values: Vec<String>,
    },
    DeleteKey {
        path: String,
    },
}

impl RegEntry {
    pub fn path(&self) -> &str {
        match self {
            Self::SetKey { path, .. } | Self::DeleteKey { path } => path,
        }
    }
}

/// Human-checkable summary shown before an import is applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportPreview {
    pub keys_to_set: usize,
    pub values_to_set: usize,
    pub values_to_delete: usize,
    pub keys_to_delete: usize,
    pub dangerous_paths: Vec<String>,
    pub unknown_roots: Vec<String>,
}

impl ImportPreview {
    pub fn is_empty(&self) -> bool {
        self.keys_to_set == 0 && self.keys_to_delete == 0
    }
}

pub fn preview(entries: &[RegEntry]) -> ImportPreview {
    let mut p = ImportPreview::default();
    for e in entries {
        match e {
            RegEntry::SetKey {
                values,
                delete_values,
                ..
            } => {
                p.keys_to_set += 1;
                p.values_to_set += values.len();
                p.values_to_delete += delete_values.len();
            }
            RegEntry::DeleteKey { .. } => p.keys_to_delete += 1,
        }
        match RegPath::parse(e.path()) {
            Some(rp) => {
                if rp.is_dangerous() && !p.dangerous_paths.contains(&rp.0) {
                    p.dangerous_paths.push(rp.0);
                }
            }
            None => {
                if !p.unknown_roots.contains(&e.path().to_string()) {
                    p.unknown_roots.push(e.path().to_string());
                }
            }
        }
    }
    p
}

/// Export keys (path, values) to .reg text.
pub fn export_reg(keys: &[(String, Vec<RegValue>)]) -> String {
    let mut out = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
    for (path, values) in keys {
        out += &format!("[{path}]\r\n");
        for v in values {
            let name = if v.name.is_empty() {
                "@".to_string()
            } else {
                format!("\"{}\"", escape(&v.name))
            };
            out += &format!("{name}={}\r\n", format_data(&v.data));
        }
        out += "\r\n";
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn format_data(d: &ValueData) -> String {
    match d {
        ValueData::Sz(s) => format!("\"{}\"", escape(s)),
        ValueData::Dword(n) => format!("dword:{n:08x}"),
        ValueData::Qword(n) => format!("hex(b):{}", hex_bytes(&n.to_le_bytes())),
        ValueData::Binary(b) => format!("hex:{}", hex_bytes(b)),
        ValueData::ExpandSz(s) => format!("hex(2):{}", hex_bytes(&utf16le(s))),
        ValueData::MultiSz(v) => format!("hex(7):{}", hex_bytes(&utf16le(&v.join("\0")))),
        ValueData::None => "hex(0):".into(),
    }
}

fn hex_bytes(b: &[u8]) -> String {
    // Wrap long byte lists with continuation lines like regedit does.
    let parts: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.push(',');
            if i % 25 == 0 {
                out.push_str("\\\r\n  ");
            }
        }
        out.push_str(part);
    }
    out
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(|u| u.to_le_bytes())
        .collect()
}

/// Parse .reg text. Unknown value lines are an error (never silently
/// dropped) so an import preview can be trusted.
pub fn parse_reg(text: &str) -> Result<Vec<RegEntry>, String> {
    // .reg files are often UTF-16LE with BOM; callers decode, but strip a
    // stray BOM character if present.
    let text = text.trim_start_matches('\u{feff}');
    let joined = text.replace("\\\r\n", "").replace("\\\n", "");
    let mut out: Vec<RegEntry> = Vec::new();
    for (lineno, raw) in joined.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with(';')
            || line.starts_with("Windows Registry")
            || line.eq_ignore_ascii_case("REGEDIT4")
        {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = &line[1..line.len() - 1];
            if let Some(path) = inner.strip_prefix('-') {
                out.push(RegEntry::DeleteKey {
                    path: path.trim().to_string(),
                });
            } else {
                out.push(RegEntry::SetKey {
                    path: inner.trim().to_string(),
                    values: Vec::new(),
                    delete_values: Vec::new(),
                });
            }
            continue;
        }
        let Some(RegEntry::SetKey {
            values,
            delete_values,
            ..
        }) = out.last_mut()
        else {
            return Err(format!("line {}: value outside any key", lineno + 1));
        };
        let eq = find_eq(line)
            .ok_or_else(|| format!("line {}: not a value line: {line}", lineno + 1))?;
        let (name_part, data_part) = line.split_at(eq);
        let data_part = data_part[1..].trim();
        let name = if name_part.trim() == "@" {
            String::new()
        } else {
            unquote(name_part.trim())
        };
        if data_part == "-" {
            delete_values.push(name);
        } else {
            let data = parse_data(data_part).map_err(|e| format!("line {}: {e}", lineno + 1))?;
            values.push(RegValue { name, data });
        }
    }
    Ok(out)
}

/// Decode raw .reg file bytes: UTF-16LE (regedit default), UTF-8 BOM, or
/// plain UTF-8 / ANSI-ish text.
pub fn decode_reg_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xff, 0xfe]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn find_eq(line: &str) -> Option<usize> {
    let mut in_q = false;
    let mut esc = false;
    for (i, c) in line.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        match c {
            '\\' if in_q => esc = true,
            '"' => in_q = !in_q,
            '=' if !in_q => return Some(i),
            _ => {}
        }
    }
    None
}

fn unquote(s: &str) -> String {
    let inner = s
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(s);
    // Single pass so `\\` and `\"` are not double-processed.
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(next @ ('\\' | '"')) => out.push(next),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_data(s: &str) -> Result<ValueData, String> {
    if s.starts_with('"') {
        return Ok(ValueData::Sz(unquote(s)));
    }
    if let Some(h) = s.strip_prefix("dword:") {
        return Ok(ValueData::Dword(
            u32::from_str_radix(h.trim(), 16).map_err(|e| e.to_string())?,
        ));
    }
    // Longest prefixes first so hex(b) wins over hex.
    for (prefix, kind) in [
        ("hex(b):", "qword"),
        ("hex(2):", "expand"),
        ("hex(7):", "multi"),
        ("hex(0):", "none"),
        ("hex:", "binary"),
    ] {
        if let Some(h) = s.strip_prefix(prefix) {
            let bytes: Vec<u8> = h
                .split(',')
                .map(|x| x.trim())
                .filter(|x| !x.is_empty())
                .map(|x| u8::from_str_radix(x, 16).map_err(|e| e.to_string()))
                .collect::<Result<_, _>>()?;
            return Ok(match kind {
                "qword" => {
                    let mut b = [0u8; 8];
                    let n = bytes.len().min(8);
                    b[..n].copy_from_slice(&bytes[..n]);
                    ValueData::Qword(u64::from_le_bytes(b))
                }
                "expand" => ValueData::ExpandSz(decode(&bytes)),
                "multi" => ValueData::MultiSz(
                    decode(&bytes)
                        .split('\0')
                        .filter(|x| !x.is_empty())
                        .map(|x| x.into())
                        .collect(),
                ),
                "none" => ValueData::None,
                _ => ValueData::Binary(bytes),
            });
        }
    }
    Err(format!("unsupported .reg data: {s}"))
}

fn decode(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_string()
}
