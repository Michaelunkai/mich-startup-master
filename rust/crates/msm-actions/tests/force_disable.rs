//! Disabling always ends with the entry off, stays off, and can be undone.
//! Fixtures only: a temp state root, temp files and a private HKCU key. Real startup entries are never touched.
use msm_actions::*;
use msm_core::ids;
use msm_core::model::StartupItem;
use msm_core::reg::*;
use msm_core::util::b64;
use msm_state::{disabled, enabled, protected_disabled};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

static ENV: Mutex<()> = Mutex::new(());
const HKCU: &str = "HKEY_CURRENT_USER";

struct Fx { root: PathBuf, key: String, _g: std::sync::MutexGuard<'static, ()> }

fn fx(tag: &str) -> Fx {
    let g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("msm-test-force-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("startup")).unwrap();
    std::env::set_var("MSM_STATE_ROOT", root.join("msm-test-state"));
    std::env::set_var("MSM_ACTION_AUDIT_LOG", root.join("audit.log"));
    std::fs::create_dir_all(root.join("msm-test-state")).unwrap();
    Fx { root, key: format!(r"Software\MichStartupMasterTest\{}-{}", std::process::id(), tag), _g: g }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::process::Command::new("reg.exe").args(["delete", &format!(r"HKCU\{}", self.key), "/f"])
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    }
}

impl Fx {
    fn write(&self, name: &str, value: &str) {
        assert!(create_subkey(RegRoot::CurrentUser, &self.key, RegView::Default).unwrap()
            .set_value(name, RegKind::String, &RegValue::Str(value.into())));
    }
    fn read(&self, name: &str) -> Option<String> {
        open_subkey(RegRoot::CurrentUser, &self.key, RegView::Default)?.value(name).map(|(_, v)| v.display())
    }
    fn run_item(&self, name: &str, command: &str) -> StartupItem {
        self.write(name, command);
        StartupItem {
            id: ids::reg_id("User", HKCU, &self.key, name, "Registry64"), name: name.into(), source: "Registry Run".into(),
            scope: "User".into(), command: command.into(), location: format!(r"{}\{} [Registry64]", HKCU, self.key),
            enabled: true, can_disable: true, ..Default::default()
        }
    }
    fn folder_item(&self, name: &str) -> (StartupItem, PathBuf) {
        let file = self.root.join("startup").join(name);
        std::fs::write(&file, b"@echo off\r\n").unwrap();
        let path = file.to_string_lossy().into_owned();
        (StartupItem {
            id: ids::folder_id("User", &path), name: name.into(), source: "Startup Folder".into(), scope: "User".into(),
            command: path, location: self.root.join("startup").to_string_lossy().into_owned(), enabled: true, can_disable: true,
            status: "Starts through Startup folder".into(), ..Default::default()
        }, file)
    }
    fn quarantined(&self) -> usize {
        std::fs::read_dir(msm_state::disabled_startup_folder()).map(|d| d.count()).unwrap_or(0)
    }
}

fn multi(key: &str, name: &str) -> Vec<String> {
    match open_subkey(RegRoot::CurrentUser, key, RegView::Default).and_then(|k| k.value(name)) {
        Some((_, RegValue::MultiString(v))) => v,
        _ => Vec::new(),
    }
}

// ---- the reported failure: a second click on a row that is already off ----

#[test]
fn disabling_a_startup_file_twice_succeeds_and_changes_nothing_twice() {
    let f = fx("folder2");
    let (item, file) = f.folder_item("probe.cmd");
    let began = Instant::now();
    disable_forced(&item).unwrap();
    disable_forced(&item).unwrap();
    assert!(began.elapsed().as_millis() < 1000, "took {:?}", began.elapsed());
    assert!(!file.exists());
    assert_eq!(disabled::load_disabled_items().len(), 1);
    assert_eq!(f.quarantined(), 1);
}

#[test]
fn disabling_a_run_value_twice_succeeds_and_keeps_one_record() {
    let f = fx("reg2");
    let item = f.run_item("Probe", r"C:\x\probe.exe");
    disable_forced(&item).unwrap();
    disable_forced(&item).unwrap();
    assert_eq!(f.read("Probe"), None);
    assert_eq!(disabled::load_disabled_items().len(), 1);
}

#[test]
fn an_entry_that_vanished_by_itself_counts_as_off() {
    let f = fx("gone");
    let (mut item, file) = f.folder_item("gone.cmd");
    std::fs::remove_file(&file).unwrap();
    disable_forced(&item).unwrap();
    item.id = r"task|\MichStartupMasterTest-no-such-task".into();
    item.source = "Scheduled Task".into();
    item.location = r"\MichStartupMasterTest-no-such-task".into();
    disable_forced(&item).unwrap();
    item.id = ids::service_id("MichStartupMasterTestNoSuchService");
    item.source = "Windows Service".into();
    disable_forced(&item).unwrap();
    item.id = ids::wmi_startup_command_id("Startup", "MichStartupMasterTestNoSuchFile", "", "", "x.exe");
    item.source = "Startup Command".into();
    disable_forced(&item).unwrap();
    let active = StartupItem { id: ids::active_id("User", HKCU, &f.key, "Registry64"), source: "Active Setup".into(), scope: "User".into(), enabled: true, ..Default::default() };
    disable_forced(&active).unwrap();
    assert!(disabled::load_disabled_items().is_empty(), "nothing was switched off, so nothing is recorded");
}

#[test]
fn a_disabled_record_can_be_disabled_again() {
    let f = fx("record");
    disable_forced(&f.run_item("Probe", r"C:\x\probe.exe")).unwrap();
    let record = disabled::load_disabled_items().remove(0);
    disable_forced(&record).unwrap();
    // The program wrote itself back while the list still showed the disabled row.
    f.write("Probe", r"C:\x\probe-2.exe");
    disable_forced(&record).unwrap();
    assert_eq!(f.read("Probe"), None);
    assert_eq!(disabled::load_disabled_items().len(), 1);
}

// ---- several components of one value: positions move after each removal ----

#[test]
fn every_component_of_one_value_goes_off_in_one_action() {
    let f = fx("components");
    f.write("Shell", "one.exe,two.exe,three.exe");
    let key = create_subkey(RegRoot::CurrentUser, &f.key, RegView::Default).unwrap();
    key.set_value("BootExecute", RegKind::MultiString, &RegValue::MultiString(vec!["a".into(), "b".into(), "c".into()]));
    let mut routes: Vec<StartupItem> = ["one.exe", "two.exe", "three.exe"].iter().enumerate().map(|(i, c)| StartupItem {
        id: ids::winlogon_id("User", HKCU, &f.key, "Shell", i, "Registry64"), name: "Shell".into(), source: "Winlogon Autostart".into(),
        scope: "User".into(), command: (*c).into(), location: f.key.clone(), enabled: true, ..Default::default()
    }).collect();
    routes.extend(["a", "b", "c"].iter().enumerate().map(|(i, c)| StartupItem {
        id: ids::advanced_id(HKCU, &f.key, "BootExecute", i), name: "BootExecute".into(), source: "Boot Execute".into(),
        scope: "User".into(), command: (*c).into(), location: f.key.clone(), enabled: true, registry_view: "Registry64".into(), ..Default::default()
    }));
    let (applied, failures) = set_routes_best_effort(&routes, false);
    assert_eq!((applied, failures), (6, vec![]));
    assert_eq!(f.read("Shell").unwrap_or_default(), "");
    assert!(multi(&f.key, "BootExecute").is_empty());
}

// ---- Windows' own on/off flag ----

fn flagged(f: &Fx, scanned: Option<Vec<u8>>) -> StartupItem {
    let mut item = f.run_item("Flagged", r"C:\x\flagged.exe");
    item.approval_root = HKCU.into();
    item.approval_path = format!(r"{}\Approved", f.key);
    item.approval_name = "Flagged".into();
    item.approval_registry_view = "Registry64".into();
    item.approval_data = scanned;
    item
}
fn flag(f: &Fx) -> Option<u8> {
    match open_subkey(RegRoot::CurrentUser, &format!(r"{}\Approved", f.key), RegView::Default)?.value("Flagged") {
        Some((_, RegValue::Bytes(b))) => b.first().copied(),
        _ => None,
    }
}
fn set_flag(f: &Fx, first: u8) {
    let mut data = vec![0u8; 12];
    data[0] = first;
    create_subkey(RegRoot::CurrentUser, &format!(r"{}\Approved", f.key), RegView::Default).unwrap()
        .set_value("Flagged", RegKind::Binary, &RegValue::Bytes(data));
}

#[test]
fn the_windows_flag_is_set_even_when_it_changed_or_is_missing() {
    let f = fx("flag");
    set_flag(&f, 6);
    let stale = flagged(&f, Some(vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    disable_forced(&stale).unwrap();
    assert_eq!(flag(&f).map(|b| b & 1), Some(1));
    enable_forced(&stale).unwrap();
    assert_eq!(flag(&f).map(|b| b & 1), Some(0));
    create_subkey(RegRoot::CurrentUser, &format!(r"{}\Approved", f.key), RegView::Default).unwrap().delete_value("Flagged");
    disable_forced(&stale).unwrap();
    assert_eq!(flag(&f).map(|b| b & 1), Some(1));
    assert!(f.read("Flagged").is_some(), "the flag switches it off, the Run value stays");
}

#[test]
fn the_guard_sets_the_windows_flag_again() {
    let f = fx("flagguard");
    set_flag(&f, 2);
    disable_forced(&flagged(&f, Some(vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]))).unwrap();
    assert_eq!(guard::enforce(guard::Pace::Now).len(), 0);
    set_flag(&f, 2);
    assert_eq!(guard::enforce(guard::Pace::Now).len(), 1);
    assert_eq!(flag(&f).map(|b| b & 1), Some(1));
}

// ---- off stays off ----

#[test]
fn the_guard_switches_a_returning_run_value_off_and_keeps_the_new_command() {
    let f = fx("guardreg");
    disable_forced(&f.run_item("Probe", r"C:\x\old.exe")).unwrap();
    f.write("Probe", r"C:\x\new.exe");
    assert_eq!(guard::enforce(guard::Pace::Now).len(), 1);
    assert_eq!(f.read("Probe"), None);
    let records = disabled::load_disabled_items();
    assert_eq!(records.len(), 1);
    enable_forced(&records[0]).unwrap();
    assert_eq!(f.read("Probe").as_deref(), Some(r"C:\x\new.exe"));
}

#[test]
fn the_guard_moves_a_returning_startup_file_away_and_it_can_still_be_enabled() {
    let f = fx("guardfile");
    let (item, file) = f.folder_item("probe.cmd");
    disable_forced(&item).unwrap();
    std::fs::write(&file, b"new").unwrap();
    assert_eq!(guard::enforce(guard::Pace::Now).len(), 1);
    assert!(!file.exists());
    let records = disabled::load_disabled_items();
    assert_eq!(records.len(), 1);
    enable_forced(&records[0]).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"new");
}

#[test]
fn a_failed_attempt_never_costs_the_saved_copy() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = fx("heldfile");
    let (item, file) = f.folder_item("held.cmd");
    disable_forced(&item).unwrap();
    std::fs::write(&file, b"new").unwrap();
    // The program that wrote it back still holds it, and lets nobody move or delete it.
    let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).unwrap();
    assert!(guard::enforce(guard::Pace::Full).is_empty());
    let records = disabled::load_disabled_items();
    assert_eq!(records.len(), 1);
    assert!(std::path::Path::new(&records[0].command).is_file(), "the first copy is still there");
    assert_eq!(f.quarantined(), 1);
    drop(held);
    assert_eq!(guard::enforce(guard::Pace::Full).len(), 1);
    assert!(!file.exists());
    assert_eq!(disabled::load_disabled_items().len(), 1);
}

