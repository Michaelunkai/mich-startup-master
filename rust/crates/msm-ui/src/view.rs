//! View model: InventoryRow, Apps aggregation, filters, sorting, verify, export TSV.

use msm_core::model::StartupItem;
use msm_core::util::eq_ci;

/// C# `InventoryRow` — one rendered row (application summary or exact route).
#[derive(Clone)]
pub struct InventoryRow {
    pub key: String,
    pub target_identity: String,
    pub display_name: String,
    pub routes: Vec<StartupItem>,
    pub primary: usize, // index into routes
    pub is_app_summary: bool,
}

impl InventoryRow {
    pub fn primary_item(&self) -> &StartupItem {
        &self.routes[self.primary.min(self.routes.len().saturating_sub(1))]
    }

    pub fn is_ambiguous(&self) -> bool {
        self.routes.len() > 1
    }

    /// Routes that decide the row state: WMI mirrors covered by a native route never count.
    fn counted(&self) -> Vec<&StartupItem> {
        let real: Vec<&StartupItem> = self.routes.iter()
            .filter(|x| !is_covered_startup_command_mirror(x, &self.routes)).collect();
        if real.is_empty() { self.routes.iter().collect() } else { real }
    }

    pub fn all_enabled(&self) -> bool {
        !self.routes.is_empty() && self.counted().iter().all(|x| display_state(x) == "Enabled")
    }

    pub fn all_disabled(&self) -> bool {
        !self.routes.is_empty() && self.counted().iter().all(|x| display_state(x) == "Disabled")
    }

    pub fn any_enabled(&self) -> bool {
        self.counted().iter().any(|x| display_state(x) == "Enabled")
    }

    pub fn effective_enabled(&self) -> bool {
        if self.is_app_summary { self.any_enabled() } else { self.all_enabled() }
    }

    /// Last user-change timestamp for default "enabled first, newest change first".
    pub fn changed_at(&self) -> u128 {
        self.routes.iter()
            .map(|x| msm_core::denykey::all_keys(x).into_iter().map(|k| msm_state::changed_at::utc_of(&k)).max().unwrap_or(0))
            .max()
            .unwrap_or(0)
    }

    pub fn has_attention(&self) -> bool {
        self.routes.iter().any(|x| x.risk_level() == "Critical" || x.risk_level() == "Review" || x.advice_level() == "Cleanup")
    }

    pub fn has_managed(&self) -> bool {
        self.routes.iter().any(|x| x.is_managed)
    }

    pub fn status_text(&self) -> String {
        if self.effective_enabled() {
            return if self.all_enabled() { "\u{25CF} Enabled".into() } else { "\u{25CF} Enabled \u{00B7} mixed routes".into() };
        }
        if self.all_disabled() {
            return if self.routes.iter().any(route_running_now) { "\u{25CB} Disabled \u{00B7} running now".into() } else { "\u{25CB} Disabled".into() };
        }
        if self.routes.iter().any(|x| x.state_text() == "Drifted") { return "Drifted".into(); }
        "\u{25D0} Mixed".into()
    }

    pub fn aggregate_mode_text(&self) -> String {
        let mut modes: Vec<String> = self.routes.iter().map(mode_text).collect();
        modes.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        if modes.len() == 1 { modes[0].clone() } else { "Mixed".into() }
    }

    pub fn source_text(&self) -> String {
        let mut sources: Vec<&str> = self.routes.iter().map(|x| x.source.as_str()).collect();
        sources.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        if sources.len() == 1 { sources[0].to_string() } else { format!("{} routes", self.routes.len()) }
    }

    /// The routes whose cost belongs to startup: the enabled ones. An app that is switched off keeps
    /// all its routes, so its row still shows whether it runs because someone opened it.
    pub fn starting_routes(&self) -> impl Iterator<Item = &StartupItem> {
        let any = self.any_enabled();
        self.routes.iter().filter(move |route| route.enabled || !any)
    }

    pub fn is_hidden(&self) -> bool {
        self.routes.iter().all(is_denied)
    }

    pub fn is_windows_component(&self) -> bool {
        self.routes.iter().all(is_windows_component)
    }

    pub fn entry_text(&self) -> String {
        if self.routes.len() == 1 { self.primary_item().name.clone() } else { format!("{} registrations", self.routes.len()) }
    }

    /// When this route runs — real trigger times for scheduled tasks
    /// ("Weekly · Mon, Fri · 09:00"), phase text for the other surfaces.
    pub fn schedule_text(&self) -> String {
        let mut schedules: Vec<&str> = self.routes.iter()
            .map(|x| x.schedule.as_str())
            .filter(|s| !s.trim().is_empty())
            .collect();
        schedules.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        if schedules.len() == 1 { return schedules[0].to_string(); }
        if schedules.len() > 1 {
            return format!("{} \u{00B7} +{} more", schedules[0], schedules.len() - 1);
        }
        phase_from_source(&self.primary_item().source).to_string()
    }
}

fn route_running_now(item: &StartupItem) -> bool {
    item.runtime_evidence.to_lowercase().contains("exact target running pid=")
}

/// The truth a user sees: a fresh scan of the owning surface IS the exact
/// state for direct registrations; verified readback refines it; "Unknown"
/// must never render (the user's zero-Unknown law).
pub fn display_state(item: &StartupItem) -> &'static str {
    match item.state_text() {
        "Enabled" => "Enabled",
        "Disabled" => "Disabled",
        _ => if item.enabled { "Enabled" } else { "Disabled" },
    }
}

