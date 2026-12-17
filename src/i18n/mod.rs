//! Translation tables. Add a language: drop `lang/<code>.json` and add
//! one line to LANGUAGES. UI code must never hard-code user-facing text.
use std::collections::HashMap;

pub const LANGUAGES: &[(&str, &str, &str)] = &[
    ("zh-CN", "简体中文", include_str!("../../lang/zh-CN.json")),
    ("en-US", "English", include_str!("../../lang/en-US.json")),
];

pub struct I18n {
    pub code: String,
    table: HashMap<String, String>,
    fallback: HashMap<String, String>,
}

impl I18n {
    pub fn system_default() -> Self {
        Self::load(detect_system_language())
    }

    pub fn load(code: &str) -> Self {
        let parse =
            |s: &str| serde_json::from_str::<HashMap<String, String>>(s).unwrap_or_default();
        let known = LANGUAGES.iter().any(|(c, _, _)| *c == code);
        let code = if known { code } else { "en-US" };
        let table = LANGUAGES
            .iter()
            .find(|(c, _, _)| *c == code)
            .map(|(_, _, s)| parse(s))
            .unwrap_or_default();
        let fallback = parse(LANGUAGES[1].2);
        Self {
            code: code.into(),
            table,
            fallback,
        }
    }

    pub fn t(&self, key: &str) -> String {
        self.table
            .get(key)
            .or_else(|| self.fallback.get(key))
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }

    /// Translate an error produced by core: either a bare i18n key
    /// (`err_read_only`) or `key: detail`.
    pub fn error(&self, err: &str) -> String {
        match err.split_once(": ") {
            Some((key, detail)) if key.starts_with("err_") => {
                format!("{}: {detail}", self.t(key))
            }
            _ if err.starts_with("err_") => self.t(err),
            _ => err.to_string(),
        }
    }

    /// All keys defined for a language (used by the completeness test).
    #[allow(dead_code)]
    pub fn keys_of(code: &str) -> Vec<String> {
        LANGUAGES
            .iter()
            .find(|(c, _, _)| *c == code)
            .and_then(|(_, _, s)| serde_json::from_str::<HashMap<String, String>>(s).ok())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }
}

fn detect_system_language() -> &'static str {
    for var in ["LANG", "LC_ALL", "LANGUAGE"] {
        if let Ok(v) = std::env::var(var) {
            let v = v.to_lowercase();
            if v.starts_with("zh") {
                return "zh-CN";
            }
            if !v.is_empty() {
                return "en-US";
            }
        }
    }
    // Windows does not set LANG; default to Chinese for this app's
    // primary audience, switchable in Settings.
    if cfg!(windows) {
        "zh-CN"
    } else {
        "en-US"
    }
}
