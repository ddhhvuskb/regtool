//! Installed-app inventory and registry-trace correlation.
//!
//! Honesty rule: the registry does not record *who* changed a key.
//! Everything here is evidence with a confidence level — an exact trace
//! match is `Certain`, a name/path/date resemblance is only `Likely` or
//! `Possible`, and the UI must label it as inference, never as fact.
use super::backend::RegistryBackend;
use super::model::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Confidence {
    Unknown,
    Possible,
    Likely,
    Certain,
}

impl Confidence {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::Certain => "confidence_certain",
            Self::Likely => "confidence_likely",
            Self::Possible => "confidence_possible",
            Self::Unknown => "confidence_unknown",
        }
    }
}

/// Why an app was linked to a change; UI translates the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    /// Changed by this tool, recorded in its own journal.
    OwnJournal,
    /// The changed key is one of the app's own trace keys.
    TraceKey,
    /// A value in the changed key points into the install folder.
    InstallPathInData,
    /// Publisher / app name appears as a path segment.
    NameInPath,
    /// Key last-write time is close to the app's install date.
    DateProximity,
    None,
}

impl Evidence {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::OwnJournal => "evidence_journal",
            Self::TraceKey => "evidence_trace",
            Self::InstallPathInData => "evidence_install_path",
            Self::NameInPath => "evidence_name",
            Self::DateProximity => "evidence_date",
            Self::None => "evidence_none",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstalledApp {
    pub display_name: String,
    pub publisher: String,
    pub version: String,
    /// Raw `InstallDate` value (usually YYYYMMDD), may be empty.
    pub install_date: String,
    pub install_location: String,
    pub uninstall_string: String,
    pub quiet_uninstall_string: String,
    /// The Uninstall key this entry was read from.
    pub uninstall_key: String,
    pub system_component: bool,
    /// `EstimatedSize` in KB as registered by the installer; 0 = unknown.
    #[serde(default)]
    pub estimated_size_kb: u64,
    /// Microsoft core / OS component: uninstalling can break Windows.
    pub is_system_core: bool,
}

impl InstalledApp {
    /// Preferred command: quiet variant first, as the vendor intended.
    pub fn command(&self) -> &str {
        if self.quiet_uninstall_string.trim().is_empty() {
            self.uninstall_string.trim()
        } else {
            self.quiet_uninstall_string.trim()
        }
    }

    pub fn install_epoch(&self) -> Option<i64> {
        parse_install_date(&self.install_date)
    }
}

const UNINSTALL_ROOTS: [&str; 3] = [
    "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
];

fn value_text(values: &[RegValue], name: &str) -> String {
    values
        .iter()
        .find(|v| v.name.eq_ignore_ascii_case(name))
        .map(|v| match &v.data {
            ValueData::Sz(s) | ValueData::ExpandSz(s) => s.clone(),
            ValueData::Dword(n) => n.to_string(),
            _ => String::new(),
        })
        .unwrap_or_default()
}

/// Enumerate installed apps from the three Uninstall hives. Unreadable
/// hives are skipped, not fatal; duplicates (same name+publisher+version
/// in both views) collapse to the first sighting.
pub fn list_installed_apps(backend: &dyn RegistryBackend) -> Vec<InstalledApp> {
    let mut out: Vec<InstalledApp> = Vec::new();
    for root in UNINSTALL_ROOTS {
        let root_path = RegPath(root.into());
        let Ok(subs) = backend.list_subkeys(&root_path) else {
            continue;
        };
        for sub in subs {
            let key = root_path.join(&sub);
            let Ok(values) = backend.list_values(&key) else {
                continue;
            };
            let display_name = value_text(&values, "DisplayName");
            if display_name.trim().is_empty() {
                continue;
            }
            let publisher = value_text(&values, "Publisher");
            let version = value_text(&values, "DisplayVersion");
            if out.iter().any(|a: &InstalledApp| {
                a.display_name.eq_ignore_ascii_case(&display_name)
                    && a.publisher.eq_ignore_ascii_case(&publisher)
                    && a.version == version
            }) {
                continue;
            }
            let system_component = values.iter().any(|v| {
                v.name.eq_ignore_ascii_case("SystemComponent")
                    && matches!(v.data, ValueData::Dword(n) if n != 0)
            });
            out.push(InstalledApp {
                is_system_core: is_system_core(&display_name, &publisher, system_component),
                display_name,
                publisher,
                version,
                install_date: value_text(&values, "InstallDate"),
                install_location: value_text(&values, "InstallLocation"),
                uninstall_string: value_text(&values, "UninstallString"),
                quiet_uninstall_string: value_text(&values, "QuietUninstallString"),
                uninstall_key: key.0,
                system_component,
                estimated_size_kb: values
                    .iter()
                    .find(|v| v.name.eq_ignore_ascii_case("EstimatedSize"))
                    .map(|v| match &v.data {
                        ValueData::Dword(n) => *n as u64,
                        ValueData::Qword(n) => *n,
                        _ => 0,
                    })
                    .unwrap_or(0),
            });
        }
    }
    out.sort_by_key(|a| a.display_name.to_lowercase());
    out
}

/// Heuristic, deliberately conservative: Microsoft-published system
/// components and OS-servicing packages are flagged red in the UI.
pub fn is_system_core(name: &str, publisher: &str, system_component: bool) -> bool {
    let n = name.to_lowercase();
    let microsoft = publisher.to_lowercase().contains("microsoft");
    if system_component && microsoft {
        return true;
    }
    microsoft
        && (n.starts_with("microsoft windows")
            || n.starts_with("windows ")
            || n.contains(".net runtime")
            || n.contains(".net framework")
            || n.contains("visual c++")
            || n.contains("update for windows")
            || n.contains("security update"))
}

/// Parse `InstallDate` (YYYYMMDD, sometimes with separators) to epoch secs.
pub fn parse_install_date(raw: &str) -> Option<i64> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let year: i64 = digits.get(0..4)?.parse().ok()?;
    let month: i64 = digits.get(4..6)?.parse().ok()?;
    let day: i64 = digits.get(6..8)?.parse().ok()?;
    if !(1990..=2100).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // days_from_civil (Howard Hinnant), inverse of journal::format_timestamp.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TraceKind {
    UninstallKey,
    VendorKey,
    AutostartValue,
    AppPathsKey,
}

