//! Recursive registry search. Designed to run on a background thread:
//! cancellable via an AtomicBool, streams hits through a callback,
//! and stops at a result limit so the UI never drowns.
use super::backend::*;
use super::model::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug)]
pub struct Hit {
    pub path: String,
    /// None = the key name itself matched.
    pub value_name: Option<String>,
    pub preview: String,
}

#[derive(Clone, Debug)]
pub struct SearchOptions {
    pub query: String,
    pub match_keys: bool,
    pub match_value_names: bool,
    pub match_data: bool,
    pub case_sensitive: bool,
    pub limit: usize,
    /// Hard cap on visited keys so a whole-hive scan stays bounded.
    pub max_visited: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            match_keys: true,
            match_value_names: true,
            match_data: true,
            case_sensitive: false,
            limit: 1000,
            max_visited: 500_000,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchStats {
    pub visited: usize,
    pub hits: usize,
    pub cancelled: bool,
    pub limit_reached: bool,
    pub errors: usize,
}

/// Depth-first search from each start path. `on_hit` returns false to stop.
/// Inaccessible keys are counted in `errors`, never abort the scan.
pub fn search<B: RegistryBackend>(
    backend: &B,
    starts: &[RegPath],
    opts: &SearchOptions,
    cancel: &AtomicBool,
    on_hit: &mut dyn FnMut(Hit) -> bool,
) -> SearchStats {
    let mut stats = SearchStats::default();
    let query = if opts.case_sensitive {
        opts.query.clone()
    } else {
        opts.query.to_lowercase()
    };
    if query.is_empty() {
        return stats;
    }
    let matches = |haystack: &str| -> bool {
        if opts.case_sensitive {
            haystack.contains(&query)
        } else {
            haystack.to_lowercase().contains(&query)
        }
    };

    let mut stack: Vec<RegPath> = starts.to_vec();
    while let Some(path) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            stats.cancelled = true;
            break;
        }
        if stats.hits >= opts.limit || stats.visited >= opts.max_visited {
            stats.limit_reached = true;
            break;
        }
        stats.visited += 1;

        if opts.match_keys && !path.is_root() && matches(path.name()) {
            stats.hits += 1;
            if !on_hit(Hit {
                path: path.0.clone(),
                value_name: None,
                preview: path.name().to_string(),
            }) {
                stats.cancelled = true;
                break;
            }
            if stats.hits >= opts.limit {
                stats.limit_reached = true;
                break;
            }
        }

        if opts.match_value_names || opts.match_data {
            match backend.list_values(&path) {
                Ok(values) => {
                    for v in values {
                        let name_hit = opts.match_value_names && matches(&v.name);
                        let data_hit = opts.match_data && matches(&v.data.display());
                        if name_hit || data_hit {
                            stats.hits += 1;
                            let keep_going = on_hit(Hit {
                                path: path.0.clone(),
                                value_name: Some(v.name.clone()),
                                preview: format!("{} = {}", v.display_name(), v.data.display()),
                            });
                            if !keep_going {
                                stats.cancelled = true;
                                return stats;
                            }
                            if stats.hits >= opts.limit {
                                stats.limit_reached = true;
                                return stats;
                            }
                        }
                    }
                }
                Err(_) => stats.errors += 1,
            }
        }

        match backend.list_subkeys(&path) {
            Ok(subs) => {
                // Bounded frontier, same invariant as the timeline
                // scan: visited + stack never exceeds max_visited,
                // however wide a hive is. Reverse so traversal
                // order stays alphabetical.
                let budget = opts.max_visited.saturating_sub(stats.visited + stack.len());
                if subs.len() > budget {
                    stats.limit_reached = true;
                }
                for sub in subs.iter().take(budget).rev() {
                    stack.push(path.join(sub));
                }
            }
            Err(_) => stats.errors += 1,
        }
    }
    stats
}
