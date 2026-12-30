//! One app, one name: which entries belong together, and switching all of them with one click.
//! The window and the command line both go through here.

use crate::view::{self, InventoryRow, SortMode};
use msm_core::model::StartupItem;
use msm_core::util::expand_env;
use msm_state::disabled_apps;
use once_cell::sync::Lazy;
use regex::Regex;

/// Folders that hold one folder per app.
static APP_PARENTS: Lazy<Vec<String>> = Lazy::new(|| {
    [r"%ProgramFiles%", r"%ProgramFiles(x86)%", r"%ProgramW6432%", r"%ProgramData%", r"%LOCALAPPDATA%\Programs", r"%LOCALAPPDATA%", r"%APPDATA%", r"F:\backup\windowsapps\installed"]
        .iter().map(|p| expand_env(p).trim_end_matches('\\').to_lowercase()).filter(|p| p.contains(":\\")).collect()
});
/// Folders named after a maker, a store or nothing: the app is one level further down.
const MAKERS: [&str; 36] = ["google", "microsoft", "nvidia corporation", "nvidia", "amd", "intel", "adobe", "corsair", "razer", "logitech", "logi", "asus",
    "msi", "gigabyte", "dell", "hp", "lenovo", "samsung", "jetbrains", "apple", "oracle", "java", "vmware", "autodesk", "valve", "epic games", "ea games",
    "iobit", "windowsapps", "packages", "programs", "package cache", "temp", "tools", "mozilla", "fixers"];
const SHARED: [&str; 5] = ["common files", "microsoft shared", "nodejs", "autohotkey", "microsoft.net"];
/// Names that say what an entry does, not whose it is.
static GENERIC: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"^(?:(?:auto|app|my|new|the)?(?:update|updater|updateservice|helper|service|services|launcher|start|startup|run|runner|watchdog|agent|tray|main|index|server|client|background|monitor|setup|install|installer|install|script|task|tasks|test|program|application|app|bridge|daemon|host|loader|default|shell|current|user|admin|system|logon|login|boot|installed|scheduled|microsoft|windows|local|open|session|backup|study|project|work|data|home|file|document|download|desktop|public|game|media|music|video|photo|tool|util|dev|code|source|bin|diag)s?)+$").unwrap());

/// A name without version, architecture, scope and id: "Plex Media Server 1.43.6 (x64)" is "Plex Media Server".
pub fn easy_name(name: &str) -> String {
    static NOISE: Lazy<Regex> = Lazy::new(|| Regex::new(
        r"(?i)[_\s-]*\{?[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\}?|\s*\((?:x64|x86|user|machine|64-bit|32-bit|64 bit|32 bit|current user|all users)[^)]*\)|[\s_-]*\bv?\d+(?:\.\d+){1,}\b\.?|\.(?:exe|lnk|cmd|bat|vbs|ps1|url)$|[_\s][0-9a-f]{8,32}$").unwrap());
    let clean = NOISE.replace_all(name.trim(), "").trim_matches(|c: char| c.is_whitespace() || "-_·.,".contains(c)).to_string();
    if clean.chars().filter(|c| c.is_alphanumeric()).count() < 2 { name.trim().to_string() } else { clean }
}

fn bare(text: &str) -> String { text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() }

fn name_key(name: &str) -> Option<String> {
    let bare = bare(&easy_name(name));
    (bare.chars().count() >= 4 && !GENERIC.is_match(&bare)).then(|| format!("name:{}", bare))
}

/// "UnrestrictedAi-Health" is about UnrestrictedAi.
fn first_word(name: &str) -> String {
    easy_name(name).split(|c: char| c.is_whitespace() || "-_.".contains(c)).next().unwrap_or("").to_string()
}