impl TraceKind {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::UninstallKey => "trace_uninstall",
            Self::VendorKey => "trace_vendor",
            Self::AutostartValue => "trace_autostart",
            Self::AppPathsKey => "trace_app_paths",
        }
    }
}

/// One registry footprint of an app. `value_name` set = a single value
/// inside `path` (e.g. a Run entry); None = the whole key subtree.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceItem {
    pub kind: TraceKind,
    pub path: String,
    pub value_name: Option<String>,
}

impl TraceItem {
    pub fn is_dangerous(&self) -> bool {
        RegPath(self.path.clone()).is_dangerous()
    }
    pub fn label(&self) -> String {
        match &self.value_name {
            Some(name) => format!("{} \\ {}", self.path, name),
            None => self.path.clone(),
        }
    }
}

/// Tokens worth matching against path segments: publisher and the first
/// significant words of the display name.
fn name_tokens(app: &InstalledApp) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut push = |raw: &str| {
        for word in raw.split(|c: char| !c.is_alphanumeric()) {
            let w = word.to_lowercase();
            if w.len() >= 3 && !tokens.contains(&w) {
                tokens.push(w);
            }
        }
    };
    push(&app.publisher);
    push(&app.display_name);
    tokens
}

fn exe_name(app: &InstalledApp) -> Option<String> {
    let cmd = app.command().trim().trim_matches('"');
    let first = cmd.split_whitespace().next()?;
    let base = first.rsplit('\\').next()?.trim_matches('"');
    if base.to_lowercase().ends_with(".exe") {
        Some(base.to_string())
    } else {
        None
    }
}

/// Enumerate the app's registry footprints that actually exist.
/// Candidates are probed, never assumed.
pub fn app_traces(backend: &dyn RegistryBackend, app: &InstalledApp) -> Vec<TraceItem> {
    let mut out = Vec::new();
    let mut push_key = |kind: TraceKind, path: String| {
        if backend.key_exists(&RegPath(path.clone()))
            && !out
                .iter()
                .any(|t: &TraceItem| t.path.eq_ignore_ascii_case(&path) && t.value_name.is_none())
        {
            out.push(TraceItem {
                kind,
                path,
                value_name: None,
            });
        }
    };
    push_key(TraceKind::UninstallKey, app.uninstall_key.clone());
    // Vendor software keys, per-machine and per-user.
    // Registry is case-insensitive; probe both casings (memory/demo
    // backend is not), dedupe above keeps one.
    for hive in ["HKEY_LOCAL_MACHINE", "HKEY_CURRENT_USER"] {
        for software in ["SOFTWARE", "Software"] {
            if !app.publisher.trim().is_empty() {
                // Never the bare publisher key: it is shared by every product
                // from that vendor (SOFTWARE\Microsoft above all).
                push_key(
                    TraceKind::VendorKey,
                    format!(
                        "{hive}\\{software}\\{}\\{}",
                        app.publisher.trim(),
                        app.display_name.trim()
                    ),
                );
            }
            push_key(
                TraceKind::VendorKey,
                format!("{hive}\\{software}\\{}", app.display_name.trim()),
            );
        }
    }
    if let Some(exe) = exe_name(app) {
        push_key(
            TraceKind::AppPathsKey,
            format!(
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{exe}"
            ),
        );
    }
    // Autostart values pointing into the install folder / at the exe.
    let location = app
        .install_location
        .trim()
        .trim_end_matches('\\')
        .to_lowercase();
    let exe = exe_name(app).map(|e| e.to_lowercase());
    for hive in ["HKEY_LOCAL_MACHINE", "HKEY_CURRENT_USER"] {
        for run in ["Run", "RunOnce"] {
            let path = format!("{hive}\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\{run}");
            let Ok(values) = backend.list_values(&RegPath(path.clone())) else {
                continue;
            };
            for v in values {
                let data = v.data.display().to_lowercase();
                let hit = (!location.is_empty() && data.contains(&location))
                    || exe.as_ref().is_some_and(|e| data.contains(e));
                if hit {
                    out.push(TraceItem {
                        kind: TraceKind::AutostartValue,
                        path: path.clone(),
                        value_name: Some(v.name),
                    });
                }
            }
        }
    }
    out
}

