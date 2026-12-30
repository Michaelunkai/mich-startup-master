//! Temp-dir fixtures only: MSM_STATE_ROOT points at a unique MichStartupMaster-test-* dir.
use msm_core::model::StartupItem;
use msm_state::{disabled, enabled, first_seen, known, protected_disabled, protected_quiet, store};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

static LOCK: Mutex<()> = Mutex::new(());

struct Fixture {
    root: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl Fixture {
    fn new(tag: &str) -> Fixture {
        let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("MichStartupMaster-test-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::env::set_var("MSM_STATE_ROOT", &root);
        std::env::remove_var("MSM_KNOWN_STORE");
        std::env::remove_var("MSM_FIRST_SEEN_STORE");
        assert!(msm_state::disabled_store().starts_with(&root), "state path must be under temp root");
        Fixture { root, _guard: guard }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn item(name: &str, command: &str) -> StartupItem {
    StartupItem {
        id: format!("reg|{}", name), name: name.into(), source: "Registry Run".into(),
        scope: "User".into(), command: command.into(), location: r"HKCU\Run".into(), ..Default::default()
    }
}

fn residue(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp.") || n.ends_with(".bak") || n.contains(".rollback.")).collect()).unwrap_or_default()
}

// (a) boot reconciliation
#[test]
fn retired_disabled_record_is_not_resurrected() {
    let _f = Fixture::new("retire");
    let id = disabled::add("folder", "Foo", "User", r"C:\x\foo.lnk", r"C:\x", "st");
    assert_eq!(disabled::load_disabled_items().len(), 1);
    disabled::remove(&id);
    assert!(disabled::load_disabled_items().is_empty());
    // boot reconcile reads/enforces; nothing may bring the record back
    let _ = protected_quiet::enforce_protected();
    assert!(disabled::load_disabled_items().is_empty());
    assert!(std::fs::read_to_string(msm_state::disabled_store()).unwrap().trim().is_empty());
}

#[test]
fn protected_disabled_store_adds_and_removes_one_row() {
    let _f = Fixture::new("protdis");
    let mut it = item("Ghost", r"C:\no\such\ghost.exe");
    it.id = "disabled|folder|abc".into();
    it.source = "Startup Folder".into();
    it.status = r"C:\no\such\ghost.lnk".into(); // missing file: enforcement is a no-op
    protected_disabled::protect(&it);
    let key = protected_disabled::key_for_item(&it);
    assert!(protected_disabled::is_protected(&key));
    assert_eq!(protected_disabled::load_rows_cached().len(), 1);
    protected_disabled::unprotect(&it);
    assert!(!protected_disabled::is_protected(&key));
    assert!(protected_disabled::load_rows_cached().is_empty());
}

#[test]
fn protected_quiet_missing_target_fails_without_touching_store() {
    let _f = Fixture::new("protq");
    let task = r"\MichStartupMaster\Quiet-Test";
    protected_quiet::protect_task(task, r"C:\no\such\app.exe", "--x");
    assert!(protected_quiet::is_protected(task));
    let before = std::fs::read(msm_state::protected_quiet_store()).unwrap();
    let receipt = protected_quiet::enforce_protected();
    assert!(receipt.contains("protected=1 actions=0 started=0 failures=1"), "{}", receipt);
    assert_eq!(std::fs::read(msm_state::protected_quiet_store()).unwrap(), before);
    protected_quiet::unprotect_task(task);
    assert!(!protected_quiet::is_protected(task));
}

#[test]
fn one_record_per_place_and_the_first_start_type_wins() {
    let _f = Fixture::new("place");
    let add = |status: &str| disabled::add("service", "Svc", "Machine", "x.exe", r"HKLM\Services\Svc", status);
    add("Svc\t2");
    add("Svc\t3"); // a program made it manual, then it was switched off again
    assert_eq!(disabled::load_disabled_items().len(), 2, "nothing is dropped before the switch worked");
    disabled::keep_newest();
    let records = disabled::load_disabled_items();
    assert_eq!(records.iter().map(|r| r.status.as_str()).collect::<Vec<_>>(), ["Svc\t2"]);
    // Copies an older version left behind: the newer one says manual, the first one automatic.
    let store = msm_state::disabled_store();
    let line = |id: &str, status: &str| [id, "service", &msm_core::util::b64("Old"), &msm_core::util::b64("Machine"), &msm_core::util::b64("x"), &msm_core::util::b64("l"), &msm_core::util::b64(status)].join("\t");
    let mut text = std::fs::read_to_string(&store).unwrap();
    text.push_str(&format!("{}\r\n{}\r\n", line("disabled|service|1", "Old\t2"), line("disabled|service|2", "Old\t3")));
    std::fs::write(&store, text).unwrap();
    disabled::keep_newest();
    assert_eq!(disabled::load_disabled_items().iter().map(|r| (r.id.as_str(), r.status.as_str())).filter(|(id, _)| id.len() < 20).collect::<Vec<_>>(), [("disabled|service|2", "Old\t2")]);
    add("Other\t3");
    assert_eq!(disabled::load_disabled_items().len(), 3);
}

#[test]
fn an_enabled_app_is_forgotten_with_everything_it_was_known_by() {
    use msm_state::disabled_apps;
    let _f = Fixture::new("apps");
    disabled_apps::add(&["path:a".into(), "name:app".into()], "App");
    disabled_apps::add(&["path:old".into()], "App  \u{00B7}  startup\\app.cmd");
    disabled_apps::add(&["path:b".into()], "Other");
    disabled_apps::remove(&["path:unknown".into()]);
    assert_eq!(disabled_apps::load().len(), 4);
    disabled_apps::remove(&["name:app".into()]);
    assert_eq!(disabled_apps::load().into_iter().map(|(key, _)| key).collect::<Vec<_>>(), ["path:b"]);
}

#[test]
fn enabled_store_roundtrip_and_remove() {
    let _f = Fixture::new("enabled");
    let task = r"\MichStartupMaster\A";
    let row = enabled::Row { kind: "registry".into(), name: "A".into(), location: r"HKCU\Run".into(),
        mode: "tray".into(), task_location: task.into(), ..Default::default() };
    enabled::upsert(&row);
    enabled::upsert(&row); // idempotent
    assert_eq!(enabled::load().len(), 1);
    assert!(msm_state::is_quiet_task(task));
    enabled::remove_by_task(task);
    assert!(enabled::load().is_empty());
}

// (b) toast baseline
#[test]
fn known_baseline_persists_no_duplicate_notifications() {
    let _f = Fixture::new("known");
    let a = item("A", r"C:\a.exe");
    let b = item("B", r"C:\b.exe");
    assert!(known::detect_new_with(&[a.clone()]).is_empty(), "first call seeds only");
    assert!(msm_state::known_store_path().exists());
    // "restart": no in-memory state, baseline comes from disk
    assert!(known::detect_new_with(&[a.clone()]).is_empty());
    let fresh = known::detect_new_with(&[a.clone(), b.clone()]);
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].name, "B");
    assert!(known::detect_new_with(&[a.clone(), b.clone()]).is_empty(), "B notified once only");
    let mut err = item("E", "x");
    err.id = "error|scan".into();
    assert!(known::detect_new_with(&[a, b, err]).is_empty(), "error rows never notify");
}

#[test]
fn first_seen_timestamp_is_stable_across_observations() {
    let _f = Fixture::new("firstseen");
    let a = item("A", r"C:\a.exe");
    assert_eq!(first_seen::utc_of(&a), 0);
    first_seen::observe(&[a.clone()]);
    let t1 = first_seen::utc_of(&a);
    assert!(t1 > 0);
    std::thread::sleep(std::time::Duration::from_millis(5));
    first_seen::observe(&[a.clone(), item("B", "b")]);
    assert_eq!(first_seen::utc_of(&a), t1, "baseline must not move");
    assert!(first_seen::utc_of(&item("B", "b")) >= t1);
}

// (d) failed disable leaves zero residue
#[test]
fn rolled_back_disable_leaves_no_residue() {
    let f = Fixture::new("rollback");
    let dis = msm_state::disabled_store();
    let en = msm_state::enabled_store();
    let snaps = (store::StoreSnapshot::capture(&dis), store::StoreSnapshot::capture(&en));
    // disable attempt writes both stores, then fails
    let id = disabled::add("reg", "Foo", "User", "cmd", r"HKCU\Run", "st");
    enabled::upsert(&enabled::Row { kind: "registry".into(), name: "Foo".into(), location: r"HKCU\Run".into(), ..Default::default() });
    assert!(dis.exists() && en.exists() && !id.is_empty());
    snaps.0.restore().unwrap();
    snaps.1.restore().unwrap();
    assert!(!dis.exists(), "disabled store must be absent again");
    assert!(!en.exists(), "enabled store must be absent again");
    assert!(disabled::load_disabled_items().is_empty() && enabled::load().is_empty());
    assert!(residue(&f.root).is_empty(), "{:?}", residue(&f.root));
}

#[test]
fn rollback_restores_preexisting_content_exactly() {
    let f = Fixture::new("rollback2");
    let keep = disabled::add("folder", "Keep", "User", "c", "l", "s");
    let snap = store::StoreSnapshot::capture(&msm_state::disabled_store());
    let before = std::fs::read(msm_state::disabled_store()).unwrap();
    disabled::add("folder", "Extra", "User", "c", "l", "s");
    snap.restore().unwrap();
    let items = disabled::load_disabled_items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, keep);
    assert_eq!(std::fs::read(msm_state::disabled_store()).unwrap(), before);
    assert!(residue(&f.root).is_empty());
}
