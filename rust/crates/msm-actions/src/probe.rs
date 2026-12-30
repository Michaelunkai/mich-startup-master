//! Reads whether a startup route is off right now, straight from the place Windows starts it from.
//! Disable, enable, undo and the guard all decide by this, never by what an earlier scan said.

use msm_core::ids;
use msm_core::model::StartupItem;
use msm_core::reg::*;
use msm_core::util::unb64;
use msm_state::{disabled, protected_disabled};

/// Windows' own on/off flag for a Run value or a Startup-folder file.
pub struct Flag { pub root: RegRoot, pub path: String, pub name: String, pub view: RegView }

const RUN: &str = r"software\microsoft\windows\currentversion\run";
const RUN32: &str = r"software\wow6432node\microsoft\windows\currentversion\run";

impl Flag {
    fn at(root: RegRoot, prefix: &str, kind: &str, name: &str) -> Flag {
        Flag { root, path: format!(r"{}Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{}", prefix, kind),
            name: name.to_string(), view: native_registry_view() }
    }

    /// The flag this entry was listed with.
    pub fn of_item(item: &StartupItem) -> Option<Flag> {
        if item.approval_root.trim().is_empty() || item.approval_name.trim().is_empty() { return None; }
        Some(Flag { root: RegRoot::parse(&item.approval_root)?, path: item.approval_path.clone(), name: item.approval_name.clone(),
            view: if item.approval_registry_view.is_empty() { native_registry_view() } else { RegView::parse(&item.approval_registry_view) } })
    }