#[test]
fn the_guard_honours_the_registry_view() {
    let f = fx("view");
    // HKCU\Software\Classes\CLSID is a key Windows keeps separately for 32-bit programs.
    let sub = format!(r"Software\Classes\CLSID\{{4d696368-5a5a-4a57-8c01-{:012x}}}", std::process::id());
    let write = || create_subkey(RegRoot::CurrentUser, &sub, RegView::Registry32).unwrap()
        .set_value("Probe", RegKind::String, &RegValue::Str("x.exe".into()));
    let present = || open_subkey(RegRoot::CurrentUser, &sub, RegView::Registry32).and_then(|k| k.value("Probe")).is_some();
    write();
    let mut item = f.run_item("Probe", "x.exe");
    item.id = ids::reg_id("User", HKCU, &sub, "Probe", "Registry32");
    disable_forced(&item).unwrap();
    let off = !present();
    write();
    let acted = guard::enforce(guard::Pace::Now).len();
    let off_again = !present();
    let _ = std::process::Command::new("reg.exe").args(["delete", &format!(r"HKCU\{}", sub), "/f", "/reg:32"]).output();
    assert!(off && acted == 1 && off_again, "off={} acted={} off_again={}", off, acted, off_again);
}

#[test]
fn repeated_fights_slow_the_guard_down() {
    let f = fx("backoff");
    disable_forced(&f.run_item("Fighter", "x.exe")).unwrap();
    let mut acted = 0;
    for _ in 0..10 {
        f.write("Fighter", "x.exe");
        acted += guard::enforce(guard::Pace::Now).len();
    }
    assert!((1..=3).contains(&acted), "acted {} times without a pause", acted);
    assert_eq!(guard::enforce(guard::Pace::Full).len(), 1, "the periodic full pass still switches it off");
}

