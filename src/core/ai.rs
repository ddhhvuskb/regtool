//! AI mode: a headless, structured interface for external AI tools.
//! No AI API is called and no key is needed — RegTool only emits
//! JSON that the user (or their agent) can feed to any model.
//!
//! Safety contract: read commands never write. Write commands are
//! dry-run by default and return the plan as JSON; only an explicit
//! `--apply` executes, and even then through `core::service`
//! (backup-before-write + journal), exactly like the GUI.
use super::apps::list_installed_apps;
use super::backend::RegistryBackend;
use super::health::{run_health_check, system_env, system_exists};
use super::model::*;
use super::optimize::{fix_for_issue, plan_from_issues};
use super::search::{search, SearchOptions};
use super::service::Service;
use super::snapshot::{capture_snapshot, diff_snapshots, Snapshot, SnapshotOptions};
use super::timeline::{build_timeline_cancellable, TimelineOptions};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, PartialEq)]
pub enum AiCommand {
    Search {
        query: String,
        root: Option<String>,
        limit: usize,
    },
    Get {
        path: String,
    },
    Apps,
    Health,
    Optimize {
        apply: bool,
    },
    Trace {
        root: Option<String>,
    },
    SnapshotDiff {
        file: String,
    },
    SetValue {
        path: String,
        name: String,
        kind: String,
        value: String,
        apply: bool,
    },
    DeleteValue {
        path: String,
        name: String,
        apply: bool,
    },
}

pub const USAGE: &str = "usage: regtool --ai <search|get|apps|health|optimize|trace|snapshot-diff|set|delete-value> [args] [--apply]";

/// Hand-rolled argument parsing (no new dependencies). `args` is
/// everything after `--ai`.
pub fn parse_args(args: &[String]) -> Result<AiCommand, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut root: Option<String> = None;
    let mut limit = 200usize;
    let mut apply = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--apply" => apply = true,
            "--root" => {
                i += 1;
                root = Some(args.get(i).cloned().ok_or(USAGE)?);
            }
            "--limit" => {
                i += 1;
                limit = args.get(i).and_then(|v| v.parse().ok()).ok_or(USAGE)?;
            }
            other if other.starts_with("--") => return Err(USAGE.into()),
            other => positional.push(other.to_string()),
        }
        i += 1;
    }
    let (cmd, rest) = positional.split_first().ok_or(USAGE)?;
    match cmd.as_str() {
        "search" if rest.len() == 1 => Ok(AiCommand::Search {
            query: rest[0].clone(),
            root,
            limit: limit.clamp(1, 5000),
        }),
        "get" if rest.len() == 1 => Ok(AiCommand::Get {
            path: rest[0].clone(),
        }),
        "apps" if rest.is_empty() => Ok(AiCommand::Apps),
        "health" if rest.is_empty() => Ok(AiCommand::Health),
        "optimize" if rest.is_empty() => Ok(AiCommand::Optimize { apply }),
        "trace" if rest.is_empty() => Ok(AiCommand::Trace { root }),
        "snapshot-diff" if rest.len() == 1 => Ok(AiCommand::SnapshotDiff {
            file: rest[0].clone(),
        }),
        // set <path> <name> <sz|expand|multi|dword|qword|binary> <value>
        "set" if rest.len() == 4 => Ok(AiCommand::SetValue {
            path: rest[0].clone(),
            name: rest[1].clone(),
            kind: rest[2].clone(),
            value: rest[3].clone(),
            apply,
        }),
        "delete-value" if rest.len() == 2 => Ok(AiCommand::DeleteValue {
            path: rest[0].clone(),
            name: rest[1].clone(),
            apply,
        }),
        _ => Err(USAGE.into()),
    }
}

fn parse_path(raw: &str) -> Result<RegPath, String> {
    RegPath::parse(raw).ok_or_else(|| "err_unknown_root".to_string())
}

fn value_json(name: &str, data: &ValueData) -> Value {
    json!({
        "name": name,
        "type": data.type_name(),
        "data": data.display(),
    })
}

fn parse_typed_value(kind: &str, value: &str) -> Result<ValueData, String> {
    let template = match kind.to_lowercase().as_str() {
        "sz" => ValueData::Sz(String::new()),
        "expand" => ValueData::ExpandSz(String::new()),
        "multi" => ValueData::MultiSz(Vec::new()),
        "dword" => ValueData::Dword(0),
        "qword" => ValueData::Qword(0),
        "binary" => ValueData::Binary(Vec::new()),
        _ => return Err("err_value_type".into()),
    };
    super::validate::parse_like(&template, value).map_err(|e| e.to_string())
}

