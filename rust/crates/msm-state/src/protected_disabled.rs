//! ProtectedDisabledService — the boot-disabled guard. Row: 8 B64 columns
//! (Key, Id, Type, Name, Scope, Command, Location, Status) and, since 3.4, when the user switched it off
//! (Unix milliseconds). `msm-actions::guard` acts on these rows.

use crate::{protected_disabled_store, store};
use msm_core::util::{b64, eq_ci, unb64};
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct Row {
    pub key: String,
    pub id: String,
    pub kind: String,
    pub name: String,
    pub scope: String,
    pub command: String,
    pub location: String,
    pub status: String,
    /// When the user switched it off; 0 in rows written before 3.4.
    pub since: u128,
}

/// C# `CanonicalizeKey` — normalize stored keys against their live metadata.
fn canonicalize_key(row: &Row) -> String {
    if row.key.to_lowercase().starts_with("advanced|")
        || row.id.to_lowercase().starts_with("disabled|winlogon|")
        || row.id.to_lowercase().starts_with("disabled|appinit|")
        || row.id.to_lowercase().starts_with("disabled|advanced|") {
        let item = msm_core::model::StartupItem { id: row.id.clone(), status: row.status.clone(), ..Default::default() };
        let advanced = advanced_protection_key_for_item(&item);
        if !advanced.is_empty() {
            return advanced;
        }
    }
    let meta: Vec<&str> = row.status.split('\t').collect();
    let lower_key = row.key.to_lowercase();
    if lower_key.starts_with("reg|") || row.kind.to_lowercase().starts_with("registry ") {
        if meta.len() >= 3 && meta[0].starts_with("HKEY_") {
            return msm_core::reg::registry_protection_key(&row.scope, meta[0], meta[1], meta[2], if meta.len() > 6 { meta[6] } else { "" });
        }
    }
    if lower_key.starts_with("active|") || row.kind == "Active Setup" {
        if meta.len() >= 2 {
            return msm_core::ids::active_setup_protection_key(&row.scope, meta[0], meta[1], if meta.len() > 5 { meta[5] } else { "" });
        }
    }
    if lower_key.starts_with("driver|") || row.kind == "System Driver" {
        if !meta.is_empty() {
            return msm_core::ids::service_protection_key("driver", meta[0]);
        }
    }
    if lower_key.starts_with("service|") || row.kind == "Windows Service" {
        if !meta.is_empty() {
            return msm_core::ids::service_protection_key("service", meta[0]);
        }
    }
    if lower_key.starts_with("wmisub|") || row.kind == "WMI Event Consumer" {
        return msm_core::ids::wmi_protection_key(&row.location);
    }
    if lower_key.starts_with("task|") {
        return format!("task|{}", row.location);
    }
    row.key.clone()
}

fn parse_rows(lines: Vec<String>) -> Vec<Row> {
    let mut rows = Vec::new();
    for line in lines {
        if line.trim().is_empty() { continue; }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 8 { continue; }
        let mut row = Row {
            key: unb64(parts[0]), id: unb64(parts[1]), kind: unb64(parts[2]), name: unb64(parts[3]),
            scope: unb64(parts[4]), command: unb64(parts[5]), location: unb64(parts[6]), status: unb64(parts[7]),
            since: parts.get(8).and_then(|s| s.trim().parse().ok()).unwrap_or(0),
        };
        row.key = canonicalize_key(&row);
        rows.push(row);
    }
    rows
}

fn serialize(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|r| [
        b64(&r.key), b64(&r.id), b64(&r.kind), b64(&r.name), b64(&r.scope),
        b64(&r.command), b64(&r.location), b64(&r.status), r.since.to_string(),
    ].join("\t")).collect()
}

pub fn load_rows() -> Vec<Row> {
    parse_rows(store::read_all_lines(&protected_disabled_store()))
}

/// The rows, read again only after the file changed: the guard asks every time something moves.
pub fn load_rows_cached() -> std::sync::Arc<Vec<Row>> {
    type Cache = Option<((std::path::PathBuf, Option<std::time::SystemTime>, u64), std::sync::Arc<Vec<Row>>)>;
    static CACHE: std::sync::Mutex<Cache> = std::sync::Mutex::new(None);
    let path = protected_disabled_store();
    let meta = std::fs::metadata(&path).ok();
    let stamp = (path, meta.as_ref().and_then(|m| m.modified().ok()), meta.map_or(0, |m| m.len()));
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((known, rows)) = cache.as_ref() {
        if *known == stamp { return rows.clone(); }
    }
    let rows = std::sync::Arc::new(load_rows());
    *cache = Some((stamp, rows.clone()));
    rows
}

