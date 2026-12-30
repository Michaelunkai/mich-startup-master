//! A cheap look at everything that decides what starts with Windows. A new, changed or removed entry
//! changes the number; nothing else does. Milliseconds of work, so it can run at every notification.

use crate::reg::*;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

const CURRENT: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion";
const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// (key, levels below it) read in both registry views of the machine and in every loaded profile.
fn places() -> Vec<(String, u8)> {
    let mut all: Vec<(String, u8)> = crate::views::RUN_KEYS.iter().map(|key| (key.to_string(), 0)).collect();
    all.extend([
        (format!(r"{}\RunOnceEx", CURRENT), 2), (format!(r"{}\Winlogon", NT), 0), (format!(r"{}\Winlogon\Notify", NT), 1),
        (format!(r"{}\Winlogon\GpExtensions", NT), 0), (format!(r"{}\Windows", NT), 0), (format!(r"{}\Image File Execution Options", NT), 1),
        (format!(r"{}\SilentProcessExit", NT), 1), (format!(r"{}\Font Drivers", NT), 0), (format!(r"{}\Drivers32", NT), 0),
        (r"SOFTWARE\Microsoft\Active Setup\Installed Components".into(), 1), (r"SOFTWARE\Microsoft\Command Processor".into(), 0),
        (format!(r"{}\ShellServiceObjectDelayLoad", CURRENT), 0), (format!(r"{}\Explorer\SharedTaskScheduler", CURRENT), 0),
        (format!(r"{}\Explorer\ShellServiceObjects", CURRENT), 1), (format!(r"{}\Explorer\ShellIconOverlayIdentifiers", CURRENT), 1),
        (format!(r"{}\Explorer\Browser Helper Objects", CURRENT), 0), (format!(r"{}\Explorer\StartupApproved", CURRENT), 1),
        (format!(r"{}\Authentication", CURRENT), 2), (format!(r"{}\Group Policy\Scripts", CURRENT), 4), ("Environment".into(), 0),
    ]);
    all
}
const MACHINE: [(&str, u8); 7] = [
    (r"SYSTEM\CurrentControlSet\Control\Session Manager", 0), (r"SYSTEM\CurrentControlSet\Control\Session Manager\AppCertDlls", 0),
    (r"SYSTEM\CurrentControlSet\Control\Session Manager\KnownDLLs", 0), (r"SYSTEM\CurrentControlSet\Control\Lsa", 0),
    (r"SYSTEM\CurrentControlSet\Control\SecurityProviders", 0), (r"SYSTEM\CurrentControlSet\Control\Print\Monitors", 1),
    (r"SYSTEM\CurrentControlSet\Control\NetworkProvider\Order", 0),
];

fn key(hash: &mut DefaultHasher, root: RegRoot, path: &str, view: RegView, depth: u8, names: Option<&[&str]>) {
    let Some(handle) = open_subkey(root, path, view) else { return };
    path.hash(hash);
    for name in handle.value_names() {
        if names.is_some_and(|wanted| !wanted.iter().any(|w| w.eq_ignore_ascii_case(&name))) { continue; }
        name.hash(hash);
        if let Some((_, value)) = handle.value(&name) { value.serialize().hash(hash); }
    }
    if depth > 0 {
        for child in handle.subkey_names() { key(hash, root, &format!("{}\\{}", path, child), view, depth - 1, names); }
    }
}

fn folder(hash: &mut DefaultHasher, path: &std::path::Path, depth: u8) {
    let Ok(entries) = std::fs::read_dir(path) else { return };
    let mut files: Vec<_> = entries.flatten().map(|e| (e.path(), e.metadata().ok())).collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, meta) in files {
        path.hash(hash);
        match meta {
            Some(meta) if meta.is_dir() => if depth > 0 { folder(hash, &path, depth - 1) },
            Some(meta) => (meta.len(), meta.modified().ok()).hash(hash),
            None => {}
        }
    }
}

