# Changelog

## 1.2.0 — 2026-12-17

### Added
- **One-Click Optimization** in the Health Check window: every issue
  gets a checkbox (nothing checked by default), with select
  all / select none and an "Optimize (clean N selected)" button.
  Cleanup mapping: broken or duplicate autostart deletes that
  Run/RunOnce value (the first duplicate is kept); a broken App
  Path deletes that App Paths subkey; a broken uninstaller deletes
  that Uninstall registration subkey; a missing install folder
  clears only the InstallLocation value and keeps the registration
  (stated in the UI; if the broken-uninstaller issue for the same
  app is also selected, the key deletion subsumes the clear).
  Safety: read-only mode blocks with a clear message; a second
  confirmation lists every deletion; affected keys are backed up
  to .reg before anything is deleted and a backup failure aborts
  the batch; items run independently (one failure or an
  already-gone target never stops the rest) with a
  done/failed/skipped summary; the batch is one journal entry and
  undo restores deleted keys (whole subtree), values and cleared
  InstallLocation. The health check re-runs afterwards so the
  score refreshes next to the cleanup result.
- **AI mode**: `health` issues now carry an executable `fix`
  description (action + target), and a new
  `regtool --ai optimize` command prints the cleanup plan as JSON
  (dry-run by default); `--apply` executes through backup+journal
  with dangerous paths still refusing headlessly.

## 1.1.1 — 2026-12-17

### Added
- **Registry Health Check**: one-click scan scoring 0–100. Finds
  autostart entries (Run/RunOnce, incl. WOW6432Node), App Paths and
  uninstall registrations pointing at files that no longer exist,
  missing install folders, and duplicate autostart targets. Every
  issue shows severity and evidence and jumps to its key. Command
  parsing handles quotes, arguments and `%VAR%` expansion; system
  launchers (rundll32, msiexec, …), PATH lookups and unknown env
  vars are skipped rather than flagged — no false positives by
  design. Background thread with progress and cancellation.
- **Snapshot Diff**: capture any subtree to versioned JSON under
  Documents\RegTool\snapshots (bounded: 5000 keys / depth 32,
  truncation recorded in the snapshot), compare against the live
  registry later — added/removed keys, added/removed/modified
  values with old → new (type changes included) — and export a
  Markdown diff report.
- **Standalone Force Uninstall tool**: all installed apps in one
  window, searchable, sortable by name / estimated size / install
  date, with registry traces and uninstall command; runs the same
  two-mode flow (restore defaults / keep config) with per-item
  leftover checks, backup, read-only guard and second confirmation.
- **Structure Map**: radial visualization of the current subtree or
  all five hives (bounded sampling, 600 nodes, truncation stated).
  Node size by subkey+value count, colour by hive or recent
  modification, pan/zoom, hover stats, click to jump; export
  self-contained SVG or HTML.
- **AI Mode** (no AI API, zero cost): `regtool --ai <command>`
  headless JSON interface — search / get / apps / health / trace /
  snapshot-diff; writes are dry-run plans by default and only
  execute with `--apply`, through backup+journal, with dangerous
  paths refusing even then. The GUI copies structured context
  (JSON + prompt) for the current key, health report or selected
  app to paste into any AI. See docs/AI-MODE.md.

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