/// The program an entry really starts, with short 8.3 names written out.
fn program_of(item: &StartupItem) -> Option<String> {
    let identity = view::canonical_target_identity(item);
    let path = identity.strip_prefix("path:")?.to_string();
    if msm_core::humans::is_shared_host(&path) { return None; }
    // A script in a Startup folder is only the switch of some app: its name says which.
    if item.source == "Startup Folder" && msm_core::humans::is_script_path(&path) && path.contains(r"\start menu\programs\startup\") { return None; }
    Some(if path.contains('~') { msm_core::paths::long_path(&path).to_lowercase() } else { path })
}

fn install_root(path: &str) -> Option<String> {
    let parent = APP_PARENTS.iter().filter(|p| path.starts_with(&format!("{}\\", p))).max_by_key(|p| p.len())?;
    // Data folders are full of scripts that belong to something else.
    if msm_core::humans::is_script_path(path) && !parent.contains("program files") && !parent.contains("installed") { return None; }
    let mut parts = path[parent.len() + 1..].split('\\');
    let first = parts.next()?;
    if SHARED.contains(&first) { return None; }
    let folder = if MAKERS.contains(&first) { format!("{}\\{}", first, parts.next()?) } else { first.to_string() };
    // Windows' own data folder holds the Startup folders: what lies there belongs to many apps.
    if folder == r"microsoft\windows" { return None; }
    // The last part is the program itself: it must sit inside the app folder, not next to it.
    parts.next()?;
    Some(format!("root:{}", folder))
}

/// A project folder that carries the entry's own first word: `D:\\work\\MyTool\\jobs\\check.ps1` of "MyTool-Check".
fn project_root(path: &str, name: &str) -> Option<String> {
    let word = bare(&first_word(name));
    if word.chars().count() < 5 || GENERIC.is_match(&word) { return None; }
    let mut at = 0;
    path.rsplit_once('\\')?.0.split('\\').find_map(|segment| {
        at += segment.len() + 1;
        (bare(segment) == word).then(|| format!("root:{}", &path[..at - 1]))
    })
}

/// A redirection in the image list usually blocks its program. It never belongs to the app it blocks.
fn stands_alone(item: &StartupItem) -> bool {
    item.source == "Image Hijack" || item.id.starts_with("error|")
}

/// Everything this entry's app is known by. Two entries that share one key are the same app.
pub fn keys(item: &StartupItem) -> Vec<String> {
    let mut keys = vec![view::application_group_identity(item).to_lowercase()];
    // Parts of Windows keep their own rows: their names and folders say nothing about an app.
    if stands_alone(item) || view::is_windows_component(item) { return keys; }
    match program_of(item) {
        Some(program) => {
            keys.extend(install_root(&program));
            keys.extend(project_root(&program, &item.name));
            keys.push(format!("path:{}", program));
        }
        // No program of its own (a leftover flag, a store app): the name is all there is.
        None => keys.extend(name_key(&own_name(item))),
    }
    keys.sort();
    keys.dedup();
    keys
}

/// Join groups that share a key. The order of the first member decides the order of the result.
pub(crate) fn merge(groups: Vec<(String, Vec<StartupItem>)>) -> Vec<(String, Vec<StartupItem>)> {
    fn top(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i { parent[i] = parent[parent[i]]; i = parent[i]; }
        i
    }
    let mut parent: Vec<usize> = (0..groups.len()).collect();
    let mut owner: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (index, (_, routes)) in groups.iter().enumerate() {
        for key in routes.iter().flat_map(keys) {
            let known = *owner.entry(key).or_insert(index);
            let (a, b) = (top(&mut parent, known), top(&mut parent, index));
            parent[a.max(b)] = a.min(b);
        }
    }
    // An entry without a program of its own joins the app of its name, unless two apps carry that name.
    let mut named: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
    for (index, (_, routes)) in groups.iter().enumerate() {
        for route in routes.iter().filter(|r| !stands_alone(r) && !view::is_windows_component(r)) {
            if let Some(key) = name_key(&own_name(route)) { named.entry(key).or_default().push(index); }
        }
    }
    // Windows' own mirror of a Startup file names no program of its own either.
    let nameless: Vec<bool> = groups.iter().map(|(_, routes)| {
        let own = |r: &&StartupItem| r.source != "Startup Command";
        if routes.iter().any(|r| own(&r)) { routes.iter().filter(own).all(|r| program_of(r).is_none()) } else { routes.iter().all(|r| program_of(r).is_none()) }
    }).collect();
    for members in named.values() {
        let mut apps: Vec<usize> = members.iter().filter(|&&i| !nameless[i]).map(|&i| top(&mut parent, i)).collect();
        apps.sort();
        apps.dedup();
        if apps.len() != 1 { continue; }
        for &index in members.iter().filter(|&&i| nameless[i]) {
            let (a, b) = (top(&mut parent, apps[0]), top(&mut parent, index));
            parent[a.max(b)] = a.min(b);
        }
    }
    let mut merged: std::collections::BTreeMap<usize, (String, Vec<StartupItem>)> = std::collections::BTreeMap::new();
    for (index, (identity, routes)) in groups.into_iter().enumerate() {
        let entry = merged.entry(top(&mut parent, index)).or_insert_with(|| (identity.clone(), Vec::new()));
        // The scan order changes from run to run; the row must keep its key.
        if identity < entry.0 { entry.0 = identity; }
        entry.1.extend(routes);
    }
    merged.into_values().collect()
}

/// What an entry calls itself. A script is not called after the program that runs it.
fn own_name(item: &StartupItem) -> String {
    let hosted = item.application_identity.starts_with("installed-product:") && view::application_group_identity(item) != item.application_identity;
    let own = easy_name(item.name.rsplit('\\').next().unwrap_or(&item.name));
    let given = easy_name(item.human_name());
    if hosted || given.chars().filter(|c| c.is_alphanumeric()).count() < 3 { own } else { given }
}

/// The words these names have in common at the front: "Advanced SystemCare Service", "Advanced SystemCare Tray".
fn shared_words(names: &[String], first: &str) -> String {
    let words = |name: &str| name.split(|c: char| c.is_whitespace() || "-_.".contains(c)).map(str::to_string).collect::<Vec<_>>();
    let mut common: Option<Vec<String>> = None;
    for name in names.iter().filter(|name| first_word(name).eq_ignore_ascii_case(first)) {
        let these = words(name);
        common = Some(match common {
            None => these,
            Some(known) => known.into_iter().zip(these).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).map(|(a, _)| a).collect(),
        });
    }
    common.unwrap_or_default().join(" ")
}

