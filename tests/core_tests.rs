//! Core logic tests against the in-memory backend (no Windows needed).
#[path = "../src/core/mod.rs"]
#[allow(dead_code)] // shim includes the whole core; tests use a subset
mod core;
#[path = "../src/i18n/mod.rs"]
#[allow(dead_code)]
mod i18n;

use core::backend::*;
use core::model::*;
use core::regfile::{self, RegEntry};
use core::search::{search, SearchOptions};
use core::service::Service;
use core::validate;
use std::sync::atomic::AtomicBool;

fn svc() -> Service<MemoryBackend> {
    let mut s = Service::new(MemoryBackend::demo());
    s.auto_backup = false;
    s
}

fn demo_path() -> RegPath {
    RegPath("HKEY_CURRENT_USER\\Software\\RegToolDemo".into())
}

// ---------- guards & safety ----------

#[test]
fn read_only_guard_blocks_every_write() {
    let mut s = svc();
    let p = demo_path();
    assert_eq!(
        s.set_value(&p, "X", ValueData::Dword(1), true).unwrap_err(),
        "err_read_only"
    );
    assert!(s.delete_value(&p, "Version", true).is_err());
    assert!(s.create_key(&p.join("Sub"), true).is_err());
    assert!(s.delete_key(&p, true).is_err());
    assert!(s.rename_value(&p, "Version", "V2", true).is_err());
    assert!(s.rename_key(&p, "Renamed", true).is_err());
    let entries = regfile::parse_reg(
        "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Software\\X]\n\"A\"=dword:00000001\n",
    )
    .unwrap();
    assert!(s.apply_import(&entries, true).is_err());
    s.edit_mode = true;
    assert!(s.set_value(&p, "X", ValueData::Dword(1), true).is_ok());
}

#[test]
fn dangerous_paths_need_confirmation_and_match_segments() {
    let mut s = svc();
    s.edit_mode = true;
    for path in [
        "HKEY_LOCAL_MACHINE\\SYSTEM\\Setup",
        "HKEY_LOCAL_MACHINE\\SAM\\Domains",
        "HKEY_LOCAL_MACHINE\\SECURITY\\Policy",
        "HKEY_LOCAL_MACHINE\\BCD00000000\\Objects",
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon",
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\Microsoft",
        "HKEY_USERS\\.DEFAULT\\Software",
    ] {
        let p = RegPath(path.into());
        assert!(p.is_dangerous(), "{path} should be dangerous");
        assert_eq!(
            s.set_value(&p, "X", ValueData::Dword(1), false)
                .unwrap_err(),
            "err_dangerous"
        );
    }
    // Segment-aware: SYSTEMATIC is not SYSTEM.
    assert!(!RegPath("HKEY_LOCAL_MACHINE\\SYSTEMATIC\\X".into()).is_dangerous());
    assert!(!RegPath("HKEY_CURRENT_USER\\Software\\System".into()).is_dangerous());
}

#[test]
fn backup_failure_blocks_the_write() {
    let mut s = svc();
    s.edit_mode = true;
    s.auto_backup = true;
    // A regular file where the backup directory should be: create_dir_all
    // and the subsequent write both fail.
    let blocker = std::env::temp_dir().join("regtool-backup-blocker");
    std::fs::write(&blocker, b"x").unwrap();
    s.backup_dir = blocker.join("sub");
    let p = demo_path();
    let err = s
        .set_value(&p, "LaunchCount", ValueData::Dword(100), true)
        .unwrap_err();
    assert!(err.starts_with("err_backup_failed"), "got {err}");
    // The value must be untouched.
    assert_eq!(
        s.backend.get_value(&p, "LaunchCount").unwrap(),
        Some(ValueData::Dword(42))
    );
    assert_eq!(s.journal.entries.len(), 0);
}

#[test]
fn backup_file_is_written_before_change() {
    let mut s = svc();
    s.edit_mode = true;
    s.auto_backup = true;
    s.backup_dir = std::env::temp_dir().join("regtool-test-backups");
    let p = demo_path();
    s.set_value(&p, "LaunchCount", ValueData::Dword(7), true)
        .unwrap();
    let backup = s.journal.entries[0].backup_file.clone().unwrap();
    let text = std::fs::read_to_string(&backup).unwrap();
    assert!(
        text.contains("LaunchCount"),
        "backup holds old state: {text}"
    );
    assert!(text.contains("dword:0000002a"), "old value 42 in backup");
    let _ = std::fs::remove_file(backup);
}

// ---------- undo / journal ----------

#[test]
fn undo_restores_set_delete_create() {
    let mut s = svc();
    s.edit_mode = true;
    let p = demo_path();
    s.set_value(&p, "LaunchCount", ValueData::Dword(99), true)
        .unwrap();
    s.undo().unwrap();
    assert_eq!(
        s.backend.get_value(&p, "LaunchCount").unwrap(),
        Some(ValueData::Dword(42))
    );
    s.delete_value(&p, "Version", true).unwrap();
    s.undo().unwrap();
    assert_eq!(
        s.backend.get_value(&p, "Version").unwrap(),
        Some(ValueData::Sz("0.2.0".into()))
    );
    // New value creation undoes to absence.
    s.set_value(&p, "BrandNew", ValueData::Sz("x".into()), true)
        .unwrap();
    s.undo().unwrap();
    assert_eq!(s.backend.get_value(&p, "BrandNew").unwrap(), None);
}

#[test]
fn undo_delete_key_restores_whole_subtree() {
    let mut s = svc();
    s.edit_mode = true;
    let p = demo_path();
    s.set_value(&p.join("Nested"), "Deep", ValueData::Dword(5), true)
        .unwrap();
    s.delete_key(&p, true).unwrap();
    assert!(!s.backend.key_exists(&p));
    s.undo().unwrap();
    assert_eq!(
        s.backend.get_value(&p, "Version").unwrap(),
        Some(ValueData::Sz("0.2.0".into()))
    );
    assert_eq!(
        s.backend.get_value(&p.join("Nested"), "Deep").unwrap(),
        Some(ValueData::Dword(5))
    );
}

#[test]
fn undo_to_steps_back_multiple_entries() {
    let mut s = svc();
    s.edit_mode = true;
    let p = demo_path();
    s.set_value(&p, "A", ValueData::Dword(1), true).unwrap();
    s.set_value(&p, "B", ValueData::Dword(2), true).unwrap();
    s.set_value(&p, "C", ValueData::Dword(3), true).unwrap();
    // Undo to the first entry: all three are reverted.
    assert_eq!(s.undo_to(0).unwrap(), 3);
    for name in ["A", "B", "C"] {
        assert_eq!(s.backend.get_value(&p, name).unwrap(), None);
    }
    assert_eq!(s.journal.undoable_count(), 0);
    assert!(s.undo().is_err());
}

#[test]
fn rename_value_and_key_with_undo() {
    let mut s = svc();
    s.edit_mode = true;
    let p = demo_path();
    s.rename_value(&p, "Version", "VersionRenamed", true)
        .unwrap();
    assert_eq!(s.backend.get_value(&p, "Version").unwrap(), None);
    assert_eq!(
        s.backend.get_value(&p, "VersionRenamed").unwrap(),
        Some(ValueData::Sz("0.2.0".into()))
    );
    s.undo().unwrap();
    assert!(s.backend.get_value(&p, "Version").unwrap().is_some());

    // Renaming onto an existing value is refused.
    assert!(s.rename_value(&p, "Version", "LaunchCount", true).is_err());
    // Default value cannot be renamed.
    assert!(s.rename_value(&p, "", "X", true).is_err());

    let new_path = s.rename_key(&p, "RegToolRenamed", true).unwrap();
    assert!(s.backend.key_exists(&new_path));
    assert!(s.backend.key_exists(&new_path.join("Nested")));
    assert!(!s.backend.key_exists(&p));
    s.undo().unwrap();
    assert!(s.backend.key_exists(&p));
    assert!(s.backend.key_exists(&p.join("Nested")));
}

