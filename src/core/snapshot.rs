//! Subtree snapshots and diffs: capture a key tree to a versioned
//! JSON document, later capture again and list exactly what was
//! added, removed or changed — old value → new value.
//!
//! Capture is bounded (keys, depth, values per key) with the same
//! frontier invariant as the timeline scan: `captured + stack`
//! never exceeds the key cap, and any truncation is recorded in
//! the snapshot itself so a partial capture is never presented
//! as complete. Diffing is a pure function over two snapshots.
use super::backend::RegistryBackend;
use super::journal::now_string;
use super::model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

pub const SNAPSHOT_FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug)]
pub struct SnapshotOptions {
    pub max_keys: usize,
    pub max_depth: usize,
    pub max_values_per_key: usize,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        Self {
            max_keys: 5000,
            max_depth: 32,
            max_values_per_key: 1000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapshotKey {
    pub path: String,
    pub values: Vec<RegValue>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub format_version: u32,
    /// Local timestamp string (journal format).
    pub created_at: String,
    pub root: String,
    /// True when a bound cut the capture short.
    pub truncated: bool,
    pub keys: Vec<SnapshotKey>,
}

impl Snapshot {
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("err_snapshot_write: {e}"))
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let snap: Snapshot =
            serde_json::from_str(text).map_err(|e| format!("err_snapshot_read: {e}"))?;
        if snap.format_version != SNAPSHOT_FORMAT_VERSION {
            return Err("err_snapshot_version".into());
        }
        Ok(snap)
    }
}

/// Capture `root` and its subtree. A missing root yields an empty
/// snapshot (diffing then honestly reports everything as removed);
/// unreadable keys are recorded with no values rather than aborting.
/// Progress reports keys captured so far.
pub fn capture_snapshot(
    backend: &dyn RegistryBackend,
    root: &RegPath,
    options: &SnapshotOptions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize),
) -> Snapshot {
    let mut keys: Vec<SnapshotKey> = Vec::new();
    let mut truncated = false;
    if backend.key_exists(root) {
        // Stack of (path, depth). Frontier invariant:
        // keys.len() + stack.len() <= max_keys at all times, so the
        // walk itself is bounded, not just the retained result.
        let mut stack: Vec<(RegPath, usize)> = vec![(root.clone(), 0)];
        while let Some((path, depth)) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                truncated = true;
                break;
            }
            let mut values = backend.list_values(&path).unwrap_or_default();
            if values.len() > options.max_values_per_key {
                values.truncate(options.max_values_per_key);
                truncated = true;
            }
            values.sort_by_key(|a| a.name.to_lowercase());
            keys.push(SnapshotKey {
                path: path.0.clone(),
                values,
            });
            progress(keys.len());
            if depth >= options.max_depth {
                if backend
                    .list_subkeys(&path)
                    .map(|s| !s.is_empty())
                    .unwrap_or(false)
                {
                    truncated = true;
                }
                continue;
            }
            let Ok(mut subs) = backend.list_subkeys(&path) else {
                continue;
            };
            subs.sort_by_key(|s| s.to_lowercase());
            for sub in subs.into_iter().rev() {
                if keys.len() + stack.len() >= options.max_keys {
                    truncated = true;
                    break;
                }
                stack.push((path.join(&sub), depth + 1));
            }
        }
    }
    keys.sort_by_key(|a| a.path.to_lowercase());
    Snapshot {
        format_version: SNAPSHOT_FORMAT_VERSION,
        created_at: now_string(),
        root: root.0.clone(),
        truncated,
        keys,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Modified,
}

impl ChangeKind {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::Added => "diff_added",
            Self::Removed => "diff_removed",
            Self::Modified => "diff_modified",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ValueChange {
    pub path: String,
    pub name: String,
    pub kind: ChangeKind,
    pub old: Option<ValueData>,
    pub new: Option<ValueData>,
}

/// Diff result. Added/removed keys are listed once at key level;
/// their values are not repeated as value changes. Value changes
/// cover keys present in both snapshots, including type changes
/// (same name, different `ValueData` variant counts as modified).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnapshotDiff {
    pub added_keys: Vec<String>,
    pub removed_keys: Vec<String>,
    pub value_changes: Vec<ValueChange>,
}

impl SnapshotDiff {
    pub fn is_empty(&self) -> bool {
        self.added_keys.is_empty() && self.removed_keys.is_empty() && self.value_changes.is_empty()
    }

    pub fn total(&self) -> usize {
        self.added_keys.len() + self.removed_keys.len() + self.value_changes.len()
    }
}

fn key_map(snap: &Snapshot) -> BTreeMap<String, &SnapshotKey> {
    snap.keys
        .iter()
        .map(|k| (k.path.to_lowercase(), k))
        .collect()
}

