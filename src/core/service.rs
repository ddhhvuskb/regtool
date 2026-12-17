//! The single write path. UI and app code must never write to the backend
//! directly: every mutation goes through here so the read-only guard,
//! dangerous-path confirmation, pre-write backup and journal/undo
//! invariants cannot be bypassed.
use super::backend::*;
use super::journal::*;
use super::model::*;
use super::regfile;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Service<B: RegistryBackend> {
    pub backend: B,
    pub journal: Journal,
    pub edit_mode: bool,
    pub backup_dir: std::path::PathBuf,
    pub auto_backup: bool,
}

static BACKUP_COUNTER: AtomicU64 = AtomicU64::new(0);

impl<B: RegistryBackend> Service<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            journal: Journal::default(),
            edit_mode: false,
            backup_dir: default_backup_dir(),
            auto_backup: true,
        }
    }

    fn guard(&self, path: &RegPath, confirmed_dangerous: bool) -> RegResult<()> {
        if !self.edit_mode {
            return Err("err_read_only".into());
        }
        if path.is_dangerous() && !confirmed_dangerous {
            return Err("err_dangerous".into());
        }
        Ok(())
    }

    /// Write a .reg backup of the subtree. When auto-backup is on, a
    /// backup failure is an error and the caller must not proceed —
    /// writing without the promised safety net is worse than not writing.
    pub(crate) fn backup(&self, path: &RegPath) -> RegResult<Option<String>> {
        if !self.auto_backup {
            return Ok(None);
        }
        std::fs::create_dir_all(&self.backup_dir).map_err(|e| format!("err_backup_failed: {e}"))?;
        let keys = self.snapshot_tree(path, 16);
        let n = BACKUP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let stamp = now_string().replace(['-', ' ', ':'], "");
        let leaf: String = path
            .name()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .take(40)
            .collect();
        let file = self
            .backup_dir
            .join(format!("backup-{stamp}-{n}-{leaf}.reg"));
        std::fs::write(&file, regfile::export_reg(&keys))
            .map_err(|e| format!("err_backup_failed: {e}"))?;
        Ok(Some(file.to_string_lossy().to_string()))
    }

    /// Subtree snapshot (path, values), depth-capped. Unreadable keys are
    /// recorded with no values rather than aborting the whole snapshot.
    pub fn snapshot_tree(&self, path: &RegPath, depth: usize) -> Vec<(String, Vec<RegValue>)> {
        let mut out = vec![(
            path.0.clone(),
            self.backend.list_values(path).unwrap_or_default(),
        )];
        if depth > 0 {
            if let Ok(subs) = self.backend.list_subkeys(path) {
                for sub in subs {
                    out.extend(self.snapshot_tree(&path.join(&sub), depth - 1));
                }
            }
        }
        out
    }

    pub fn set_value(
        &mut self,
        path: &RegPath,
        name: &str,
        data: ValueData,
        confirmed: bool,
    ) -> RegResult<()> {
        self.guard(path, confirmed)?;
        if !valid_value_name(name) {
            return Err("err_value_name".into());
        }
        let before = self.backend.get_value(path, name)?;
        let backup = self.backup(path)?;
        self.backend.set_value(path, name, &data)?;
        self.journal.push(
            format!("set {path} \\ {}", display_name(name)),
            Change::SetValue {
                path: path.0.clone(),
                name: name.into(),
                before,
                after: data,
            },
            backup,
        );
        Ok(())
    }

    pub fn delete_value(&mut self, path: &RegPath, name: &str, confirmed: bool) -> RegResult<()> {
        self.guard(path, confirmed)?;
        let before = self
            .backend
            .get_value(path, name)?
            .ok_or("err_no_such_value")?;
        let backup = self.backup(path)?;
        self.backend.delete_value(path, name)?;
        self.journal.push(
            format!("delete value {path} \\ {}", display_name(name)),
            Change::DeleteValue {
                path: path.0.clone(),
                name: name.into(),
                before,
            },
            backup,
        );
        Ok(())
    }

    pub fn create_key(&mut self, path: &RegPath, confirmed: bool) -> RegResult<()> {
        self.guard(path, confirmed)?;
        if path.is_root() || !valid_key_name(path.name()) {
            return Err("err_key_name".into());
        }
        if self.backend.key_exists(path) {
            return Err("err_key_exists".into());
        }
        let backup = match path.parent() {
            Some(parent) => self.backup(&parent)?,
            None => None,
        };
        self.backend.create_key(path)?;
        self.journal.push(
            format!("create key {path}"),
            Change::CreateKey {
                path: path.0.clone(),
            },
            backup,
        );
        Ok(())
    }

    pub fn delete_key(&mut self, path: &RegPath, confirmed: bool) -> RegResult<()> {
        self.guard(path, confirmed)?;
        if path.is_root() {
            return Err("err_cannot_delete_root".into());
        }
        if !self.backend.key_exists(path) {
            return Err("err_no_such_key".into());
        }
        let backup_data = self.snapshot_tree(path, 32);
        let backup = self.backup(path)?;
        self.backend.delete_key(path)?;
        self.journal.push(
            format!("delete key {path}"),
            Change::DeleteKey {
                path: path.0.clone(),
                backup: backup_data,
            },
            backup,
        );
        Ok(())
    }

    pub fn rename_value(
        &mut self,
        path: &RegPath,
        from: &str,
        to: &str,
        confirmed: bool,
    ) -> RegResult<()> {
        self.guard(path, confirmed)?;
        if from.is_empty() {
            return Err("err_cannot_rename_default".into());
        }
        if !valid_value_name(to) || to.is_empty() {
            return Err("err_value_name".into());
        }
        if self.backend.get_value(path, to)?.is_some() {
            return Err("err_value_exists".into());
        }
        let data = self
            .backend
            .get_value(path, from)?
            .ok_or("err_no_such_value")?;
        let backup = self.backup(path)?;
        self.backend.set_value(path, to, &data)?;
        if let Err(e) = self.backend.delete_value(path, from) {
            // Roll back the copy so we never leave a half-renamed pair.
            let _ = self.backend.delete_value(path, to);
            return Err(e);
        }
        self.journal.push(
            format!("rename value {path} \\ {from} -> {to}"),
            Change::RenameValue {
                path: path.0.clone(),
                from: from.into(),
                to: to.into(),
            },
            backup,
        );
        Ok(())
    }

    pub fn rename_key(
        &mut self,
        from: &RegPath,
        to_name: &str,
        confirmed: bool,
    ) -> RegResult<RegPath> {
        self.guard(from, confirmed)?;
        if from.is_root() {
            return Err("err_cannot_rename_root".into());
        }
        if !valid_key_name(to_name) {
            return Err("err_key_name".into());
        }
        let parent = from.parent().ok_or("err_cannot_rename_root")?;
        let to = parent.join(to_name.trim());
        if to == *from {
            return Ok(to);
        }
        if self.backend.key_exists(&to) {
            return Err("err_key_exists".into());
        }
        let backup = self.backup(from)?;
        self.backend.rename_key(from, &to)?;
        self.journal.push(
            format!("rename key {from} -> {to}"),
            Change::RenameKey {
                from: from.0.clone(),
                to: to.0.clone(),
            },
            backup,
        );
        Ok(to)
    }

    /// Undo the newest change. Returns its summary.
    pub fn undo(&mut self) -> RegResult<String> {
        let idx = self
            .journal
            .last_undoable_index()
            .ok_or("err_nothing_to_undo")?;
        self.undo_entry(idx)
    }

    /// Undo every not-yet-undone entry from newest down to `index`
    /// (inclusive) — the journal UI's "undo to here".
    pub fn undo_to(&mut self, index: usize) -> RegResult<usize> {
        let mut undone = 0;
        while let Some(idx) = self.journal.last_undoable_index() {
            if idx < index {
                break;
            }
            self.undo_entry(idx)?;
            undone += 1;
        }
        Ok(undone)
    }

    fn undo_entry(&mut self, index: usize) -> RegResult<String> {
        let entry = self
            .journal
            .entries
            .get(index)
            .ok_or("err_nothing_to_undo")?;
        if entry.undone {
            return Err("err_nothing_to_undo".into());
        }
        let change = entry.change.clone();
        let summary = entry.summary.clone();
        self.apply_inverse(&change)?;
        self.journal.entries[index].undone = true;
        Ok(summary)
    }

    fn apply_inverse(&mut self, change: &Change) -> RegResult<()> {
        match change {
            Change::SetValue {
                path, name, before, ..
            } => {
                let p = RegPath(path.clone());
                match before {
                    Some(d) => self.backend.set_value(&p, name, d),
                    None => self.backend.delete_value(&p, name),
                }
            }
            Change::DeleteValue { path, name, before } => {
                self.backend.set_value(&RegPath(path.clone()), name, before)
            }
            Change::CreateKey { path } => self.backend.delete_key(&RegPath(path.clone())),
            Change::DeleteKey { backup, .. } => self.restore_snapshot(backup),
            Change::RenameValue { path, from, to } => {
                let p = RegPath(path.clone());
                match self.backend.get_value(&p, to)? {
                    Some(d) => {
                        self.backend.set_value(&p, from, &d)?;
                        self.backend.delete_value(&p, to)
                    }
                    None => Err("err_no_such_value".into()),
                }
            }
            Change::RenameKey { from, to } => self
                .backend
                .rename_key(&RegPath(to.clone()), &RegPath(from.clone())),
            Change::Import {
                overwritten,
                created_keys,
                deleted,
                deleted_keys,
            } => {
                for (path, name, before) in overwritten.iter().chain(deleted.iter()) {
                    let p = RegPath(path.clone());
                    match before {
                        Some(d) => {
                            let _ = self.backend.create_key(&p);
                            self.backend.set_value(&p, name, d)?;
                        }
                        None => {
                            let _ = self.backend.delete_value(&p, name);
                        }
                    }
                }
                // Deepest first so parents do not block child removal.
                let mut created: Vec<&String> = created_keys.iter().collect();
                created.sort_by_key(|k| std::cmp::Reverse(k.matches('\\').count()));
                for k in created {
                    let _ = self.backend.delete_key(&RegPath(k.clone()));
                }
                self.restore_snapshot(deleted_keys)
            }
            Change::Uninstall {
                removed_keys,
                removed_values,
                restored_before,
                ..
            } => {
                // Restore traces; the app itself cannot be reinstalled
                // by undo — only its registry footprints come back.
                self.restore_snapshot(removed_keys)?;
                for (path, name, before) in removed_values {
                    let p = RegPath(path.clone());
                    let _ = self.backend.create_key(&p);
                    self.backend.set_value(&p, name, before)?;
                }
                for (path, name, before) in restored_before {
                    let p = RegPath(path.clone());
                    match before {
                        Some(d) => {
                            let _ = self.backend.create_key(&p);
                            self.backend.set_value(&p, name, d)?;
                        }
                        None => {
                            let _ = self.backend.delete_value(&p, name);
                        }
                    }
                }
                Ok(())
            }
            Change::Optimize {
                removed_keys,
                removed_values,
                cleared_before,
            } => {
                self.restore_snapshot(removed_keys)?;
                for (path, name, before) in removed_values.iter().chain(cleared_before.iter()) {
                    let p = RegPath(path.clone());
                    let _ = self.backend.create_key(&p);
                    self.backend.set_value(&p, name, before)?;
                }
                Ok(())
            }
        }
    }

    fn restore_snapshot(&mut self, snapshot: &[(String, Vec<RegValue>)]) -> RegResult<()> {
        for (p, values) in snapshot {
            let rp = RegPath(p.clone());
            self.backend.create_key(&rp)?;
            for v in values {
                self.backend.set_value(&rp, &v.name, &v.data)?;
            }
        }
        Ok(())
    }

    /// Export a subtree as .reg text.
    pub fn export_reg(&self, path: &RegPath) -> String {
        regfile::export_reg(&self.snapshot_tree(path, 32))
    }
}

fn display_name(name: &str) -> &str {
    if name.is_empty() {
        "(Default)"
    } else {
        name
    }
}

pub fn default_backup_dir() -> std::path::PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("regtool").join("backups")
}