// ---------- validation ----------

#[test]
fn dword_validation_rejects_overflow_and_garbage() {
    assert_eq!(validate::parse_dword("4294967295").unwrap(), u32::MAX);
    assert_eq!(validate::parse_dword("0xffffffff").unwrap(), u32::MAX);
    assert_eq!(validate::parse_dword("0").unwrap(), 0);
    assert!(validate::parse_dword("4294967296").is_err()); // would truncate
    assert!(validate::parse_dword("0x100000000").is_err());
    assert!(validate::parse_dword("-1").is_err());
    assert!(validate::parse_dword("12.5").is_err());
    assert!(validate::parse_dword("").is_err());
    assert!(validate::parse_dword("0x").is_err());
    assert!(validate::parse_dword("abc").is_err());
}

#[test]
fn qword_and_binary_and_multi_validation() {
    assert_eq!(
        validate::parse_qword("18446744073709551615").unwrap(),
        u64::MAX
    );
    assert!(validate::parse_qword("18446744073709551616").is_err());
    assert_eq!(
        validate::parse_binary("de ad,be ef").unwrap(),
        vec![0xde, 0xad, 0xbe, 0xef]
    );
    assert_eq!(validate::parse_binary("deadbeef").unwrap().len(), 4);
    assert_eq!(validate::parse_binary("").unwrap().len(), 0);
    assert!(validate::parse_binary("dea").is_err()); // odd nibbles
    assert!(validate::parse_binary("zz").is_err());
    assert_eq!(
        validate::parse_multi("a\n\nb\n\n").unwrap(),
        vec!["a".to_string(), String::new(), "b".to_string()]
    );
    assert!(validate::parse_like(&ValueData::Sz(String::new()), "a\0b").is_err());
}

// ---------- path parsing ----------

#[test]
fn address_bar_normalization() {
    assert_eq!(
        RegPath::parse("hkcu\\software").unwrap().0,
        "HKEY_CURRENT_USER\\software"
    );
    assert_eq!(
        RegPath::parse("Computer\\HKEY_LOCAL_MACHINE\\SOFTWARE\\")
            .unwrap()
            .0,
        "HKEY_LOCAL_MACHINE\\SOFTWARE"
    );
    assert_eq!(
        RegPath::parse("\"HKLM/SOFTWARE/Microsoft\"").unwrap().0,
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft"
    );
    assert!(RegPath::parse("HKEY_NOPE\\X").is_none());
    assert!(RegPath::parse("").is_none());
    assert!(RegPath::parse("Software").is_none());
}

// ---------- .reg files ----------

#[test]
fn reg_export_parse_roundtrip_all_types() {
    let keys = vec![(
        "HKEY_CURRENT_USER\\Software\\Demo".to_string(),
        vec![
            RegValue {
                name: String::new(),
                data: ValueData::Sz("default".into()),
            },
            RegValue {
                name: "S".into(),
                data: ValueData::Sz("a\"b\\c".into()),
            },
            RegValue {
                name: "D".into(),
                data: ValueData::Dword(0xdead),
            },
            RegValue {
                name: "Q".into(),
                data: ValueData::Qword(123456789),
            },
            RegValue {
                name: "B".into(),
                data: ValueData::Binary(vec![1, 2, 255]),
            },
            RegValue {
                name: "M".into(),
                data: ValueData::MultiSz(vec!["x".into(), "y".into()]),
            },
            RegValue {
                name: "E".into(),
                data: ValueData::ExpandSz("%PATH%".into()),
            },
            RegValue {
                name: "N".into(),
                data: ValueData::None,
            },
        ],
    )];
    let text = regfile::export_reg(&keys);
    let parsed = regfile::parse_reg(&text).unwrap();
    match &parsed[0] {
        RegEntry::SetKey { values, .. } => assert_eq!(*values, keys[0].1),
        other => panic!("expected SetKey, got {other:?}"),
    }
}

#[test]
fn reg_parse_delete_markers_and_preview() {
    let text = "Windows Registry Editor Version 5.00\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\Demo]\r\n\
        \"Keep\"=\"1\"\r\n\"Gone\"=-\r\n\r\n\
        [-HKEY_CURRENT_USER\\Software\\Old]\r\n";
    let entries = regfile::parse_reg(text).unwrap();
    let preview = regfile::preview(&entries);
    assert_eq!(preview.keys_to_set, 1);
    assert_eq!(preview.values_to_set, 1);
    assert_eq!(preview.values_to_delete, 1);
    assert_eq!(preview.keys_to_delete, 1);
    // Garbage is an error, never silently skipped.
    assert!(regfile::parse_reg("[HKEY_CURRENT_USER\\X]\n\"A\"=bogus:1\n").is_err());
    assert!(regfile::parse_reg("\"A\"=\"1\"\n").is_err());
}

#[test]
fn reg_decode_utf16le() {
    let text =
        "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\X]\r\n\"A\"=\"中文\"\r\n";
    let mut bytes = vec![0xff, 0xfe];
    for u in text.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let decoded = regfile::decode_reg_bytes(&bytes);
    let entries = regfile::parse_reg(&decoded).unwrap();
    assert_eq!(entries.len(), 1);
}

#[test]
fn import_applies_as_one_undoable_unit() {
    let mut s = svc();
    s.edit_mode = true;
    let p = demo_path();
    let text = format!(
        "Windows Registry Editor Version 5.00\n\n\
         [{}]\n\"Version\"=\"9.9.9\"\n\"LaunchCount\"=-\n\n\
         [HKEY_CURRENT_USER\\Software\\BrandNewKey]\n\"A\"=dword:00000001\n",
        p.0
    );
    let (entries, preview) = s.preview_import(&text).unwrap();
    assert_eq!(preview.values_to_set, 2);
    assert_eq!(preview.values_to_delete, 1);
    let journal_before = s.journal.entries.len();
    s.apply_import(&entries, true).unwrap();
    assert_eq!(s.journal.entries.len(), journal_before + 1);
    assert_eq!(
        s.backend.get_value(&p, "Version").unwrap(),
        Some(ValueData::Sz("9.9.9".into()))
    );
    assert_eq!(s.backend.get_value(&p, "LaunchCount").unwrap(), None);
    // One undo reverts everything, including the created key.
    s.undo().unwrap();
    assert_eq!(
        s.backend.get_value(&p, "Version").unwrap(),
        Some(ValueData::Sz("0.2.0".into()))
    );
    assert_eq!(
        s.backend.get_value(&p, "LaunchCount").unwrap(),
        Some(ValueData::Dword(42))
    );
    assert!(!s
        .backend
        .key_exists(&RegPath("HKEY_CURRENT_USER\\Software\\BrandNewKey".into())));
}

#[test]
fn import_dangerous_aborts_before_any_write() {
    let mut s = svc();
    s.edit_mode = true;
    let text = "Windows Registry Editor Version 5.00\n\n\
        [HKEY_CURRENT_USER\\Software\\Safe]\n\"A\"=dword:00000001\n\n\
        [HKEY_LOCAL_MACHINE\\SYSTEM\\Setup]\n\"B\"=dword:00000002\n";
    let (entries, preview) = s.preview_import(text).unwrap();
    assert_eq!(preview.dangerous_paths.len(), 1);
    assert_eq!(
        s.apply_import(&entries, false).unwrap_err(),
        "err_dangerous"
    );
    // The safe key listed first must not have been written either.
    assert!(!s
        .backend
        .key_exists(&RegPath("HKEY_CURRENT_USER\\Software\\Safe".into())));
}