fn mutate(update: impl FnOnce(Vec<Row>) -> Vec<Row>) {
    store::update_lines(&protected_disabled_store(), |lines| serialize(&update(parse_rows(lines))));
}

/// C# `Key(item)` — canonical protection identity for a route.
pub fn key_for_item(item: &msm_core::model::StartupItem) -> String {
    let id = &item.id;
    let lower = id.to_lowercase();
    if ["disabled|winlogon|", "disabled|appinit|", "disabled|advanced|", "winlogon|", "appinit|", "advanced|", "extension|"].iter().any(|p| lower.starts_with(p)) {
        let key = advanced_protection_key_for_item(item);
        return if key.is_empty() && !lower.starts_with("disabled|") { id.clone() } else { key };
    }
    let meta: Vec<&str> = item.status.split('\t').collect();
    if lower.starts_with("disabled|reg|") {
        if meta.len() >= 4 && meta[0].starts_with("HKEY_") {
            return msm_core::reg::registry_protection_key(&item.scope, meta[0], meta[1], meta[2], if meta.len() > 6 { meta[6] } else { "" });
        }
        let root = if item.scope == "Machine" { "HKEY_LOCAL_MACHINE" } else { "HKEY_CURRENT_USER" };
        return msm_core::reg::registry_protection_key(&item.scope, root,
            r"Software\Microsoft\Windows\CurrentVersion\Run", if meta.is_empty() { &item.name } else { meta[0] }, "");
    }
    if lower.starts_with("disabled|active|") && meta.len() >= 2 {
        return msm_core::ids::active_setup_protection_key(&item.scope, meta[0], meta[1], if meta.len() > 5 { meta[5] } else { "" });
    }
    if lower.starts_with("disabled|service|") || lower.starts_with("disabled|driver|") {
        return msm_core::ids::service_protection_key(if lower.starts_with("disabled|driver|") { "driver" } else { "service" }, meta.first().copied().unwrap_or(""));
    }
    if lower.starts_with("disabled|wmisub|") {
        return msm_core::ids::wmi_protection_key(&item.location);
    }
    if lower.starts_with("disabled|folder|") {
        return format!("folder|{}|{}", item.scope, item.status);
    }
    id.clone()
}

/// One component of a list value. Its text is the identity: its position moves when a neighbour is removed.
fn component_key(root: &str, sub_key: &str, value: &str, view: &str, component: &str) -> String {
    format!("{}|{}", msm_core::ids::advanced_protection_key(root, sub_key, value, -1, view), b64(component.trim()))
}

fn advanced_protection_key_for_item(item: &msm_core::model::StartupItem) -> String {
    let id = &item.id;
    let lower = id.to_lowercase();
    if lower.starts_with("disabled|winlogon|") || lower.starts_with("disabled|appinit|") || lower.starts_with("disabled|advanced|") {
        if let Ok(record) = crate::disabled::decode_advanced(&item.status) {
            return if matches!(record.route_type.as_str(), "winlogon" | "advanced") || record.route_type.starts_with("list:") {
                component_key(&record.root_name, &record.sub_key, &record.value_name, &record.registry_view, &record.component)
            } else {
                msm_core::ids::advanced_protection_key(&record.root_name, &record.sub_key, &record.value_name, -1, &record.registry_view)
            };
        }
    }
    if lower.starts_with("winlogon|") {
        let parts: Vec<&str> = id.split('|').collect();
        if parts.len() >= 7 {
            return component_key(&unb64(parts[2]), &unb64(parts[3]), &unb64(parts[4]), parts[6], &item.command);
        }
    }
    if lower.starts_with("advanced|") {
        let parts: Vec<&str> = id.split('|').collect();
        if parts.len() >= 5 {
            let view = if item.registry_view.is_empty() { msm_core::reg::native_registry_view().label() } else { &item.registry_view };
            return component_key(&unb64(parts[1]), &unb64(parts[2]), &unb64(parts[3]), view, &item.command);
        }
    }
    if lower.starts_with("appinit|") {
        let parts: Vec<&str> = id.split('|').collect();
        if parts.len() >= 3 {
            return msm_core::ids::advanced_protection_key("HKEY_LOCAL_MACHINE", &msm_core::util::unb64(parts[1]), "LoadAppInit_DLLs", -1, parts[2]);
        }
    }
    if lower.starts_with("extension|") {
        let parts: Vec<&str> = id.split('|').collect();
        if parts.len() >= 6 {
            let view = if item.registry_view.is_empty() { msm_core::reg::native_registry_view().label().to_string() } else { item.registry_view.clone() };
            let name = unb64(parts[4]);
            if let Some((name, _)) = name.split_once('#') {
                return component_key(&unb64(parts[2]), &unb64(parts[3]), name, &view, &item.command);
            }
            return msm_core::ids::advanced_protection_key(&unb64(parts[2]), &unb64(parts[3]), &name, -1, &view);
        }
    }
    String::new()
}

