//! Force-uninstall execution, split into prepare / finish so the UI can
//! run the vendor uninstaller on a background thread between them.
//! Same invariants as every write: edit mode required, dangerous or
//! system-core targets need explicit confirmation, backup failure
//! aborts before anything runs, every step lands in the journal.
use super::backend::*;
use super::journal::*;
use super::model::*;
use super::service::Service;
use super::uninstall::*;

/// State carried from prepare to finish (backups already written).
pub struct PreparedUninstall {
    pub plan: UninstallPlan,
    pub backups: Vec<String>,
}

impl<B: RegistryBackend> Service<B> {
    /// Validate + back up. Nothing is executed or deleted here.
    /// `confirmed` must be true when the app is system-core or any
    /// checked trace sits on a dangerous path.
    pub fn prepare_uninstall(
        &mut self,
        plan: UninstallPlan,
        confirmed: bool,
    ) -> RegResult<PreparedUninstall> {
        if !self.edit_mode {
            return Err("err_read_only".into());
        }
        let needs_confirm = plan.app.is_system_core
            || plan.cleanup.iter().any(|t| t.is_dangerous())
            || plan
                .restore
                .iter()
                .any(|r| RegPath(r.path.clone()).is_dangerous());
        if needs_confirm && !confirmed {
            return Err("err_dangerous".into());
        }
        // Back up every checked trace subtree before anything runs.
        // A backup failure aborts the whole uninstall (rule 7).
        let mut backups = Vec::new();
        for trace in &plan.cleanup {
            let path = RegPath(trace.path.clone());
            if self.backend.key_exists(&path) {
                if let Some(file) = self.backup(&path)? {
                    backups.push(file);
                }
            }
        }
        Ok(PreparedUninstall { plan, backups })
    }

    /// Synchronous whole flow (tests, and any non-UI caller).
    #[allow(dead_code)] // UI uses prepare/finish around a background thread
    pub fn force_uninstall(
        &mut self,
        plan: UninstallPlan,
        confirmed: bool,
        runner: &dyn CommandRunner,
    ) -> RegResult<UninstallReport> {
        let prepared = self.prepare_uninstall(plan, confirmed)?;
        let command = silent_command(&prepared.plan.app);
        let outcome = if command.is_empty() {
            Err("err_no_uninstall_command".to_string())
        } else {
            runner.run(&command)
        };
        Ok(self.finish_uninstall(prepared, command, outcome))
    }

    /// After the vendor uninstaller has run (successfully or not —
    /// "force" means checked leftovers are still cleaned, and the
    /// report shows the failure): remove checked traces that remain,
    /// optionally restore defaults, journal everything for undo.
    pub fn finish_uninstall(
        &mut self,
        prepared: PreparedUninstall,
        command: String,
        outcome: Result<i32, String>,
    ) -> UninstallReport {
        let PreparedUninstall { plan, backups } = prepared;
        let mut report = UninstallReport {
            command,
            backups: backups.clone(),
            ..Default::default()
        };
        match outcome {
            Ok(code) => report.exit_code = Some(code),
            Err(e) => report.command_error = Some(e),
        }

        let mut removed_keys: Vec<(String, Vec<RegValue>)> = Vec::new();
        let mut removed_values: Vec<(String, String, ValueData)> = Vec::new();
        for trace in &plan.cleanup {
            let path = RegPath(trace.path.clone());
            match &trace.value_name {
                Some(name) => match self.backend.get_value(&path, name) {
                    Ok(Some(before)) => match self.backend.delete_value(&path, name) {
                        Ok(()) => {
                            removed_values.push((trace.path.clone(), name.clone(), before));
                            report.removed.push(trace.label());
                        }
                        Err(e) => report.remove_failed.push(format!("{}: {e}", trace.label())),
                    },
                    Ok(None) => {} // uninstaller already removed it
                    Err(e) => report.remove_failed.push(format!("{}: {e}", trace.label())),
                },
                None => {
                    if !self.backend.key_exists(&path) {
                        continue;
                    }
                    if path.is_root() {
                        report.remove_failed.push(trace.label());
                        continue;
                    }
                    let snapshot = self.snapshot_tree(&path, 32);
                    match self.backend.delete_key(&path) {
                        Ok(()) => {
                            removed_keys.extend(snapshot);
                            report.removed.push(trace.label());
                        }
                        Err(e) => report.remove_failed.push(format!("{}: {e}", trace.label())),
                    }
                }
            }
        }

        // Mode A: put back the pre-change values recovered from the
        // journal. No record = nothing honest to restore; say so.
        let mut restored_before: Vec<(String, String, Option<ValueData>)> = Vec::new();
        if plan.mode == UninstallMode::RestoreDefault {
            if plan.restore.is_empty() {
                report.restore_note_no_record = true;
            }
            for entry in &plan.restore {
                let path = RegPath(entry.path.clone());
                let current = self.backend.get_value(&path, &entry.name).unwrap_or(None);
                let result = match &entry.before {
                    Some(data) => {
                        let _ = self.backend.create_key(&path);
                        self.backend.set_value(&path, &entry.name, data)
                    }
                    None => self.backend.delete_value(&path, &entry.name),
                };
                match result {
                    Ok(()) => {
                        restored_before.push((entry.path.clone(), entry.name.clone(), current));
                        report
                            .restored
                            .push(format!("{} \\ {}", entry.path, entry.name));
                    }
                    Err(e) => report
                        .remove_failed
                        .push(format!("{} \\ {}: {e}", entry.path, entry.name)),
                }
            }
        }

        let mode_tag = match plan.mode {
            UninstallMode::RestoreDefault => "restore-default",
            UninstallMode::KeepConfig => "keep-config",
        };
        self.journal.push(
            format!(
                "force-uninstall {} ({mode_tag}, exit {:?})",
                plan.app.display_name, report.exit_code
            ),
            Change::Uninstall {
                app_name: plan.app.display_name.clone(),
                removed_keys,
                removed_values,
                restored_before,
            },
            backups.first().cloned(),
        );
        report
    }

    /// Earliest journal "before" states for values under the given
    /// paths — the honest source for mode A's restore-to-default.
    pub fn restore_entries_for(&self, paths: &[String]) -> Vec<RestoreEntry> {
        let mut out: Vec<RestoreEntry> = Vec::new();
        for entry in &self.journal.entries {
            let (path, name, before) = match &entry.change {
                Change::SetValue {
                    path, name, before, ..
                } => (path, name, before.clone()),
                Change::DeleteValue { path, name, before } => (path, name, Some(before.clone())),
                _ => continue,
            };
            let under = paths.iter().any(|p| {
                path.eq_ignore_ascii_case(p)
                    || path
                        .to_lowercase()
                        .starts_with(&format!("{}\\", p.to_lowercase()))
            });
            if under
                && !out
                    .iter()
                    .any(|r: &RestoreEntry| &r.path == path && &r.name == name)
            {
                out.push(RestoreEntry {
                    path: path.clone(),
                    name: name.clone(),
                    before,
                });
            }
        }
        out
    }
}