/// Deny-list lookup for this item (purged/hidden apps never render again).
pub fn is_denied(item: &StartupItem) -> bool {
    !item.id.starts_with("disabled|") && (
        msm_state::denied::contains(&msm_core::denykey::route_key(item))
            || msm_state::denied::contains(&msm_core::denykey::name_key(item))
            || msm_state::denied::contains(&msm_core::denykey::target_key(item))
    )
}

/// Stamp change timestamps after a user mutation (drives the default sort).
pub fn note_change(routes: &[StartupItem]) {
    let mut keys: Vec<String> = Vec::new();
    for route in routes {
        keys.extend(msm_core::denykey::all_keys(route));
    }
    msm_state::changed_at::bump(&keys);
}

/// When a non-task surface runs its registrations.
fn phase_from_source(source: &str) -> &'static str {
    match source {
        "Registry Run" | "Registry RunOnce" | "Registry RunOnceEx" | "Startup Folder"
        | "Startup Approval" | "Startup Command" | "Packaged Startup Task" | "Active Setup"
        | "Group Policy Script" | "Winlogon Autostart" | "Winlogon Notification"
        | "Terminal Server Startup" | "Explorer Startup Extension" | "Legacy v2" => "At log on",
        "Windows Service" | "Service (Trigger Start)" | "System Driver" | "Boot Execute"
        | "LSA Startup Package" | "Network Provider" | "Security Provider" | "AppCert DLLs"
        | "Known DLL" | "Media Codec" => "At boot",
        "Winsock Provider" | "Print Monitor" | "Print Provider" | "Explorer Shell Extension"
        | "Icon Service Library" | "Service Dependency" => "On demand",
        "WMI Event Consumer" => "On event",
        "AppInit DLLs" => "In every GUI app",
        "Image Hijack" => "On launch",
        "URL Search Hook" | "Internet Explorer Add-on" => "In-browser",
        _ => "\u{2014}",
    }
}

fn mode_text(item: &StartupItem) -> String {
    match item.popup_label() {
        "Enabled" => "Window".into(),
        "Disabled" => "Quiet (tray)".into(),
        _ => "Not supported".into(),
    }
}

fn route_severity(item: &StartupItem) -> u8 {
    match item.risk_level() {
        "Critical" => 4,
        "Review" => 3,
        "System" => 2,
        _ => 1,
    }
}

/// C# `SearchText(item)` for row matching.
pub fn search_text(item: &StartupItem) -> String {
    [item.human_name().to_string(), item.name.clone(), item.command.clone(), item.source.clone(),
        item.location.clone(), item.status.clone(), item.advice_reason()]
        .into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(" ")
}

/// C# `MatchesFilter`.
pub fn matches_filter(item: &StartupItem, filter: &str) -> bool {
    match filter {
        "Apps" => is_app_route(item),
        "Enabled" => item.enabled || item.state_text() == "Enabled" || item.state_text() == "Drifted",
        "Disabled" => !item.enabled || item.state_text() == "Disabled",
        _ => true,
    }
}

/// Column sort modes. `Smart` is the default standing order: enabled first,
/// most-recently-changed first (the user's "just-enabled shows first" law).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortMode { Smart, Name, Source, Schedule, Impact, Status }

impl SortMode {
    pub const ALL: [SortMode; 6] = [SortMode::Smart, SortMode::Name, SortMode::Source, SortMode::Schedule, SortMode::Impact, SortMode::Status];
    pub fn label(self) -> &'static str {
        match self { SortMode::Smart => "Recent", SortMode::Name => "Name", SortMode::Source => "Source", SortMode::Schedule => "Schedule", SortMode::Impact => "Impact", SortMode::Status => "Status" }
    }
}

/// C# `IsAppRoute` — exact excluded-source list.
pub fn is_app_route(item: &StartupItem) -> bool {
    if item.id.starts_with("error|") { return false; }
    if msm_core::humans::has_concrete_user_application_target(item) { return true; }
    if item.source == "Windows Service" {
        return item.application_identity.starts_with("installed-product:");
    }
    !matches!(item.source.as_str(),
        "System Driver" | "Winlogon Autostart" | "Winlogon Notification" | "AppInit DLLs"
        | "Active Setup" | "Boot Execute" | "Image Hijack" | "Known DLL" | "Network Provider"
        | "Winsock Provider" | "Print Monitor" | "Print Provider" | "Security Provider"
        | "Terminal Server Startup" | "Icon Service Library" | "URL Search Hook"
        | "Service Dependency" | "Media Codec" | "WMI Event Consumer" | "Group Policy Script"
        | "Explorer Startup Extension" | "Explorer Shell Extension" | "Internet Explorer Add-on"
        | "AppCert DLLs" | "LSA Startup Package" | "Stale Startup Metadata")
}

