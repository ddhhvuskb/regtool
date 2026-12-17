//! Application state machine. Holds UI-facing state and delegates all
//! registry writes to core::service. No drawing code lives here.
pub mod features_state;
pub mod search_task;
pub mod settings;
pub mod tools_state;
pub mod trace_state;

use crate::core::backend::{new_backend, RegistryBackend};
use crate::core::model::*;
use crate::core::regfile::{ImportPreview, RegEntry};
use crate::core::search::SearchOptions;
use crate::core::service::Service;
use crate::i18n::{I18n, LANGUAGES};
use features_state::{HealthState, SnapshotState};
use search_task::SearchTask;
use settings::Settings;
use std::collections::{HashMap, HashSet};
use tools_state::{ForceState, MapState};
use trace_state::{TraceState, UninstallDialog};

/// What a confirmation dialog will do when accepted.
#[derive(Clone, Debug)]
pub enum ConfirmAction {
    DeleteValue {
        path: RegPath,
        name: String,
    },
    DeleteKey {
        path: RegPath,
    },
    /// A write that hit the dangerous-path guard; retry with confirmation.
    DangerousWrite(Box<PendingWrite>),
    Import,
}

#[derive(Clone, Debug)]
pub enum PendingWrite {
    SetValue {
        path: RegPath,
        name: String,
        data: ValueData,
    },
    DeleteValue {
        path: RegPath,
        name: String,
    },
    CreateKey {
        path: RegPath,
    },
    DeleteKey {
        path: RegPath,
    },
    RenameValue {
        path: RegPath,
        from: String,
        to: String,
    },
    RenameKey {
        from: RegPath,
        to_name: String,
    },
}

pub struct EditDialog {
    pub path: RegPath,
    pub name: String,
    pub text: String,
    pub original: ValueData,
    pub error: Option<String>,
}

pub struct RenameDialog {
    /// Some = renaming a value in this key; None = renaming the key itself.
    pub value_in: Option<RegPath>,
    pub target: RegPath,
    pub from: String,
    pub to: String,
    pub error: Option<String>,
}

pub struct ImportDialog {
    pub file_path: String,
    pub entries: Option<Vec<RegEntry>>,
    pub preview: Option<ImportPreview>,
    pub error: Option<String>,
}

pub struct App {
    pub svc: Service<Box<dyn RegistryBackend>>,
    pub i18n: I18n,
    pub settings: Settings,
    pub current: RegPath,
    pub history: Vec<RegPath>,
    pub history_pos: usize,
    pub expanded: HashSet<String>,
    /// Tree children cache; cleared on refresh / mutation / view switch.
    pub children_cache: HashMap<String, Result<Vec<String>, String>>,
    pub selected_value: Option<String>,
    pub query: String,
    pub search_all_hives: bool,
    pub search_opts: SearchOptions,
    pub search: SearchTask,
    pub status: String,
    pub status_is_error: bool,
    pub show_journal: bool,
    pub show_trace: bool,
    pub trace: TraceState,
    pub uninstall_dialog: Option<UninstallDialog>,
    pub show_settings: bool,
    pub show_health: bool,
    pub health: HealthState,
    pub show_snapshot: bool,
    pub snapshot: SnapshotState,
    pub show_force: bool,
    pub force: ForceState,
    pub show_map: bool,
    pub map: MapState,
    pub edit_dialog: Option<EditDialog>,
    pub rename_dialog: Option<RenameDialog>,
    pub import_dialog: Option<ImportDialog>,
    pub confirm: Option<ConfirmAction>,
    pub new_name: String,
    pub new_value_kind: usize,
    pub goto_text: String,
    pub goto_focused: bool,
    pub focus_search: bool,
    pub focus_goto: bool,
}