/// Values of the Session Manager and Winlogon keys that change on their own and start nothing.
fn starts_something(path: &str) -> Option<&'static [&'static str]> {
    if path.ends_with("Session Manager") { return Some(&["BootExecute", "SetupExecute", "Execute", "S0InitialCommand"]); }
    if path.ends_with(r"CurrentVersion\Winlogon") { return Some(&["Shell", "Userinit", "Taskman", "AppSetup", "System", "VmApplet"]); }
    if path.ends_with(r"CurrentVersion\Windows") { return Some(&["Load", "Run", "AppInit_DLLs", "LoadAppInit_DLLs", "IconServiceLib"]); }
    if path.ends_with(r"Control\Lsa") { return Some(&["Authentication Packages", "Notification Packages", "Security Packages"]); }
    if path.ends_with("Environment") { return Some(&["UserInitMprLogonScript"]); }
    None
}

pub fn take() -> u64 {
    let mut hash = DefaultHasher::new();
    let places = places();
    for (path, depth) in &places {
        for view in startup_registry_views() { key(&mut hash, RegRoot::LocalMachine, path, view, *depth, starts_something(path)); }
        key(&mut hash, RegRoot::CurrentUser, path, RegView::Default, *depth, starts_something(path));
    }
    for (path, depth) in MACHINE { key(&mut hash, RegRoot::LocalMachine, path, RegView::Default, depth, starts_something(path)); }
    for (sid, _) in crate::hive::loaded_user_hives() {
        for (path, depth) in &places { key(&mut hash, RegRoot::Users, &format!("{}\\{}", sid, path), RegView::Default, *depth, starts_something(path)); }
    }
    const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
    if let Some(services) = open_subkey(RegRoot::LocalMachine, SERVICES, RegView::Default) {
        for name in services.subkey_names() {
            let Some(service) = open_subkey(RegRoot::LocalMachine, &format!("{}\\{}", SERVICES, name), RegView::Default) else { continue };
            let Some((_, start)) = service.value("Start") else { continue };
            // Windows moves BITS between automatic and manual by itself.
            if name.eq_ignore_ascii_case("BITS") { continue; }
            (name, start.serialize(), service.value("ImagePath").map(|(_, v)| v.serialize())).hash(&mut hash);
        }
    }
    key(&mut hash, RegRoot::LocalMachine, crate::tasks_com::TASK_TREE, RegView::Default, 8, Some(&["Id"]));
    folder(&mut hash, std::path::Path::new(&crate::scan_folders::user_startup_folder()), 0);
    folder(&mut hash, std::path::Path::new(&crate::scan_folders::common_startup_folder()), 0);
    folder(&mut hash, &std::path::Path::new(&crate::paths::system_dir()).join("Tasks"), 8);
    hash.finish()
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_is_stable_and_cheap() {
        let began = std::time::Instant::now();
        let first = super::take();
        let took = began.elapsed();
        assert_eq!(first, super::take());
        assert!(took.as_millis() < 1500, "took {:?}", took);
        eprintln!("fingerprint took {:?}", took);
    }

    #[test]
    fn a_new_entry_changes_it() {
        use crate::reg::*;
        let path = format!(r"Software\MichStartupMasterTest\{}-print", std::process::id());
        let take = || { let mut h = std::collections::hash_map::DefaultHasher::new(); super::key(&mut h, RegRoot::CurrentUser, &path, RegView::Default, 1, None); std::hash::Hasher::finish(&h) };
        let empty = take();
        create_subkey(RegRoot::CurrentUser, &path, RegView::Default).unwrap().set_value("New", RegKind::String, &RegValue::Str("x.exe".into()));
        let one = take();
        create_subkey(RegRoot::CurrentUser, &path, RegView::Default).unwrap().set_value("New", RegKind::String, &RegValue::Str("y.exe".into()));
        let changed = take();
        let _ = std::process::Command::new("reg.exe").args(["delete", &format!(r"HKCU\{}", path), "/f"]).output();
        assert!(empty != one && one != changed);
    }
}