/// Executable fix description for one health issue, so an AI
/// caller sees exactly what `optimize --apply` would do.
fn fix_json(issue: &super::health::HealthIssue) -> Value {
    let action = fix_for_issue(issue);
    json!({
        "action": action.tag(),
        "target": action.target_label(),
        "key_path": action.key_path(),
        "dangerous": action.is_dangerous(),
    })
}

/// Execute one command against the service and return the JSON
/// document to print. Errors are returned as `{"ok":false,...}`
/// documents, not process failures, so callers can always parse.
pub fn execute<B: RegistryBackend>(svc: &mut Service<B>, cmd: &AiCommand) -> Value {
    match execute_inner(svc, cmd) {
        Ok(mut doc) => {
            if let Some(obj) = doc.as_object_mut() {
                obj.insert("ok".into(), json!(true));
            }
            doc
        }
        Err(e) => json!({"ok": false, "error": e}),
    }
}

fn execute_inner<B: RegistryBackend>(
    svc: &mut Service<B>,
    cmd: &AiCommand,
) -> Result<Value, String> {
    match cmd {
        AiCommand::Search { query, root, limit } => {
            let starts = match root {
                Some(r) => vec![parse_path(r)?],
                None => ROOTS.iter().map(|r| RegPath::root(r)).collect(),
            };
            let opts = SearchOptions {
                query: query.clone(),
                limit: *limit,
                ..SearchOptions::default()
            };
            let mut hits = Vec::new();
            let stats = search(
                &svc.backend,
                &starts,
                &opts,
                &AtomicBool::new(false),
                &mut |hit| {
                    hits.push(json!({
                        "path": hit.path,
                        "value_name": hit.value_name,
                        "preview": hit.preview,
                    }));
                    true
                },
            );
            Ok(json!({
                "command": "search",
                "query": query,
                "hits": hits,
                "visited": stats.visited,
                "limit_reached": stats.limit_reached,
            }))
        }
        AiCommand::Get { path } => {
            let path = parse_path(path)?;
            if !svc.backend.key_exists(&path) {
                return Err("err_path_not_found".into());
            }
            let subkeys = svc.backend.list_subkeys(&path).unwrap_or_default();
            let values = svc.backend.list_values(&path).unwrap_or_default();
            Ok(json!({
                "command": "get",
                "path": path.0,
                "subkeys": subkeys,
                "values": values.iter().map(|v| value_json(&v.name, &v.data)).collect::<Vec<_>>(),
                "last_write_epoch": svc.backend.key_last_write(&path),
            }))
        }
        AiCommand::Apps => {
            let apps = list_installed_apps(&svc.backend);
            Ok(json!({
                "command": "apps",
                "apps": apps.iter().map(|a| json!({
                    "name": a.display_name,
                    "publisher": a.publisher,
                    "version": a.version,
                    "install_date": a.install_date,
                    "install_location": a.install_location,
                    "uninstall_string": a.uninstall_string,
                    "estimated_size_kb": a.estimated_size_kb,
                    "uninstall_key": a.uninstall_key,
                    "system_core": a.is_system_core,
                })).collect::<Vec<_>>(),
            }))
        }
        AiCommand::Health => {
            let report = run_health_check(
                &svc.backend,
                &system_exists,
                &system_env,
                &AtomicBool::new(false),
                &mut |_| {},
            );
            Ok(json!({
                "command": "health",
                "score": report.score,
                "checked": report.checked,
                "truncated": report.truncated,
                "issues": report.issues.iter().map(|i| json!({
                    "kind": format!("{:?}", i.kind),
                    "severity": format!("{:?}", i.severity),
                    "key_path": i.key_path,
                    "title": i.title,
                    "evidence": i.evidence,
                    "detail": i.detail,
                    "fix": fix_json(i),
                })).collect::<Vec<_>>(),
            }))
        }
        AiCommand::Optimize { apply } => {
            let report = run_health_check(
                &svc.backend,
                &system_exists,
                &system_env,
                &AtomicBool::new(false),
                &mut |_| {},
            );
            let plan = plan_from_issues(report.issues.iter());
            let items: Vec<Value> = plan
                .iter()
                .map(|item| {
                    json!({
                        "kind": format!("{:?}", item.kind),
                        "title": item.title,
                        "evidence": item.evidence,
                        "action": item.action.tag(),
                        "target": item.action.target_label(),
                        "dangerous": item.action.is_dangerous(),
                    })
                })
                .collect();
            let mut doc = json!({
                "command": "optimize",
                "dry_run": !apply,
                "score_before": report.score,
                "checked": report.checked,
                "plan": items,
            });
            if !apply {
                return Ok(doc);
            }
            // Explicit --apply: backup+journal via service, and
            // dangerous targets refuse headlessly (confirmed=false).
            svc.edit_mode = true;
            let outcome = svc.optimize(plan, false)?;
            doc["applied"] = json!(true);
            doc["backups"] = json!(outcome.backups);
            doc["outcomes"] = json!(outcome
                .outcomes
                .iter()
                .map(|o| json!({
                    "title": o.item.title,
                    "action": o.item.action.tag(),
                    "target": o.item.action.target_label(),
                    "status": o.status.tag(),
                    "reason": o.reason,
                }))
                .collect::<Vec<_>>());
            Ok(doc)
        }
        AiCommand::Trace { root } => {
            let root = match root {
                Some(r) => parse_path(r)?,
                None => RegPath::root("HKEY_LOCAL_MACHINE"),
            };
            let apps = list_installed_apps(&svc.backend);
            let timeline = build_timeline_cancellable(
                &svc.backend,
                &svc.journal,
                &apps,
                &root,
                &TimelineOptions::default(),
                &AtomicBool::new(false),
                &mut |_| {},
            );
            Ok(json!({
                "command": "trace",
                "root": root.0,
                "scanned": timeline.scanned,
                "truncated": timeline.truncated,
                "events": timeline.events.iter().map(|e| json!({
                    "epoch": e.epoch,
                    "path": e.path,
                    "summary": e.summary,
                    "confidence": format!("{:?}", e.confidence),
                    "app": e.app_index.and_then(|i| apps.get(i)).map(|a| a.display_name.clone()),
                    "from_journal": e.from_journal,
                })).collect::<Vec<_>>(),
            }))
        }
        AiCommand::SnapshotDiff { file } => {
            let text =
                std::fs::read_to_string(file).map_err(|e| format!("err_snapshot_read: {e}"))?;
            let old = Snapshot::from_json(&text)?;
            let root = parse_path(&old.root)?;
            let new = capture_snapshot(
                &svc.backend,
                &root,
                &SnapshotOptions::default(),
                &AtomicBool::new(false),
                &mut |_| {},
            );
            let diff = diff_snapshots(&old, &new);
            Ok(json!({
                "command": "snapshot-diff",
                "root": old.root,
                "snapshot_created_at": old.created_at,
                "truncated": old.truncated || new.truncated,
                "added_keys": diff.added_keys,
                "removed_keys": diff.removed_keys,
                "value_changes": diff.value_changes.iter().map(|c| json!({
                    "path": c.path,
                    "name": c.name,
                    "kind": format!("{:?}", c.kind),
                    "old": c.old.as_ref().map(|d| json!({"type": d.type_name(), "data": d.display()})),
                    "new": c.new.as_ref().map(|d| json!({"type": d.type_name(), "data": d.display()})),
                })).collect::<Vec<_>>(),
            }))
        }
        AiCommand::SetValue {
            path,
            name,
            kind,
            value,
            apply,
        } => {
            let path = parse_path(path)?;
            let data = parse_typed_value(kind, value)?;
            let current = svc.backend.get_value(&path, name).unwrap_or(None);
            let plan = json!({
                "command": "set",
                "dry_run": !apply,
                "path": path.0,
                "name": name,
                "current": current.as_ref().map(|d| json!({"type": d.type_name(), "data": d.display()})),
                "planned": {"type": data.type_name(), "data": data.display()},
                "dangerous": path.is_dangerous(),
            });
            if !apply {
                return Ok(plan);
            }
            // Explicit --apply: same guards as the GUI. Dangerous
            // paths still refuse — an AI caller must not be able to
            // confirm its way past them headlessly.
            svc.edit_mode = true;
            svc.set_value(&path, name, data, false)?;
            let mut doc = plan;
            doc["applied"] = json!(true);
            Ok(doc)
        }
        AiCommand::DeleteValue { path, name, apply } => {
            let path = parse_path(path)?;
            let current = svc.backend.get_value(&path, name).unwrap_or(None);
            let plan = json!({
                "command": "delete-value",
                "dry_run": !apply,
                "path": path.0,
                "name": name,
                "current": current.as_ref().map(|d| json!({"type": d.type_name(), "data": d.display()})),
                "dangerous": path.is_dangerous(),
            });
            if !apply {
                return Ok(plan);
            }
            svc.edit_mode = true;
            svc.delete_value(&path, name, false)?;
            let mut doc = plan;
            doc["applied"] = json!(true);
            Ok(doc)
        }
    }
}

/// Structured context for the GUI "copy for AI" action: the JSON
/// payload plus a short instruction prompt, ready to paste into
/// any AI chat. `subject` describes what the payload is about.
pub fn ai_context_text(subject: &str, payload: &Value, prompt: &str) -> String {
    format!(
        "{prompt}\n\nSubject: {subject}\n\n```json\n{}\n```\n",
        serde_json::to_string_pretty(payload).unwrap_or_default()
    )
}
