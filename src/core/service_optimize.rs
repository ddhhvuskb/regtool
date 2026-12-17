//! One-click optimization execution. Same invariants as every
//! write: edit mode required, dangerous targets need explicit
//! confirmation (the GUI's confirmation dialog; headless callers
//! pass `confirmed = false` and are refused), every affected key
//! is backed up to .reg before anything is deleted and a backup
//! failure aborts the whole cleanup, and the batch lands in the
//! journal as one undoable unit.
//!
//! Within the batch, items are independent: one failure (or a
//! target that already vanished) never stops the rest, and the
//! report states each outcome honestly.
use super::backend::*;
use super::journal::*;
use super::model::*;
use super::optimize::*;
use super::service::Service;
use std::collections::HashSet;

impl<B: RegistryBackend> Service<B> {
    /// Execute a cleanup plan built by `optimize::plan_from_issues`
    /// from issues the user explicitly selected.
    pub fn optimize(
        &mut self,
        plan: Vec<OptimizeItem>,
        confirmed: bool,
    ) -> RegResult<OptimizeReport> {
        if !self.edit_mode {
            return Err("err_read_only".into());
        }
        if !confirmed && plan.iter().any(|i| i.action.is_dangerous()) {
            return Err("err_dangerous".into());
        }
        // Back up every affected key first, deduplicated. A backup
        // failure aborts before a single deletion (rule 7).
        let mut backups = Vec::new();
        let mut backed_up: HashSet<String> = HashSet::new();
        for item in &plan {
            let key = item.action.key_path();
            if !backed_up.insert(key.to_lowercase()) {
                continue;
            }
            let path = RegPath(key.to_string());
            if self.backend.key_exists(&path) {
                if let Some(file) = self.backup(&path)? {
                    backups.push(file);
                }
            }
        }

        let mut report = OptimizeReport {
            outcomes: Vec::with_capacity(plan.len()),
            backups: backups.clone(),
        };
        let mut removed_keys: Vec<(String, Vec<RegValue>)> = Vec::new();
        let mut removed_values: Vec<(String, String, ValueData)> = Vec::new();
        let mut cleared_before: Vec<(String, String, ValueData)> = Vec::new();

        for item in plan {
            let (status, reason) = match &item.action {
                FixAction::DeleteValue { path, name } => {
                    let p = RegPath(path.clone());
                    match self.backend.get_value(&p, name) {
                        Ok(Some(before)) => match self.backend.delete_value(&p, name) {
                            Ok(()) => {
                                removed_values.push((path.clone(), name.clone(), before));
                                (OutcomeStatus::Done, None)
                            }
                            Err(e) => (OutcomeStatus::Failed, Some(e)),
                        },
                        Ok(None) => (OutcomeStatus::Skipped, Some("err_no_such_value".into())),
                        Err(e) => (OutcomeStatus::Failed, Some(e)),
                    }
                }
                FixAction::DeleteKey { path } => {
                    let p = RegPath(path.clone());
                    if p.is_root() {
                        (OutcomeStatus::Failed, Some("err_cannot_delete_root".into()))
                    } else if !self.backend.key_exists(&p) {
                        (OutcomeStatus::Skipped, Some("err_no_such_key".into()))
                    } else {
                        // Whole subtree snapshot so undo restores
                        // the key with every value it had.
                        let snapshot = self.snapshot_tree(&p, 32);
                        match self.backend.delete_key(&p) {
                            Ok(()) => {
                                removed_keys.extend(snapshot);
                                (OutcomeStatus::Done, None)
                            }
                            Err(e) => (OutcomeStatus::Failed, Some(e)),
                        }
                    }
                }
                FixAction::ClearValue { path, name } => {
                    let p = RegPath(path.clone());
                    match self.backend.get_value(&p, name) {
                        Ok(Some(before)) => {
                            // Clear, keeping the value's string type.
                            let cleared = match before {
                                ValueData::ExpandSz(_) => ValueData::ExpandSz(String::new()),
                                _ => ValueData::Sz(String::new()),
                            };
                            match self.backend.set_value(&p, name, &cleared) {
                                Ok(()) => {
                                    cleared_before.push((path.clone(), name.clone(), before));
                                    (OutcomeStatus::Done, None)
                                }
                                Err(e) => (OutcomeStatus::Failed, Some(e)),
                            }
                        }
                        Ok(None) => (OutcomeStatus::Skipped, Some("err_no_such_value".into())),
                        Err(e) => (OutcomeStatus::Failed, Some(e)),
                    }
                }
            };
            report.outcomes.push(OptimizeOutcome {
                item,
                status,
                reason,
            });
        }

        let done = report.count(OutcomeStatus::Done);
        if done > 0 {
            self.journal.push(
                format!(
                    "optimize cleanup: {done} done, {} failed, {} skipped",
                    report.count(OutcomeStatus::Failed),
                    report.count(OutcomeStatus::Skipped),
                ),
                Change::Optimize {
                    removed_keys,
                    removed_values,
                    cleared_before,
                },
                backups.first().cloned(),
            );
        }
        Ok(report)
    }
}
