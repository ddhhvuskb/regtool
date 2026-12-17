//! Change timeline: "顺着更改日期往上爬" — climb from a change date
//! up to the app that probably made it.
//!
//! Three evidence sources, strongest first:
//! 1. this tool's own journal (certain: we did it, at this time);
//! 2. key last-write times from the registry itself (when, not who);
//! 3. installed-app inventory correlated by trace/name/date (inference).
use super::apps::{string_values_lower, AppProfile, Confidence, Evidence, InstalledApp};
use super::backend::RegistryBackend;
use super::journal::{Change, Journal};
use super::model::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug)]
pub struct ChangeEvent {
    /// Epoch seconds; journal entries parse from their timestamp string.
    pub epoch: i64,
    pub path: String,
    /// Journal summary or empty for last-write sightings.
    pub summary: String,
    pub confidence: Confidence,
    pub evidence: Evidence,
    /// Index into the installed-apps list, when correlated.
    pub app_index: Option<usize>,
    pub from_journal: bool,
}

fn change_path(change: &Change) -> Option<String> {
    match change {
        Change::SetValue { path, .. }
        | Change::DeleteValue { path, .. }
        | Change::CreateKey { path }
        | Change::DeleteKey { path, .. }
        | Change::RenameValue { path, .. } => Some(path.clone()),
        Change::RenameKey { to, .. } => Some(to.clone()),
        Change::Import { overwritten, .. } => overwritten.first().map(|(p, _, _)| p.clone()),
        Change::Uninstall { app_name, .. } => Some(app_name.clone()),
        Change::Optimize { removed_keys, .. } => removed_keys.first().map(|(p, _)| p.clone()),
    }
}

/// Parse "YYYY-MM-DD HH:MM:SS" (journal format) back to epoch seconds.
pub fn parse_timestamp(s: &str) -> Option<i64> {
    let mut parts = s.split(['-', ' ', ':']);
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    let h: i64 = parts.next().unwrap_or("0").parse().ok()?;
    let m: i64 = parts.next().unwrap_or("0").parse().ok()?;
    let sec: i64 = parts.next().unwrap_or("0").parse().ok()?;
    let date = super::apps::parse_install_date(&format!("{year:04}{month:02}{day:02}"))?;
    Some(date + h * 3600 + m * 60 + sec)
}

/// Bounds for one timeline scan. Every bound exists because the scan
/// runs against a live registry whose size the tool does not control:
/// an unbounded walk (or an unbounded event list handed to the UI)
/// is how this window used to freeze the whole application.
#[derive(Clone, Copy, Debug)]
pub struct TimelineOptions {
    /// Maximum keys visited.
    pub max_keys: usize,
    /// Maximum events retained (newest win; journal entries always kept).
    pub max_events: usize,
    /// Maximum depth below the scan root.
    pub max_depth: usize,
}

impl Default for TimelineOptions {
    fn default() -> Self {
        Self {
            max_keys: 4000,
            max_events: 1000,
            max_depth: 64,
        }
    }
}

pub struct Timeline {
    pub events: Vec<ChangeEvent>,
    pub scanned: usize,
    pub truncated: bool,
    pub cancelled: bool,
}

/// Build the timeline for a subtree: journal entries (certain) merged
/// with key last-write sightings (correlated, labelled by confidence),
/// newest first. Synchronous convenience wrapper; the UI uses
/// [`build_timeline_cancellable`] on a background thread.
#[allow(dead_code)] // core API exercised by tests; UI scans async
pub fn build_timeline(
    backend: &dyn RegistryBackend,
    journal: &Journal,
    apps: &[InstalledApp],
    root: &RegPath,
    cap: usize,
) -> Timeline {
    let opts = TimelineOptions {
        max_keys: cap,
        ..TimelineOptions::default()
    };
    build_timeline_cancellable(
        backend,
        journal,
        apps,
        root,
        &opts,
        &AtomicBool::new(false),
        &mut |_| {},
    )
}

