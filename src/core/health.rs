//! Registry health check: find entries that point at files which no
//! longer exist — broken autostart, App Paths, uninstallers — plus
//! duplicate autostart targets, and score the result 0–100.
//!
//! False positives are the enemy: a health check that cries wolf on
//! `rundll32`, `msiexec /X{GUID}` or an unexpandable `%VAR%` is worse
//! than none. Anything whose target cannot be resolved with
//! confidence is skipped, never reported. File existence and
//! environment lookup are injected so the logic is pure and testable.
use super::apps::list_installed_apps;
use super::backend::RegistryBackend;
use super::model::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Low,
    Medium,
    High,
}

impl Severity {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::High => "severity_high",
            Self::Medium => "severity_medium",
            Self::Low => "severity_low",
        }
    }

    /// Score deduction per issue of this severity.
    fn deduction(&self) -> u32 {
        match self {
            Self::High => 8,
            Self::Medium => 4,
            Self::Low => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    BrokenAutostart,
    BrokenAppPath,
    BrokenUninstaller,
    MissingInstallLocation,
    DuplicateAutostart,
}

impl IssueKind {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::BrokenAutostart => "health_broken_autostart",
            Self::BrokenAppPath => "health_broken_app_path",
            Self::BrokenUninstaller => "health_broken_uninstaller",
            Self::MissingInstallLocation => "health_missing_install_location",
            Self::DuplicateAutostart => "health_duplicate_autostart",
        }
    }
}

#[derive(Clone, Debug)]
pub struct HealthIssue {
    pub kind: IssueKind,
    pub severity: Severity,
    /// Registry key to jump to when the issue is clicked.
    pub key_path: String,
    /// Entry name (autostart value name, app name, …).
    pub title: String,
    /// Evidence: the resolved target that is missing / duplicated.
    pub evidence: String,
    /// Extra context (e.g. where the first duplicate lives).
    pub detail: String,
    /// Raw value name the issue is about, when it is about one
    /// value (autostart entry, InstallLocation). The cleanup
    /// planner needs the raw name — `title` is a display string
    /// ("(Default)" for the default value) and must not be deleted by.
    pub value_name: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct HealthReport {
    pub issues: Vec<HealthIssue>,
    /// Entries actually examined (autostart + app paths + apps).
    pub checked: usize,
    pub score: u32,
    pub cancelled: bool,
    /// Issue list hit the retention cap; more may exist.
    pub truncated: bool,
}

impl HealthReport {
    pub fn count(&self, severity: Severity) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == severity)
            .count()
    }
}

/// Retained-issue cap: a pathological registry must not hand the UI
/// an unbounded list. The score still reflects every issue found.
const MAX_ISSUES: usize = 2000;

const AUTOSTART_ROOTS: [&str; 6] = [
    "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
    "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
    "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
    "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
    "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
    "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
];

const APP_PATHS_ROOTS: [&str; 3] = [
    "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths",
    "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\App Paths",
    "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths",
];

/// System launchers whose arguments, not the binary, carry the
/// payload. Their absence/presence says nothing about app health,
/// and their argument DLLs/GUIDs must never be stat'ed as files.
const SYSTEM_LAUNCHERS: [&str; 14] = [
    "rundll32.exe",
    "rundll64.exe",
    "msiexec.exe",
    "regsvr32.exe",
    "conhost.exe",
    "dllhost.exe",
    "svchost.exe",
    "explorer.exe",
    "wscript.exe",
    "cscript.exe",
    "powershell.exe",
    "pwsh.exe",
    "cmd.exe",
    "control.exe",
];

const EXECUTABLE_EXTS: [&str; 6] = [".exe", ".bat", ".cmd", ".com", ".msi", ".scr"];

