//! State for the health-check and snapshot windows. Both run their
//! registry work on background threads with their own backend
//! instance (same pattern as search/trace): the UI only polls.
use super::App;
use crate::core::backend::new_backend;
use crate::core::health::{run_health_check, system_env, system_exists, HealthReport};
use crate::core::model::RegPath;
use crate::core::optimize::{plan_from_issues, OptimizeReport, OutcomeStatus};
use crate::core::snapshot::{
    capture_snapshot, diff_snapshots, render_report, snapshot_file_name, ChangeKind, ReportLabels,
    Snapshot, SnapshotDiff, SnapshotOptions,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

// ---------- health check ----------

enum HealthMsg {
    Progress(usize),
    Done(HealthReport),
}

#[derive(Default)]
pub struct HealthState {
    pub report: Option<HealthReport>,
    pub scanning: bool,
    pub progress: usize,
    /// Per-issue cleanup selection, aligned with report.issues.
    /// Always starts all-unchecked: nothing is deleted by default.
    pub selected: Vec<bool>,
    /// Confirmation dialog for the selected cleanup is showing.
    pub confirm_optimize: bool,
    /// Outcome of the last cleanup, kept across the auto re-scan
    /// so the user sees what happened next to the fresh score.
    pub last_optimize: Option<OptimizeReport>,
    cancel: Arc<AtomicBool>,
    receiver: Option<Receiver<HealthMsg>>,
}

// ---------- snapshots ----------

/// One flattened diff row for the virtualized list.
#[derive(Clone, Debug)]
pub enum DiffRow {
    AddedKey(String),
    RemovedKey(String),
    Value {
        path: String,
        name: String,
        kind: ChangeKind,
        old: String,
        new: String,
    },
}

impl DiffRow {
    pub fn path(&self) -> &str {
        match self {
            Self::AddedKey(p) | Self::RemovedKey(p) => p,
            Self::Value { path, .. } => path,
        }
    }
}

enum SnapshotMsg {
    Progress(usize),
    /// Snapshot written to disk.
    Saved {
        file: PathBuf,
        keys: usize,
        truncated: bool,
    },
    /// Old snapshot loaded, current state captured, diff computed.
    Compared {
        old: Snapshot,
        new: Snapshot,
        diff: SnapshotDiff,
    },
    Failed(String),
}

#[derive(Default)]
pub struct SnapshotState {
    /// Saved snapshot files, newest first.
    pub files: Vec<PathBuf>,
    pub selected: Option<usize>,
    pub busy: bool,
    pub progress: usize,
    pub rows: Vec<DiffRow>,
    pub diff: Option<SnapshotDiff>,
    pub compared_old: Option<Snapshot>,
    pub compared_new: Option<Snapshot>,
    cancel: Arc<AtomicBool>,
    receiver: Option<Receiver<SnapshotMsg>>,
}

/// Documents\RegTool\snapshots (temp dir fallback off-Windows).
pub fn snapshot_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join("Documents"))
        .unwrap_or_else(std::env::temp_dir);
    base.join("RegTool").join("snapshots")
}

impl App {
    // ----- health -----

    pub fn open_health(&mut self) {
        self.show_health = true;
        if self.health.report.is_none() && !self.health.scanning {
            self.start_health();
        }
    }

    pub fn start_health(&mut self) {
        self.cancel_health();
        let wow64 = self.svc.backend.wow64_32();
        let cancel = Arc::new(AtomicBool::new(false));
        self.health.cancel = cancel.clone();
        let (tx, rx) = channel::<HealthMsg>();
        self.health.receiver = Some(rx);
        self.health.scanning = true;
        self.health.progress = 0;
        std::thread::spawn(move || {
            let backend = new_backend(wow64);
            let tx_progress = tx.clone();
            let report = run_health_check(
                &backend,
                &system_exists,
                &system_env,
                &cancel,
                &mut |checked| {
                    let _ = tx_progress.send(HealthMsg::Progress(checked));
                },
            );
            let _ = tx.send(HealthMsg::Done(report));
        });
    }

    pub fn cancel_health(&mut self) {
        self.health.cancel.store(true, Ordering::Relaxed);
        self.health.receiver = None;
        self.health.scanning = false;
    }

    pub fn selected_issue_count(&self) -> usize {
        self.health.selected.iter().filter(|s| **s).count()
    }

    /// Ask to clean up the selected issues. Read-only mode blocks
    /// here with a clear message; otherwise the confirmation
    /// dialog (listing every deletion) is the gate.
    pub fn request_optimize(&mut self) {
        if self.selected_issue_count() == 0 || self.health.scanning {
            return;
        }
        if !self.svc.edit_mode {
            self.set_error("err_optimize_readonly");
            return;
        }
        self.health.confirm_optimize = true;
    }

