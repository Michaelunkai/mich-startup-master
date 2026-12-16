//! Fixture tests: temp state root + temp audit log only. Never touches live startup items.
use msm_actions::*;
use msm_core::model::StartupItem;
use msm_core::util::b64;
use std::path::PathBuf;
use std::sync::Mutex;

static ENV: Mutex<()> = Mutex::new(());

struct Fx { root: PathBuf, audit: PathBuf, _g: std::sync::MutexGuard<'static, ()> }

fn fx(tag: &str) -> Fx {
    let g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("msm-test-actions-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let audit = root.join("audit.log");
    std::env::set_var("MSM_STATE_ROOT", &root);
    std::env::set_var("MSM_ACTION_AUDIT_LOG", &audit);
    Fx { root, audit, _g: g }
}
impl Drop for Fx { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); } }

fn good(n: &str) -> StartupItem {
    StartupItem { id: format!("legacy|{}", b64(n)), location: format!("fx-good-{}", n), enabled: true, can_disable: true, ..Default::default() }
}
fn bad(n: &str) -> StartupItem {
    StartupItem { id: format!("zzbogus|{}", n), location: format!("fx-bad-{}", n), enabled: true, can_disable: true, ..Default::default() }
}
fn bad_enable(n: &str) -> StartupItem {
    StartupItem { id: format!("staleapproval|{}", n), location: format!("fx-stale-{}", n), enabled: false, can_disable: true, ..Default::default() }
}

fn stores() -> Vec<(PathBuf, Option<Vec<u8>>)> {
    [msm_state::disabled_store(), msm_state::enabled_store(), msm_state::protected_disabled_store(),
     msm_state::protected_quiet_store(), msm_state::migrated_marker_path()]
        .into_iter().map(|p| { let b = std::fs::read(&p).ok(); (p, b) }).collect()
}

fn seed() {
    std::fs::write(msm_state::enabled_store(), b"seed-enabled\n").unwrap();
    std::fs::write(msm_state::disabled_store(), b"seed-disabled\n").unwrap();
}

#[test]
fn mixed_row_three_routes_reports_each_failing_route() {
    let _f = fx("mixed");
    let routes = vec![good("a"), bad("b"), bad("c")];
    let (applied, failures) = set_routes_best_effort(&routes, false);
    assert_eq!(applied, 1);
    assert_eq!(failures.len(), 2);
    assert!(failures[0].starts_with("fx-bad-b: ") && failures[1].starts_with("fx-bad-c: "), "{:?}", failures);
    assert!(failures.iter().all(|f| f.contains("stage zzbogus")));
}

#[test]
fn mixed_row_all_good_disables_all() {
    let _f = fx("mixedok");
    let (applied, failures) = set_routes_best_effort(&[good("a"), good("b"), good("c")], false);
    assert_eq!((applied, failures.len()), (3, 0));
}

#[test]
fn bulk_disable_failure_names_item_and_restores_prior_state() {
    let _f = fx("bulkdis");
    seed();
    let before = stores();
    let err = disable_all_routes(&[good("a"), bad("b")], false).unwrap_err();
    assert!(err.contains("fx-bad-b"), "{}", err);
    assert!(err.contains("every earlier startup route and intent store was restored"), "{}", err);
    assert_eq!(stores(), before, "stores must be byte-identical (migrated marker from good route rolled back)");
}

#[test]
fn bulk_enable_partial_failure_restores_prior_state() {
    let _f = fx("bulkena");
    seed();
    let before = stores();
    let err = enable_all_routes(&[bad_enable("x"), bad_enable("y")], false).unwrap_err();
    assert!(err.contains("Bulk enable failed at fx-stale-") , "{}", err);
    assert_eq!(stores(), before);
}

#[test]
fn failed_disable_leaves_no_residue() {
    let f = fx("residue");
    let err = disable_forced(&bad("r")).unwrap_err();
    assert!(err.contains("fx-bad-r"));
    for (p, b) in stores() { assert!(b.is_none(), "residue in {:?}", p); }
    // seeded stores stay identical too
    seed();
    let before = stores();
    let _ = disable_forced(&bad("r2")).unwrap_err();
    assert_eq!(stores(), before);
    drop(f);
}

#[test]
fn audit_one_line_per_action_with_stage_results() {
    let f = fx("audit");
    disable_forced(&good("a")).unwrap();
    disable_forced(&bad("b")).unwrap_err();
    let text = std::fs::read_to_string(&f.audit).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{}", text);
    assert!(lines[0].contains("\tDisable\t") && lines[0].ends_with("mutate=ok"), "{}", lines[0]);
    assert!(lines[1].contains("\tDisable\t") && lines[1].contains("fx-bad-b") && lines[1].contains("mutate=err(") && lines[1].contains("rollback=ok"), "{}", lines[1]);
    assert!(!f.audit.starts_with(msm_core::paths::local_app_data()) );
}
