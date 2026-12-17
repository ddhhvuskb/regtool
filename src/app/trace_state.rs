//! State for the change-trace window and force-uninstall dialog.
//! Kept out of app/mod.rs so the state machine file stays lean.
use super::App;
use crate::core::apps::{app_traces, list_installed_apps, InstalledApp, TraceItem};
use crate::core::backend::new_backend;
use crate::core::service_uninstall::PreparedUninstall;
use crate::core::timeline::{build_timeline_cancellable, Timeline, TimelineOptions};
use crate::core::uninstall::{silent_command, UninstallMode, UninstallPlan, UninstallReport};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

enum TraceMsg {
    Progress(usize),
    Done {
        apps: Vec<InstalledApp>,
        timeline: Timeline,
    },
}

/// State for the change-trace window. Scanning runs on a background
/// thread with its own backend instance (same pattern as search):
/// opening this window must never block the UI on registry reads.
#[derive(Default)]
pub struct TraceState {
    pub apps: Vec<InstalledApp>,
    pub timeline: Option<Timeline>,
    pub selected_app: Option<usize>,
    pub traces: Vec<TraceItem>,
    /// Scan the current subtree (false) or HKLM (true, capped).
    pub scan_all: bool,
    pub scanning: bool,
    pub scan_progress: usize,
    cancel: Arc<AtomicBool>,
    receiver: Option<Receiver<TraceMsg>>,
}

pub struct UninstallDialog {
    pub app: InstalledApp,
    pub mode: UninstallMode,
    /// (trace, user-checked) — cleanup deletes only checked items.
    pub items: Vec<(TraceItem, bool)>,
    pub restore_count: usize,
    pub confirmed: bool,
    pub running: bool,
    pub report: Option<UninstallReport>,
    pub error: Option<String>,
    /// Background uninstaller outcome, polled per frame.
    pub pending: Option<Receiver<Result<i32, String>>>,
    pub prepared: Option<PreparedUninstall>,
    pub command: String,
}

impl App {
    /// Open the trace window: inventory apps, build the timeline for
    /// the current subtree (climb from change dates to apps).
    pub fn open_trace(&mut self) {
        self.show_trace = true;
        self.refresh_trace();
    }

    /// Start a background scan; results land via `poll_trace`.
    /// Any scan already running is cancelled and its results dropped.
    pub fn refresh_trace(&mut self) {
        self.cancel_trace();
        let root = if self.trace.scan_all {
            crate::core::model::RegPath::root("HKEY_LOCAL_MACHINE")
        } else {
            self.current.clone()
        };
        let journal = self.svc.journal.clone();
        let wow64 = self.svc.backend.wow64_32();
        let cancel = Arc::new(AtomicBool::new(false));
        self.trace.cancel = cancel.clone();
        let (tx, rx) = channel::<TraceMsg>();
        self.trace.receiver = Some(rx);
        self.trace.scanning = true;
        self.trace.scan_progress = 0;
        std::thread::spawn(move || {
            let backend = new_backend(wow64);
            let apps = list_installed_apps(&backend);
            let tx_progress = tx.clone();
            let timeline = build_timeline_cancellable(
                &backend,
                &journal,
                &apps,
                &root,
                &TimelineOptions::default(),
                &cancel,
                &mut |scanned| {
                    let _ = tx_progress.send(TraceMsg::Progress(scanned));
                },
            );
            let _ = tx.send(TraceMsg::Done { apps, timeline });
        });
    }

    pub fn cancel_trace(&mut self) {
        self.trace.cancel.store(true, Ordering::Relaxed);
        self.trace.receiver = None;
        self.trace.scanning = false;
    }

    /// Drain scan messages. Returns true while scanning so the UI
    /// keeps repainting (progress bar, spinner).
    pub fn poll_trace(&mut self) -> bool {
        let Some(rx) = &self.trace.receiver else {
            return false;
        };
        loop {
            match rx.try_recv() {
                Ok(TraceMsg::Progress(scanned)) => self.trace.scan_progress = scanned,
                Ok(TraceMsg::Done { apps, timeline }) => {
                    self.trace.apps = apps;
                    self.trace.timeline = Some(timeline);
                    self.trace.scanning = false;
                    self.trace.receiver = None;
                    match self.trace.selected_app {
                        Some(i) if i < self.trace.apps.len() => self.select_app(i),
                        _ => {
                            self.trace.selected_app = None;
                            self.trace.traces.clear();
                        }
                    }
                    return false;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.trace.scanning,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.trace.scanning = false;
                    self.trace.receiver = None;
                    return false;
                }
            }
        }
    }