    /// The flag Windows would read for this entry, whether or not it exists yet.
    pub fn for_route(item: &StartupItem) -> Option<Flag> {
        let parts: Vec<&str> = item.id.split('|').collect();
        match parts[0].to_lowercase().as_str() {
            "folder" => {
                let (folder, file) = item.command.rsplit_once('\\')?;
                let root = if folder.eq_ignore_ascii_case(msm_core::scan_folders::user_startup_folder().trim_end_matches('\\')) { RegRoot::CurrentUser }
                    else if folder.eq_ignore_ascii_case(msm_core::scan_folders::common_startup_folder().trim_end_matches('\\')) { RegRoot::LocalMachine }
                    else { return None };
                Some(Flag::at(root, "", "StartupFolder", file))
            }
            "reg" if parts.len() >= 5 => {
                let root = RegRoot::parse(&unb64(parts[2]))?;
                let sub_key = unb64(parts[3]);
                let (prefix, key) = if matches!(root, RegRoot::Users) { sub_key.split_once('\\')? } else { ("", sub_key.as_str()) };
                let narrow = key.eq_ignore_ascii_case(RUN32)
                    || (matches!(root, RegRoot::LocalMachine) && parts.get(5).is_some_and(|v| v.eq_ignore_ascii_case("Registry32")));
                if !narrow && !key.eq_ignore_ascii_case(RUN) { return None; }
                let prefix = if prefix.is_empty() { String::new() } else { format!("{}\\", prefix) };
                Some(Flag::at(root, &prefix, if narrow { "Run32" } else { "Run" }, &unb64(parts[4])))
            }
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<Vec<u8>> {
        match open_subkey(self.root, &self.path, self.view)?.value(&self.name)? {
            (RegKind::Binary, RegValue::Bytes(bytes)) => Some(bytes),
            _ => None,
        }
    }

    pub fn is_off(&self) -> bool {
        self.bytes().is_some_and(|b| msm_core::approvals::try_decode_startup_approval(&b) == Ok(true))
    }

    /// Set the flag from its live value. When Windows holds none (it means "on"), it is created the way
    /// Task Manager does it: 03, then the time it was switched off.
    pub fn set(&self, on: bool) -> Result<(), String> {
        let current = self.bytes();
        let data = match current.as_deref().map(|b| msm_core::approvals::apply_startup_approval_state(b, on)) {
            Some(Ok(data)) => data,
            _ if on && current.is_none() => return Ok(()),
            _ => {
                let filetime = (msm_core::util::tick_ms() as u64 + 11_644_473_600_000) * 10_000;
                let mut fresh = vec![if on { 2 } else { 3 }, 0, 0, 0];
                fresh.extend(if on { 0 } else { filetime }.to_le_bytes());
                fresh
            }
        };
        let key = create_subkey(self.root, &self.path, self.view).ok_or("Windows refused to open its startup on/off list")?;
        if !key.set_value(&self.name, RegKind::Binary, &RegValue::Bytes(data.clone())) || self.bytes() != Some(data) {
            return Err("Windows refused to change its startup on/off flag".into());
        }
        Ok(())
    }
}

fn state(root: &str, sub_key: &str, name: &str, view: &str) -> Option<RegistryValueState> {
    Some(read_registry_value_state(RegRoot::parse(root)?, sub_key, name, RegView::parse(view)))
}

fn view_of<'a>(item: &'a StartupItem, part: Option<&&'a str>) -> &'a str {
    match part { Some(view) if !view.is_empty() => view, _ if !item.registry_view.is_empty() => &item.registry_view, _ => native_registry_view().label() }
}

/// `Some(true)`: nothing starts from this route. `Some(false)`: it is on. `None`: this kind cannot be read directly.
pub fn is_off(item: &StartupItem) -> Option<bool> {
    let parts: Vec<&str> = item.id.split('|').collect();
    let kind = parts[0].to_lowercase();
    match kind.as_str() {
        "legacy" | "staleapproval" => return Some(true),
        "disabled" => return live_route(item).map_or(Some(true), |live| is_off(&live)),
        "startupapproval" => return Flag::of_item(item).map(|flag| flag.is_off() || flag.bytes().is_none()),
        _ => {}
    }
    if kind != "packaged" {
        if let Some(flag) = Flag::of_item(item).or_else(|| Flag::for_route(item)) {
            if flag.is_off() { return Some(true); }
        }
    }
    match kind.as_str() {
        "folder" => std::path::Path::new(&item.command).try_exists().ok().map(|exists| !exists),
        "reg" if parts.len() >= 5 => state(&unb64(parts[2]), &unb64(parts[3]), &unb64(parts[4]), view_of(item, parts.get(5))).map(|s| !s.exists),
        "active" if parts.len() >= 4 => state(&unb64(parts[2]), &unb64(parts[3]), "StubPath", view_of(item, parts.get(4))).map(|s| !s.exists),
        "task" => msm_core::tasks_com::task_enabled(&item.location).ok().map(|enabled| enabled != Some(true)),
        "service" | "driver" => {
            let name = crate::service_name_from_item(item);
            if name.is_empty() { return None; }
            Some(match msm_core::services::read_service_start_value(&name, -1) {
                0..=2 => false,
                // On demand: a trigger still lets Windows start it by itself.
                3 => open_subkey(RegRoot::LocalMachine, &format!(r"SYSTEM\CurrentControlSet\Services\{}\TriggerInfo", name), RegView::Default).is_none_or(|key| key.subkey_names().is_empty()),
                _ => true,
            })
        }
        "packaged" => Some(matches!(msm_core::packaged::read_packaged_startup_task_state(&item.name), Some(0) | Some(1) | Some(3))),
        "winlogon" if parts.len() >= 7 => {
            let value = state(&unb64(parts[2]), &unb64(parts[3]), &unb64(parts[4]), parts[6])?;
            if !value.exists { return Some(true); }
            crate::locate_winlogon(&value, 0, &item.command).map(|_| false).or_else(|| msm_core::scan_registry::try_split_winlogon_components(&value.payload).map(|_| true))
        }
        "advanced" if parts.len() >= 5 => {
            let value = state(&unb64(parts[1]), &unb64(parts[2]), &unb64(parts[3]), view_of(item, None))?;
            Some(crate::locate_multi_string(&value, 0, &item.command).is_none())
        }
        "appinit" if parts.len() >= 3 => {
            let sub_key = unb64(parts[1]);
            let dlls = state("HKEY_LOCAL_MACHINE", &sub_key, "AppInit_DLLs", parts[2])?;
            let load = state("HKEY_LOCAL_MACHINE", &sub_key, "LoadAppInit_DLLs", parts[2])?;
            Some(dlls.payload.trim().is_empty() || !load.exists || load.payload.trim() == "0")
        }
        "extension" if parts.len() >= 6 => {
            let view = unb64(parts[5]);
            let view = view_of(item, Some(&view.as_str()));
            let (sub_key, name) = (unb64(parts[3]), unb64(parts[4]));
            if crate::switched_by_key(parts[1], &sub_key) {
                return Some(open_subkey(RegRoot::parse(&unb64(parts[2]))?, &sub_key, RegView::parse(view)).is_none());
            }
            let value = state(&unb64(parts[2]), &sub_key, name.split('#').next().unwrap_or(""), view)?;
            Some(match parts[1] {
                "service-dependency" => !value.exists || value.payload.trim() == "4",
                "credential-provider" => value.payload.trim() == "1",
                "winsock-namespace" => !value.exists || value.payload.trim() == "0",
                _ if name.contains('#') => !value.exists || crate::list_without(&value, &item.command).is_none(),
                _ => !value.exists,
            })
        }
        "wmi" => natives_of_mirror(item).iter().map(is_off).collect::<Option<Vec<bool>>>().map(|off| off.iter().all(|&off| off)),
        "wmisub" => msm_state::wmi_guard::binding_exists(&item.location).ok().map(|exists| !exists),
        "gpscript" if parts.len() >= 3 => state(&unb64(parts[1]), &unb64(parts[2]), "Script", "").map(|s| !s.exists),
        "winsock" if parts.len() >= 4 => match msm_core::scan_extensions::winsock_snapshot(parts[1] == "32", parts[3]) {
            Ok(_) => Some(false),
            Err(e) if e.contains("no longer in the catalog") => Some(true),
            Err(_) => None,
        },
        _ => None,
    }
}

/// The live route a disabled record (or a guard row, which has the same shape) was made from.
pub fn live_route(item: &StartupItem) -> Option<StartupItem> {
    let mut live = item.clone();
    live.enabled = true;
    let lower = item.id.to_lowercase();
    if lower.starts_with("disabled|winsock|") {
        let meta: Vec<&str> = item.status.split('\t').collect();
        if meta.len() < 2 { return None; }
        live.id = format!("winsock|{}|0|{}", meta[0], meta[1]);
        return Some(live);
    }
    if ["disabled|winlogon|", "disabled|appinit|", "disabled|advanced|"].iter().any(|p| lower.starts_with(p)) {
        let record = disabled::decode_advanced(&item.status).ok()?;
        live.registry_view = record.registry_view.clone();
        live.command = record.component.clone();
        live.source = record.source.clone();
        live.id = match record.route_type.as_str() {
            "winlogon" => ids::winlogon_id(&item.scope, &record.root_name, &record.sub_key, &record.value_name, record.original_index.max(0) as usize, &record.registry_view),
            "appinit" => ids::appinit_id(&record.sub_key, &record.registry_view),
            "advanced" => ids::advanced_id(&record.root_name, &record.sub_key, &record.value_name, record.original_index.max(0) as usize),
            "gpscript" => ids::gpscript_id(&record.root_name, &record.sub_key),
            route => {
                // Records from before 3.4 name no kind.
                let (route, kind) = route.split_once(':').unwrap_or((route, if record.source == "Service Dependency" { "service-dependency" } else { "value" }));
                ids::extension_id(kind, &record.root_name, &record.sub_key, &if route == "list" { format!("{}#", record.value_name) } else { record.value_name.clone() }, &record.registry_view)
            }
        };
        return Some(live);
    }
    let key = protected_disabled::key_for_item(item);
    match key.split('|').next().unwrap_or("").to_lowercase().as_str() {
        "folder" => {
            // Record: the original path is the status. Guard row of a live entry: it is the command.
            if lower.starts_with("disabled|folder|") { live.command = item.status.clone(); }
            live.id = ids::folder_id(&item.scope, &live.command);
        }
        "reg" | "active" | "service" | "driver" | "wmisub" | "task" | "packaged" => live.id = key,
        "startupapproval" => {
            let parts: Vec<&str> = item.id.split('|').collect();
            if parts.len() < 5 { return None; }
            live.approval_root = unb64(parts[2]);
            live.approval_path = unb64(parts[3]);
            live.approval_name = unb64(parts[4]);
        }
        _ => return None,
    }
    Some(live)
}

/// The newest disabled record made from this live route.
pub fn record_of(item: &StartupItem) -> Option<StartupItem> {
    let key = protected_disabled::key_for_item(item);
    let parts: Vec<&str> = item.id.split('|').collect();
    disabled::load_disabled_items().into_iter().rev().find(|record| {
        if record.id.eq_ignore_ascii_case(&item.id) || protected_disabled::key_for_item(record).eq_ignore_ascii_case(&key) { return true; }
        let Some(live) = live_route(record) else { return false };
        let other: Vec<&str> = live.id.split('|').collect();
        if !other[0].eq_ignore_ascii_case(parts[0]) { return false; }
        match parts[0].to_lowercase().as_str() {
            // The position inside the value moves when a neighbour is removed: the component text is the identity.
            "winlogon" => parts.len() >= 7 && other.len() >= 7 && parts[2..5] == other[2..5] && live.command.trim() == item.command.trim(),
            "advanced" => parts.len() >= 5 && other.len() >= 5 && parts[1..4] == other[1..4] && live.command == item.command,
            "extension" => {
                let name = |p: &[&str]| unb64(p[4]).split('#').next().unwrap_or("").to_lowercase();
                parts.len() >= 6 && other.len() >= 6 && parts[2..4] == other[2..4] && parts[5] == other[5] && name(&parts) == name(&other)
                    && (!unb64(other[4]).contains('#') || live.command.eq_ignore_ascii_case(&item.command))
            }
            "winsock" => parts.len() >= 4 && other.len() >= 4 && parts[1] == other[1] && parts[3].eq_ignore_ascii_case(other[3]),
            "gpscript" | "appinit" => live.id.eq_ignore_ascii_case(&item.id),
            _ => false,
        }
    })
}

/// `Win32_StartupCommand` only mirrors entries that live elsewhere: find those.
pub fn natives_of_mirror(item: &StartupItem) -> Vec<StartupItem> {
    let raw = unb64(item.id.split('|').nth(1).unwrap_or(""));
    let parts: Vec<&str> = raw.splitn(5, '|').collect();
    if parts.len() < 5 { return Vec::new(); }
    let (location, name) = (parts[0], parts[1]);
    let folder = match location.to_lowercase().as_str() {
        "startup" => Some((msm_core::scan_folders::user_startup_folder(), "User")),
        "common startup" => Some((msm_core::scan_folders::common_startup_folder(), "Machine")),
        _ => None,
    };
    if let Some((folder, scope)) = folder {
        let folder = folder.trim_end_matches('\\').to_string();
        return std::fs::read_dir(&folder).into_iter().flatten().filter_map(|e| e.ok()).filter_map(|entry| {
            let leaf = entry.file_name().to_string_lossy().into_owned();
            let stem = leaf.rsplit_once('.').map_or(leaf.as_str(), |(stem, _)| stem);
            if !leaf.eq_ignore_ascii_case(name) && !stem.eq_ignore_ascii_case(name) { return None; }
            let path = format!("{}\\{}", folder, leaf);
            Some(StartupItem { id: ids::folder_id(scope, &path), name: leaf, source: "Startup Folder".into(), scope: scope.into(),
                command: path, location: folder.clone(), enabled: true, ..Default::default() })
        }).collect();
    }
    let Some((root, mut sub_key)) = location.split_once('\\').and_then(|(root, sub)| Some((RegRoot::parse(root)?, sub.to_string()))) else { return Vec::new() };
    let mut root = root;
    let own = format!("{}\\", msm_core::util::current_user_sid()).to_lowercase();
    if matches!(root, RegRoot::Users) && sub_key.to_lowercase().starts_with(&own) {
        root = RegRoot::CurrentUser;
        sub_key = sub_key[own.len()..].to_string();
    }
    let view = native_registry_view();
    if !read_registry_value_state(root, &sub_key, name, view).exists { return Vec::new(); }
    let scope = if matches!(root, RegRoot::LocalMachine) { "Machine" } else { "User" };
    vec![StartupItem { id: ids::reg_id(scope, root.name(), &sub_key, name, view.label()), name: name.into(), source: "Registry Run".into(),
        scope: scope.into(), command: parts[4].into(), location: format!("{}\\{} [{}]", root.name(), sub_key, view.label()), enabled: true, ..Default::default() }]
}