    /// Execute the confirmed cleanup through the service
    /// (backup + journal + undo), report the outcome, then
    /// re-run the health check so the score refreshes.
    pub fn execute_optimize(&mut self) {
        self.health.confirm_optimize = false;
        let Some(report) = &self.health.report else {
            return;
        };
        let plan = plan_from_issues(
            report
                .issues
                .iter()
                .zip(self.health.selected.iter())
                .filter(|(_, selected)| **selected)
                .map(|(issue, _)| issue),
        );
        if plan.is_empty() {
            return;
        }
        match self.svc.optimize(plan, true) {
            Ok(outcome) => {
                let msg = format!(
                    "{} {} · {} {} · {} {}",
                    self.i18n.t("optimize_done"),
                    outcome.count(OutcomeStatus::Done),
                    self.i18n.t("optimize_failed"),
                    outcome.count(OutcomeStatus::Failed),
                    self.i18n.t("optimize_skipped"),
                    outcome.count(OutcomeStatus::Skipped),
                );
                if outcome.count(OutcomeStatus::Failed) > 0 {
                    self.status = msg;
                    self.status_is_error = true;
                } else {
                    self.set_status(msg);
                }
                self.health.last_optimize = Some(outcome);
                self.invalidate_cache();
                self.start_health();
            }
            Err(e) => self.set_error(&e),
        }
    }

    /// Returns true while scanning so the UI keeps repainting.
    pub fn poll_health(&mut self) -> bool {
        let Some(rx) = &self.health.receiver else {
            return false;
        };
        loop {
            match rx.try_recv() {
                Ok(HealthMsg::Progress(n)) => self.health.progress = n,
                Ok(HealthMsg::Done(report)) => {
                    self.health.selected = vec![false; report.issues.len()];
                    self.health.confirm_optimize = false;
                    self.health.report = Some(report);
                    self.health.scanning = false;
                    self.health.receiver = None;
                    return false;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.health.scanning,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.health.scanning = false;
                    self.health.receiver = None;
                    return false;
                }
            }
        }
    }

    // ----- snapshots -----

    pub fn open_snapshot(&mut self) {
        self.show_snapshot = true;
        self.refresh_snapshot_files();
    }