#[test]
fn the_guard_costs_nothing_while_nothing_changed() {
    let f = fx("idle");
    disable_forced(&f.run_item("Probe", "x.exe")).unwrap();
    for n in 0..300 {
        protected_disabled::protect(&StartupItem { id: format!(r"task|\MichStartupMasterTest\missing-{}", n), source: "Scheduled Task".into(),
            name: format!("missing-{}", n), location: format!(r"\MichStartupMasterTest\missing-{}", n), ..Default::default() });
    }
    let began = Instant::now();
    assert_eq!(guard::enforce(guard::Pace::Full).len(), 0);
    assert!(began.elapsed().as_millis() < 500, "took {:?}", began.elapsed());
}

// ---- only Enable lifts it, and Undo really undoes ----

#[test]
fn undo_brings_back_the_exact_entry_and_the_guard_leaves_it_alone() {
    let f = fx("undo");
    let run = f.run_item("Probe", r"C:\x\probe.exe --a");
    let (file_item, file) = f.folder_item("probe.cmd");
    let (applied, failures) = set_routes_best_effort(&[run.clone(), file_item.clone()], false);
    assert_eq!((applied, failures), (2, vec![]));
    // Undo passes the routes exactly as they were captured before the click.
    let (undone, failures) = undo_toggle(&[run, file_item], false);
    assert_eq!((undone, failures), (2, vec![]));
    assert_eq!(f.read("Probe").as_deref(), Some(r"C:\x\probe.exe --a"));
    assert!(file.is_file());
    assert_eq!(guard::enforce(guard::Pace::Full).len(), 0);
    assert_eq!(f.read("Probe").as_deref(), Some(r"C:\x\probe.exe --a"));
    assert!(file.is_file());
    assert!(disabled::load_disabled_items().is_empty());
}