/// Part of Windows itself, or an add-on that another program loads on demand, as opposed to an app
/// that starts by itself.
pub fn is_windows_component(item: &StartupItem) -> bool {
    if matches!(item.source.as_str(), "Protocol Handler" | "Context Menu Handler" | "User COM Registration") { return true; }
    // Somebody put it there to run at sign-in, whatever program it runs through.
    if matches!(item.source.as_str(), "Registry Run" | "Registry RunOnce" | "Startup Folder" | "Startup Command") { return false; }
    if item.source.starts_with("Scheduled Task") && item.location.to_lowercase().starts_with(r"\microsoft\windows\") { return true; }
    let command = msm_core::util::expand_env(&readable_command(&item.command)).to_lowercase().replace('/', "\\");
    if command.contains(r"\microsoft\windows defender\") || command.contains(r"\program files\windows defender\") { return true; }
    if msm_core::humans::has_concrete_user_application_target(item) { return false; }
    if !is_app_route(item) && item.source != "Windows Service" { return true; }
    let windows = format!("{}\\", msm_core::paths::windows_dir().trim_end_matches('\\').to_lowercase());
    let outside = command.match_indices(":\\").any(|(at, _)| at > 0 && !command[at - 1..].starts_with(&windows));
    let host = msm_core::humans::try_split_command(&command).is_some_and(|(target, _)| msm_core::humans::is_shared_host(&target));
    !outside && (command.contains(&windows) || host)
}

/// C# `CanonicalTargetIdentity`.
pub fn canonical_target_identity(item: &StartupItem) -> String {
    if item.source == "Startup Approval" {
        return format!("approval:{}", if item.id.is_empty() { item.location.clone() } else { item.id.clone() });
    }
    if msm_core::humans::opens_a_page(&item.command) {
        return format!("raw:{}", item.command.trim().to_lowercase().split_whitespace().collect::<Vec<_>>().join(" "));
    }
    let mut target = String::new();
    let mut arguments = String::new();
    if item.source == "Startup Folder" {
        // A switched-off file lies in this app's own folder. It is still the file it was.
        let original = if item.id.starts_with("disabled|folder|") { &item.status } else { &item.command };
        if original.to_lowercase().ends_with(".lnk") {
            let (t, a) = msm_core::humans::resolve_shortcut(&item.command);
            if t != item.command { target = t; arguments = a; }
        }
        if msm_core::humans::is_shared_host(&target) {
            target = msm_core::humans::command_scripts(&arguments).into_iter().next().unwrap_or_default();
        }
        if target.trim().is_empty() { target = original.clone(); }
    }
    if target.trim().is_empty() {
        if let Some((t, a)) = msm_core::humans::try_decode_tray_payload(&item.command) {
            target = t;
            arguments = a;
        }
    }
    if !target.trim().is_empty() {
        return normalize_target_identity(&target);
    }
    let payloads = msm_core::humans::application_payload_candidates(item);
    if let Some(first) = payloads.iter().find(|payload| !msm_core::humans::is_shared_host(payload)) {
        return normalize_target_identity(first);
    }
    if let Some((t, _)) = msm_core::humans::try_split_command(&item.command) {
        if msm_core::humans::is_shared_host(&t) {
            if let Some(program) = msm_core::humans::program_after_script(&item.command) { return normalize_target_identity(&program); }
            // Everything behind one host would share a row, and one click would switch all of it.
            if matches!(item.source.as_str(), "Windows Service" | "Service (Trigger Start)" | "Service Dependency") {
                return format!("service:{}", item.location.trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_lowercase());
            }
            if let Some(script) = msm_core::humans::command_scripts(&item.command).into_iter().next() {
                return normalize_target_identity(&script);
            }
        } else if !t.trim().is_empty() {
            return normalize_target_identity(&t);
        }
    }
    let _ = arguments;
    let raw: String = item.command.trim().to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    if raw.is_empty() {
        format!("route:{}", if item.id.is_empty() { format!("{}|{}|{}", item.source, item.location, item.name) } else { item.id.clone() })
    } else {
        format!("raw:{}", raw)
    }
}

pub fn normalize_target_identity(target: &str) -> String {
    let value = msm_core::util::expand_env(target.trim().trim_matches('"')).replace('/', "\\");
    let value = if std::path::Path::new(&value).is_absolute() { msm_core::paths::canonical(&value) } else { value };
    format!("path:{}", value.trim_end_matches('\\').to_lowercase())
}

/// C# `ApplicationGroupIdentity`.
pub fn application_group_identity(item: &StartupItem) -> String {
    // A redirection usually blocks its program: switching the app off must not take the block away.
    // Services and tasks of Windows share its programs without having anything to do with each other.
    let own_row = item.source == "Image Hijack" || ((item.source.contains("Service") || item.source.starts_with("Scheduled Task")) && is_windows_component(item));
    if own_row { return format!("entry:{}", if item.id.is_empty() { format!("{}|{}|{}", item.source, item.location, item.name) } else { item.id.clone() }.to_lowercase()); }
    if item.id.starts_with("disabled|folder|") { return canonical_target_identity(item); }
    // The product that owns an interpreter does not own the scripts it runs.
    let host_only = msm_core::humans::opens_a_page(&item.command) || msm_core::humans::program_after_script(&item.command).is_some()
        || item.application_identity.strip_prefix("path:").is_some_and(msm_core::humans::is_shared_host)
        || (item.application_identity.starts_with("installed-product:")
            && msm_core::humans::try_split_command(&item.command).is_some_and(|(target, _)| msm_core::humans::is_shared_host(&target)));
    if !item.application_identity.trim().is_empty() && !host_only {
        item.application_identity.clone()
    } else {
        canonical_target_identity(item)
    }
}

/// C# `BuildVisibleRows` — default standing order (Smart sort).
pub fn build_visible_rows(items: &[StartupItem], filter: &str, query: &str) -> Vec<InventoryRow> {
    build_visible_rows_sorted(items, filter, query, SortMode::Smart)
}

/// `BuildVisibleRows` with an explicit column sort. Purged/hidden apps never
/// render (deny-list); the Hidden view lists exactly those, ungrouped.
pub fn build_visible_rows_sorted(items: &[StartupItem], filter: &str, query: &str, sort: SortMode) -> Vec<InventoryRow> {
    build_rows(items, filter, query, sort, false)
}

/// Every surface, grouped by application, core Windows services and drivers included. "Apps" leaves those out.
pub const EVERYTHING: &str = "Everything";

/// Every row, hidden ones included: hiding an entry in the window does not stop it from starting.
pub fn build_app_rows_with_hidden(items: &[StartupItem], sort: SortMode) -> Vec<InventoryRow> {
    build_rows(items, EVERYTHING, "", sort, true)
}

fn build_rows(items: &[StartupItem], filter: &str, query: &str, sort: SortMode, include_hidden: bool) -> Vec<InventoryRow> {
    let filtered = query.trim().to_lowercase();
    let hidden_view = filter == "Hidden";
    let visible: Vec<&StartupItem> = items.iter()
        .filter(|i| if hidden_view { is_denied(i) || i.id.starts_with("error|") } else { include_hidden || !is_denied(i) })
        .filter(|i| hidden_view || matches_filter(i, filter))
        .collect();
    let mut rows: Vec<InventoryRow> = Vec::new();
    if (filter == "Apps" || filter == EVERYTHING) && !hidden_view {
        // Stable grouping by application identity.
        let mut groups: Vec<(String, Vec<StartupItem>)> = Vec::new();
        let natives: Vec<(String, String)> = visible.iter()
            .filter(|i| i.source == "Startup Folder")
            .map(|i| {
                let n = i.name.trim().to_lowercase();
                (n.rsplit_once('.').map(|(stem, _)| stem.to_string()).unwrap_or(n), application_group_identity(i))
            }).collect();
        // Approval-only and stale-metadata rows join the app row of their real twin (same name, any case).
        let twin_key = |i: &StartupItem| -> String {
            let n = i.name.trim().to_lowercase();
            let n = n.strip_prefix("stale metadata: ").unwrap_or(&n).to_string();
            n.rsplit('\\').next().unwrap_or("").to_string()
        };
        let is_meta = |i: &StartupItem| i.source == "Startup Approval" || i.source == "Stale Startup Metadata";
        let twins: Vec<(String, String)> = visible.iter()
            .filter(|i| !is_meta(i) && i.source != "Startup Command")
            .flat_map(|i| { let id = application_group_identity(i); [(twin_key(i), id.clone()), (i.app_name.trim().to_lowercase(), id)] })
            .filter(|(k, _)| !k.is_empty()).collect();
        for item in visible {
            // A WMI Startup Command projection joins the row of the Startup-folder shortcut it mirrors.
            let mirror_name = item.name.trim().to_lowercase();
            let identity = if item.source == "Startup Command" {
                natives.iter().find(|(stem, _)| *stem == mirror_name).map(|(_, id)| id.clone())
                    .unwrap_or_else(|| application_group_identity(item))
            } else if is_meta(item) {
                let key = twin_key(item);
                twins.iter().find(|(k, _)| *k == key).map(|(_, id)| id.clone()).unwrap_or_else(|| application_group_identity(item))
            } else { application_group_identity(item) };
            match groups.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&identity)) {
                Some((_, group)) => group.push(item.clone()),
                None => groups.push((identity, vec![item.clone()])),
            }
        }
        for (identity, routes) in crate::apps::merge(groups) {
            if !filtered.is_empty() && !routes.iter().any(|x| search_text(x).to_lowercase().contains(&filtered)) {
                continue;
            }
            let primary = pick_primary(&routes);
            rows.push(InventoryRow {
                key: format!("app|{}", identity),
                target_identity: identity,
                display_name: String::new(),
                routes,
                primary,
                is_app_summary: true,
            });
        }
    } else {
        for item in visible {
            if !filtered.is_empty() && !search_text(item).to_lowercase().contains(&filtered) {
                continue;
            }
            let identity = canonical_target_identity(item);
            rows.push(InventoryRow {
                key: format!("route|{}", if item.id.is_empty() { identity.clone() } else { item.id.clone() }),
                target_identity: identity,
                display_name: String::new(),
                routes: vec![item.clone()],
                primary: 0,
                is_app_summary: false,
            });
        }
    }
    // Disambiguate repeated display names: "Name  ·  parent\file".
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for row in &rows {
        *counts.entry(crate::apps::name_of(&row.routes, row.primary).to_lowercase()).or_insert(0) += 1;
    }
    for row in &mut rows {
        let human = crate::apps::name_of(&row.routes, row.primary);
        row.display_name = if counts.get(&human.to_lowercase()).copied().unwrap_or(0) > 1 {
            let primary_item = &row.routes[row.primary.min(row.routes.len() - 1)];
            format!("{}  \u{00B7}  {}", human, readable_disambiguator(&row.target_identity, primary_item))
        } else {
            human
        };
    }
    let first_seen_of = |row: &InventoryRow| row.routes.iter().map(msm_state::first_seen::utc_of).max().unwrap_or(0);
    match sort {
        SortMode::Name => rows.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase())
            .then_with(|| a.target_identity.to_lowercase().cmp(&b.target_identity.to_lowercase()))),
        SortMode::Source => rows.sort_by(|a, b| a.source_text().to_lowercase().cmp(&b.source_text().to_lowercase())
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))),
        SortMode::Schedule => rows.sort_by(|a, b| a.schedule_text().cmp(&b.schedule_text())
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))),
        // The caller ranks by measured use (`sort_by_usage`): figures come from a process snapshot, not the inventory.
        SortMode::Impact => rows.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase())),
        SortMode::Status => rows.sort_by(|a, b| (b.effective_enabled() as u8).cmp(&(a.effective_enabled() as u8))
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))),
        SortMode::Smart => rows.sort_by(|a, b| {
            // Newest activity first: whatever was added, enabled or disabled last is row 1.
            b.changed_at().max(first_seen_of(b)).cmp(&a.changed_at().max(first_seen_of(a)))
                .then_with(|| (b.effective_enabled() as u8).cmp(&(a.effective_enabled() as u8)))
                .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
                .then_with(|| a.target_identity.to_lowercase().cmp(&b.target_identity.to_lowercase()))
        }),
    }
    rows
}

