//! .reg import application, split from service.rs to keep files focused.
//! Same invariants: guards checked before the first write, backups first,
//! the whole import is one journal entry.
use super::backend::*;
use super::journal::*;
use super::model::*;
use super::regfile::{self, ImportPreview, RegEntry};
use super::service::Service;

impl<B: RegistryBackend> Service<B> {
    /// Parse + preview an import without touching the registry.
    pub fn preview_import(&self, text: &str) -> RegResult<(Vec<RegEntry>, ImportPreview)> {
        let entries = regfile::parse_reg(text)?;
        let preview = regfile::preview(&entries);
        Ok((entries, preview))
    }

    /// Apply a previewed import as one journal entry (one undo step).
    /// All guards are checked before the first write, and every affected
    /// top-level key is backed up before anything changes.
    pub fn apply_import(
        &mut self,
        entries: &[RegEntry],
        confirmed_dangerous: bool,
    ) -> RegResult<usize> {
        if !self.edit_mode {
            return Err("err_read_only".into());
        }
        // Resolve and guard everything up front: no partial imports
        // because a later key turned out to be dangerous or unknown.
        let mut resolved: Vec<(RegPath, &RegEntry)> = Vec::new();
        for e in entries {
            let p = RegPath::parse(e.path()).ok_or("err_unknown_root")?;
            if p.is_dangerous() && !confirmed_dangerous {
                return Err("err_dangerous".into());
            }
            resolved.push((p, e));
        }
        // Back up each distinct affected key once, before writing.
        let mut backed_up: Vec<String> = Vec::new();
        let mut first_backup: Option<String> = None;
        for (p, _) in &resolved {
            if self.backend.key_exists(p) && !backed_up.contains(&p.0) {
                let b = self.backup(p)?;
                if first_backup.is_none() {
                    first_backup = b;
                }
                backed_up.push(p.0.clone());
            }
        }

        let mut overwritten = Vec::new();
        let mut created_keys = Vec::new();
        let mut deleted = Vec::new();
        let mut deleted_keys = Vec::new();
        let mut applied = 0usize;

        for (p, entry) in &resolved {
            match entry {
                RegEntry::SetKey {
                    values,
                    delete_values,
                    ..
                } => {
                    if !self.backend.key_exists(p) {
                        created_keys.push(p.0.clone());
                    }
                    self.backend.create_key(p)?;
                    for v in values {
                        let before = self.backend.get_value(p, &v.name)?;
                        overwritten.push((p.0.clone(), v.name.clone(), before));
                        self.backend.set_value(p, &v.name, &v.data)?;
                        applied += 1;
                    }
                    for name in delete_values {
                        let before = self.backend.get_value(p, name)?;
                        if before.is_some() {
                            deleted.push((p.0.clone(), name.clone(), before));
                            self.backend.delete_value(p, name)?;
                            applied += 1;
                        }
                    }
                }
                RegEntry::DeleteKey { .. } => {
                    if p.is_root() {
                        return Err("err_cannot_delete_root".into());
                    }
                    if self.backend.key_exists(p) {
                        deleted_keys.extend(self.snapshot_tree(p, 32));
                        self.backend.delete_key(p)?;
                        applied += 1;
                    }
                }
            }
        }
        self.journal.push(
            format!("import .reg ({applied} changes)"),
            Change::Import {
                overwritten,
                created_keys,
                deleted,
                deleted_keys,
            },
            first_backup,
        );
        Ok(applied)
    }
}