pub fn diff_snapshots(old: &Snapshot, new: &Snapshot) -> SnapshotDiff {
    let old_map = key_map(old);
    let new_map = key_map(new);
    let mut diff = SnapshotDiff::default();
    for (lower, key) in &new_map {
        if !old_map.contains_key(lower) {
            diff.added_keys.push(key.path.clone());
        }
    }
    for (lower, key) in &old_map {
        match new_map.get(lower) {
            None => diff.removed_keys.push(key.path.clone()),
            Some(new_key) => {
                let old_values: BTreeMap<String, &RegValue> = key
                    .values
                    .iter()
                    .map(|v| (v.name.to_lowercase(), v))
                    .collect();
                let new_values: BTreeMap<String, &RegValue> = new_key
                    .values
                    .iter()
                    .map(|v| (v.name.to_lowercase(), v))
                    .collect();
                for (name_lower, value) in &new_values {
                    match old_values.get(name_lower) {
                        None => diff.value_changes.push(ValueChange {
                            path: new_key.path.clone(),
                            name: value.name.clone(),
                            kind: ChangeKind::Added,
                            old: None,
                            new: Some(value.data.clone()),
                        }),
                        Some(old_value) if old_value.data != value.data => {
                            diff.value_changes.push(ValueChange {
                                path: new_key.path.clone(),
                                name: value.name.clone(),
                                kind: ChangeKind::Modified,
                                old: Some(old_value.data.clone()),
                                new: Some(value.data.clone()),
                            });
                        }
                        _ => {}
                    }
                }
                for (name_lower, value) in &old_values {
                    if !new_values.contains_key(name_lower) {
                        diff.value_changes.push(ValueChange {
                            path: key.path.clone(),
                            name: value.name.clone(),
                            kind: ChangeKind::Removed,
                            old: Some(value.data.clone()),
                            new: None,
                        });
                    }
                }
            }
        }
    }
    diff.added_keys.sort_by_key(|p| p.to_lowercase());
    diff.removed_keys.sort_by_key(|p| p.to_lowercase());
    diff.value_changes.sort_by(|a, b| {
        a.path
            .to_lowercase()
            .cmp(&b.path.to_lowercase())
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    diff
}

/// Labels for the exported report, supplied by the UI layer from
/// i18n so core stays free of user-visible sentences.
pub struct ReportLabels<'a> {
    pub title: &'a str,
    pub root: &'a str,
    pub before: &'a str,
    pub after: &'a str,
    pub added_keys: &'a str,
    pub removed_keys: &'a str,
    pub value_changes: &'a str,
    pub no_changes: &'a str,
    pub truncated_note: &'a str,
}

fn value_line(data: &Option<ValueData>) -> String {
    match data {
        Some(d) => format!("{} {}", d.type_name(), d.display()),
        None => "—".to_string(),
    }
}

/// Render the diff as a Markdown report.
pub fn render_report(
    old: &Snapshot,
    new: &Snapshot,
    diff: &SnapshotDiff,
    labels: &ReportLabels,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", labels.title));
    out.push_str(&format!("- {}: `{}`\n", labels.root, old.root));
    out.push_str(&format!("- {}: {}\n", labels.before, old.created_at));
    out.push_str(&format!("- {}: {}\n", labels.after, new.created_at));
    if old.truncated || new.truncated {
        out.push_str(&format!("- {}\n", labels.truncated_note));
    }
    out.push('\n');
    if diff.is_empty() {
        out.push_str(labels.no_changes);
        out.push('\n');
        return out;
    }
    if !diff.added_keys.is_empty() {
        out.push_str(&format!(
            "## {} ({})\n\n",
            labels.added_keys,
            diff.added_keys.len()
        ));
        for path in &diff.added_keys {
            out.push_str(&format!("- `{path}`\n"));
        }
        out.push('\n');
    }
    if !diff.removed_keys.is_empty() {
        out.push_str(&format!(
            "## {} ({})\n\n",
            labels.removed_keys,
            diff.removed_keys.len()
        ));
        for path in &diff.removed_keys {
            out.push_str(&format!("- `{path}`\n"));
        }
        out.push('\n');
    }
    if !diff.value_changes.is_empty() {
        out.push_str(&format!(
            "## {} ({})\n\n",
            labels.value_changes,
            diff.value_changes.len()
        ));
        for change in &diff.value_changes {
            let name = if change.name.is_empty() {
                "(Default)"
            } else {
                &change.name
            };
            out.push_str(&format!(
                "- `{}` \\ `{}`: {} → {}\n",
                change.path,
                name,
                value_line(&change.old),
                value_line(&change.new)
            ));
        }
        out.push('\n');
    }
    out
}

/// Filesystem-safe snapshot file name from root leaf + timestamp.
pub fn snapshot_file_name(root: &RegPath, created_at: &str) -> String {
    let leaf: String = root
        .name()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .take(40)
        .collect();
    let stamp: String = created_at.chars().filter(|c| c.is_ascii_digit()).collect();
    format!("snapshot-{leaf}-{stamp}.json")
}