/// Biggest measured memory first, then CPU time; entries without a running process last.
pub fn sort_by_usage(rows: &mut [InventoryRow], usage: &std::collections::HashMap<String, msm_core::usage::Usage>) {
    let rank = |row: &InventoryRow| usage.get(&row.key).map(|u| (u.private_bytes, (u.cpu_seconds * 10.0) as u64)).unwrap_or_default();
    rows.sort_by(|a, b| rank(b).cmp(&rank(a)));
}

/// Measured use of every row, from one snapshot.
pub fn measure_rows(rows: &[InventoryRow], now: &msm_core::usage::Snapshot, before: Option<&msm_core::usage::Snapshot>)
    -> std::collections::HashMap<String, msm_core::usage::Usage> {
    rows.iter().map(|row| (row.key.clone(), now.usage(row.starting_routes(), before))).collect()
}

pub fn usage_tooltip(usage: &msm_core::usage::Usage) -> String {
    use msm_core::usage::{format_bytes, format_percent, format_seconds};
    if !usage.running() { return "Not running now, so it uses nothing.".into(); }
    let mut text = format!("Measured now: {} memory \u{00B7} {} CPU on average, {} CPU time \u{00B7} disk and other I/O {} read, {} written \u{00B7} {} process{}",
        format_bytes(usage.private_bytes), format_percent(usage.cpu_average), format_seconds(usage.cpu_seconds),
        format_bytes(usage.read_bytes), format_bytes(usage.write_bytes), usage.pids.len(), if usage.pids.len() == 1 { "" } else { "es" });
    if usage.shared { text.push_str(" (shared with other Windows services)"); }
    text
}