/// The one name of an app: the installed product's own, else the name several entries carry, else the word
/// most of them start with, else the folder they are named after, else the shortest name.
pub fn name_of(routes: &[StartupItem], primary: usize) -> String {
    let named: Vec<(&StartupItem, String)> = routes.iter().filter(|r| !r.source.starts_with("Stale")).map(|r| (r, own_name(r))).collect();
    if named.is_empty() { return routes.get(primary).map(|r| r.human_name().to_string()).unwrap_or_default(); }
    if let Some((_, name)) = named.iter().find(|(r, _)| r.application_identity.starts_with("installed-product:") && view::application_group_identity(r) == r.application_identity) { return name.clone(); }
    let count = |words: &[String], word: &str| words.iter().filter(|other| other.eq_ignore_ascii_case(word)).count();
    let most = |words: &[String]| words.iter().max_by(|a, b| count(words, a).cmp(&count(words, b)).then(b.chars().count().cmp(&a.chars().count())).then(b.cmp(a))).cloned().unwrap_or_default();
    let names: Vec<String> = named.iter().map(|(_, name)| name.clone()).collect();
    let common = most(&names);
    if names.len() == 1 || count(&names, &common) > 1 { return common; }
    let words: Vec<String> = names.iter().map(|name| first_word(name)).collect();
    let word = most(&words);
    if count(&words, &word) > 1 && count(&words, &word) * 2 >= words.len() && name_key(&word).is_some()
        && !MAKERS.iter().any(|maker| maker.split(' ').next() == Some(&word.to_lowercase())) { return shared_words(&names, &word); }
    named.iter().filter_map(|(r, _)| program_of(r)).filter_map(|program| {
        let folder = install_root(&program)?.rsplit(['\\', ':']).next()?.to_string();
        let real = msm_core::paths::long_path(&program).split('\\').find(|part| part.eq_ignore_ascii_case(&folder))?.to_string();
        names.iter().filter(|name| bare(name).contains(&bare(&real))).min_by_key(|name| (!name.contains(' '), name.chars().count())).cloned()
    }).next().unwrap_or(common)
}

