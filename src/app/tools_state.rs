//! State for the standalone force-uninstall tool, the structure
//! map, and AI-context copy. Same pattern as features_state:
//! background threads with their own backend, UI only polls.
use super::features_state::snapshot_dir;
use super::App;
use crate::core::ai::ai_context_text;
use crate::core::apps::{app_traces, list_installed_apps, InstalledApp, TraceItem};
use crate::core::backend::new_backend;
use crate::core::model::{RegPath, ROOTS};
use crate::core::optimize::fix_for_issue;
use crate::core::structure::{
    build_structure, layout_radial, render_html, render_svg, StructureMap, StructureOptions,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

// ---------- force uninstall (standalone tool) ----------

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum AppSort {
    #[default]
    Name,
    Size,
    InstallDate,
}

#[derive(Default)]
pub struct ForceState {
    pub apps: Vec<InstalledApp>,
    pub loading: bool,
    pub query: String,
    pub sort: AppSort,
    pub selected: Option<usize>,
    pub traces: Vec<TraceItem>,
    receiver: Option<Receiver<Vec<InstalledApp>>>,
}

impl ForceState {
    /// Indices of apps matching the search query, in sort order.
    /// Sorting is stable and total so the list never jumps around.
    pub fn visible(&self) -> Vec<usize> {
        let query = self.query.trim().to_lowercase();
        let mut indices: Vec<usize> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                query.is_empty()
                    || a.display_name.to_lowercase().contains(&query)
                    || a.publisher.to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();
        match self.sort {
            AppSort::Name => indices.sort_by_key(|&i| self.apps[i].display_name.to_lowercase()),
            AppSort::Size => indices.sort_by(|&a, &b| {
                self.apps[b]
                    .estimated_size_kb
                    .cmp(&self.apps[a].estimated_size_kb)
                    .then(
                        self.apps[a]
                            .display_name
                            .to_lowercase()
                            .cmp(&self.apps[b].display_name.to_lowercase()),
                    )
            }),
            AppSort::InstallDate => indices.sort_by(|&a, &b| {
                self.apps[b]
                    .install_epoch()
                    .cmp(&self.apps[a].install_epoch())
                    .then(
                        self.apps[a]
                            .display_name
                            .to_lowercase()
                            .cmp(&self.apps[b].display_name.to_lowercase()),
                    )
            }),
        }
        indices
    }
}

// ---------- structure map ----------

enum MapMsg {
    Progress(usize),
    Done(StructureMap),
}

#[derive(Default)]
pub struct MapState {
    pub map: Option<StructureMap>,
    pub positions: Vec<(f32, f32)>,
    /// false = current subtree, true = five-hive overview.
    pub overview: bool,
    /// Colour by recent modification instead of by hive.
    pub color_by_recency: bool,
    pub loading: bool,
    pub progress: usize,
    pub zoom: f32,
    pub pan: (f32, f32),
    cancel: Arc<AtomicBool>,
    receiver: Option<Receiver<MapMsg>>,
}

impl App {
    // ----- force uninstall -----

    pub fn open_force_uninstall(&mut self) {
        self.show_force = true;
        self.refresh_force_apps();
    }

    pub fn refresh_force_apps(&mut self) {
        let wow64 = self.svc.backend.wow64_32();
        let (tx, rx) = channel::<Vec<InstalledApp>>();
        self.force.receiver = Some(rx);
        self.force.loading = true;
        std::thread::spawn(move || {
            let backend = new_backend(wow64);
            let _ = tx.send(list_installed_apps(&backend));
        });
    }

    pub fn poll_force(&mut self) -> bool {
        let Some(rx) = &self.force.receiver else {
            return false;
        };
        match rx.try_recv() {
            Ok(apps) => {
                self.force.apps = apps;
                self.force.loading = false;
                self.force.receiver = None;
                match self.force.selected {
                    Some(i) if i < self.force.apps.len() => self.select_force_app(i),
                    _ => {
                        self.force.selected = None;
                        self.force.traces.clear();
                    }
                }
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => self.force.loading,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.force.loading = false;
                self.force.receiver = None;
                false
            }
        }
    }

    pub fn select_force_app(&mut self, index: usize) {
        self.force.selected = Some(index);
        self.force.traces = match self.force.apps.get(index) {
            Some(app) => app_traces(&*self.svc.backend, app),
            None => Vec::new(),
        };
    }

    // ----- structure map -----

    pub fn open_map(&mut self) {
        self.show_map = true;
        self.refresh_map();
    }

    pub fn refresh_map(&mut self) {
        self.map.cancel.store(true, Ordering::Relaxed);
        let (roots, title) = if self.map.overview {
            (
                ROOTS.iter().map(|r| RegPath::root(r)).collect::<Vec<_>>(),
                self.i18n.t("map_overview"),
            )
        } else {
            (vec![self.current.clone()], self.current.0.clone())
        };
        let wow64 = self.svc.backend.wow64_32();
        let cancel = Arc::new(AtomicBool::new(false));
        self.map.cancel = cancel.clone();
        let (tx, rx) = channel::<MapMsg>();
        self.map.receiver = Some(rx);
        self.map.loading = true;
        self.map.progress = 0;
        self.map.zoom = 1.0;
        self.map.pan = (0.0, 0.0);
        std::thread::spawn(move || {
            let backend = new_backend(wow64);
            let tx_progress = tx.clone();
            let map = build_structure(
                &backend,
                &roots,
                &title,
                &StructureOptions::default(),
                &cancel,
                &mut |n| {
                    let _ = tx_progress.send(MapMsg::Progress(n));
                },
            );
            let _ = tx.send(MapMsg::Done(map));
        });
    }

    pub fn cancel_map(&mut self) {
        self.map.cancel.store(true, Ordering::Relaxed);
        self.map.receiver = None;
        self.map.loading = false;
    }

    pub fn poll_map(&mut self) -> bool {
        let Some(rx) = &self.map.receiver else {
            return false;
        };
        loop {
            match rx.try_recv() {
                Ok(MapMsg::Progress(n)) => self.map.progress = n,
                Ok(MapMsg::Done(map)) => {
                    self.map.positions = layout_radial(&map);
                    self.map.map = Some(map);
                    self.map.loading = false;
                    self.map.receiver = None;
                    return false;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.map.loading,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.map.loading = false;
                    self.map.receiver = None;
                    return false;
                }
            }
        }
    }

    /// Export the current map as SVG or self-contained HTML into
    /// Documents\RegTool\maps.
    pub fn export_map(&mut self, html: bool) {
        let Some(map) = &self.map.map else { return };
        let note = self.i18n.t("map_truncated");
        let text = if html {
            render_html(map, &self.map.positions, &note)
        } else {
            render_svg(map, &self.map.positions, &note)
        };
        let dir = snapshot_dir()
            .parent()
            .map(|p| p.join("maps"))
            .unwrap_or_else(|| PathBuf::from("maps"));
        let stamp: String = crate::core::journal::now_string()
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        let file = dir.join(format!(
            "structure-map-{stamp}.{}",
            if html { "html" } else { "svg" }
        ));
        match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, text)) {
            Ok(()) => self.set_status(format!("{} {}", self.i18n.t("exported"), file.display())),
            Err(e) => self.set_error(&format!("err_file_write: {e}")),
        }
    }

    // ----- AI context copy -----

    /// JSON + prompt for the current key, ready to paste into any AI.
    pub fn ai_context_current_key(&self) -> String {
        let values = self
            .svc
            .backend
            .list_values(&self.current)
            .unwrap_or_default();
        let subkeys = self
            .svc
            .backend
            .list_subkeys(&self.current)
            .unwrap_or_default();
        let payload = serde_json::json!({
            "path": self.current.0,
            "subkeys": subkeys,
            "values": values.iter().map(|v| serde_json::json!({
                "name": v.name, "type": v.data.type_name(), "data": v.data.display()
            })).collect::<Vec<_>>(),
        });
        ai_context_text(&self.current.0, &payload, &self.i18n.t("ai_prompt_key"))
    }

    /// JSON + prompt for the health report, when one exists.
    pub fn ai_context_health(&self) -> Option<String> {
        let report = self.health.report.as_ref()?;
        let payload = serde_json::json!({
            "score": report.score,
            "checked": report.checked,
            "issues": report.issues.iter().map(|i| serde_json::json!({
                "kind": format!("{:?}", i.kind),
                "severity": format!("{:?}", i.severity),
                "key_path": i.key_path,
                "title": i.title,
                "evidence": i.evidence,
                "fix": {
                    "action": fix_for_issue(i).tag(),
                    "target": fix_for_issue(i).target_label(),
                },
            })).collect::<Vec<_>>(),
        });
        Some(ai_context_text(
            "registry health check",
            &payload,
            &self.i18n.t("ai_prompt_health"),
        ))
    }

    /// JSON + prompt for the app selected in force uninstall.
    pub fn ai_context_selected_app(&self) -> Option<String> {
        let app = self.force.apps.get(self.force.selected?)?;
        let payload = serde_json::json!({
            "name": app.display_name,
            "publisher": app.publisher,
            "version": app.version,
            "install_location": app.install_location,
            "uninstall_string": app.uninstall_string,
            "estimated_size_kb": app.estimated_size_kb,
            "uninstall_key": app.uninstall_key,
            "traces": self.force.traces.iter().map(|t| t.label()).collect::<Vec<_>>(),
        });
        Some(ai_context_text(
            &app.display_name,
            &payload,
            &self.i18n.t("ai_prompt_app"),
        ))
    }
}