fn pick_primary(routes: &[StartupItem]) -> usize {
    let mut best = 0usize;
    let mut best_key = (0u8, false, String::new());
    for (index, item) in routes.iter().enumerate() {
        let key = (route_severity(item), item.is_managed, item.human_name().to_lowercase());
        if key > best_key {
            best_key = key;
            best = index;
        }
    }
    best
}

/// Human-readable tail for duplicate names. Internal identities (`approval:<base64 id>`,
/// `route:<id>`, `raw:<cmd>`) are never shown: fall back to the source and the last
/// segment of the registry/file location, which a person can recognise.
pub fn readable_disambiguator(identity: &str, item: &StartupItem) -> String {
    let lower = identity.to_lowercase();
    if lower.starts_with("approval:") || lower.starts_with("route:") || lower.starts_with("raw:") || identity.contains('|') {
        let loc = item.location.trim();
        let tail = loc.rsplit(|c| c == '\\' || c == '/').next().unwrap_or(loc);
        let tail = if tail.is_empty() { loc } else { tail };
        let tail: String = tail.chars().take(48).collect();
        return if tail.is_empty() { item.source.clone() } else { format!("{} \u{2014} {}", item.source, tail) };
    }
    target_disambiguator(identity)
}

/// Honest one-line subtitle for rows whose launch command Windows never exposed.
pub fn subtitle_command(item: &StartupItem) -> String {
    if item.source == "Startup Approval" && item.command.starts_with("Windows did not expose") {
        return format!("{} · {} · no launch command exposed by Windows", item.source, if item.enabled { "enabled" } else { "disabled" });
    }
    readable_command(&item.command)
}

/// One toggle action at a time: a rapid second click while a job runs is ignored, never queued.
#[derive(Default, Debug)]
pub struct ActionGate { running: usize }
impl ActionGate {
    pub fn try_begin(&mut self) -> bool { if self.running > 0 { false } else { self.running = 1; true } }
    pub fn force_begin(&mut self) { self.running += 1; }
    pub fn finish(&mut self) { self.running = self.running.saturating_sub(1); }
    pub fn busy(&self) -> bool { self.running > 0 }
}

/// A failure message is held for 10 s so it can be read; after that, or when a fresh scan
/// completes past the hold, the status returns to the live line.
pub const ERROR_HOLD_SECONDS: f64 = 10.0;
/// Add-dialog validation: the typed program must be an existing file (env vars expanded).
pub fn validate_add_program(program: &str) -> Result<std::path::PathBuf, String> {
    let program = program.trim().trim_matches('"');
    if program.is_empty() {
        return Err("Enter the full path of a program.".into());
    }
    let expanded = std::path::PathBuf::from(msm_core::util::expand_env(program));
    if !expanded.is_file() {
        return Err(format!("Not found: {} \u{2014} enter the full path of an existing program file.", program));
    }
    Ok(expanded)
}

