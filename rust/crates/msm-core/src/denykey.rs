//! Shared deny/changed-at keys — one identity vocabulary shared by the purge
//! action (writes keys) and the view filter (reads keys), so a purged app can
//! never re-render from any surface.

use crate::model::StartupItem;

pub fn route_key(item: &StartupItem) -> String {
    item.id.trim().to_lowercase()
}

pub fn name_key(item: &StartupItem) -> String {
    format!("name:{}", item.human_name().trim().to_lowercase())
}

/// Canonical executable identity: tray payload → shortcut target → split
/// command → installed payload candidates, normalized to a lower-cased path.
pub fn target_key(item: &StartupItem) -> String {
    let mut target = String::new();
    if item.source == "Startup Folder" && item.command.to_lowercase().ends_with(".lnk") {
        let (resolved, _) = crate::humans::resolve_shortcut(&item.command);
        target = resolved;
    }
    if target.trim().is_empty() {
        if let Some((resolved, _)) = crate::humans::try_decode_tray_payload(&item.command) {
            target = resolved;
        }
    }
    if target.trim().is_empty() {
        if let Some(first) = crate::humans::application_payload_candidates(item).into_iter().find(|p| !crate::humans::is_shared_host(p)) {
            target = first;
        }
    }
    if target.trim().is_empty() {
        if let Some((resolved, _)) = crate::humans::try_split_command(&item.command) {
            target = resolved;
        }
    }
    if crate::humans::is_shared_host(&target) {
        // powershell, conhost, node and the like run everybody's scripts: the script is the identity,
        // or hiding one entry would hide every entry that uses the same host.
        target = crate::humans::command_scripts(&item.command).into_iter().next().unwrap_or_default();
    }
    if target.trim().is_empty() {
        return format!("raw:{}", item.command.trim().to_lowercase());
    }
    let value = crate::util::expand_env(target.trim().trim_matches('"')).replace('/', "\\");
    let value = if std::path::Path::new(&value).is_absolute() { crate::paths::canonical(&value) } else { value };
    format!("target:{}", value.trim_end_matches('\\').to_lowercase())
}

/// Every key that identifies this item for deny-listing and change tracking.
pub fn all_keys(item: &StartupItem) -> Vec<String> {
    vec![route_key(item), name_key(item), target_key(item)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiding_one_script_does_not_hide_its_host() {
        let item = |command: &str| StartupItem { source: "Scheduled Task".into(), command: command.into(), ..Default::default() };
        let one = target_key(&item(r#""conhost.exe" --headless powershell.exe -NoProfile -File "D:\a\one.ps1""#));
        let two = target_key(&item(r#""conhost.exe" --headless powershell.exe -NoProfile -File "D:\b\two.ps1""#));
        assert_eq!(one, r"target:d:\a\one.ps1");
        assert_ne!(one, two);
        assert!(target_key(&item("rundll32.exe other.dll,Run")).starts_with("raw:"));
        assert_eq!(target_key(&item(r"C:\Program Files\App\app.exe --tray")), r"target:c:\program files\app\app.exe");
    }
}
