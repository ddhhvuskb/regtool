//! Background search: runs core::search on its own thread with its own
//! backend instance, streams hits over a channel, supports cancellation.
//! The UI polls `poll()` each frame; it never blocks on the registry.
use crate::core::backend::new_backend;
use crate::core::model::{RegPath, ROOTS};
use crate::core::search::{search, Hit, SearchOptions, SearchStats};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

pub enum SearchMsg {
    Hit(Hit),
    Done(SearchStats),
}

pub struct SearchTask {
    pub hits: Vec<Hit>,
    pub running: bool,
    pub stats: Option<SearchStats>,
    cancel: Arc<AtomicBool>,
    receiver: Option<Receiver<SearchMsg>>,
    /// Incremented per run so stale messages from an old search are dropped.
    generation: u64,
}

impl Default for SearchTask {
    fn default() -> Self {
        Self {
            hits: Vec::new(),
            running: false,
            stats: None,
            cancel: Arc::new(AtomicBool::new(false)),
            receiver: None,
            generation: 0,
        }
    }
}

impl SearchTask {
    pub fn start(
        &mut self,
        current: &RegPath,
        all_hives: bool,
        mut opts: SearchOptions,
        wow64_32: bool,
    ) {
        self.cancel();
        self.generation += 1;
        self.hits.clear();
        self.stats = None;
        if opts.query.trim().is_empty() {
            self.running = false;
            return;
        }
        opts.query = opts.query.trim().to_string();
        let starts: Vec<RegPath> = if all_hives {
            ROOTS.iter().map(|r| RegPath::root(r)).collect()
        } else {
            vec![current.clone()]
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        let (tx, rx) = channel::<SearchMsg>();
        self.receiver = Some(rx);
        self.running = true;
        std::thread::spawn(move || {
            let backend = new_backend(wow64_32);
            let tx_hits = tx.clone();
            let stats = search(&backend, &starts, &opts, &cancel, &mut |hit| {
                tx_hits.send(SearchMsg::Hit(hit)).is_ok()
            });
            let _ = tx.send(SearchMsg::Done(stats));
        });
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.receiver = None;
        self.running = false;
    }

    pub fn clear(&mut self) {
        self.cancel();
        self.hits.clear();
        self.stats = None;
    }

    /// Drain pending messages. Returns true while still running
    /// (caller should request a repaint).
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.receiver else {
            return false;
        };
        loop {
            match rx.try_recv() {
                Ok(SearchMsg::Hit(hit)) => self.hits.push(hit),
                Ok(SearchMsg::Done(stats)) => {
                    self.stats = Some(stats);
                    self.running = false;
                    self.receiver = None;
                    return false;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.running,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.running = false;
                    self.receiver = None;
                    return false;
                }
            }
        }
    }
}