pub fn error_hold_active(now: f64, hold_until: f64) -> bool { now < hold_until }

/// Row hover text: full name, schedule, every source with its readable command.
/// Bounded so a 39-route app never produces a screen-high tooltip.
pub fn row_tooltip(row: &InventoryRow) -> String {
    let mut lines = vec![row.display_name.clone()];
    let schedule = row.schedule_text();
    if !schedule.is_empty() { lines.push(format!("Schedule: {}", schedule)); }
    for route in &row.routes {
        lines.push(format!("{} \u{00B7} {} \u{00B7} {}", route.source, display_state(route), route.location));
        lines.push(subtitle_command(route));
    }
    let text = lines.join("\n");
    if text.chars().count() > 2400 {
        let cut: String = text.chars().take(2400).collect();
        format!("{}\n\u{2026} {} routes in total \u{2014} expand the row to see each one.", cut, row.routes.len())
    } else { text }
}

/// Command text for people: a Quiet-mode wrapper carries its real target as a base64 payload
/// (`--tray-run <base64>`); show the decoded target instead of the raw encoding.
pub fn readable_command(command: &str) -> String {
    if let Some((target, arguments)) = msm_core::humans::try_decode_tray_payload(command) {
        let target = target.trim();
        if !target.is_empty() {
            let arguments = arguments.trim();
            return if arguments.is_empty() {
                format!("Quiet tray launch \u{2192} {}", target)
            } else {
                format!("Quiet tray launch \u{2192} {} {}", target, arguments)
            };
        }
    }
    command.to_string()
}

#[cfg(test)]
mod readable_command_tests {
    use super::readable_command;

    #[test]
    fn decodes_tray_payload_and_keeps_plain_commands() {
        let wrapped = "C:\\x\\MichStartupMaster.exe --tray-run RjpcYmFja3VwXHdpbmRvd3NhcHBzXGluc3RhbGxlZFxoYW5keVxoYW5keS5leGUK";
        let shown = readable_command(wrapped);
        assert!(shown.contains("F:\\backup\\windowsapps\\installed\\handy\\handy.exe"), "{}", shown);
        assert!(!shown.contains("RjpcYm"), "{}", shown);
        assert_eq!(readable_command("C:\\a\\b.exe /x"), "C:\\a\\b.exe /x");
    }
}

pub fn target_disambiguator(identity: &str) -> String {
    let mut value = identity.to_string();
    if let Some(stripped) = value.strip_prefix("path:") {
        value = stripped.to_string();
    } else if let Some(stripped) = value.strip_prefix("installed-product:") {
        value = stripped.to_string();
        if let Some(index) = value.to_lowercase().find("|registration:") {
            value = value[..index].to_string();
        }
    }
    let file = value.rsplit('\\').next().unwrap_or("").to_string();
    let parent = value.rsplit_once('\\').map(|(dir, _)| dir.rsplit('\\').next().unwrap_or("").to_string()).unwrap_or_default();
    if !parent.is_empty() && !file.is_empty() {
        format!("{}\\{}", parent, file)
    } else if !file.is_empty() {
        file
    } else {
        value
    }
}

/// C# `IsCoveredStartupCommandMirror` + `BulkStateCandidates` + `CanBulkSetEnabled`.
pub fn is_covered_startup_command_mirror(route: &StartupItem, group: &[StartupItem]) -> bool {
    if route.source != "Startup Command" { return false; }
    // A Startup-folder shortcut/script registers under the same name as the WMI projection:
    // that native route is the authority, the projection is its mirror.
    let mirror_name = route.name.trim().to_lowercase();
    let named_by_native = !mirror_name.is_empty() && group.iter().any(|other| {
        if other.source != "Startup Folder" { return false; }
        let n = other.name.trim().to_lowercase();
        n == mirror_name || n.rsplit_once('.').map(|(stem, _)| stem == mirror_name).unwrap_or(false)
    });
    if named_by_native { return true; }
    let mirror_command = msm_core::dedupe::norm_boot_key(&route.command);
    if mirror_command.len() <= 8 { return false; }
    group.iter().any(|other| {
        !(other.source == "Startup Command") && route_command_covers_mirror(other, &mirror_command)
    })
}

fn route_command_covers_mirror(candidate: &StartupItem, mirror_command: &str) -> bool {
    let command_key = msm_core::dedupe::norm_boot_key(&candidate.command);
    if command_key.len() > 8 && (command_key == mirror_command || (command_key.len() >= mirror_command.len() && command_key.starts_with(mirror_command))) {
        return true;
    }
    candidate.application_targets.iter().any(|target| {
        let target_key = msm_core::dedupe::norm_boot_key(target);
        target_key.len() > 8 && (target_key == mirror_command || mirror_command.starts_with(&target_key))
    })
}

pub fn bulk_state_candidates(row: &InventoryRow, enabled_state: bool) -> Vec<StartupItem> {
    row.routes.iter()
        .filter(|route| route.enabled != enabled_state
            && !is_covered_startup_command_mirror(route, &row.routes))
        .cloned()
        .collect()
}

