//! Core data types: registry paths and values. No I/O, no UI.
use serde::{Deserialize, Serialize};

pub const ROOTS: [&str; 5] = [
    "HKEY_CLASSES_ROOT",
    "HKEY_CURRENT_USER",
    "HKEY_LOCAL_MACHINE",
    "HKEY_USERS",
    "HKEY_CURRENT_CONFIG",
];

/// Short aliases accepted in the address bar and .reg files.
const ROOT_ALIASES: [(&str, &str); 5] = [
    ("HKCR", "HKEY_CLASSES_ROOT"),
    ("HKCU", "HKEY_CURRENT_USER"),
    ("HKLM", "HKEY_LOCAL_MACHINE"),
    ("HKU", "HKEY_USERS"),
    ("HKCC", "HKEY_CURRENT_CONFIG"),
];

/// Leading path segments (upper-cased) that need an extra confirmation
/// before any write. Matching is segment-aware so e.g. `SYSTEMATIC` is safe.
const DANGEROUS_PREFIXES: &[&[&str]] = &[
    &["HKEY_LOCAL_MACHINE", "SYSTEM"],
    &["HKEY_LOCAL_MACHINE", "SAM"],
    &["HKEY_LOCAL_MACHINE", "SECURITY"],
    &["HKEY_LOCAL_MACHINE", "BCD00000000"],
    &["HKEY_LOCAL_MACHINE", "HARDWARE"],
    &[
        "HKEY_LOCAL_MACHINE",
        "SOFTWARE",
        "MICROSOFT",
        "WINDOWS NT",
        "CURRENTVERSION",
        "WINLOGON",
    ],
    &[
        "HKEY_LOCAL_MACHINE",
        "SOFTWARE",
        "MICROSOFT",
        "WINDOWS NT",
        "CURRENTVERSION",
        "IMAGE FILE EXECUTION OPTIONS",
    ],
    &[
        "HKEY_LOCAL_MACHINE",
        "SOFTWARE",
        "MICROSOFT",
        "WINDOWS",
        "CURRENTVERSION",
        "POLICIES",
    ],
    &["HKEY_LOCAL_MACHINE", "SOFTWARE", "POLICIES"],
    &[
        "HKEY_CURRENT_USER",
        "SOFTWARE",
        "MICROSOFT",
        "WINDOWS",
        "CURRENTVERSION",
        "POLICIES",
    ],
    &["HKEY_USERS", ".DEFAULT"],
];

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RegPath(pub String);

impl RegPath {
    pub fn root(name: &str) -> Self {
        Self(name.to_string())
    }

    pub fn join(&self, child: &str) -> Self {
        Self(format!("{}\\{}", self.0, child))
    }

    pub fn parent(&self) -> Option<Self> {
        self.0.rfind('\\').map(|i| Self(self.0[..i].to_string()))
    }

    pub fn name(&self) -> &str {
        self.0.rsplit('\\').next().unwrap_or(&self.0)
    }

    pub fn segments(&self) -> Vec<&str> {
        self.0.split('\\').filter(|s| !s.is_empty()).collect()
    }

    pub fn is_root(&self) -> bool {
        ROOTS.contains(&self.0.as_str())
    }

    pub fn is_dangerous(&self) -> bool {
        let segs: Vec<String> = self.segments().iter().map(|s| s.to_uppercase()).collect();
        DANGEROUS_PREFIXES.iter().any(|danger| {
            segs.len() >= danger.len()
                && segs[..danger.len()]
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    == *danger
        })
    }

    /// Normalize user-typed input: quotes, `Computer\` prefix, forward
    /// slashes, HKCU-style aliases, stray separators, root casing.
    /// Returns None when the root is not a known hive.
    pub fn parse(input: &str) -> Option<Self> {
        let mut s = input.trim().trim_matches('"').trim().replace('/', "\\");
        // Byte-slicing user input must respect char boundaries:
        // "computer\\" is ASCII, so a match implies byte 9 is one.
        if s.get(..9)
            .is_some_and(|p| p.eq_ignore_ascii_case("computer\\"))
        {
            s = s[9..].to_string();
        }
        let mut parts: Vec<String> = s
            .split('\\')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.is_empty() {
            return None;
        }
        let first_upper = parts[0].to_uppercase();
        let root = ROOTS
            .iter()
            .find(|r| **r == first_upper)
            .map(|r| r.to_string())
            .or_else(|| {
                ROOT_ALIASES
                    .iter()
                    .find(|(a, _)| *a == first_upper)
                    .map(|(_, full)| full.to_string())
            })?;
        parts[0] = root;
        Some(Self(parts.join("\\")))
    }
}

impl std::fmt::Display for RegPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ValueData {
    Sz(String),
    ExpandSz(String),
    MultiSz(Vec<String>),
    Dword(u32),
    Qword(u64),
    Binary(Vec<u8>),
    None,
}

impl ValueData {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Sz(_) => "REG_SZ",
            Self::ExpandSz(_) => "REG_EXPAND_SZ",
            Self::MultiSz(_) => "REG_MULTI_SZ",
            Self::Dword(_) => "REG_DWORD",
            Self::Qword(_) => "REG_QWORD",
            Self::Binary(_) => "REG_BINARY",
            Self::None => "REG_NONE",
        }
    }

    /// One-line preview for the value grid and search results.
    pub fn display(&self) -> String {
        match self {
            Self::Sz(s) | Self::ExpandSz(s) => s.clone(),
            Self::MultiSz(v) => v.join(" | "),
            Self::Dword(n) => format!("0x{n:08x} ({n})"),
            Self::Qword(n) => format!("0x{n:016x} ({n})"),
            // Preview only: a multi-megabyte blob must not expand
            // into a multi-megabyte string on every frame. The edit
            // dialog (editable_text) still shows every byte.
            Self::Binary(b) => {
                const PREVIEW_BYTES: usize = 256;
                let mut hex = b
                    .iter()
                    .take(PREVIEW_BYTES)
                    .map(|x| format!("{x:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                if b.len() > PREVIEW_BYTES {
                    hex.push_str(&format!(" … ({} bytes)", b.len()));
                }
                hex
            }
            Self::None => String::new(),
        }
    }

    /// Text shown in the edit dialog; round-trips through `validate::parse_like`.
    pub fn editable_text(&self) -> String {
        match self {
            Self::Sz(s) | Self::ExpandSz(s) => s.clone(),
            Self::MultiSz(v) => v.join("\n"),
            Self::Dword(n) => n.to_string(),
            Self::Qword(n) => n.to_string(),
            Self::Binary(b) => b
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect::<Vec<_>>()
                .join(" "),
            Self::None => String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegValue {
    pub name: String,
    pub data: ValueData,
}

impl RegValue {
    /// The default value has an empty name in the registry.
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            "(Default)"
        } else {
            &self.name
        }
    }
}

/// A key name (single segment) must be non-empty and contain no separator.
pub fn valid_key_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && !n.contains('\\') && !n.contains('\0') && n.chars().count() <= 255
}

/// A value name may be empty (the default value) but must not contain NUL.
pub fn valid_value_name(name: &str) -> bool {
    !name.contains('\0') && name.chars().count() <= 16383
}