/// Every entry of the apps these entries belong to, hidden ones included.
pub fn whole_app(items: &[StartupItem], picked: &[StartupItem]) -> Vec<StartupItem> {
    let mut routes: Vec<StartupItem> = view::build_app_rows_with_hidden(items, SortMode::Name).into_iter()
        .filter(|row| row.routes.iter().any(|r| picked.iter().any(|p| p.id == r.id))).flat_map(|row| row.routes).collect();
    for route in picked {
        if !routes.iter().any(|r| r.id == route.id) { routes.push(route.clone()); }
    }
    routes
}

#[derive(Default)]
pub struct Outcome {
    pub done: usize,
    pub failures: Vec<String>,
    /// What was asked to change: the input for Undo.
    pub routes: Vec<StartupItem>,
    /// Drivers left on because a device stops working without them.
    pub left_on: Vec<String>,
}

fn is_driver(item: &StartupItem) -> bool { item.source == "System Driver" }

/// What one click switches off: the clicked entries and everything else of the same app.
pub fn disable_plan(items: &[StartupItem], picked: &[StartupItem]) -> (Vec<StartupItem>, Vec<String>) {
    let app = whole_app(items, picked);
    // Clicking a driver itself switches it off. As a part of an app it stays when hardware hangs on it.
    let only_drivers = picked.iter().filter(|r| r.enabled).all(is_driver);
    let mut left_on = Vec::new();
    let routes = app.iter().filter(|r| r.enabled && !view::is_covered_startup_command_mirror(r, &app))
        .filter(|r| picked.iter().any(|p| p.id == r.id) || !(stands_alone(r) || view::is_windows_component(r)))
        .filter(|r| {
            let needed = is_driver(r) && !only_drivers && msm_core::services::is_device_filter(&msm_actions::service_name_from_item(r));
            if needed { left_on.push(r.name.clone()); }
            !needed
        }).cloned().collect();
    (routes, left_on)
}

pub fn disable(items: &[StartupItem], picked: &[StartupItem], name: &str) -> Outcome {
    let (routes, left_on) = disable_plan(items, picked);
    let (done, failures) = msm_actions::set_routes_best_effort(&routes, false);
    if failures.is_empty() {
        keep_app_off(items, picked, name);
    }
    Outcome { done, failures, routes, left_on }
}

/// Whatever this app registers from now on is switched off, without touching what it has now.
pub fn keep_app_off(items: &[StartupItem], picked: &[StartupItem], name: &str) {
    disabled_apps::add(&app_keys(&whole_app(items, picked)), name);
}

pub fn enable(items: &[StartupItem], picked: &[StartupItem]) -> Outcome {
    disabled_apps::remove(&app_keys(&whole_app(items, picked)));
    // On, but still marked to stay off: something else switched it on. Without this the guard would go on fighting it.
    let guarded = msm_state::protected_disabled::load_rows_cached();
    let is_guarded = |r: &StartupItem| { let key = msm_state::protected_disabled::key_for_item(r); guarded.iter().any(|row| row.key.eq_ignore_ascii_case(&key)) };
    let mut routes: Vec<StartupItem> = picked.iter().filter(|r| (!r.enabled || is_guarded(r)) && !view::is_covered_startup_command_mirror(r, picked)).cloned().collect();
    routes.iter_mut().for_each(|r| r.enabled = false);
    let (done, failures) = msm_actions::set_routes_best_effort(&routes, true);
    Outcome { done, failures, routes, left_on: Vec::new() }
}