// ---------- search ----------

#[test]
fn search_matches_keys_values_data_with_options() {
    let b = MemoryBackend::demo();
    let root = RegPath::root("HKEY_CURRENT_USER");
    let cancel = AtomicBool::new(false);
    let run = |opts: SearchOptions| {
        let mut hits = Vec::new();
        let stats = search(&b, std::slice::from_ref(&root), &opts, &cancel, &mut |h| {
            hits.push(h);
            true
        });
        (hits, stats)
    };
    let (hits, _) = run(SearchOptions {
        query: "launchcount".into(),
        ..Default::default()
    });
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].value_name.as_deref(), Some("LaunchCount"));

    let (hits, _) = run(SearchOptions {
        query: "regtooldemo".into(),
        match_value_names: false,
        match_data: false,
        ..Default::default()
    });
    assert!(hits.iter().all(|h| h.value_name.is_none()));
    assert!(!hits.is_empty());

    // Case-sensitive search must not match different casing.
    let (hits, _) = run(SearchOptions {
        query: "LAUNCHCOUNT".into(),
        case_sensitive: true,
        ..Default::default()
    });
    assert!(hits.is_empty());
}

#[test]
fn search_limit_and_cancellation() {
    let b = MemoryBackend::demo();
    let root = RegPath::root("HKEY_CURRENT_USER");
    let cancel = AtomicBool::new(false);
    let mut count = 0;
    let stats = search(
        &b,
        std::slice::from_ref(&root),
        &SearchOptions {
            query: "e".into(),
            limit: 2,
            ..Default::default()
        },
        &cancel,
        &mut |_| {
            count += 1;
            true
        },
    );
    assert_eq!(count, 2);
    assert!(stats.limit_reached);

    let cancelled = AtomicBool::new(true);
    let stats = search(
        &b,
        std::slice::from_ref(&root),
        &SearchOptions {
            query: "e".into(),
            ..Default::default()
        },
        &cancelled,
        &mut |_| true,
    );
    assert!(stats.cancelled);
    assert_eq!(stats.hits, 0);
}

// ---------- i18n ----------

#[test]
fn i18n_key_sets_are_identical_and_complete() {
    let mut zh = i18n::I18n::keys_of("zh-CN");
    let mut en = i18n::I18n::keys_of("en-US");
    zh.sort();
    en.sort();
    assert_eq!(zh, en, "zh/en language files must define the same keys");
    assert!(zh.len() >= 100, "expected a full UI string table");
    let zh_i18n = i18n::I18n::load("zh-CN");
    let en_i18n = i18n::I18n::load("en-US");
    for key in &zh {
        assert!(!zh_i18n.t(key).is_empty(), "empty zh translation for {key}");
        assert!(!en_i18n.t(key).is_empty(), "empty en translation for {key}");
        // Chinese text must actually be translated, not echo the key.
        assert_ne!(zh_i18n.t(key), *key, "missing zh translation for {key}");
    }
}

#[test]
fn journal_timestamp_format() {
    assert_eq!(core::journal::format_timestamp(0), "1970-01-01 00:00:00");
    assert_eq!(
        core::journal::format_timestamp(1767225600),
        "2026-01-01 00:00:00"
    );
}

// ---------- change trace & force uninstall ----------

use core::apps::{app_traces, correlate, list_installed_apps, Confidence, Evidence, TraceKind};
use core::timeline::build_timeline;
use core::uninstall::{silent_command, CommandRunner, UninstallMode, UninstallPlan};

struct MockRunner(Result<i32, String>);
impl CommandRunner for MockRunner {
    fn run(&self, _command: &str) -> Result<i32, String> {
        self.0.clone()
    }
}

fn demo_app(s: &Service<MemoryBackend>) -> core::apps::InstalledApp {
    list_installed_apps(&s.backend)
        .into_iter()
        .find(|a| a.display_name == "DemoChat")
        .expect("demo app present")
}

#[test]
fn installed_apps_and_traces_enumerated() {
    let s = svc();
    let app = demo_app(&s);
    assert_eq!(app.publisher, "DemoSoft");
    assert_eq!(app.version, "3.2.1");
    assert!(app.install_epoch().is_some());
    assert!(!app.is_system_core);
    let traces = app_traces(&s.backend, &app);
    assert!(traces.iter().any(|t| t.kind == TraceKind::UninstallKey));
    assert!(traces
        .iter()
        .any(|t| t.kind == TraceKind::VendorKey && t.path.ends_with("DemoSoft\\DemoChat")));
    assert!(traces.iter().any(
        |t| t.kind == TraceKind::AutostartValue && t.value_name.as_deref() == Some("DemoChat")
    ));
    // Bare publisher key must never be a cleanup target.
    assert!(!traces
        .iter()
        .any(|t| t.path.ends_with("Software\\DemoSoft")));
}

#[test]
fn correlation_confidence_is_honest() {
    let s = svc();
    let app = demo_app(&s);
    // Own trace key: certain.
    let (conf, ev) = correlate(
        &s.backend,
        &app,
        "HKEY_CURRENT_USER\\Software\\DemoSoft\\DemoChat",
        None,
    );
    assert_eq!(conf, Confidence::Certain);
    assert_eq!(ev, Evidence::TraceKey);
    // Unrelated key, no date: unknown, not dressed up as fact.
    let (conf, _) = correlate(&s.backend, &app, "HKEY_CURRENT_USER\\Software\\Other", None);
    assert_eq!(conf, Confidence::Unknown);
    // Date proximity alone is only Possible.
    let installed = app.install_epoch().unwrap();
    let (conf, ev) = correlate(
        &s.backend,
        &app,
        "HKEY_CURRENT_USER\\Software\\Other",
        Some(installed + 3600),
    );
    assert_eq!(conf, Confidence::Possible);
    assert_eq!(ev, Evidence::DateProximity);
}

#[test]
fn timeline_merges_journal_certain_and_last_write() {
    let mut s = svc();
    s.edit_mode = true;
    let p = demo_path();
    s.set_value(&p, "LaunchCount", ValueData::Dword(43), true)
        .unwrap();
    let apps = list_installed_apps(&s.backend);
    let root = RegPath("HKEY_CURRENT_USER\\Software".into());
    let tl = build_timeline(&s.backend, &s.journal, &apps, &root, 4000);
    assert!(tl.events.iter().any(|e| e.from_journal
        && e.confidence == Confidence::Certain
        && e.evidence == Evidence::OwnJournal));
    // DemoChat vendor key carries a last-write time and links Certain.
    assert!(tl.events.iter().any(|e| !e.from_journal
        && e.path.ends_with("DemoSoft\\DemoChat")
        && e.confidence == Confidence::Certain
        && e.app_index.is_some()));
    // Newest first.
    assert!(tl.events.windows(2).all(|w| w[0].epoch >= w[1].epoch));
}

#[test]
fn silent_command_variants() {
    let s = svc();
    let mut app = demo_app(&s);
    // NSIS-style uninstall.exe gains /S.
    assert!(silent_command(&app).ends_with(" /S"));
    // MSI /I becomes /X /quiet.
    app.uninstall_string = "MsiExec.exe /I{12345678-1234-1234-1234-1234567890AB}".into();
    app.quiet_uninstall_string.clear();
    let cmd = silent_command(&app);
    assert!(cmd.contains("/X{12345678"), "{cmd}");
    assert!(cmd.contains("/quiet"), "{cmd}");
    // Quiet string is used verbatim.
    app.quiet_uninstall_string = "\"C:\\App\\unins000.exe\" /VERYSILENT".into();
    assert_eq!(
        silent_command(&app),
        "\"C:\\App\\unins000.exe\" /VERYSILENT"
    );
}

