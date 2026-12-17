//! Operation journal + undo stack (回溯). Every change records enough
//! state to apply its exact inverse; undo can step back multiple entries.
use super::model::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Change {
    SetValue {
        path: String,
        name: String,
        before: Option<ValueData>,
        after: ValueData,
    },
    DeleteValue {
        path: String,
        name: String,
        before: ValueData,
    },
    CreateKey {
        path: String,
    },
    DeleteKey {
        path: String,
        /// Full subtree snapshot taken before deletion.
        backup: Vec<(String, Vec<RegValue>)>,
    },
    RenameValue {
        path: String,
        from: String,
        to: String,
    },
    RenameKey {
        from: String,
        to: String,
    },
    /// A whole .reg import applied as one undoable unit.
    Import {
        /// (path, value name, value before import; None = did not exist)
        overwritten: Vec<(String, String, Option<ValueData>)>,
        /// Keys that did not exist before the import.
        created_keys: Vec<String>,
        /// (path, value name, value before) removed by `-` delete markers.
        deleted: Vec<(String, String, Option<ValueData>)>,
        /// Subtrees removed by `[-key]` markers, for restoration.
        deleted_keys: Vec<(String, Vec<RegValue>)>,
    },
    /// Force-uninstall of an app. Undo restores the removed registry
    /// traces and pre-restore values; it cannot reinstall the app
    /// itself — the journal summary says so honestly.
    Uninstall {
        app_name: String,
        /// Whole trace subtrees removed (snapshot before removal).
        removed_keys: Vec<(String, Vec<RegValue>)>,
        /// Single values removed: (path, name, value before).
        removed_values: Vec<(String, String, ValueData)>,
        /// Values overwritten by the restore-to-default step:
        /// (path, name, value before restore; None = did not exist).
        restored_before: Vec<(String, String, Option<ValueData>)>,
    },
    /// One-click optimization cleanup as a single undoable unit.
    Optimize {
        /// Whole subtrees removed (App Paths / Uninstall keys),
        /// snapshot before removal.
        removed_keys: Vec<(String, Vec<RegValue>)>,
        /// Single values removed (autostart entries):
        /// (path, name, value before).
        removed_values: Vec<(String, String, ValueData)>,
        /// Values cleared (InstallLocation):
        /// (path, name, value before clearing).
        cleared_before: Vec<(String, String, ValueData)>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JournalEntry {
    pub time: String,
    pub summary: String,
    pub change: Change,
    pub backup_file: Option<String>,
    pub undone: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Journal {
    pub entries: Vec<JournalEntry>,
}

impl Journal {
    pub fn push(&mut self, summary: String, change: Change, backup_file: Option<String>) {
        self.entries.push(JournalEntry {
            time: now_string(),
            summary,
            change,
            backup_file,
            undone: false,
        });
    }

    pub fn undoable_count(&self) -> usize {
        self.entries.iter().filter(|e| !e.undone).count()
    }

    /// Index of the newest not-yet-undone entry.
    pub fn last_undoable_index(&self) -> Option<usize> {
        self.entries.iter().rposition(|e| !e.undone)
    }
}

/// Local timestamp without a chrono dependency: civil-from-days conversion.
pub fn now_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_timestamp(secs + local_offset_secs())
}

fn local_offset_secs() -> i64 {
    // Best effort: TZ env is rarely set on Windows; UTC display is acceptable
    // for journal ordering, and backup filenames stay unique via a counter.
    0
}

pub fn format_timestamp(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400);
    let (h, m, s) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{d:02} {h:02}:{m:02}:{s:02}")
}