#[test]
fn undo_of_an_enable_switches_it_off_again() {
    let f = fx("undoenable");
    disable_forced(&f.run_item("Probe", "x.exe")).unwrap();
    let record = disabled::load_disabled_items().remove(0);
    enable_forced(&record).unwrap();
    assert!(f.read("Probe").is_some());
    let (undone, failures) = undo_toggle(&[record], true);
    assert_eq!((undone, failures), (1, vec![]));
    assert_eq!(f.read("Probe"), None);
}

#[test]
fn enabling_twice_is_fine() {
    let f = fx("enable2");
    let item = f.run_item("Probe", "x.exe");
    disable_forced(&item).unwrap();
    enable_forced(&item).unwrap();
    enable_forced(&item).unwrap();
    assert_eq!(f.read("Probe").as_deref(), Some("x.exe"));
}

#[test]
fn a_disabled_entry_is_no_longer_wanted_on_by_the_boot_repair() {
    let f = fx("intent");
    let item = f.run_item("Probe", r"C:\x\probe.exe");
    enabled::upsert(&enabled::Row { kind: "registry".into(), name: item.name.clone(), scope: "User".into(), command: item.command.clone(),
        location: item.location.clone(), status: format!("{}\t{}\tProbe\tString\tRegistry Run\t\tRegistry64", HKCU, f.key), ..Default::default() });
    let (file_item, _) = f.folder_item("probe.cmd");
    enabled::upsert(&enabled::Row { kind: "folder".into(), name: file_item.name.clone(), scope: "User".into(), command: file_item.command.clone(),
        location: file_item.location.clone(), ..Default::default() });
    let (applied, failures) = set_routes_best_effort(&[item, file_item], false);
    assert_eq!((applied, failures), (2, vec![]));
    assert!(enabled::load().is_empty(), "the boot repair would switch it back on");
}

#[test]
fn a_missing_entry_is_no_work_for_the_guard_and_no_failure() {
    let _f = fx("ghost");
    protected_disabled::protect(&StartupItem { id: "disabled|folder|abc".into(), name: "Ghost".into(), source: "Startup Folder".into(), scope: "User".into(),
        status: r"C:\no\such\ghost.lnk".into(), ..Default::default() });
    let before = std::fs::read(msm_state::protected_disabled_store()).unwrap();
    assert_eq!(guard::enforce_receipt(), "ENFORCE_DISABLED protected=1 actions=0 failures=0");
    assert_eq!(std::fs::read(msm_state::protected_disabled_store()).unwrap(), before);
}