    pub fn select_app(&mut self, index: usize) {
        self.trace.selected_app = Some(index);
        self.trace.traces = match self.trace.apps.get(index) {
            Some(app) => app_traces(&*self.svc.backend, app),
            None => Vec::new(),
        };
    }

    /// Open the force-uninstall dialog for the selected app, traces
    /// listed individually for the user to check/uncheck.
    pub fn open_uninstall(&mut self, mode: UninstallMode) {
        let Some(index) = self.trace.selected_app else {
            return;
        };
        let Some(app) = self.trace.apps.get(index).cloned() else {
            return;
        };
        self.open_uninstall_for(app, mode);
    }

    /// Shared entry for the trace window and the standalone force
    /// uninstall tool: same dialog, same safety flow, one copy.
    pub fn open_uninstall_for(&mut self, app: InstalledApp, mode: UninstallMode) {
        let traces = app_traces(&*self.svc.backend, &app);
        let paths: Vec<String> = traces.iter().map(|t| t.path.clone()).collect();
        let restore_count = self.svc.restore_entries_for(&paths).len();
        self.uninstall_dialog = Some(UninstallDialog {
            items: traces
                .into_iter()
                // Dangerous traces start unchecked: opting in is explicit.
                .map(|t| {
                    let checked = !t.is_dangerous();
                    (t, checked)
                })
                .collect(),
            app,
            mode,
            restore_count,
            confirmed: false,
            running: false,
            report: None,
            error: None,
            pending: None,
            prepared: None,
            command: String::new(),
        });
    }

    /// Validate + back up via service, then run the vendor uninstaller
    /// on a background thread; finish (cleanup/restore/journal) when
    /// it exits. Read-only mode is refused by the service guard.
    pub fn start_uninstall(&mut self) {
        let Some(dialog) = &mut self.uninstall_dialog else {
            return;
        };
        let cleanup: Vec<TraceItem> = dialog
            .items
            .iter()
            .filter(|(_, checked)| *checked)
            .map(|(t, _)| t.clone())
            .collect();
        let paths: Vec<String> = cleanup.iter().map(|t| t.path.clone()).collect();
        let restore = if dialog.mode == UninstallMode::RestoreDefault {
            self.svc.restore_entries_for(&paths)
        } else {
            Vec::new()
        };
        let plan = UninstallPlan {
            app: dialog.app.clone(),
            mode: dialog.mode,
            cleanup,
            restore,
        };
        let confirmed = dialog.confirmed;
        match self.svc.prepare_uninstall(plan, confirmed) {
            Ok(prepared) => {
                let command = silent_command(&prepared.plan.app);
                let (tx, rx) = channel();
                if command.is_empty() {
                    let _ = tx.send(Err("err_no_uninstall_command".to_string()));
                } else {
                    let cmd = command.clone();
                    std::thread::spawn(move || {
                        use crate::core::uninstall::CommandRunner;
                        let _ = tx.send(crate::core::uninstall::SystemRunner.run(&cmd));
                    });
                }
                if let Some(dialog) = &mut self.uninstall_dialog {
                    dialog.prepared = Some(prepared);
                    dialog.command = command;
                    dialog.pending = Some(rx);
                    dialog.running = true;
                    dialog.error = None;
                }
            }
            Err(e) => {
                if let Some(dialog) = &mut self.uninstall_dialog {
                    dialog.error = Some(self.i18n.error(&e));
                }
            }
        }
    }

    /// Poll the background uninstaller; returns true while running so
    /// the UI keeps repainting.
    pub fn poll_uninstall(&mut self) -> bool {
        let outcome = match &self.uninstall_dialog {
            Some(d) => match &d.pending {
                Some(rx) => match rx.try_recv() {
                    Ok(outcome) => Some(outcome),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        Some(Err("err_uninstall_spawn".to_string()))
                    }
                },
                None => return false,
            },
            None => return false,
        };
        if let (Some(outcome), Some(dialog)) = (outcome, &mut self.uninstall_dialog) {
            dialog.pending = None;
            dialog.running = false;
            if let Some(prepared) = dialog.prepared.take() {
                let command = dialog.command.clone();
                let report = self.svc.finish_uninstall(prepared, command, outcome);
                dialog.report = Some(report);
                self.invalidate_cache();
                self.refresh_trace();
            }
        }
        false
    }
}