#[test]
fn force_uninstall_keep_config_cleans_only_checked() {
    let mut s = svc();
    let app = demo_app(&s);
    let traces = app_traces(&s.backend, &app);
    // Check only the vendor key; uninstall key + autostart stay.
    let cleanup: Vec<_> = traces
        .iter()
        .filter(|t| t.kind == TraceKind::VendorKey)
        .cloned()
        .collect();
    let plan = UninstallPlan {
        app: app.clone(),
        mode: UninstallMode::KeepConfig,
        cleanup,
        restore: vec![],
    };
    // Read-only guard blocks uninstall like every write.
    let err = s
        .force_uninstall(plan.clone(), true, &MockRunner(Ok(0)))
        .unwrap_err();
    assert_eq!(err, "err_read_only");
    s.edit_mode = true;
    let report = s.force_uninstall(plan, true, &MockRunner(Ok(0))).unwrap();
    assert_eq!(report.exit_code, Some(0));
    assert_eq!(report.removed.len(), 1);
    assert!(!s.backend.key_exists(&RegPath(
        "HKEY_CURRENT_USER\\Software\\DemoSoft\\DemoChat".into()
    )));
    assert!(s.backend.key_exists(&RegPath(app.uninstall_key.clone())));
    // Undo restores the trace (not the app itself).
    s.undo().unwrap();
    assert!(s.backend.key_exists(&RegPath(
        "HKEY_CURRENT_USER\\Software\\DemoSoft\\DemoChat".into()
    )));
}

#[test]
fn force_uninstall_restore_default_and_failure_report() {
    let mut s = svc();
    s.edit_mode = true;
    let app = demo_app(&s);
    // Journal records a change the app supposedly made: Theme dark->light,
    // with the pre-change value known. Mode A must put "dark" back...
    // but cleanup removes the vendor key, so restore recreates it.
    let vendor = RegPath("HKEY_CURRENT_USER\\Software\\DemoSoft\\DemoChat".into());
    s.set_value(&vendor, "Theme", ValueData::Sz("light".into()), true)
        .unwrap();
    let traces = app_traces(&s.backend, &app);
    let paths: Vec<String> = traces.iter().map(|t| t.path.clone()).collect();
    let restore = s.restore_entries_for(&paths);
    assert_eq!(restore.len(), 1);
    assert_eq!(restore[0].before, Some(ValueData::Sz("dark".into())));
    let plan = UninstallPlan {
        app,
        mode: UninstallMode::RestoreDefault,
        cleanup: traces,
        restore,
    };
    // Uninstaller fails: report shows it, checked leftovers still cleaned.
    let report = s
        .force_uninstall(plan, true, &MockRunner(Ok(1603)))
        .unwrap();
    assert_eq!(report.exit_code, Some(1603));
    assert!(!report.removed.is_empty());
    assert_eq!(report.restored.len(), 1);
    assert_eq!(
        s.backend.get_value(&vendor, "Theme").unwrap(),
        Some(ValueData::Sz("dark".into()))
    );
}

#[test]
fn system_core_uninstall_needs_confirmation() {
    let mut s = svc();
    s.edit_mode = true;
    let mut app = demo_app(&s);
    app.is_system_core = true;
    let plan = UninstallPlan {
        app,
        mode: UninstallMode::KeepConfig,
        cleanup: vec![],
        restore: vec![],
    };
    assert_eq!(
        s.force_uninstall(plan.clone(), false, &MockRunner(Ok(0)))
            .unwrap_err(),
        "err_dangerous"
    );
    assert!(s.force_uninstall(plan, true, &MockRunner(Ok(0))).is_ok());
}

#[test]
fn uninstall_backup_failure_aborts_before_running() {
    let mut s = svc();
    s.edit_mode = true;
    s.auto_backup = true;
    let blocker = std::env::temp_dir().join("regtool-uninstall-blocker");
    std::fs::write(&blocker, b"x").unwrap();
    s.backup_dir = blocker.join("sub");
    let app = demo_app(&s);
    let traces = app_traces(&s.backend, &app);
    let plan = UninstallPlan {
        app,
        mode: UninstallMode::KeepConfig,
        cleanup: traces,
        restore: vec![],
    };
    let err = s
        .force_uninstall(plan, true, &MockRunner(Ok(0)))
        .unwrap_err();
    assert!(err.starts_with("err_backup_failed"), "got {err}");
    // Nothing was removed.
    assert!(s.backend.key_exists(&RegPath(
        "HKEY_CURRENT_USER\\Software\\DemoSoft\\DemoChat".into()
    )));
}

// ---------- change-trace freeze regression ----------
//
// Root cause of the v0.3.0 freeze: build_timeline called correlate()
// for every scanned key x every installed app, and correlate()
// re-probed the registry (app_traces: ~15 key opens + Run values)
// on every call — millions of registry opens on the UI thread.
// These tests pin the fix: profiles are built once, correlation is
// pure, and every scan bound is honoured.

/// Backend wrapper that counts registry reads.
struct CountingBackend {
    inner: MemoryBackend,
    reads: std::cell::Cell<usize>,
}

impl CountingBackend {
    fn bump(&self) {
        self.reads.set(self.reads.get() + 1);
    }
}

impl RegistryBackend for CountingBackend {
    fn list_subkeys(&self, p: &RegPath) -> RegResult<Vec<String>> {
        self.bump();
        self.inner.list_subkeys(p)
    }
    fn list_values(&self, p: &RegPath) -> RegResult<Vec<RegValue>> {
        self.bump();
        self.inner.list_values(p)
    }
    fn get_value(&self, p: &RegPath, n: &str) -> RegResult<Option<ValueData>> {
        self.bump();
        self.inner.get_value(p, n)
    }
    fn set_value(&mut self, p: &RegPath, n: &str, d: &ValueData) -> RegResult<()> {
        self.inner.set_value(p, n, d)
    }
    fn delete_value(&mut self, p: &RegPath, n: &str) -> RegResult<()> {
        self.inner.delete_value(p, n)
    }
    fn create_key(&mut self, p: &RegPath) -> RegResult<()> {
        self.inner.create_key(p)
    }
    fn delete_key(&mut self, p: &RegPath) -> RegResult<()> {
        self.inner.delete_key(p)
    }
    fn rename_key(&mut self, f: &RegPath, t: &RegPath) -> RegResult<()> {
        self.inner.rename_key(f, t)
    }
    fn key_exists(&self, p: &RegPath) -> bool {
        self.bump();
        self.inner.key_exists(p)
    }
    fn key_last_write(&self, p: &RegPath) -> Option<i64> {
        self.bump();
        self.inner.key_last_write(p)
    }
}

