//! One-click optimization: turn health-check issues the user has
//! explicitly selected into a cleanup plan, and describe the
//! outcome of executing it. Pure logic — execution lives in
//! `service_optimize`, behind the same backup/journal invariants
//! as every other write.
//!
//! Mapping (deliberately conservative):
//! - broken / duplicate autostart → delete that Run/RunOnce value
//!   (duplicates keep the first entry; only the flagged copy goes)
//! - broken App Path → delete that App Paths subkey
//! - broken uninstaller → delete that Uninstall registration subkey
//! - missing install folder → clear only the InstallLocation value;
//!   the registration itself stays unless its broken-uninstaller
//!   issue was selected separately (then the key deletion subsumes
//!   the clear, and the plan says so by dropping the redundant item)
use super::health::{HealthIssue, IssueKind};
use super::model::RegPath;

/// One concrete registry mutation a cleanup item will perform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixAction {
    DeleteValue { path: String, name: String },
    DeleteKey { path: String },
    ClearValue { path: String, name: String },
}

impl FixAction {
    /// Stable tag for JSON output and tests.
    pub fn tag(&self) -> &'static str {
        match self {
            Self::DeleteValue { .. } => "delete_value",
            Self::DeleteKey { .. } => "delete_key",
            Self::ClearValue { .. } => "clear_value",
        }
    }

    /// i18n key describing the action in the UI. Core emits keys,
    /// never user-visible sentences (architecture rule 2).
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::DeleteValue { .. } => "optimize_fix_delete_value",
            Self::DeleteKey { .. } => "optimize_fix_delete_key",
            Self::ClearValue { .. } => "optimize_fix_clear_install_location",
        }
    }

    /// The key the action touches (the value's key, or the key
    /// itself for a key deletion) — used for backup and the
    /// dangerous-path guard.
    pub fn key_path(&self) -> &str {
        match self {
            Self::DeleteValue { path, .. }
            | Self::DeleteKey { path }
            | Self::ClearValue { path, .. } => path,
        }
    }

    pub fn is_dangerous(&self) -> bool {
        RegPath(self.key_path().to_string()).is_dangerous()
    }

    /// Human-readable target for confirmation lists and reports.
    /// Identifiers only (paths/names), no prose.
    pub fn target_label(&self) -> String {
        match self {
            Self::DeleteValue { path, name } | Self::ClearValue { path, name } => {
                let shown = if name.is_empty() { "(Default)" } else { name };
                format!("{path} \\ {shown}")
            }
            Self::DeleteKey { path } => path.clone(),
        }
    }
}

/// The cleanup action for one health issue.
pub fn fix_for_issue(issue: &HealthIssue) -> FixAction {
    match issue.kind {
        IssueKind::BrokenAutostart | IssueKind::DuplicateAutostart => FixAction::DeleteValue {
            path: issue.key_path.clone(),
            // Raw value name from the scan; title is display-only.
            name: issue.value_name.clone().unwrap_or_default(),
        },
        IssueKind::BrokenAppPath | IssueKind::BrokenUninstaller => FixAction::DeleteKey {
            path: issue.key_path.clone(),
        },
        IssueKind::MissingInstallLocation => FixAction::ClearValue {
            path: issue.key_path.clone(),
            name: issue
                .value_name
                .clone()
                .unwrap_or_else(|| "InstallLocation".into()),
        },
    }
}

/// One planned cleanup: which issue it came from + what it does.
#[derive(Clone, Debug)]
pub struct OptimizeItem {
    pub kind: IssueKind,
    pub title: String,
    pub evidence: String,
    pub action: FixAction,
}

/// Build a plan from the issues the user selected. Identical
/// actions are deduplicated (an entry can be both broken and a
/// duplicate), and a value-clear inside a key that is being
/// deleted anyway is dropped as redundant.
pub fn plan_from_issues<'a>(
    issues: impl IntoIterator<Item = &'a HealthIssue>,
) -> Vec<OptimizeItem> {
    let mut items: Vec<OptimizeItem> = Vec::new();
    for issue in issues {
        let action = fix_for_issue(issue);
        if items.iter().any(|i| i.action == action) {
            continue;
        }
        items.push(OptimizeItem {
            kind: issue.kind,
            title: issue.title.clone(),
            evidence: issue.evidence.clone(),
            action,
        });
    }
    let deleted_keys: Vec<String> = items
        .iter()
        .filter_map(|i| match &i.action {
            FixAction::DeleteKey { path } => Some(path.to_lowercase()),
            _ => None,
        })
        .collect();
    items.retain(|i| match &i.action {
        FixAction::ClearValue { path, .. } | FixAction::DeleteValue { path, .. } => {
            !deleted_keys.contains(&path.to_lowercase())
        }
        FixAction::DeleteKey { .. } => true,
    });
    items
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutcomeStatus {
    Done,
    Failed,
    /// Target already gone (or otherwise nothing to do).
    Skipped,
}

impl OutcomeStatus {
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::Done => "optimize_done",
            Self::Failed => "optimize_failed",
            Self::Skipped => "optimize_skipped",
        }
    }
}

#[derive(Clone, Debug)]
pub struct OptimizeOutcome {
    pub item: OptimizeItem,
    pub status: OutcomeStatus,
    /// i18n error key / backend error for Failed and Skipped.
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct OptimizeReport {
    pub outcomes: Vec<OptimizeOutcome>,
    /// .reg backup files written before anything was deleted.
    pub backups: Vec<String>,
}

impl OptimizeReport {
    pub fn count(&self, status: OutcomeStatus) -> usize {
        self.outcomes.iter().filter(|o| o.status == status).count()
    }
}