/// Take back `disable` (`now_enabled` false) or `enable` (true).
pub fn undo(routes: &[StartupItem], now_enabled: bool, name: &str) -> Outcome {
    let keys = app_keys(routes);
    if now_enabled { disabled_apps::add(&keys, name) } else { disabled_apps::remove(&keys) }
    let (done, failures) = msm_actions::undo_toggle(routes, now_enabled);
    Outcome { done, failures, routes: routes.to_vec(), left_on: Vec::new() }
}

fn app_keys(routes: &[StartupItem]) -> Vec<String> {
    // A mirror knows only a file name, not where it is.
    let mirrors_only = routes.iter().all(|r| r.source == "Startup Command");
    let mut all: Vec<String> = routes.iter().filter(|r| !stands_alone(r) && (mirrors_only || r.source != "Startup Command"))
        .flat_map(|r| keys(r).into_iter().chain(name_key(&own_name(r)).filter(|_| !view::is_windows_component(r)))).collect();
    all.sort();
    all.dedup();
    all
}

/// Entries that are on although the user switched their whole app off: a new version of its updater, a task instead of a Run value.
pub fn returned(items: &[StartupItem]) -> Vec<StartupItem> {
    let off = disabled_apps::load();
    if off.is_empty() { return Vec::new(); }
    // What the user added or enabled through this app is wanted, whatever the rest of the app is.
    let wanted = msm_state::enabled::load();
    let is_wanted = |item: &StartupItem| wanted.iter().any(|row| (!row.task_location.is_empty() && row.task_location.eq_ignore_ascii_case(&item.location))
        || (row.location.eq_ignore_ascii_case(&item.location) && row.name.eq_ignore_ascii_case(&item.name)));
    items.iter().filter(|item| item.enabled && !is_wanted(item) && !stands_alone(item) && !is_driver(item) && !view::is_windows_component(item)
        && !msm_core::util::is_own_infrastructure(&format!("{} {} {}", item.name, item.location, item.command)))
        // Nothing of the app was left on, and enabling any part of it ends this: whatever is on came back by itself.
        .filter(|item| keys(item).iter().any(|key| off.iter().any(|(known, _)| known == key))).cloned().collect()
}

/// Said right after switching off something Windows itself starts with. Nothing is asked before.
pub fn boot_warning(routes: &[StartupItem]) -> Option<&'static str> {
    let risky = |r: &StartupItem| matches!(r.source.as_str(), "Winlogon Autostart" | "Boot Execute" | "LSA Startup Package" | "Known DLL" | "Security Provider")
        || r.name.starts_with("Sign-in option: ")
        || (matches!(r.source.as_str(), "System Driver" | "Windows Service" | "Service Dependency") && view::is_windows_component(r));
    routes.iter().any(risky).then_some("Part of Windows: it may not start or let you sign in without it. Undo before you restart if unsure.")
}