fn many_apps_backend(apps: usize, keys: usize) -> (CountingBackend, Vec<core::apps::InstalledApp>) {
    let mut inner = MemoryBackend::demo();
    for i in 0..keys {
        let path = format!("HKEY_CURRENT_USER\\Software\\Bulk\\Key{i}");
        inner.keys.insert(path.clone(), Default::default());
        inner.last_write.insert(path, 1_766_000_000 + i as i64);
    }
    inner.keys.insert(
        "HKEY_CURRENT_USER\\Software\\Bulk".into(),
        Default::default(),
    );
    let backend = CountingBackend {
        inner,
        reads: std::cell::Cell::new(0),
    };
    let installed = (0..apps)
        .map(|i| core::apps::InstalledApp {
            display_name: format!("BulkApp{i}"),
            publisher: format!("BulkSoft{i}"),
            version: "1.0".into(),
            install_date: "20261210".into(),
            install_location: format!("C:\\Program Files\\BulkApp{i}"),
            uninstall_string: format!("\"C:\\Program Files\\BulkApp{i}\\uninstall.exe\""),
            quiet_uninstall_string: String::new(),
            uninstall_key: format!(
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\BulkApp{i}"
            ),
            system_component: false,
            estimated_size_kb: 0,
            is_system_core: false,
        })
        .collect();
    (backend, installed)
}

#[test]
fn timeline_registry_reads_do_not_scale_with_keys_times_apps() {
    let (backend, apps) = many_apps_backend(50, 200);
    let journal = core::journal::Journal::default();
    let root = RegPath("HKEY_CURRENT_USER\\Software\\Bulk".into());
    let tl = core::timeline::build_timeline(&backend, &journal, &apps, &root, 4000);
    assert_eq!(tl.scanned, 201);
    // Linear bound: one profile build per app (~20 probes) plus a
    // constant few reads per key. The old design needed
    // keys x apps x probes = 200 x 50 x ~15 = 150_000 reads here.
    let bound = apps.len() * 24 + tl.scanned * 4;
    assert!(
        backend.reads.get() <= bound,
        "registry reads {} exceeded linear bound {bound}",
        backend.reads.get()
    );
}

