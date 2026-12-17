# Changelog

## 0.3.1 — 2026-12-17

### Fixed
- **Change Trace froze / crashed the app on open.** Root cause: the
  timeline scan correlated every scanned key against every installed
  app, and each correlation re-probed the registry (trace keys,
  autostart values) — millions of registry opens, synchronously on
  the UI thread. Correlation profiles are now built once per app and
  matching is pure string work; registry reads scale linearly with
  keys scanned, not keys × apps. A regression test counts backend
  reads and pins the linear bound.
- The trace scan now runs on a background thread with progress and
  cancellation, like search; opening the window never blocks the UI.
- Timeline and app lists are virtualized (only visible rows render);
  retained events are capped (journal entries always kept).
- Address-bar parsing no longer panics on multi-byte input at the
  `Computer\` prefix boundary.
- Binary value previews are capped at 256 bytes instead of expanding
  whole blobs into hex strings every frame (edit dialog unaffected).
- Search frontier is bounded by the visited-key budget; .reg import
  refuses files over 64 MB instead of reading them whole on the UI
  thread.

### Changed
- Timeline scan bounds are explicit (`TimelineOptions`: max keys,
  max events, max depth) and truncation/cancellation are reported
  in the window instead of silently presenting partial results.

## 0.3.0 — 2026-12-16

- Initial release: browsing/search/editing with read-only-by-default,
  backup-before-write, journal + multi-step undo, import/export
  preview, WOW64 view, change trace with confidence-labelled app
  correlation, force-uninstall with restore-default option,
  zh/en i18n, Fluent-style UI.