/// Show the result of an action at once, before the next scan confirms it: a row that still looks
/// switched on invites a second click.
pub fn apply_change(items: &mut [StartupItem], routes: &[StartupItem], enabled: bool) {
    for item in items.iter_mut().filter(|item| routes.iter().any(|route| route.id == item.id)) {
        item.enabled = enabled;
        item.verified_state = if enabled { "Enabled" } else { "Disabled" }.into();
    }
}

/// The reason first, the technical wrapping after it: the status line is one line long.
pub fn failure_text(error: &str) -> String {
    match error.rsplit_once("Cause: ") {
        Some((detail, cause)) => format!("{} \u{2014} {}", cause.trim().trim_end_matches('.'), detail.trim()),
        None => error.to_string(),
    }
}

/// Confirmation text for switching many or expert-level routes on. Switching off never asks: one click,
/// and Undo.
pub fn bulk_confirm_text(row: &InventoryRow, enable: bool) -> Option<String> {
    if !enable { return None; }
    let candidates = bulk_state_candidates(row, enable);
    let total = candidates.len();
    let expert = candidates.iter().filter(|route| route.requires_expert_confirmation).count();
    let external = candidates.iter().filter(|route| !route.external_authority.trim().is_empty()).count();
    if total == 0 || (total < 5 && expert == 0 && external == 0) { return None; }
    let verb = if enable { "Enable" } else { "Disable" };
    let mut text = format!("{} {} startup {} for {}?", verb, total, if total == 1 { "entry" } else { "entries" }, row.display_name);
    if expert > 0 {
        text.push_str(&format!("\n{} of them {} expert-level (boot or system) and can affect how Windows starts.", expert, if expert == 1 { "is" } else { "are" }));
    }
    if external > 0 {
        text.push_str(&format!("\n{} of them {} controlled by another program that may undo the change.", external, if external == 1 { "is" } else { "are" }));
    }
    text.push_str("\nYou can undo this right after.");
    Some(text)
}

pub fn can_bulk_set_enabled(row: &InventoryRow, enabled_state: bool) -> bool {
    if !row.is_ambiguous() { return false; }
    let candidates = bulk_state_candidates(row, enabled_state);
    !candidates.is_empty()
        && candidates.iter().all(|route| route.can_disable && route.external_authority.trim().is_empty())
}

/// C# `BuildStartupExportTsv` — exact 35-column header and row values.
pub fn build_startup_export_tsv(items: &[StartupItem]) -> String {
    let mut rows: Vec<&StartupItem> = items.iter().collect();
    rows.sort_by(|a, b| a.human_name().to_lowercase().cmp(&b.human_name().to_lowercase())
        .then_with(|| a.id.to_lowercase().cmp(&b.id.to_lowercase())));
    let mut output = String::from("Startup ID\tApplication\tRegistration name\tSource\tScope\tConfigured enabled\tVerified state\tStatus\tEvidence reason\tPresentation state\tPresentation reason\tStartup mode\tPopup enabled\tRisk\tCan disable\tManaged by Startup Master\tLocation\tLaunch command\tApplication identity\tApplication root\tApplication identity reason\tApplication targets\tRuntime evidence\tMutation capability\tMutation reason\tRequires expert confirmation\tRequires elevation\tRequires reboot\tExternal authority\tApproval root\tApproval path\tApproval name\tApproval data hex\tApproval registry view\tRegistry view");
    for item in rows {
        let tsv = |value: &str| value.replace('\t', " ").replace("\r\n", "\\n").replace('\r', "\\n").replace('\n', "\\n");
        let boolean = |value: bool| if value { "true".to_string() } else { "false".to_string() };
        let bytes_hex = |data: &Option<Vec<u8>>| data.as_ref()
            .map(|d| d.iter().map(|b| format!("{:02X}", b)).collect::<String>())
            .unwrap_or_default();
        let fields = [
            tsv(&item.id), tsv(item.human_name()), tsv(&item.name), tsv(&item.source), tsv(&item.scope),
            boolean(item.enabled), tsv(&item.verified_state), tsv(&item.status), tsv(&item.evidence_reason),
            tsv(&item.presentation_state), tsv(&item.presentation_reason), item.popup_label().to_string(),
            boolean(item.popup_enabled()), item.risk_level().to_string(), boolean(item.can_disable),
            boolean(item.is_managed), tsv(&item.location), tsv(&item.command), tsv(&item.application_identity),
            tsv(&item.application_root), tsv(&item.application_identity_reason),
            tsv(&item.application_targets.join("; ")), tsv(&item.runtime_evidence),
            tsv(&item.mutation_capability), tsv(&item.mutation_reason), boolean(item.requires_expert_confirmation),
            boolean(item.requires_elevation), boolean(item.requires_reboot), tsv(&item.external_authority),
            tsv(&item.approval_root), tsv(&item.approval_path), tsv(&item.approval_name),
            bytes_hex(&item.approval_data), tsv(&item.approval_registry_view), tsv(&item.registry_view),
        ];
        output.push_str("\r\n");
        output.push_str(&fields.join("\t"));
    }
    output
}

// ---------------------------------------------------------------------------
// UI logic kept headless so --ui-self-test can prove it.
// ---------------------------------------------------------------------------

/// Status-bar state: a held failure wins, then a running scan, then a running action, else live.
pub fn status_state(scanning: bool, busy: bool, error_hold: bool) -> &'static str {
    if error_hold { "error" } else if scanning { "scanning" } else if busy { "working" } else { "live" }
}