impl App {
    pub fn new() -> Self {
        let settings = Settings::load();
        let i18n = if settings.language.is_empty() {
            I18n::system_default()
        } else {
            I18n::load(&settings.language)
        };
        let mut svc = Service::new(new_backend(settings.wow64_32));
        svc.auto_backup = settings.auto_backup;
        if !settings.backup_dir.trim().is_empty() {
            svc.backup_dir = settings.backup_dir.clone().into();
        }
        let start = settings
            .recent
            .first()
            .and_then(|p| RegPath::parse(p))
            .filter(|p| svc.backend.key_exists(p))
            .unwrap_or_else(|| RegPath::root("HKEY_CURRENT_USER"));
        let mut expanded = HashSet::new();
        let mut cur = start.clone();
        while let Some(parent) = cur.parent() {
            expanded.insert(parent.0.clone());
            cur = parent;
        }
        Self {
            svc,
            i18n,
            settings,
            history: vec![start.clone()],
            history_pos: 0,
            current: start,
            expanded,
            children_cache: HashMap::new(),
            selected_value: None,
            query: String::new(),
            search_all_hives: false,
            search_opts: SearchOptions::default(),
            search: SearchTask::default(),
            status: String::new(),
            status_is_error: false,
            show_journal: false,
            show_trace: false,
            trace: TraceState::default(),
            uninstall_dialog: None,
            show_settings: false,
            show_health: false,
            health: HealthState::default(),
            show_snapshot: false,
            snapshot: SnapshotState::default(),
            show_force: false,
            force: ForceState::default(),
            show_map: false,
            map: MapState::default(),
            edit_dialog: None,
            rename_dialog: None,
            import_dialog: None,
            confirm: None,
            new_name: String::new(),
            new_value_kind: 0,
            goto_text: String::new(),
            goto_focused: false,
            focus_search: false,
            focus_goto: false,
        }
    }

    pub fn set_status(&mut self, msg: String) {
        self.status = msg;
        self.status_is_error = false;
    }

    pub fn set_error(&mut self, err: &str) {
        self.status = self.i18n.error(err);
        self.status_is_error = true;
    }

    /// Report a service result; dangerous-path errors become a
    /// confirmation dialog that retries the same write when accepted.
    pub fn report_write(&mut self, result: Result<(), String>, retry: PendingWrite) -> bool {
        match result {
            Ok(()) => {
                self.set_status(self.i18n.t("saved"));
                self.invalidate_cache();
                true
            }
            Err(e) if e == "err_dangerous" => {
                self.confirm = Some(ConfirmAction::DangerousWrite(Box::new(retry)));
                false
            }
            Err(e) => {
                self.set_error(&e);
                false
            }
        }
    }

    pub fn execute_pending(&mut self, write: PendingWrite, confirmed: bool) {
        let result = match &write {
            PendingWrite::SetValue { path, name, data } => {
                self.svc.set_value(path, name, data.clone(), confirmed)
            }
            PendingWrite::DeleteValue { path, name } => {
                self.svc.delete_value(path, name, confirmed)
            }
            PendingWrite::CreateKey { path } => self.svc.create_key(path, confirmed),
            PendingWrite::DeleteKey { path } => self.svc.delete_key(path, confirmed),
            PendingWrite::RenameValue { path, from, to } => {
                self.svc.rename_value(path, from, to, confirmed)
            }
            PendingWrite::RenameKey { from, to_name } => self
                .svc
                .rename_key(from, to_name, confirmed)
                .map(|new_path| {
                    if self.current == *from {
                        self.current = new_path;
                    }
                }),
        };
        if confirmed {
            match result {
                Ok(()) => {
                    self.set_status(self.i18n.t("saved"));
                    self.invalidate_cache();
                }
                Err(e) => self.set_error(&e),
            }
        } else {
            self.report_write(result, write);
        }
    }

    pub fn navigate(&mut self, path: RegPath) {
        if path == self.current {
            return;
        }
        self.history.truncate(self.history_pos + 1);
        self.history.push(path.clone());
        self.history_pos += 1;
        self.set_current(path);
    }

    fn set_current(&mut self, path: RegPath) {
        self.current = path;
        self.selected_value = None;
        self.settings.push_recent(&self.current.0.clone());
        // Expand ancestors so the tree shows where we are.
        let mut cur = self.current.clone();
        while let Some(parent) = cur.parent() {
            self.expanded.insert(parent.0.clone());
            cur = parent;
        }
    }