#[test]
fn timeline_scan_is_cancellable_and_bounded() {
    let (backend, apps) = many_apps_backend(5, 500);
    let journal = core::journal::Journal::default();
    let root = RegPath("HKEY_CURRENT_USER\\Software\\Bulk".into());

    // Pre-cancelled: stops immediately, reports honestly.
    let cancel = AtomicBool::new(true);
    let tl = core::timeline::build_timeline_cancellable(
        &backend,
        &journal,
        &apps,
        &root,
        &core::timeline::TimelineOptions::default(),
        &cancel,
        &mut |_| {},
    );
    assert!(tl.cancelled);
    assert_eq!(tl.scanned, 0);

    // Key cap and event cap both hold on a wide subtree.
    let opts = core::timeline::TimelineOptions {
        max_keys: 120,
        max_events: 30,
        max_depth: 64,
    };
    let tl = core::timeline::build_timeline_cancellable(
        &backend,
        &journal,
        &apps,
        &root,
        &opts,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(tl.scanned <= 120, "scanned {}", tl.scanned);
    assert!(tl.events.len() <= 30, "events {}", tl.events.len());
    assert!(tl.truncated);
}

#[test]
fn address_parse_and_binary_preview_never_panic_or_expand() {
    // Multi-byte input at the "computer\" slice boundary used to panic.
    assert!(RegPath::parse("注册表工具的路径\\Software").is_none());
    assert!(RegPath::parse("Computer\\HKEY_CURRENT_USER\\Software").is_some());
    // Preview of a large blob is capped; editable text is complete.
    let blob = ValueData::Binary(vec![0xab; 100_000]);
    assert!(blob.display().len() < 1_000);
    assert!(blob.editable_text().len() > 200_000);
}

// ---------- health check ----------

use core::health::{command_target, plain_target, run_health_check, IssueKind, Severity};

fn test_env(name: &str) -> Option<String> {
    match name {
        "ProgramFiles" => Some("C:\\Program Files".into()),
        "SystemRoot" => Some("C:\\Windows".into()),
        "LOCALAPPDATA" => Some("C:\\Users\\me\\AppData\\Local".into()),
        _ => None,
    }
}

#[test]
fn command_target_parses_quotes_args_and_env() {
    assert_eq!(
        command_target("\"C:\\Program Files\\App\\app.exe\" --minimized", &test_env).as_deref(),
        Some("C:\\Program Files\\App\\app.exe")
    );
    assert_eq!(
        command_target("C:\\Tools\\app.exe -flag value", &test_env).as_deref(),
        Some("C:\\Tools\\app.exe")
    );
    // Unquoted path with spaces: the .exe boundary decides.
    assert_eq!(
        command_target("C:\\Program Files\\App\\app.exe /background", &test_env).as_deref(),
        Some("C:\\Program Files\\App\\app.exe")
    );
    assert_eq!(
        command_target("%ProgramFiles%\\App\\app.exe", &test_env).as_deref(),
        Some("C:\\Program Files\\App\\app.exe")
    );
    assert_eq!(
        command_target("\"%LOCALAPPDATA%\\App\\app.exe\" --hidden", &test_env).as_deref(),
        Some("C:\\Users\\me\\AppData\\Local\\App\\app.exe")
    );
}

#[test]
fn command_target_skips_system_launchers_and_unresolvable() {
    // System launchers: payload is in the arguments, never flagged.
    for cmd in [
        "rundll32.exe C:\\Windows\\System32\\shell32.dll,Control_RunDLL",
        "\"C:\\Windows\\System32\\rundll32.exe\" shell32.dll,SHHelpShortcuts_RunDLL",
        "MsiExec.exe /X{12345678-1234-1234-1234-1234567890AB}",
        "C:\\Windows\\System32\\msiexec.exe /uninstall {GUID}",
        "regsvr32 /s C:\\App\\thing.dll",
        "explorer.exe C:\\Some\\Folder",
    ] {
        assert_eq!(command_target(cmd, &test_env), None, "{cmd}");
    }
    // Unknown env var, bare name (PATH lookup), ambiguous unquoted
    // path without an executable extension: skip, never guess.
    assert_eq!(command_target("%NOPE%\\app.exe", &test_env), None);
    assert_eq!(command_target("app.exe --flag", &test_env), None);
    assert_eq!(
        command_target("C:\\Program Files\\App\\launcher --flag", &test_env),
        None
    );
    assert_eq!(command_target("", &test_env), None);
    // .exe as a substring of a longer name is not a boundary.
    assert_eq!(
        command_target("C:\\App\\app.exe.backup --flag", &test_env),
        None
    );
}

#[test]
fn plain_target_expands_and_requires_absolute() {
    assert_eq!(
        plain_target("\"%ProgramFiles%\\App\\\"", &test_env).as_deref(),
        Some("C:\\Program Files\\App")
    );
    assert_eq!(plain_target("relative\\path", &test_env), None);
    assert_eq!(plain_target("%UNKNOWN%\\App", &test_env), None);
    assert_eq!(plain_target("", &test_env), None);
}

fn health_backend() -> MemoryBackend {
    let mut b = MemoryBackend::default();
    let mut add = |p: &str, vals: Vec<(&str, ValueData)>| {
        b.keys.insert(
            p.into(),
            vals.into_iter().map(|(n, d)| (n.into(), d)).collect(),
        );
    };
    add(
        "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
        vec![
            (
                "GoodApp",
                ValueData::Sz("\"C:\\Apps\\good.exe\" --min".into()),
            ),
            ("DeadApp", ValueData::Sz("C:\\Apps\\dead.exe".into())),
            (
                "SysThing",
                ValueData::Sz("rundll32.exe shell32.dll,Run".into()),
            ),
            ("DupApp", ValueData::Sz("C:\\Apps\\good.exe".into())),
        ],
    );
    add(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths",
        vec![],
    );
    add(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\gone.exe",
        vec![("", ValueData::Sz("C:\\Apps\\gone.exe".into()))],
    );
    add(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        vec![],
    );
    add(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DeadSoft",
        vec![
            ("DisplayName", ValueData::Sz("DeadSoft".into())),
            ("Publisher", ValueData::Sz("Dead Inc".into())),
            (
                "InstallLocation",
                ValueData::Sz("C:\\Program Files\\DeadSoft".into()),
            ),
            (
                "UninstallString",
                ValueData::Sz("\"C:\\Program Files\\DeadSoft\\uninstall.exe\"".into()),
            ),
        ],
    );
    add(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MsiApp",
        vec![
            ("DisplayName", ValueData::Sz("MsiApp".into())),
            ("Publisher", ValueData::Sz("Msi Inc".into())),
            ("InstallLocation", ValueData::Sz("C:\\Apps".into())),
            (
                "UninstallString",
                ValueData::Sz("MsiExec.exe /X{GUID}".into()),
            ),
        ],
    );
    b
}

#[test]
fn health_check_finds_real_issues_without_false_positives() {
    let backend = health_backend();
    // Only C:\Apps\good.exe and the C:\Apps folder exist.
    let exists = |p: &str| p.eq_ignore_ascii_case("C:\\Apps\\good.exe") || p == "C:\\Apps";
    let report = run_health_check(
        &backend,
        &exists,
        &test_env,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    let kinds: Vec<IssueKind> = report.issues.iter().map(|i| i.kind).collect();
    assert!(kinds.contains(&IssueKind::BrokenAutostart), "{kinds:?}");
    assert!(kinds.contains(&IssueKind::DuplicateAutostart), "{kinds:?}");
    assert!(kinds.contains(&IssueKind::BrokenAppPath), "{kinds:?}");
    assert!(kinds.contains(&IssueKind::BrokenUninstaller), "{kinds:?}");
    assert!(
        kinds.contains(&IssueKind::MissingInstallLocation),
        "{kinds:?}"
    );
    // rundll32 autostart and the msiexec uninstaller must not appear.
    assert!(report.issues.iter().all(|i| i.title != "SysThing"));
    assert!(report.issues.iter().all(|i| i.title != "MsiApp"));
    // Worst first; score = 100 - (8+8+4+4+2).
    assert_eq!(report.issues[0].severity, Severity::High);
    assert_eq!(report.score, 100 - 26);
    assert!(!report.cancelled);
}

#[test]
fn health_check_clean_registry_scores_100_and_cancel_is_honest() {
    let backend = health_backend();
    let report = run_health_check(
        &backend,
        &|_| true,
        &test_env,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    // Everything exists: only the duplicate remains (low, -2).
    assert_eq!(report.issues.len(), 1);
    assert_eq!(report.score, 98);
    let cancelled = run_health_check(
        &backend,
        &|_| false,
        &test_env,
        &AtomicBool::new(true),
        &mut |_| {},
    );
    assert!(cancelled.cancelled);
}

// ---------- snapshot diff ----------

use core::snapshot::{
    capture_snapshot, diff_snapshots, render_report, ChangeKind, ReportLabels, SnapshotOptions,
};

fn snapshot_backend() -> MemoryBackend {
    let mut b = MemoryBackend::default();
    let mut add = |p: &str, vals: Vec<(&str, ValueData)>| {
        b.keys.insert(
            p.into(),
            vals.into_iter().map(|(n, d)| (n.into(), d)).collect(),
        );
    };
    add(
        "HKEY_CURRENT_USER\\Software\\Snap",
        vec![
            ("Keep", ValueData::Sz("same".into())),
            ("Change", ValueData::Dword(1)),
            ("Remove", ValueData::Sz("bye".into())),
            ("TypeChange", ValueData::Sz("42".into())),
        ],
    );
    add("HKEY_CURRENT_USER\\Software\\Snap\\Child", vec![]);
    add(
        "HKEY_CURRENT_USER\\Software\\Snap\\Doomed",
        vec![("X", ValueData::Dword(9))],
    );
    b
}

#[test]
fn snapshot_capture_is_bounded_and_round_trips_json() {
    let backend = snapshot_backend();
    let root = RegPath("HKEY_CURRENT_USER\\Software\\Snap".into());
    let snap = capture_snapshot(
        &backend,
        &root,
        &SnapshotOptions::default(),
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert_eq!(snap.keys.len(), 3);
    assert!(!snap.truncated);
    let json = snap.to_json().unwrap();
    let back = core::snapshot::Snapshot::from_json(&json).unwrap();
    assert_eq!(back, snap);
    // Tight cap: capture stops at the bound and says so.
    let capped = capture_snapshot(
        &backend,
        &root,
        &SnapshotOptions {
            max_keys: 2,
            ..SnapshotOptions::default()
        },
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert_eq!(capped.keys.len(), 2);
    assert!(capped.truncated);
    // Bad version is refused, not misread.
    let bad = json.replace("\"format_version\": 1", "\"format_version\": 99");
    assert!(core::snapshot::Snapshot::from_json(&bad).is_err());
}

#[test]
fn snapshot_diff_reports_added_removed_modified_and_type_change() {
    let mut backend = snapshot_backend();
    let root = RegPath("HKEY_CURRENT_USER\\Software\\Snap".into());
    let opts = SnapshotOptions::default();
    let before = capture_snapshot(&backend, &root, &opts, &AtomicBool::new(false), &mut |_| {});
    // Mutate: change a value, remove a value, change a type, add a
    // value, add a key, delete a key.
    let key = "HKEY_CURRENT_USER\\Software\\Snap";
    backend
        .keys
        .get_mut(key)
        .unwrap()
        .insert("Change".into(), ValueData::Dword(2));
    backend.keys.get_mut(key).unwrap().remove("Remove");
    backend
        .keys
        .get_mut(key)
        .unwrap()
        .insert("TypeChange".into(), ValueData::Dword(42));
    backend
        .keys
        .get_mut(key)
        .unwrap()
        .insert("Brand".into(), ValueData::Sz("new".into()));
    backend.keys.insert(
        "HKEY_CURRENT_USER\\Software\\Snap\\Fresh".into(),
        Default::default(),
    );
    backend
        .keys
        .remove("HKEY_CURRENT_USER\\Software\\Snap\\Doomed");
    let after = capture_snapshot(&backend, &root, &opts, &AtomicBool::new(false), &mut |_| {});
    let diff = diff_snapshots(&before, &after);
    assert_eq!(
        diff.added_keys,
        ["HKEY_CURRENT_USER\\Software\\Snap\\Fresh"]
    );
    assert_eq!(
        diff.removed_keys,
        ["HKEY_CURRENT_USER\\Software\\Snap\\Doomed"]
    );
    let by_name = |n: &str| diff.value_changes.iter().find(|c| c.name == n).unwrap();
    assert_eq!(by_name("Change").kind, ChangeKind::Modified);
    assert_eq!(by_name("Change").old, Some(ValueData::Dword(1)));
    assert_eq!(by_name("Change").new, Some(ValueData::Dword(2)));
    assert_eq!(by_name("Remove").kind, ChangeKind::Removed);
    assert_eq!(by_name("Brand").kind, ChangeKind::Added);
    // Same name, different type: modified, both types preserved.
    assert_eq!(by_name("TypeChange").kind, ChangeKind::Modified);
    assert_eq!(by_name("TypeChange").old, Some(ValueData::Sz("42".into())));
    assert_eq!(by_name("TypeChange").new, Some(ValueData::Dword(42)));
    // Identical snapshots diff to nothing.
    assert!(diff_snapshots(&before, &before).is_empty());
    // Report renders old → new.
    let labels = ReportLabels {
        title: "T",
        root: "Root",
        before: "Before",
        after: "After",
        added_keys: "Added keys",
        removed_keys: "Removed keys",
        value_changes: "Value changes",
        no_changes: "No changes",
        truncated_note: "Truncated",
    };
    let report = render_report(&before, &after, &diff, &labels);
    assert!(report.contains("REG_DWORD 0x00000001 (1) → REG_DWORD 0x00000002 (2)"));
    assert!(report.contains("Fresh"));
}

// ---------- structure map ----------

use core::structure::{build_structure, layout_radial, render_html, render_svg, StructureOptions};

#[test]
fn structure_sampling_is_bounded_and_layout_separates_nodes() {
    let backend = snapshot_backend();
    let root = RegPath("HKEY_CURRENT_USER\\Software\\Snap".into());
    let map = build_structure(
        &backend,
        std::slice::from_ref(&root),
        "Snap",
        &StructureOptions::default(),
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert_eq!(map.nodes.len(), 3);
    assert!(!map.truncated);
    // Parent indices point at real earlier nodes.
    for node in &map.nodes[1..] {
        assert_eq!(node.parent, Some(0));
    }
    let positions = layout_radial(&map);
    assert_eq!(positions.len(), map.nodes.len());
    assert_eq!(positions[0], (0.0, 0.0));
    // No two nodes share a position.
    for i in 0..positions.len() {
        for j in i + 1..positions.len() {
            let (x1, y1) = positions[i];
            let (x2, y2) = positions[j];
            assert!((x1 - x2).hypot(y1 - y2) > 0.01, "nodes {i} {j} overlap");
        }
    }
    // Cap is honoured and truncation is stated.
    let capped = build_structure(
        &backend,
        &[root],
        "Snap",
        &StructureOptions {
            max_nodes: 2,
            max_depth: 12,
        },
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert_eq!(capped.nodes.len(), 2);
    assert!(capped.truncated);
    // Overview gets a synthetic centre with the hives as children.
    let overview = build_structure(
        &backend,
        &[
            RegPath::root("HKEY_CURRENT_USER"),
            RegPath::root("HKEY_LOCAL_MACHINE"),
        ],
        "Overview",
        &StructureOptions::default(),
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(overview.nodes[0].path.is_empty());
    assert!(overview.nodes.len() >= 3);
    // Exports are self-contained documents.
    let svg = render_svg(&map, &positions, "truncated");
    assert!(svg.starts_with("<svg") && svg.contains("Snap"));
    let html = render_html(&map, &positions, "truncated");
    assert!(html.starts_with("<!DOCTYPE html>") && html.contains("<svg"));
}

// ---------- AI mode ----------

use core::ai::{execute, parse_args, AiCommand};

#[test]
fn ai_parse_args_covers_commands_and_flags() {
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse_args(&args(&["search", "demo", "--limit", "5"])).unwrap(),
        AiCommand::Search {
            query: "demo".into(),
            root: None,
            limit: 5
        }
    );
    assert_eq!(
        parse_args(&args(&["get", "HKCU\\Software"])).unwrap(),
        AiCommand::Get {
            path: "HKCU\\Software".into()
        }
    );
    assert_eq!(
        parse_args(&args(&["set", "HKCU\\Software\\X", "V", "dword", "3"])).unwrap(),
        AiCommand::SetValue {
            path: "HKCU\\Software\\X".into(),
            name: "V".into(),
            kind: "dword".into(),
            value: "3".into(),
            apply: false
        }
    );
    assert!(matches!(
        parse_args(&args(&[
            "set",
            "HKCU\\Software\\X",
            "V",
            "dword",
            "3",
            "--apply"
        ]))
        .unwrap(),
        AiCommand::SetValue { apply: true, .. }
    ));
    assert!(parse_args(&args(&["nope"])).is_err());
    assert!(parse_args(&args(&[])).is_err());
    assert!(parse_args(&args(&["search"])).is_err());
}

#[test]
fn ai_dry_run_never_writes_and_apply_goes_through_service() {
    let mut s = svc();
    let path = demo_path();
    let dry = execute(
        &mut s,
        &AiCommand::SetValue {
            path: path.0.clone(),
            name: "Version".into(),
            kind: "sz".into(),
            value: "9.9.9".into(),
            apply: false,
        },
    );
    assert_eq!(dry["ok"], true);
    assert_eq!(dry["dry_run"], true);
    // Nothing changed.
    assert_eq!(
        s.backend.get_value(&path, "Version").unwrap(),
        Some(ValueData::Sz("0.2.0".into()))
    );
    let applied = execute(
        &mut s,
        &AiCommand::SetValue {
            path: path.0.clone(),
            name: "Version".into(),
            kind: "sz".into(),
            value: "9.9.9".into(),
            apply: true,
        },
    );
    assert_eq!(applied["applied"], true);
    assert_eq!(
        s.backend.get_value(&path, "Version").unwrap(),
        Some(ValueData::Sz("9.9.9".into()))
    );
    // Journal recorded it, so the GUI can undo an AI-applied write.
    assert!(s.journal.undoable_count() > 0);
    // Dangerous paths refuse even with --apply (no headless confirm).
    let dangerous = execute(
        &mut s,
        &AiCommand::SetValue {
            path: "HKEY_LOCAL_MACHINE\\SYSTEM\\Setup".into(),
            name: "X".into(),
            kind: "dword".into(),
            value: "1".into(),
            apply: true,
        },
    );
    assert_eq!(dangerous["ok"], false);
    // Read commands return structured documents.
    let got = execute(
        &mut s,
        &AiCommand::Get {
            path: path.0.clone(),
        },
    );
    assert_eq!(got["ok"], true);
    assert!(got["values"].as_array().is_some_and(|v| !v.is_empty()));
    let apps = execute(&mut s, &AiCommand::Apps);
    assert_eq!(apps["ok"], true);
}

// ---------- one-click optimization ----------

use core::optimize::{fix_for_issue, plan_from_issues, FixAction, OutcomeStatus};

fn health_report_for(backend: &MemoryBackend) -> core::health::HealthReport {
    let exists = |p: &str| p.eq_ignore_ascii_case("C:\\Apps\\good.exe") || p == "C:\\Apps";
    run_health_check(
        backend,
        &exists,
        &test_env,
        &AtomicBool::new(false),
        &mut |_| {},
    )
}

#[test]
fn optimize_plan_maps_each_issue_kind_to_its_fix() {
    let backend = health_backend();
    let report = health_report_for(&backend);
    for issue in &report.issues {
        let action = fix_for_issue(issue);
        match issue.kind {
            IssueKind::BrokenAutostart | IssueKind::DuplicateAutostart => {
                assert!(
                    matches!(action, FixAction::DeleteValue { .. }),
                    "{action:?}"
                );
            }
            IssueKind::BrokenAppPath | IssueKind::BrokenUninstaller => {
                assert!(matches!(action, FixAction::DeleteKey { .. }), "{action:?}");
            }
            IssueKind::MissingInstallLocation => {
                // Only the value is cleared; registration stays.
                assert_eq!(
                    action,
                    FixAction::ClearValue {
                        path: issue.key_path.clone(),
                        name: "InstallLocation".into(),
                    }
                );
            }
        }
    }
    // Selecting everything: DeadSoft's InstallLocation clear is
    // subsumed by deleting its Uninstall key, so 5 issues -> 4 items.
    let plan = plan_from_issues(report.issues.iter());
    assert_eq!(plan.len(), 4, "{plan:?}");
    // Selecting only the missing-location issue keeps the clear.
    let only_location: Vec<_> = report
        .issues
        .iter()
        .filter(|i| i.kind == IssueKind::MissingInstallLocation)
        .collect();
    let plan = plan_from_issues(only_location);
    assert_eq!(plan.len(), 1);
    assert!(matches!(plan[0].action, FixAction::ClearValue { .. }));
    // Identical actions deduplicate (broken + duplicate same value).
    let dup = report
        .issues
        .iter()
        .find(|i| i.kind == IssueKind::DuplicateAutostart)
        .unwrap();
    assert_eq!(plan_from_issues([dup, dup]).len(), 1);
}

#[test]
fn optimize_executes_selected_and_undo_restores_everything() {
    let mut s = Service::new(health_backend());
    s.auto_backup = false;
    s.edit_mode = true;
    let report = health_report_for(&s.backend);
    let plan = plan_from_issues(report.issues.iter());
    let outcome = s.optimize(plan, true).unwrap();
    assert_eq!(outcome.count(OutcomeStatus::Done), 4);
    assert_eq!(outcome.count(OutcomeStatus::Failed), 0);
    let run =
        RegPath("HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run".into());
    // Broken autostart gone; of the duplicate pair exactly one
    // entry remains (which one is "first" depends on enumeration
    // order — both launch the same target).
    assert_eq!(s.backend.get_value(&run, "DeadApp").unwrap(), None);
    let pair = ["GoodApp", "DupApp"]
        .iter()
        .filter(|n| s.backend.get_value(&run, n).unwrap().is_some())
        .count();
    assert_eq!(pair, 1);
    // Broken App Path and dead uninstall registration deleted.
    assert!(!s.backend.key_exists(&RegPath(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\gone.exe"
            .into()
    )));
    assert!(!s.backend.key_exists(&RegPath(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DeadSoft"
            .into()
    )));
    // The healthy MSI app was never touched.
    assert!(s.backend.key_exists(&RegPath(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MsiApp"
            .into()
    )));
    // One journal entry; undo restores keys and values whole.
    assert_eq!(s.journal.undoable_count(), 1);
    s.undo().unwrap();
    assert!(s.backend.get_value(&run, "DeadApp").unwrap().is_some());
    assert!(s.backend.get_value(&run, "DupApp").unwrap().is_some());
    let dead = RegPath(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DeadSoft"
            .into(),
    );
    assert_eq!(
        s.backend.get_value(&dead, "DisplayName").unwrap(),
        Some(ValueData::Sz("DeadSoft".into()))
    );
    assert!(s.backend.key_exists(&RegPath(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\gone.exe"
            .into()
    )));
}

#[test]
fn optimize_clear_install_location_keeps_registration() {
    let mut s = Service::new(health_backend());
    s.auto_backup = false;
    s.edit_mode = true;
    let report = health_report_for(&s.backend);
    let plan = plan_from_issues(
        report
            .issues
            .iter()
            .filter(|i| i.kind == IssueKind::MissingInstallLocation),
    );
    let outcome = s.optimize(plan, true).unwrap();
    assert_eq!(outcome.count(OutcomeStatus::Done), 1);
    let dead = RegPath(
        "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DeadSoft"
            .into(),
    );
    assert!(s.backend.key_exists(&dead));
    assert_eq!(
        s.backend.get_value(&dead, "InstallLocation").unwrap(),
        Some(ValueData::Sz(String::new()))
    );
    s.undo().unwrap();
    assert_eq!(
        s.backend.get_value(&dead, "InstallLocation").unwrap(),
        Some(ValueData::Sz("C:\\Program Files\\DeadSoft".into()))
    );
}

#[test]
fn optimize_guards_read_only_dangerous_and_backup_failure() {
    let report = health_report_for(&health_backend());
    let plan = plan_from_issues(report.issues.iter());
    // Read-only blocks.
    let mut s = Service::new(health_backend());
    s.auto_backup = false;
    assert_eq!(s.optimize(plan.clone(), true).unwrap_err(), "err_read_only");
    // Dangerous target without confirmation refuses, deletes nothing.
    s.edit_mode = true;
    let dangerous = vec![core::optimize::OptimizeItem {
        kind: IssueKind::BrokenAppPath,
        title: "x".into(),
        evidence: String::new(),
        action: FixAction::DeleteKey {
            path: "HKEY_LOCAL_MACHINE\\SYSTEM\\Setup".into(),
        },
    }];
    assert_eq!(s.optimize(dangerous, false).unwrap_err(), "err_dangerous");
    // Backup failure aborts before any deletion.
    let blocker = std::env::temp_dir().join("regtool-optimize-backup-blocker");
    std::fs::write(&blocker, b"x").unwrap();
    s.auto_backup = true;
    s.backup_dir = blocker.join("sub");
    assert!(s
        .optimize(plan, true)
        .unwrap_err()
        .starts_with("err_backup_failed"));
    let run =
        RegPath("HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run".into());
    assert!(s.backend.get_value(&run, "DeadApp").unwrap().is_some());
    let _ = std::fs::remove_file(&blocker);
}

#[test]
fn optimize_partial_failure_and_skips_do_not_stop_the_batch() {
    let mut s = Service::new(health_backend());
    s.auto_backup = false;
    s.edit_mode = true;
    let item = |action: FixAction| core::optimize::OptimizeItem {
        kind: IssueKind::BrokenAutostart,
        title: "t".into(),
        evidence: String::new(),
        action,
    };
    let run = "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run";
    let outcome = s
        .optimize(
            vec![
                item(FixAction::DeleteValue {
                    path: run.into(),
                    name: "NoSuchValue".into(),
                }),
                item(FixAction::DeleteValue {
                    path: run.into(),
                    name: "DeadApp".into(),
                }),
                item(FixAction::DeleteKey {
                    path: "HKEY_CURRENT_USER".into(),
                }),
            ],
            true,
        )
        .unwrap();
    assert_eq!(outcome.count(OutcomeStatus::Skipped), 1);
    assert_eq!(outcome.count(OutcomeStatus::Done), 1);
    assert_eq!(outcome.count(OutcomeStatus::Failed), 1);
    assert_eq!(
        s.backend
            .get_value(&RegPath(run.into()), "DeadApp")
            .unwrap(),
        None
    );
}

#[test]
fn ai_optimize_dry_run_plans_and_apply_cleans() {
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse_args(&args(&["optimize"])).unwrap(),
        AiCommand::Optimize { apply: false }
    );
    assert_eq!(
        parse_args(&args(&["optimize", "--apply"])).unwrap(),
        AiCommand::Optimize { apply: true }
    );
    // On this platform C:\ targets do not exist, so the health
    // backend's broken entries are all flagged.
    let mut s = Service::new(health_backend());
    s.auto_backup = false;
    let health = execute(&mut s, &AiCommand::Health);
    assert_eq!(health["ok"], true);
    let issues = health["issues"].as_array().unwrap();
    assert!(!issues.is_empty());
    assert!(issues.iter().all(|i| i["fix"]["action"].is_string()));
    let dry = execute(&mut s, &AiCommand::Optimize { apply: false });
    assert_eq!(dry["ok"], true);
    assert_eq!(dry["dry_run"], true);
    assert!(!dry["plan"].as_array().unwrap().is_empty());
    let run =
        RegPath("HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run".into());
    assert!(s.backend.get_value(&run, "DeadApp").unwrap().is_some());
    let applied = execute(&mut s, &AiCommand::Optimize { apply: true });
    assert_eq!(applied["ok"], true, "{applied}");
    assert_eq!(applied["applied"], true);
    assert_eq!(s.backend.get_value(&run, "DeadApp").unwrap(), None);
    assert!(s.journal.undoable_count() > 0);
}