/// Counts shown by the filter chips and the footer; both read this one struct so they can never disagree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilterCounts { pub all: usize, pub on: usize, pub off: usize, pub hidden: usize }

pub fn filter_counts(items: &[StartupItem], hidden: usize) -> FilterCounts {
    let on = items.iter().filter(|x| x.enabled).count();
    FilterCounts { all: items.len(), on, off: items.len() - on, hidden }
}

pub fn footer_counts_text(c: &FilterCounts) -> String {
    format!("{} entries \u{00B7} {} on \u{00B7} {} off \u{00B7} {} hidden", c.all, c.on, c.off, c.hidden)
}

/// Column positions for a window width (px). The source column sits between the schedule chip and the impact column.
#[derive(Clone, Copy, Debug)]
pub struct ColumnLayout { pub toggle_x: f32, pub chip_max: f32, pub schedule_x: f32, pub source_x: f32, pub source_right: f32 }

pub fn column_layout(width: f32, margin: f32, toggle_w: f32) -> ColumnLayout {
    let toggle_x = width - margin - toggle_w;
    // Narrow windows (~900px): smaller schedule chip, source column bounded by the impact column.
    let chip_max = if width < 1100.0 { 150.0 } else { 218.0 };
    // "Medium impact" at 11.5 pt is ~126 px wide: the impact column reserves 136.
    let source_right = toggle_x - 26.0 - 136.0;
    // The source column keeps at least 150 px ("Scheduled Task", "Startup Approval" fit): the schedule column moves left first.
    let schedule_x = (width * 0.44).clamp(340.0, 640.0).min(source_right - 150.0 - chip_max - 16.0).max(260.0);
    let source_x = schedule_x + chip_max + 16.0;
    ColumnLayout { toggle_x, chip_max, schedule_x, source_x, source_right }
}

/// Tooltip text for a route whose state is governed by something outside Startup Master.
pub fn authority_tooltip(route: &StartupItem) -> Option<String> {
    let authority = route.external_authority.trim();
    if authority.is_empty() { return None; }
    let mut text = format!("Controlled by {} \u{2014} Startup Master cannot change this entry.", authority);
    let reason = route.mutation_reason.trim();
    if !reason.is_empty() { text.push(' '); text.push_str(reason); }
    Some(text)
}

/// Runs a scan job; a panic inside it becomes a status message instead of a crash or a dialog.
pub fn run_guarded_scan<T>(job: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
        .map_err(|_| "Scan failed unexpectedly \u{2014} showing the last known list; it retries on the next refresh.".to_string())
}

#[cfg(test)]
mod grouping_tests {
    use super::*;

    fn item(source: &str, name: &str, command: &str, location: &str) -> StartupItem {
        StartupItem { source: source.into(), name: name.into(), command: command.into(), location: location.into(), enabled: true, ..Default::default() }
    }

    #[test]
    fn entries_behind_one_host_stay_separate() {
        let items = [
            item("Scheduled Task", "a", r#"wscript.exe "D:\a\one.vbs""#, r"\a"),
            item("Scheduled Task", "b", r#"wscript.exe "D:\b\two.vbs""#, r"\b"),
            item("Scheduled Task", "c", r"%windir%\system32\rundll32.exe acproxy.dll,Run", r"\c"),
            item("Scheduled Task", "d", r"%windir%\system32\rundll32.exe other.dll,Run", r"\d"),
            item("Windows Service", "e", r"C:\Windows\system32\svchost.exe -k netsvcs -p", r"HKLM\SYSTEM\CurrentControlSet\Services\One"),
            item("Windows Service", "f", r"C:\Windows\system32\svchost.exe -k netsvcs -p", r"HKLM\SYSTEM\CurrentControlSet\Services\Two"),
        ];
        let mut keys: Vec<String> = items.iter().map(application_group_identity).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), items.len(), "{:?}", keys);
    }

    #[test]
    fn a_host_identity_never_groups_different_scripts() {
        let mut one = item("Scheduled Task", "a", r#""C:\Program Files\nodejs\node.exe" D:\a\one.js"#, r"\a");
        let mut two = item("Scheduled Task", "b", r#""C:\Program Files\nodejs\node.exe" D:\b\two.js"#, r"\b");
        one.application_identity = r"path:c:\program files\nodejs\node.exe".into();
        two.application_identity = one.application_identity.clone();
        assert_ne!(application_group_identity(&one), application_group_identity(&two));
    }

    #[test]
    fn windows_parts_are_told_apart_from_apps() {
        assert!(is_windows_component(&item("Windows Service", "x", r"C:\Windows\system32\svchost.exe -k netsvcs", r"HKLM\SYSTEM\CurrentControlSet\Services\X")));
        assert!(is_windows_component(&item("Scheduled Task", "x", r"%windir%\system32\x.exe", r"\Microsoft\Windows\X\Y")));
        assert!(!is_windows_component(&item("Registry Run", "x", r"C:\Program Files\App\app.exe", "HKCU")));
        assert!(!is_windows_component(&item("Scheduled Task", "x", r#"C:\Windows\System32\wscript.exe "D:\mine\run.vbs""#, r"\x")));
        assert!(!is_windows_component(&item("Windows Service", "x", r#""C:\Program Files\App\service.exe""#, r"HKLM\SYSTEM\CurrentControlSet\Services\App")));
    }
}