    pub fn refresh_snapshot_files(&mut self) {
        let dir = snapshot_dir();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| {
                        p.extension().is_some_and(|x| x == "json")
                            && p.file_name()
                                .is_some_and(|n| n.to_string_lossy().starts_with("snapshot-"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Newest first; file names carry the timestamp.
        files.sort_by(|a, b| b.cmp(a));
        files.truncate(200);
        self.snapshot.files = files;
        if self
            .snapshot
            .selected
            .is_some_and(|i| i >= self.snapshot.files.len())
        {
            self.snapshot.selected = None;
        }
    }

    /// Capture the current subtree on a background thread and save
    /// it as JSON under Documents\RegTool\snapshots.
    pub fn take_snapshot(&mut self) {
        if self.snapshot.busy {
            return;
        }
        let root = self.current.clone();
        let wow64 = self.svc.backend.wow64_32();
        let cancel = Arc::new(AtomicBool::new(false));
        self.snapshot.cancel = cancel.clone();
        let (tx, rx) = channel::<SnapshotMsg>();
        self.snapshot.receiver = Some(rx);
        self.snapshot.busy = true;
        self.snapshot.progress = 0;
        std::thread::spawn(move || {
            let backend = new_backend(wow64);
            let tx_progress = tx.clone();
            let snap = capture_snapshot(
                &backend,
                &root,
                &SnapshotOptions::default(),
                &cancel,
                &mut |n| {
                    let _ = tx_progress.send(SnapshotMsg::Progress(n));
                },
            );
            let dir = snapshot_dir();
            let file = dir.join(snapshot_file_name(&root, &snap.created_at));
            let result = snap
                .to_json()
                .and_then(|json| {
                    std::fs::create_dir_all(&dir)
                        .and_then(|_| std::fs::write(&file, json))
                        .map_err(|e| format!("err_snapshot_write: {e}"))
                })
                .map(|_| SnapshotMsg::Saved {
                    file,
                    keys: snap.keys.len(),
                    truncated: snap.truncated,
                })
                .unwrap_or_else(SnapshotMsg::Failed);
            let _ = tx.send(result);
        });
    }

    /// Load the selected snapshot, capture its root as it is now,
    /// and diff — all on a background thread.
    pub fn compare_snapshot(&mut self) {
        if self.snapshot.busy {
            return;
        }
        let Some(file) = self
            .snapshot
            .selected
            .and_then(|i| self.snapshot.files.get(i).cloned())
        else {
            return;
        };
        let wow64 = self.svc.backend.wow64_32();
        let cancel = Arc::new(AtomicBool::new(false));
        self.snapshot.cancel = cancel.clone();
        let (tx, rx) = channel::<SnapshotMsg>();
        self.snapshot.receiver = Some(rx);
        self.snapshot.busy = true;
        self.snapshot.progress = 0;
        std::thread::spawn(move || {
            let result = (|| -> Result<SnapshotMsg, String> {
                let text = std::fs::read_to_string(&file)
                    .map_err(|e| format!("err_snapshot_read: {e}"))?;
                let old = Snapshot::from_json(&text)?;
                let root = RegPath::parse(&old.root).ok_or("err_snapshot_read")?;
                let backend = new_backend(wow64);
                let tx_progress = tx.clone();
                let new = capture_snapshot(
                    &backend,
                    &root,
                    &SnapshotOptions::default(),
                    &cancel,
                    &mut |n| {
                        let _ = tx_progress.send(SnapshotMsg::Progress(n));
                    },
                );
                let diff = diff_snapshots(&old, &new);
                Ok(SnapshotMsg::Compared { old, new, diff })
            })()
            .unwrap_or_else(SnapshotMsg::Failed);
            let _ = tx.send(result);
        });
    }

    pub fn cancel_snapshot(&mut self) {
        self.snapshot.cancel.store(true, Ordering::Relaxed);
        self.snapshot.receiver = None;
        self.snapshot.busy = false;
    }

    /// Returns true while busy so the UI keeps repainting.
    pub fn poll_snapshot(&mut self) -> bool {
        let Some(rx) = &self.snapshot.receiver else {
            return false;
        };
        loop {
            match rx.try_recv() {
                Ok(SnapshotMsg::Progress(n)) => self.snapshot.progress = n,
                Ok(SnapshotMsg::Saved {
                    file,
                    keys,
                    truncated,
                }) => {
                    self.snapshot.busy = false;
                    self.snapshot.receiver = None;
                    self.refresh_snapshot_files();
                    self.snapshot.selected = self.snapshot.files.iter().position(|f| f == &file);
                    let mut msg = format!(
                        "{} {} {} · {}",
                        self.i18n.t("snapshot_saved"),
                        keys,
                        self.i18n.t("snapshot_keys"),
                        file.display()
                    );
                    if truncated {
                        msg.push_str(" · ");
                        msg.push_str(&self.i18n.t("snapshot_truncated"));
                    }
                    self.set_status(msg);
                    return false;
                }
                Ok(SnapshotMsg::Compared { old, new, diff }) => {
                    self.snapshot.rows = flatten_diff(&diff);
                    self.snapshot.diff = Some(diff);
                    self.snapshot.compared_old = Some(old);
                    self.snapshot.compared_new = Some(new);
                    self.snapshot.busy = false;
                    self.snapshot.receiver = None;
                    return false;
                }
                Ok(SnapshotMsg::Failed(e)) => {
                    self.snapshot.busy = false;
                    self.snapshot.receiver = None;
                    self.set_error(&e);
                    return false;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.snapshot.busy,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.snapshot.busy = false;
                    self.snapshot.receiver = None;
                    return false;
                }
            }
        }
    }

    /// Export the current diff as a Markdown report next to the
    /// snapshots. No-op until a comparison has run.
    pub fn export_diff_report(&mut self) {
        let (Some(old), Some(new), Some(diff)) = (
            &self.snapshot.compared_old,
            &self.snapshot.compared_new,
            &self.snapshot.diff,
        ) else {
            return;
        };
        let labels = ReportLabels {
            title: &self.i18n.t("snapshot_report_title"),
            root: &self.i18n.t("snapshot_root"),
            before: &self.i18n.t("snapshot_before"),
            after: &self.i18n.t("snapshot_after"),
            added_keys: &self.i18n.t("diff_added_keys"),
            removed_keys: &self.i18n.t("diff_removed_keys"),
            value_changes: &self.i18n.t("diff_value_changes"),
            no_changes: &self.i18n.t("diff_no_changes"),
            truncated_note: &self.i18n.t("snapshot_truncated"),
        };
        let text = render_report(old, new, diff, &labels);
        let dir = snapshot_dir();
        let stamp: String = new
            .created_at
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        let file = dir.join(format!("diff-report-{stamp}.md"));
        match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, text)) {
            Ok(()) => self.set_status(format!("{} {}", self.i18n.t("exported"), file.display())),
            Err(e) => self.set_error(&format!("err_file_write: {e}")),
        }
    }
}

fn flatten_diff(diff: &SnapshotDiff) -> Vec<DiffRow> {
    let mut rows = Vec::with_capacity(diff.total());
    rows.extend(diff.added_keys.iter().cloned().map(DiffRow::AddedKey));
    rows.extend(diff.removed_keys.iter().cloned().map(DiffRow::RemovedKey));
    rows.extend(diff.value_changes.iter().map(|c| {
        DiffRow::Value {
            path: c.path.clone(),
            name: c.name.clone(),
            kind: c.kind,
            old: c
                .old
                .as_ref()
                .map(|d| format!("{} {}", d.type_name(), d.display()))
                .unwrap_or_else(|| "—".into()),
            new: c
                .new
                .as_ref()
                .map(|d| format!("{} {}", d.type_name(), d.display()))
                .unwrap_or_else(|| "—".into()),
        }
    }));
    rows
}
