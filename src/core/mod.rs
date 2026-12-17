//! Pure logic layer: no egui, no UI state. Everything here is unit-tested
//! against the in-memory backend.
pub mod ai;
pub mod apps;
pub mod backend;
pub mod backend_windows;
pub mod elevate;
pub mod health;
pub mod journal;
pub mod model;
pub mod optimize;
pub mod regfile;
pub mod search;
pub mod service;
pub mod service_import;
pub mod service_optimize;
pub mod service_uninstall;
pub mod snapshot;
pub mod structure;
pub mod timeline;
pub mod uninstall;
pub mod validate;
