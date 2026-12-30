//! Disabled stays disabled: whatever switches a disabled entry back on is undone, until the user
//! enables it in this app. Looking costs a few file and registry reads; it only acts on a change.

use crate::probe;
use msm_core::model::StartupItem;
use msm_state::protected_disabled::{self, Row};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Pace {
    /// Right after a change. A program that keeps switching itself on is answered less and less often.
    Now,
    /// The periodic pass over everything.
    Full,
}

fn item_of(row: &Row) -> Option<StartupItem> {
    let mut item = StartupItem { id: row.id.clone(), source: row.kind.clone(), name: row.name.clone(), scope: row.scope.clone(),
        command: row.command.clone(), location: row.location.clone(), status: row.status.clone(), ..Default::default() };
    // Old rows carry a wrong id; their canonical key names the route.
    if !item.id.to_lowercase().starts_with("disabled|") && !row.key.is_empty() { item.id = row.key.clone(); }
    // A route that had no record keeps its live id: it names its place already.
    if ["winlogon|", "appinit|", "advanced|", "extension|", "gpscript|", "winsock|"].iter().any(|p| row.id.starts_with(p)) {
        item.id = row.id.clone();
        return Some(item);
    }
    let live = probe::live_route(&item)?;
    let kind = live.id.split('|').next().unwrap_or("").to_lowercase();
    // An entry that was switched off by Windows' flag is switched off by that flag again.
    if (kind == "reg" || kind == "folder") && row.status.contains("StartupApproved=") {
        let stored: Vec<&str> = row.status.split('\t').collect();
        let flag = match stored[..] {
            [_, root, path, name, view] => Some((root.to_string(), path.to_string(), name.to_string(), view.to_string())),
            _ => probe::Flag::for_route(&live).map(|f| (f.root.name().to_string(), f.path, f.name, f.view.label().to_string())),
        };
        if let Some((root, path, name, view)) = flag {
            return Some(StartupItem { approval_root: root, approval_path: path, approval_name: name, approval_registry_view: view, ..live });
        }
    }
    Some(live)
}

/// Remember that the user switched this route off.
pub(crate) fn keep_off(item: &StartupItem) {
    let id = item.id.to_lowercase();
    if ["legacy|", "staleapproval|", "wmi|"].iter().any(|p| id.starts_with(p)) { return; }
    let mut row = if item.approval_root.trim().is_empty() { probe::record_of(item).unwrap_or_else(|| item.clone()) } else { item.clone() };
    if !item.approval_root.trim().is_empty() && !id.starts_with("startupapproval|") {
        row.status = format!("Explorer StartupApproved=disabled\t{}\t{}\t{}\t{}", item.approval_root, item.approval_path, item.approval_name, item.approval_registry_view);
    }
    row.enabled = false;
    protected_disabled::protect_now(&row);
}

/// Is this disabled route on again? Cheap: it is asked about every disabled route at every change.
fn came_back(item: &StartupItem, thorough: bool) -> bool {
    match item.id.split('|').next() {
        Some("task") => msm_core::tasks_com::task_seems_on(&item.location, thorough),
        _ => probe::is_off(item) == Some(false),
    }
}

fn delay_after(times: u32) -> Duration {
    // Twice at once (a program and its helper), then 2, 4, 8... seconds, up to the pace of the full pass.
    if times < 2 { Duration::ZERO } else { Duration::from_secs(2u64.saturating_pow(times - 1).min(300)) }
}

/// Switch off every disabled route that something switched back on. Returns their names.
pub fn enforce(pace: Pace) -> Vec<String> {
    static FIGHTS: Mutex<Option<HashMap<String, (u32, Instant)>>> = Mutex::new(None);
    let returned = |row: &Row| item_of(row).filter(|item| came_back(item, pace == Pace::Full));
    let due = |row: &Row| {
        if pace == Pace::Full { return true; }
        if row.since == 0 && msm_core::util::is_own_infrastructure(&format!("{} {} {}", row.name, row.location, row.command)) { return false; }
        let mut fights = FIGHTS.lock().unwrap_or_else(|e| e.into_inner());
        let fights = fights.get_or_insert_with(HashMap::new);
        match fights.get(&row.key) {
            Some((times, last)) if last.elapsed() < delay_after(*times) => false,
            Some((_, last)) if last.elapsed() > Duration::from_secs(600) => { fights.remove(&row.key); true }
            _ => true,
        }
    };
    // Look first, without any lock: almost always nothing changed.
    let candidates: Vec<String> = protected_disabled::load_rows_cached().iter()
        .filter(|row| returned(row).is_some() && due(row)).map(|row| row.key.clone()).collect();
    if candidates.is_empty() { return Vec::new(); }
    msm_state::coordinator::run(move || {
        let mut names = Vec::new();
        // Read again inside the lock: an Enable that just finished has removed its row.
        for row in protected_disabled::load_rows().iter().filter(|row| candidates.contains(&row.key)) {
            let Some(item) = returned(row) else { continue };
            // Rows from before 3.4 were often switched back on by the user or by their own tools since. Those get
            // the plain request they always got, never the stronger route. A new click on Disable renews the row.
            let result = if row.since == 0 && item.id.starts_with("task|") {
                msm_core::managed::run_checked("schtasks.exe", &format!("/Change /TN {} /Disable", msm_core::util::q(&item.location)), 30_000)
            } else { crate::force_off(&item) };
            let mut fights = FIGHTS.lock().unwrap_or_else(|e| e.into_inner());
            let entry = fights.get_or_insert_with(HashMap::new).entry(row.key.clone()).or_insert((0, Instant::now()));
            *entry = (entry.0 + 1, Instant::now());
            // Something that never gives up must not fill the log.
            if entry.0 <= 10 || entry.0 % 100 == 0 { crate::audit::record("KeepOff", &item, &crate::audit::stage_text(&result, None)); }
            if result.is_ok() { names.push(if row.name.is_empty() { row.location.clone() } else { row.name.clone() }); }
        }
        names
    }).unwrap_or_default()
}

/// `--enforce-disabled` receipt.
pub fn enforce_receipt() -> String {
    let rows = protected_disabled::load_rows().len();
    let names = enforce(Pace::Full);
    let left = returned_routes().len();
    format!("ENFORCE_DISABLED protected={} actions={} failures={}", rows, names.len(), left)
}

/// Disabled routes that are on right now. Read-only.
pub fn returned_routes() -> Vec<StartupItem> {
    protected_disabled::load_rows().iter().filter_map(item_of).filter(|item| came_back(item, true)).collect()
}