#[test]
fn components_come_back_in_any_order() {
    let f = fx("order");
    f.write("Shell", "one.exe,two.exe,three.exe");
    let route = |i: usize, c: &str| StartupItem { id: ids::winlogon_id("User", HKCU, &f.key, "Shell", i, "Registry64"), name: "Shell".into(),
        source: "Winlogon Autostart".into(), scope: "User".into(), command: c.into(), location: f.key.clone(), enabled: true, ..Default::default() };
    let routes = [route(0, "one.exe"), route(1, "two.exe")];
    assert_eq!(set_routes_best_effort(&routes, false), (2, vec![]));
    assert_eq!(f.read("Shell").as_deref(), Some("three.exe"));
    assert_eq!(undo_toggle(&routes, false), (2, vec![]));
    let mut parts: Vec<String> = f.read("Shell").unwrap().split(',').map(String::from).collect();
    parts.sort();
    assert_eq!(parts, ["one.exe", "three.exe", "two.exe"]);
}

#[test]
fn every_extension_kind_goes_off_and_comes_back_exactly() {
    let f = fx("extensions");
    let class = format!(r"{}\Classes\{{45d30484-7ded-43d9-957a-d2fd1f046511}}", f.key);
    let write = |sub: &str, name: &str, kind: RegKind, value: RegValue| assert!(create_subkey(RegRoot::CurrentUser, sub, RegView::Default).unwrap().set_value(name, kind, &value));
    write(&class, "", RegKind::String, RegValue::Str("Helper".into()));
    write(&class, "Extra", RegKind::DWord, RegValue::DWord(7));
    write(&f.key, "Debugger", RegKind::String, RegValue::Str("cmd /c exit".into()));
    write(&f.key, "Programs", RegKind::String, RegValue::Str("one.exe, two.exe,three.exe".into()));
    write(&f.key, "Enabled", RegKind::DWord, RegValue::DWord(1));
    let item = |kind: &str, sub: &str, value: &str, command: &str| StartupItem {
        id: ids::extension_id(kind, HKCU, sub, value, "Registry64"), name: format!("{}-{}", kind, value), source: "Extension".into(), scope: "User".into(),
        command: command.into(), location: format!(r"{}\{}\{}", HKCU, sub, value), enabled: true, registry_view: "Registry64".into(), ..Default::default() };
    let expand = |s: &str| msm_core::paths::expand_system_module_path(s);
    let routes = [
        item("ie-bho", &class, "", "helper.dll"), item("image-hijack", &f.key, "Debugger", "cmd /c exit"),
        item("terminal-server-startup", &f.key, "Programs#1", &expand("one.exe")), item("terminal-server-startup", &f.key, "Programs#2", &expand("two.exe")),
        item("winsock-namespace", &f.key, "Enabled", "name.dll"), item("credential-provider", &class, "Disabled", "sign.dll"),
    ];
    let (sign_in, others) = routes.split_last().unwrap();
    disable_forced(sign_in).unwrap();
    assert_eq!(probe::is_off(sign_in), Some(true));
    enable_forced(sign_in).unwrap();
    assert_eq!(probe::is_off(sign_in), Some(false));
    assert_eq!(set_routes_best_effort(others, false), (5, vec![]));
    assert!(others.iter().all(|r| probe::is_off(r) == Some(true)));
    assert!(open_subkey(RegRoot::CurrentUser, &class, RegView::Default).is_none());
    assert_eq!(f.read("Programs").as_deref(), Some("three.exe"));
    assert_eq!(f.read("Enabled").as_deref(), Some("0"));
    assert_eq!(guard::enforce(guard::Pace::Full).len(), 0);
    write(&f.key, "Programs", RegKind::String, RegValue::Str("three.exe,two.exe".into()));
    assert_eq!(guard::enforce(guard::Pace::Now).len(), 1);
    assert_eq!(f.read("Programs").as_deref(), Some("three.exe"));
    assert_eq!(undo_toggle(others, false), (5, vec![]));
    let key = open_subkey(RegRoot::CurrentUser, &class, RegView::Default).unwrap();
    assert_eq!(key.value("Extra").map(|(_, v)| v.display()).as_deref(), Some("7"));
    assert_eq!(f.read("Debugger").as_deref(), Some("cmd /c exit"));
    assert_eq!(f.read("Enabled").as_deref(), Some("1"));
    assert!(["one.exe", "two.exe", "three.exe"].iter().all(|p| f.read("Programs").unwrap().contains(p)));
    assert_eq!(guard::enforce(guard::Pace::Full).len(), 0);
}

#[test]
fn a_kind_that_cannot_be_switched_off_says_so_at_once() {
    let _f = fx("unsupported");
    let began = Instant::now();
    let item = StartupItem { id: format!("error|x|{}", b64("y")), name: "Broken".into(), enabled: true, ..Default::default() };
    assert!(disable_forced(&item).unwrap_err().contains("cannot be switched off"));
    assert!(began.elapsed().as_millis() < 400, "took {:?}", began.elapsed());
}