/// Expand `%VAR%` references via the injected lookup. Returns None
/// when any variable is unknown — an unresolvable path must be
/// skipped, not guessed at (guessing is how false positives happen).
pub fn expand_env(s: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('%')?;
        let name = &after[..end];
        if name.is_empty() {
            return None;
        }
        out.push_str(&env(name)?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

fn is_absolute_windows_path(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || s.starts_with("\\\\")
}

/// Resolve a command line to the executable file it launches, or
/// None when that cannot be determined confidently (system launcher,
/// relative/PATH lookup, unknown env var, ambiguous unquoted path).
/// Handles quoted paths, trailing arguments and `%VAR%` expansion.
pub fn command_target(command: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let expanded = expand_env(command.trim(), env)?;
    let s = expanded.trim();
    if s.is_empty() {
        return None;
    }
    let target = if let Some(rest) = s.strip_prefix('"') {
        // Quoted: everything up to the closing quote is the path,
        // spaces and all; arguments follow.
        rest.split('"').next()?.trim().to_string()
    } else if is_absolute_windows_path(s) {
        // Unquoted absolute path: arguments may follow, and the path
        // itself may contain spaces. The executable extension is the
        // only reliable boundary; without one we cannot tell where
        // the path ends, so we refuse to guess.
        let lower = s.to_lowercase();
        let mut best: Option<usize> = None;
        for ext in EXECUTABLE_EXTS {
            if let Some(pos) = lower.find(ext) {
                let end = pos + ext.len();
                // Extension must end the token (space, quote or EOL),
                // not be a substring of a longer name like .exe.backup.
                if lower[end..].is_empty() || lower[end..].starts_with([' ', '\t', '"']) {
                    best = Some(best.map_or(end, |b: usize| b.min(end)));
                }
            }
        }
        s[..best?].trim().to_string()
    } else {
        // Bare name or relative path: resolved via PATH / App Paths
        // at launch time. Not stat-able here; skip.
        return None;
    };
    if !is_absolute_windows_path(&target) {
        return None;
    }
    let base = target
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&target)
        .to_lowercase();
    if SYSTEM_LAUNCHERS.contains(&base.as_str()) {
        return None;
    }
    Some(target)
}

/// Resolve a plain directory/file path value (InstallLocation, App
/// Paths default): quotes stripped, env expanded, must be absolute.
pub fn plain_target(value: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let expanded = expand_env(value.trim().trim_matches('"').trim(), env)?;
    let s = expanded.trim().trim_end_matches(['\\', '/']);
    if s.is_empty() || !is_absolute_windows_path(s) {
        return None;
    }
    Some(s.to_string())
}

fn text_of(data: &ValueData) -> Option<&str> {
    match data {
        ValueData::Sz(s) | ValueData::ExpandSz(s) => Some(s),
        _ => None,
    }
}

struct Collector {
    issues: Vec<HealthIssue>,
    deductions: u32,
    truncated: bool,
}

impl Collector {
    fn push(&mut self, issue: HealthIssue) {
        self.deductions += issue.severity.deduction();
        if self.issues.len() < MAX_ISSUES {
            self.issues.push(issue);
        } else {
            self.truncated = true;
        }
    }
}

/// Run the full check. `exists` stats a resolved target path;
/// `env` resolves `%VAR%`. Progress reports entries checked so far.
/// Cancellation is honoured between entries and reported honestly.
pub fn run_health_check(
    backend: &dyn RegistryBackend,
    exists: &dyn Fn(&str) -> bool,
    env: &dyn Fn(&str) -> Option<String>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize),
) -> HealthReport {
    let mut out = Collector {
        issues: Vec::new(),
        deductions: 0,
        truncated: false,
    };
    let mut checked = 0usize;
    let mut cancelled = false;
    // Normalized autostart target -> (key_path, value name) of first.
    let mut autostart_seen: HashMap<String, (String, String)> = HashMap::new();

    'autostart: for root in AUTOSTART_ROOTS {
        let path = RegPath(root.into());
        let Ok(values) = backend.list_values(&path) else {
            continue;
        };
        for value in values {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break 'autostart;
            }
            let Some(command) = text_of(&value.data) else {
                continue;
            };
            checked += 1;
            progress(checked);
            let Some(target) = command_target(command, env) else {
                continue;
            };
            if let Some((first_key, first_name)) = autostart_seen.get(&target.to_lowercase()) {
                out.push(HealthIssue {
                    kind: IssueKind::DuplicateAutostart,
                    severity: Severity::Low,
                    key_path: root.to_string(),
                    title: value.display_name().to_string(),
                    evidence: target.clone(),
                    detail: format!("{first_key} \\ {first_name}"),
                    value_name: Some(value.name.clone()),
                });
            } else {
                autostart_seen.insert(
                    target.to_lowercase(),
                    (root.to_string(), value.display_name().to_string()),
                );
            }
            if !exists(&target) {
                out.push(HealthIssue {
                    kind: IssueKind::BrokenAutostart,
                    severity: Severity::High,
                    key_path: root.to_string(),
                    title: value.display_name().to_string(),
                    evidence: target,
                    detail: command.trim().to_string(),
                    value_name: Some(value.name.clone()),
                });
            }
        }
    }

    if !cancelled {
        'app_paths: for root in APP_PATHS_ROOTS {
            let path = RegPath(root.into());
            let Ok(subs) = backend.list_subkeys(&path) else {
                continue;
            };
            for sub in subs {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break 'app_paths;
                }
                let key = path.join(&sub);
                let Ok(Some(data)) = backend.get_value(&key, "") else {
                    continue;
                };
                let Some(raw) = text_of(&data) else { continue };
                checked += 1;
                progress(checked);
                let Some(target) = plain_target(raw, env) else {
                    continue;
                };
                if !exists(&target) {
                    out.push(HealthIssue {
                        kind: IssueKind::BrokenAppPath,
                        severity: Severity::Medium,
                        key_path: key.0.clone(),
                        title: sub,
                        evidence: target,
                        detail: raw.trim().to_string(),
                        value_name: None,
                    });
                }
            }
        }
    }

    if !cancelled {
        for app in list_installed_apps(backend) {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            // OS components are serviced by Windows itself; flagging
            // their (often virtual) locations would be noise.
            if app.is_system_core {
                continue;
            }
            checked += 1;
            progress(checked);
            if let Some(target) = command_target(&app.uninstall_string, env) {
                if !exists(&target) {
                    out.push(HealthIssue {
                        kind: IssueKind::BrokenUninstaller,
                        severity: Severity::High,
                        key_path: app.uninstall_key.clone(),
                        title: app.display_name.clone(),
                        evidence: target,
                        detail: app.uninstall_string.trim().to_string(),
                        value_name: None,
                    });
                }
            }
            if let Some(location) = plain_target(&app.install_location, env) {
                if !exists(&location) {
                    out.push(HealthIssue {
                        kind: IssueKind::MissingInstallLocation,
                        severity: Severity::Medium,
                        key_path: app.uninstall_key.clone(),
                        title: app.display_name.clone(),
                        evidence: location,
                        detail: app.install_location.trim().to_string(),
                        value_name: Some("InstallLocation".into()),
                    });
                }
            }
        }
    }

    // Worst first, so the list opens on what matters.
    out.issues
        .sort_by(|a, b| b.severity.cmp(&a.severity).then(a.title.cmp(&b.title)));
    HealthReport {
        score: 100u32.saturating_sub(out.deductions),
        issues: out.issues,
        checked,
        cancelled,
        truncated: out.truncated,
    }
}

/// Real environment lookup for the app layer.
pub fn system_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Real existence probe. A path that errors (permission, dead
/// network share) counts as existing: only a definite "not there"
/// may produce an issue.
pub fn system_exists(path: &str) -> bool {
    match std::fs::metadata(path) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}
