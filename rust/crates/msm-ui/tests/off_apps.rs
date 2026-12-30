//! An app that is switched off stays off, whatever it registers next. Isolated state, no live entry involved.
use msm_core::model::StartupItem;
use msm_ui::apps;

fn item(source: &str, name: &str, command: &str, location: &str) -> StartupItem {
    StartupItem { id: format!("{}|{}|{}", source, location, name), source: source.into(), name: name.into(), command: command.into(), location: location.into(), enabled: true, ..Default::default() }
}

#[test]
fn whatever_a_switched_off_app_registers_counts_as_returned_until_the_user_enables_it() {
    let root = std::env::temp_dir().join(format!("msm-test-off-apps-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::env::set_var("MSM_STATE_ROOT", &root);
    let run = item("Registry Run", "Apollo", r"C:\Program Files\App\app.exe", "HKCU");
    let known_before = item("Scheduled Task", "App Old Task", r"C:\Program Files\App\old.exe", r"\App Old Task");
    msm_state::first_seen::observe(&[run.clone(), known_before.clone()]);
    assert!(apps::returned(&[run.clone()]).is_empty(), "nothing is off yet");
    let mut listed = run.clone();
    listed.enabled = false;
    apps::keep_app_off(&[listed.clone()], &[listed.clone()], "Apollo");
    let now = [
        known_before.clone(), item("Scheduled Task", "App Updater 9.1.2", r"C:\Program Files\App\9.1.2\up.exe", r"\App Updater"),
        item("Startup Approval", "Apollo", "Windows did not expose the launch command", "HKCU"),
        item("Image Hijack", "app.exe", r"C:\Program Files\App\app.exe", "HKLM"), item("System Driver", "appdrv", r"C:\Program Files\App\app.sys", "HKLM"),
        item("Registry Run", "Other", r"C:\Program Files\Other\other.exe", "HKCU"), listed.clone(),
    ];
    let names = |items: &[StartupItem]| apps::returned(items).into_iter().map(|i| i.name).collect::<Vec<_>>();
    assert_eq!(names(&now), ["App Old Task", "App Updater 9.1.2", "Apollo"]);
    // Added through this app: wanted.
    msm_state::enabled::upsert(&msm_state::enabled::Row { kind: "task".into(), name: "App Old Task".into(), location: r"\App Old Task".into(), task_location: r"\App Old Task".into(), ..Default::default() });
    assert_eq!(names(&now), ["App Updater 9.1.2", "Apollo"]);
    // Enabling any part of the app ends it.
    apps::undo(&[], true, "Nobody");
    apps::enable(&now, &[now[1].clone()]);
    assert!(names(&now).is_empty());

    // On although it is marked to stay off: Enable lifts the mark and leaves the entry as it is.
    use msm_core::reg::*;
    let key = format!(r"Software\MichStartupMasterTest\{}-guarded", std::process::id());
    create_subkey(RegRoot::CurrentUser, &key, RegView::Default).unwrap().set_value("Tool", RegKind::String, &RegValue::Str("tool.exe -x".into()));
    let on = StartupItem { id: msm_core::ids::reg_id("User", "HKEY_CURRENT_USER", &key, "Tool", "Registry64"), scope: "User".into(), ..item("Registry Run", "Tool", "tool.exe -x", &key) };
    msm_state::protected_disabled::protect(&on);
    let outcome = apps::enable(&[on.clone()], &[on.clone()]);
    assert_eq!((outcome.done, outcome.failures), (1, vec![]));
    assert!(msm_state::protected_disabled::load_rows().is_empty());
    assert!(msm_actions::guard::enforce(msm_actions::guard::Pace::Full).is_empty());
    let value = open_subkey(RegRoot::CurrentUser, &key, RegView::Default).and_then(|k| k.value("Tool")).map(|(_, v)| v.display());
    let _ = std::process::Command::new("reg.exe").args(["delete", &format!(r"HKCU\{}", key), "/f"]).output();
    assert_eq!(value.as_deref(), Some("tool.exe -x"));
    std::fs::remove_dir_all(&root).ok();
}