    pub fn back(&mut self) {
        if self.history_pos > 0 {
            self.history_pos -= 1;
            let p = self.history[self.history_pos].clone();
            self.set_current(p);
        }
    }

    pub fn forward(&mut self) {
        if self.history_pos + 1 < self.history.len() {
            self.history_pos += 1;
            let p = self.history[self.history_pos].clone();
            self.set_current(p);
        }
    }

    pub fn up(&mut self) {
        if let Some(parent) = self.current.parent() {
            self.navigate(parent);
        }
    }

    /// Address-bar navigation with normalization; returns false + status
    /// error when the path does not resolve.
    pub fn goto(&mut self, input: &str) -> bool {
        match RegPath::parse(input) {
            Some(p) if self.svc.backend.key_exists(&p) => {
                self.navigate(p);
                true
            }
            Some(_) => {
                self.set_error("err_path_not_found");
                false
            }
            None => {
                self.set_error("err_unknown_root");
                false
            }
        }
    }

    /// Autocomplete candidates for the address bar: subkeys of the typed
    /// parent matching the typed last segment.
    pub fn goto_suggestions(&self, input: &str) -> Vec<String> {
        let trimmed = input.trim().trim_end_matches('\\');
        let Some(parsed) = RegPath::parse(trimmed) else {
            return ROOTS
                .iter()
                .filter(|r| r.to_lowercase().starts_with(&trimmed.to_lowercase()))
                .map(|r| r.to_string())
                .collect();
        };
        if input.trim_end().ends_with('\\') {
            return self
                .svc
                .backend
                .list_subkeys(&parsed)
                .unwrap_or_default()
                .into_iter()
                .take(12)
                .map(|s| format!("{}\\{s}", parsed.0))
                .collect();
        }
        let Some(parent) = parsed.parent() else {
            return Vec::new();
        };
        let needle = parsed.name().to_lowercase();
        self.svc
            .backend
            .list_subkeys(&parent)
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.to_lowercase().starts_with(&needle))
            .take(12)
            .map(|s| format!("{}\\{s}", parent.0))
            .collect()
    }

    pub fn children(&mut self, path: &RegPath) -> Result<Vec<String>, String> {
        if let Some(cached) = self.children_cache.get(&path.0) {
            return cached.clone();
        }
        let result = self.svc.backend.list_subkeys(path).map(|mut v| {
            v.sort_by_key(|a| a.to_lowercase());
            v
        });
        self.children_cache.insert(path.0.clone(), result.clone());
        result
    }

    pub fn invalidate_cache(&mut self) {
        self.children_cache.clear();
    }

    pub fn start_search(&mut self) {
        let mut opts = self.search_opts.clone();
        opts.query = self.query.clone();
        opts.limit = self.settings.search_limit.max(1);
        let wow64 = self.svc.backend.wow64_32();
        self.search
            .start(&self.current.clone(), self.search_all_hives, opts, wow64);
    }

    pub fn set_wow64(&mut self, on: bool) {
        self.settings.wow64_32 = on;
        self.svc.backend.set_wow64_32(on);
        self.settings.save();
        self.invalidate_cache();
        self.search.clear();
        if !self.svc.backend.key_exists(&self.current) {
            self.current = RegPath::root("HKEY_CURRENT_USER");
        }
    }

    pub fn set_language(&mut self, code: &str) {
        self.settings.language = code.into();
        self.i18n = I18n::load(code);
        self.settings.save();
    }

    pub fn language_options() -> &'static [(&'static str, &'static str, &'static str)] {
        LANGUAGES
    }

    pub fn undo(&mut self) {
        match self.svc.undo() {
            Ok(summary) => {
                self.set_status(format!("{}: {summary}", self.i18n.t("undone")));
                self.invalidate_cache();
            }
            Err(e) => self.set_error(&e),
        }
    }
}