/// Cancellable timeline scan with progress reporting (`on_progress`
/// receives the visited-key count). Correlation profiles are built
/// once up front; the walk itself performs at most three registry
/// reads per key (last-write, subkeys, string values) regardless of
/// how many apps are installed.
pub fn build_timeline_cancellable(
    backend: &dyn RegistryBackend,
    journal: &Journal,
    apps: &[InstalledApp],
    root: &RegPath,
    opts: &TimelineOptions,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(usize),
) -> Timeline {
    let mut events = journal_events(journal);
    let profiles: Vec<AppProfile> = apps
        .iter()
        .map(|app| AppProfile::build(backend, app))
        .collect();
    let any_install_location = profiles.iter().any(AppProfile::has_install_location);

    let mut scanned = 0usize;
    let mut truncated = false;
    let mut cancelled = false;
    // Invariant: scanned + stack.len() <= max_keys, so the frontier
    // can never grow past the budget however wide the hive is.
    let mut stack: Vec<(RegPath, usize)> = vec![(root.clone(), 0)];
    while let Some((path, depth)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        scanned += 1;
        if scanned & 63 == 0 {
            on_progress(scanned);
        }
        if let Some(epoch) = backend.key_last_write(&path) {
            events.push(correlated_event(
                backend,
                &profiles,
                any_install_location,
                &path,
                epoch,
            ));
        }
        if depth >= opts.max_depth {
            truncated = true;
            continue;
        }
        if let Ok(subs) = backend.list_subkeys(&path) {
            let budget = opts.max_keys.saturating_sub(scanned + stack.len());
            if subs.len() > budget {
                truncated = true;
            }
            for sub in subs.into_iter().take(budget) {
                stack.push((path.join(&sub), depth + 1));
            }
        }
    }
    on_progress(scanned);

    events.sort_by_key(|e| std::cmp::Reverse(e.epoch));
    if events.len() > opts.max_events {
        // Journal entries are certain evidence; never drop them for
        // last-write sightings, however old they are.
        let mut kept: Vec<ChangeEvent> = Vec::with_capacity(opts.max_events);
        let mut sightings = 0usize;
        for event in events {
            if event.from_journal {
                kept.push(event);
            } else if sightings < opts.max_events {
                sightings += 1;
                kept.push(event);
            } else {
                truncated = true;
            }
        }
        events = kept;
    }
    Timeline {
        events,
        scanned,
        truncated,
        cancelled,
    }
}

fn journal_events(journal: &Journal) -> Vec<ChangeEvent> {
    journal
        .entries
        .iter()
        .filter(|entry| !entry.undone)
        .filter_map(|entry| {
            change_path(&entry.change).map(|path| ChangeEvent {
                epoch: parse_timestamp(&entry.time).unwrap_or(0),
                path,
                summary: entry.summary.clone(),
                confidence: Confidence::Certain,
                evidence: Evidence::OwnJournal,
                app_index: None,
                from_journal: true,
            })
        })
        .collect()
}

fn correlated_event(
    backend: &dyn RegistryBackend,
    profiles: &[AppProfile],
    any_install_location: bool,
    path: &RegPath,
    epoch: i64,
) -> ChangeEvent {
    // Fetched once per key and shared by every profile.
    let values = if any_install_location {
        string_values_lower(backend, path)
    } else {
        Vec::new()
    };
    let mut best: Option<(Confidence, Evidence, usize)> = None;
    for (i, profile) in profiles.iter().enumerate() {
        let (conf, ev) = profile.correlate(&path.0, Some(epoch), &values);
        if conf > Confidence::Unknown && best.as_ref().is_none_or(|(b, _, _)| conf > *b) {
            best = Some((conf, ev, i));
            if conf == Confidence::Certain {
                break;
            }
        }
    }
    ChangeEvent {
        epoch,
        path: path.0.clone(),
        summary: String::new(),
        confidence: best.map(|(c, _, _)| c).unwrap_or(Confidence::Unknown),
        evidence: best.map(|(_, e, _)| e).unwrap_or(Evidence::None),
        app_index: best.map(|(_, _, i)| i),
        from_journal: false,
    }
}