/// The row a name on the command line means: the exact name, else the only one that contains it.
pub fn find<'a>(rows: &'a [InventoryRow], text: &str) -> Result<&'a InventoryRow, Vec<String>> {
    let text = text.trim().trim_matches('"').to_lowercase();
    let exact = |row: &&InventoryRow| row.display_name.to_lowercase() == text || easy_name(&row.display_name).to_lowercase() == text
        || row.routes.iter().any(|r| r.id.to_lowercase() == text || r.location.to_lowercase() == text || r.name.to_lowercase() == text);
    // Two apps can carry one name; the window tells them apart by a suffix. Never pick one of them silently.
    let base = |row: &InventoryRow| easy_name(row.display_name.split("  \u{00B7}  ").next().unwrap_or("")).to_lowercase();
    let full = rows.iter().find(|row| row.display_name.to_lowercase() == text);
    let same: Vec<&InventoryRow> = rows.iter().filter(|row| base(row) == text).collect();
    match (full, &same[..]) {
        (Some(row), _) => return Ok(row),
        (None, [row]) => return Ok(*row),
        (None, []) => {}
        (None, many) => return Err(many.iter().map(|row| row.display_name.clone()).collect()),
    }
    if let Some(row) = rows.iter().find(exact) { return Ok(row); }
    let near: Vec<&InventoryRow> = rows.iter().filter(|row| row.display_name.to_lowercase().contains(&text)).collect();
    let near = if near.is_empty() { rows.iter().filter(|row| row.routes.iter().any(|r| view::search_text(r).to_lowercase().contains(&text))).collect() } else { near };
    match near[..] { [row] => Ok(row), _ => Err(near.iter().map(|row| row.display_name.clone()).collect()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(source: &str, name: &str, command: &str, location: &str) -> StartupItem {
        StartupItem { id: format!("{}|{}|{}", source, location, name), source: source.into(), name: name.into(), command: command.into(), location: location.into(), enabled: true, ..Default::default() }
    }
    fn names(items: &[StartupItem]) -> Vec<(String, usize)> {
        view::build_app_rows_with_hidden(items, SortMode::Name).iter().map(|r| (r.display_name.clone(), r.routes.len())).collect()
    }

    #[test]
    fn one_app_is_one_row_with_one_name() {
        let items = [
            item("Registry Run", "Tailscale", r"C:\Program Files\Tailscale\tailscale-ipn.exe --autostart", "HKCU"),
            item("Windows Service", "Tailscale", r#""C:\Program Files\Tailscale\tailscaled.exe""#, r"HKLM\SYSTEM\CurrentControlSet\Services\Tailscale"),
            item("Scheduled Task", "TailscaleUpdate_1.2.3", r"C:\Program Files\Tailscale\bin\upd.exe", r"\TailscaleUpdate"),
        ];
        assert_eq!(names(&items), [("Tailscale".to_string(), 3)]);
    }

    #[test]
    fn unrelated_entries_stay_apart() {
        let items = [
            item("Scheduled Task", "Updater", r"C:\Program Files\One\updater.exe", r"\One"),
            item("Scheduled Task", "Updater", r"C:\Program Files\Two\updater.exe", r"\Two"),
            item("Scheduled Task", "a", r#"powershell.exe -File "D:\s\one.ps1""#, r"\a"),
            item("Scheduled Task", "b", r#"powershell.exe -File "D:\s\two.ps1""#, r"\b"),
            item("Registry Run", "Chrome", r"C:\Program Files\Google\Chrome\Application\chrome.exe", "HKCU"),
            item("Registry Run", "Drive", r"C:\Program Files\Google\Drive File Stream\drive.exe", "HKCU"),
            item("Image Hijack", "Chrome", r"C:\Program Files\Google\Chrome\Application\chrome.exe", "HKLM"),
        ];
        assert_eq!(names(&items).len(), 7, "{:?}", names(&items));
        let windows = [
            item("Windows Service", "KeyIso", r"C:\Windows\system32\lsass.exe", r"HKLM\SYSTEM\CurrentControlSet\Services\KeyIso"), item("Windows Service", "SamSs", r"C:\Windows\system32\lsass.exe", r"HKLM\SYSTEM\CurrentControlSet\Services\SamSs"),
            item("Scheduled Task", "Time", r"C:\Windows\system32\sc.exe start w32time", r"\Microsoft\Windows\Time\Sync"), item("Scheduled Task", "Update", r"C:\Windows\system32\sc.exe start wuauserv", r"\Microsoft\Windows\WindowsUpdate\Start"),
            item("Registry Run", "Edge", r#""C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe" --win-session-start"#, "HKCU"),
            item("Scheduled Task", "MyPage", r#""C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe" --app=http://127.0.0.1:1/"#, r"\MyPage"),
            item("Scheduled Task", "QuietA", r#"wscript.exe "D:\t\quiet.vbs" "C:\Program Files\AppA\a.exe""#, r"\QuietA"), item("Scheduled Task", "QuietB", r#"wscript.exe "D:\t\quiet.vbs" "C:\Program Files\AppB\b.exe""#, r"\QuietB"),
        ];
        assert_eq!(names(&windows).len(), 8, "{:?}", names(&windows));
        let folder = [item("Scheduled Task", "Backup-Photos", r#"powershell.exe -File "D:\backup\a.ps1""#, r"\Backup-Photos"), item("Scheduled Task", "Backup-Mail", r#"powershell.exe -File "D:\backup\b.ps1""#, r"\Backup-Mail")];
        assert_eq!(names(&folder).len(), 2);
        // The same name in two places is two apps.
        let twins = [item("Registry Run", "Twin utility", r"C:\One\twin.exe", "HKCU"), item("Registry Run", "Twin utility", r"C:\Two\twin.exe", "HKLM")];
        assert_eq!(names(&twins).len(), 2);
    }

    #[test]
    fn files_in_the_startup_folders_are_separate_apps() {
        let (mine, all) = (msm_core::scan_folders::user_startup_folder(), msm_core::scan_folders::common_startup_folder());
        let items = [
            item("Startup Folder", "Alpha.cmd", &format!(r"{}\Alpha.cmd", mine), &mine), item("Startup Folder", "Beta.lnk", &format!(r"{}\Beta.lnk", all), &all),
            item("Startup Folder", "Gamma.vbs", &format!(r"{}\Gamma.vbs", all), &all), item("Windows Service", "Beta", r"C:\Program Files\Beta\betad.exe", r"HKLM\SYSTEM\CurrentControlSet\Services\Beta"),
        ];
        let off = |name: &str| StartupItem { id: format!("disabled|folder|{}", name), enabled: false, status: format!(r"{}\{}", mine, name),
            ..item("Startup Folder", name, &format!(r"C:\Users\x\AppData\Local\MichStartupMaster\DisabledStartupFolderItems\{}.1.disabled", name), &mine) };
        assert_eq!(names(&[off("One.cmd"), off("Two.vbs")]).len(), 2);
        assert_eq!(names(&[off("Alpha.cmd"), items[0].clone()]).len(), 1);
        for picked in &items {
            let planned = disable_plan(&items, std::slice::from_ref(picked)).0;
            assert!(planned.iter().all(|r| easy_name(&r.name) == easy_name(&picked.name)), "{} takes {:?}", picked.name, planned.iter().map(|r| &r.name).collect::<Vec<_>>());
        }
        let service = item("Windows Service", "Alpha", r"C:\Program Files\Alpha\alphad.exe", r"HKLM\SYSTEM\CurrentControlSet\Services\Alpha");
        assert_eq!(names(&[items[0].clone(), service.clone(), items[2].clone()]), [("Alpha".to_string(), 2), ("Gamma".to_string(), 1)]);
        let mirror = item("Startup Command", "Alpha", "Alpha.cmd", "Startup");
        assert_eq!(names(&[items[0].clone(), mirror, service]), [("Alpha".to_string(), 3)]);
        assert!(install_root(r"c:\programdata\microsoft\windows\start menu\programs\startup\x.lnk").is_none());
        assert_eq!(install_root(r"c:\program files\google\chrome\application\chrome.exe").as_deref(), Some(r"root:google\chrome"));
    }

    #[test]
    fn a_project_and_its_leftovers_share_one_name() {
        let items = [
            item("Scheduled Task", "UnrestrictedAi-Health", r#"powershell.exe -File "D:\work\UnrestrictedAi\ops\health.ps1""#, r"\UnrestrictedAi-Health"),
            item("Scheduled Task", "UnrestrictedAi-Build", r#"powershell.exe -File "D:\work\UnrestrictedAi\build.ps1""#, r"\UnrestrictedAi-Build"),
            item("Scheduled Task", "Other-Build", r#"powershell.exe -File "D:\work\UnrestrictedAi\other.ps1""#, r"\Other-Build"),
        ];
        assert_eq!(names(&items), [("Other Build".to_string(), 1), ("UnrestrictedAi".to_string(), 2)].map(|(n, c)| (n.replace("Other Build", "Other-Build"), c)));
        let leftover = [item("Registry Run", "Ditto", r"C:\Program Files\Ditto\Ditto.exe", "HKCU"), item("Startup Approval", "Ditto", "Windows did not expose the launch command", "HKCU")];
        assert_eq!(names(&leftover), [("Ditto".to_string(), 2)]);
    }

    #[test]
    fn names_are_easy() {
        let hosted = StartupItem { application_identity: "installed-product:autohotkey|registration:x".into(), app_name: "AutoHotkey (user)".into(),
            ..item("Scheduled Task", r"\QrAhk-Logon", r#""C:\Program Files\AutoHotkey\v2\AutoHotkey64.exe" "D:\ahk\current.ahk""#, r"\QrAhk-Logon") };
        assert_eq!(name_of(&[hosted], 0), "QrAhk-Logon");
        for (raw, easy) in [("Plex Media Server 1.43.6.11212 (x64)", "Plex Media Server"), ("AutoHotkey (user)", "AutoHotkey"),
            ("NVIDIA FrameView SDK 2.0.13102.39269172", "NVIDIA FrameView SDK"), ("NVIDIA App SelfUpdate_{B2FE1952-0186-46C3-BAEC-A80E35AC5B8E}", "NVIDIA App SelfUpdate"),
            ("7-Zip", "7-Zip"), ("chrome_57b31573", "chrome"), ("MicrosoftEdgeAutoLaunch_5EFC0ECB77A7585FE9DCDD0B2E946A2B", "MicrosoftEdgeAutoLaunch"), ("Tailscale.lnk", "Tailscale"), ("1.2", "1.2")] {
            assert_eq!(easy_name(raw), easy);
        }
    }

    #[test]
    fn a_click_takes_the_whole_app_hidden_parts_included_but_no_blocker_and_no_windows_part() {
        let run = item("Registry Run", "App", r"C:\Program Files\App\app.exe", "HKCU");
        let service = item("Windows Service", "App Service", r"C:\Program Files\App\svc.exe", r"HKLM\SYSTEM\CurrentControlSet\Services\AppSvc");
        let blocker = item("Image Hijack", "app.exe", r"C:\Program Files\App\app.exe", "HKLM");
        let other = item("Registry Run", "Other", r"C:\Program Files\Other\other.exe", "HKCU");
        let items = [run.clone(), service.clone(), blocker, other];
        let (routes, left_on) = disable_plan(&items, &[run.clone()]);
        assert_eq!(routes.iter().map(|r| r.id.clone()).collect::<Vec<_>>(), [run.id, service.id]);
        assert!(left_on.is_empty());
    }

    #[test]
    fn a_name_finds_its_row_and_an_unclear_one_lists_the_choices() {
        let rows = view::build_app_rows_with_hidden(&[
            item("Registry Run", "Alpha One", r"C:\Program Files\A1\a.exe", "HKCU"), item("Registry Run", "Alpha Two", r"C:\Program Files\A2\a.exe", "HKCU"),
        ], SortMode::Name);
        assert_eq!(find(&rows, "alpha one").unwrap().display_name, "Alpha One");
        assert_eq!(find(&rows, "two").unwrap().display_name, "Alpha Two");
        assert_eq!(find(&rows, "alpha").err().unwrap().len(), 2);
        assert!(find(&rows, "nothing").err().unwrap().is_empty());
        let twins = view::build_app_rows_with_hidden(&[
            item("Registry Run", "Twin", r"C:\Program Files\T1\a.exe", "HKCU"), item("Registry Run", "Twin", r"C:\Program Files\T2\a.exe", "HKLM"),
        ], SortMode::Name);
        let choices = find(&twins, "twin").err().unwrap();
        assert_eq!(choices.len(), 2);
        assert_eq!(find(&twins, &choices[1]).unwrap().display_name, choices[1]);
    }
}