pub fn protect(item: &msm_core::model::StartupItem) {
    protect_since(item, 0);
}

/// The user switched it off just now: it is guarded in real time.
pub fn protect_now(item: &msm_core::model::StartupItem) {
    protect_since(item, msm_core::util::tick_ms());
}

fn protect_since(item: &msm_core::model::StartupItem, since: u128) {
    let key = key_for_item(item);
    if key.is_empty() { return; }
    let _ = std::fs::create_dir_all(crate::app_data());
    let row = Row { key: key.clone(), id: item.id.clone(), kind: item.source.clone(), name: item.name.clone(),
        scope: item.scope.clone(), command: item.command.clone(), location: item.location.clone(), status: item.status.clone(), since };
    mutate(|mut rows| {
        let known = rows.iter().find(|r| eq_ci(&r.key, &key)).map_or(0, |r| r.since);
        rows.retain(|r| !eq_ci(&r.key, &key));
        rows.push(Row { since: row.since.max(known), ..row.clone() });
        rows
    });
}

/// Forget every row the test picks.
pub fn unprotect_where(pick: impl Fn(&Row) -> bool) {
    if load_rows_cached().iter().any(&pick) { mutate(|rows| rows.into_iter().filter(|r| !pick(r)).collect()); }
}

pub fn unprotect(item: &msm_core::model::StartupItem) {
    let key = key_for_item(item);
    if key.is_empty() { return; }
    unprotect_key(&key);
}

pub fn unprotect_key(key: &str) {
    if key.trim().is_empty() { return; }
    let owned = key.to_string();
    mutate(|rows| rows.into_iter().filter(|r| !eq_ci(&r.key, &owned)).collect());
}

pub fn is_protected(key: &str) -> bool {
    if key.trim().is_empty() { return false; }
    load_rows().iter().any(|r| eq_ci(&r.key, key))
}

/// `--protect-disabled` receipt.
pub fn protect_current_disabled() -> String {
    let mut count = 0usize;
    let agent_task = format!("{}MichStartupMasterApp", msm_core::scan::MANAGED_TASK_ROOT);
    let items = msm_core::scan::scan_all();
    for item in items.iter().filter(|x| !x.enabled
        && x.approval_root.trim().is_empty()
        && !x.id.starts_with("error|")
        && !x.id.starts_with("legacy|")
        && !eq_ci(&x.location, &agent_task)) {
        protect(item);
        count += 1;
    }
    format!("PROTECT_DISABLED count={} store={}", count, protected_disabled_store().display())
}

/// Retire a disabled protection by its exact key (used when a task is deleted).
pub fn protect_key(key: &str, location: &str, kind: &str, status: &str) {
    if key.trim().is_empty() { return; }
    let _ = std::fs::create_dir_all(crate::app_data());
    let row = Row { key: key.to_string(), id: format!("task|{}", location), kind: kind.to_string(),
        name: location.rsplit('\\').next().unwrap_or(location).to_string(), scope: "User/System".into(),
        command: String::new(), location: location.to_string(), status: status.to_string(), since: 0 };
    mutate(|mut rows| {
        rows.retain(|r| !eq_ci(&r.key, key));
        rows.push(row.clone());
        rows
    });
}

pub fn store_path() -> &'static Path {
    Path::new("")
}