/// Precomputed correlation data for one installed app.
///
/// Building a profile probes the registry once (trace keys, autostart
/// values). Correlation itself is then pure string matching, so a
/// timeline scan over thousands of keys never re-probes the registry
/// per key per app — the previous design did exactly that on the UI
/// thread and froze the window solid on real machines.
pub struct AppProfile {
    /// The app's footprints, retained for callers that display them.
    #[allow(dead_code)]
    pub traces: Vec<TraceItem>,
    trace_paths: Vec<String>,
    tokens: HashSet<String>,
    install_location: String,
    install_epoch: Option<i64>,
}

impl AppProfile {
    pub fn build(backend: &dyn RegistryBackend, app: &InstalledApp) -> Self {
        let traces = app_traces(backend, app);
        Self {
            trace_paths: traces.iter().map(|t| t.path.to_lowercase()).collect(),
            traces,
            tokens: name_tokens(app).into_iter().collect(),
            install_location: app
                .install_location
                .trim()
                .trim_end_matches('\\')
                .to_lowercase(),
            install_epoch: app.install_epoch(),
        }
    }

    pub fn has_install_location(&self) -> bool {
        !self.install_location.is_empty()
    }

    /// Correlate one changed key. `value_texts_lower` is the changed
    /// key's string values, lower-cased once by the caller and shared
    /// across every profile. Pure: no registry access.
    pub fn correlate(
        &self,
        changed_path: &str,
        changed_epoch: Option<i64>,
        value_texts_lower: &[String],
    ) -> (Confidence, Evidence) {
        let changed = changed_path.to_lowercase();
        if self
            .trace_paths
            .iter()
            .any(|tp| changed == *tp || changed.starts_with(&format!("{tp}\\")))
        {
            return (Confidence::Certain, Evidence::TraceKey);
        }
        if self.has_install_location()
            && value_texts_lower
                .iter()
                .any(|v| v.contains(&self.install_location))
        {
            return (Confidence::Likely, Evidence::InstallPathInData);
        }
        if changed_path
            .split('\\')
            .any(|seg| self.tokens.contains(&seg.to_lowercase()))
        {
            return (Confidence::Likely, Evidence::NameInPath);
        }
        if let (Some(changed_at), Some(installed)) = (changed_epoch, self.install_epoch) {
            if (changed_at - installed).abs() <= 2 * 86400 {
                return (Confidence::Possible, Evidence::DateProximity);
            }
        }
        (Confidence::Unknown, Evidence::None)
    }
}

/// String values of a key, lower-cased, for install-path correlation.
/// Non-string values cannot contain a path and are skipped — in
/// particular binary blobs are never hex-expanded here.
pub fn string_values_lower(backend: &dyn RegistryBackend, path: &RegPath) -> Vec<String> {
    backend
        .list_values(path)
        .map(|values| {
            values
                .iter()
                .filter_map(|v| match &v.data {
                    ValueData::Sz(s) | ValueData::ExpandSz(s) => Some(s.to_lowercase()),
                    ValueData::MultiSz(parts) => Some(parts.join(" ").to_lowercase()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Correlate one changed key to an app. Returns confidence + evidence;
/// callers must not present `Likely`/`Possible` as established fact.
/// One-off convenience wrapper; bulk callers must build an
/// [`AppProfile`] once and reuse it.
#[allow(dead_code)] // core API exercised by tests; UI uses profiles
pub fn correlate(
    backend: &dyn RegistryBackend,
    app: &InstalledApp,
    changed_path: &str,
    changed_epoch: Option<i64>,
) -> (Confidence, Evidence) {
    let profile = AppProfile::build(backend, app);
    let values = if profile.has_install_location() {
        string_values_lower(backend, &RegPath(changed_path.into()))
    } else {
        Vec::new()
    };
    profile.correlate(changed_path, changed_epoch, &values)
}
