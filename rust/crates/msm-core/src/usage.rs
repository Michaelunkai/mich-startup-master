//! Measured resource use of startup entries: private memory (the figure Task Manager shows), CPU
//! time and disk I/O. Everything comes from one kernel snapshot, so protected and SYSTEM processes
//! are included without elevation. Nothing here is estimated: an entry with no running process has
//! no figures.

use crate::model::StartupItem;
use once_cell::sync::Lazy;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

#[derive(Clone, Debug, Default)]
pub struct Process {
    pub pid: u32,
    /// Creation time, 100 ns units since 1601.
    pub created: i64,
    pub path: String,
    pub command_line: String,
    pub private_bytes: u64,
    pub cpu_100ns: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
}

pub struct Snapshot {
    processes: Vec<Process>,
    by_path: HashMap<String, Vec<usize>>,
    by_pid: HashMap<u32, usize>,
    /// Running service name (lower case) to process id.
    services: HashMap<String, u32>,
    services_per_pid: HashMap<u32, usize>,
    taken: i64,
    cores: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub pids: Vec<u32>,
    pub private_bytes: u64,
    pub cpu_seconds: f64,
    /// Average share of the whole CPU since the processes started.
    pub cpu_average: f64,
    /// Share of the whole CPU between two snapshots.
    pub cpu_now: Option<f64>,
    pub read_bytes: u64,
    pub write_bytes: u64,
    /// A process also hosts Windows services that belong to other entries.
    pub shared: bool,
}

impl Usage {
    pub fn running(&self) -> bool { !self.pids.is_empty() }
}

#[repr(C)]
struct UnicodeString { length: u16, maximum: u16, buffer: *mut u16 }

#[repr(C)]
struct ProcessIdInformation { pid: usize, image: UnicodeString }

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(class: u32, information: *mut core::ffi::c_void, length: u32, returned: *mut u32) -> i32;
}

const SYSTEM_PROCESS_INFORMATION: u32 = 5;
const SYSTEM_PROCESS_ID_INFORMATION: u32 = 88;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;

impl Snapshot {
    pub fn take() -> Snapshot {
        let processes = read_processes();
        let mut by_path: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_pid = HashMap::new();
        for (index, process) in processes.iter().enumerate() {
            if !process.path.is_empty() { by_path.entry(process.path.clone()).or_default().push(index); }
            by_pid.insert(process.pid, index);
        }
        let services = running_services();
        let mut services_per_pid: HashMap<u32, usize> = HashMap::new();
        for pid in services.values() { *services_per_pid.entry(*pid).or_default() += 1; }
        Snapshot {
            processes, by_path, by_pid, services, services_per_pid, taken: now_100ns(),
            cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64,
        }
    }

    /// Combined use of every process that belongs to these entries, each process counted once.
    pub fn usage<'a>(&self, items: impl IntoIterator<Item = &'a StartupItem>, previous: Option<&Snapshot>) -> Usage {
        let mut found: HashSet<usize> = HashSet::new();
        let mut own_services: HashMap<u32, usize> = HashMap::new();
        for item in items {
            if let Some(name) = service_name(item) {
                if let Some(pid) = self.services.get(&name) {
                    if let Some(index) = self.by_pid.get(pid) {
                        found.insert(*index);
                        *own_services.entry(*pid).or_default() += 1;
                    }
                }
                continue;
            }
            let matcher = matcher(item);
            for path in &matcher.executables {
                found.extend(self.by_path.get(path).into_iter().flatten());
            }
            for needle in &matcher.command_line {
                found.extend(self.processes.iter().enumerate().filter(|(_, p)| p.command_line.contains(needle.as_str())).map(|(i, _)| i));
            }
        }
        self.sum(found, &own_services, previous)
    }

    fn sum(&self, found: HashSet<usize>, own_services: &HashMap<u32, usize>, previous: Option<&Snapshot>) -> Usage {
        let mut usage = Usage::default();
        let mut busy_now = 0.0;
        for index in found {
            let process = &self.processes[index];
            usage.pids.push(process.pid);
            usage.private_bytes += process.private_bytes;
            usage.read_bytes += process.read_bytes;
            usage.write_bytes += process.write_bytes;
            usage.cpu_seconds += process.cpu_100ns as f64 / 1e7;
            let lifetime = (self.taken - process.created).max(1) as f64;
            usage.cpu_average += process.cpu_100ns as f64 / lifetime / self.cores * 100.0;
            if let Some(hosted) = self.services_per_pid.get(&process.pid) {
                if own_services.get(&process.pid).is_some_and(|own| own < hosted) { usage.shared = true; }
            }
            if let Some(before) = previous.and_then(|p| p.by_pid.get(&process.pid).map(|i| &p.processes[*i])) {
                if before.created == process.created { busy_now += process.cpu_100ns.saturating_sub(before.cpu_100ns) as f64; }
            }
        }
        usage.pids.sort_unstable();
        if let Some(previous) = previous.filter(|p| self.taken > p.taken) {
            usage.cpu_now = Some(busy_now / (self.taken - previous.taken) as f64 / self.cores * 100.0);
        }
        usage
    }
}

/// Which processes belong to one entry.
#[derive(Clone, Default)]
struct Matcher { executables: Vec<String>, command_line: Vec<String> }

fn matcher(item: &StartupItem) -> Matcher {
    static CACHE: Lazy<Mutex<HashMap<String, Matcher>>> = Lazy::new(Default::default);
    let key = format!("{}\u{1}{}", item.source, item.command);
    if let Some(hit) = CACHE.lock().unwrap().get(&key) { return hit.clone(); }
    let computed = build_matcher(item);
    CACHE.lock().unwrap().insert(key, computed.clone());
    computed
}

fn build_matcher(item: &StartupItem) -> Matcher {
    let normalize = |path: &str| crate::util::expand_env(path.trim().trim_matches('"')).replace('/', "\\").to_lowercase();
    let mut result = Matcher::default();
    // A wrapper runs its payload; the wrapper's own exe says nothing about this entry.
    let wrapped = crate::humans::try_decode_tray_payload(&item.command);
    let command = match &wrapped {
        Some((target, arguments)) => format!("\"{}\" {}", target, arguments),
        None => crate::util::expand_env(&item.command),
    };
    let mut targets = crate::humans::application_payload_candidates(item);
    targets.extend(crate::humans::try_split_command(&command).map(|(target, _)| target));
    for target in targets {
        let target = normalize(&target);
        if target.ends_with(".exe") && target.contains(":\\") && !crate::humans::is_shared_host(&target) && !result.executables.contains(&target) {
            result.executables.push(target);
        }
    }
    result.command_line = crate::humans::command_scripts(&command);
    result
}

fn service_name(item: &StartupItem) -> Option<String> {
    if !matches!(item.source.as_str(), "Windows Service" | "Service (Trigger Start)" | "Service Dependency") { return None; }
    item.location.trim_end_matches('\\').rsplit('\\').next().map(|name| name.to_lowercase()).filter(|name| !name.is_empty())
}

fn now_100ns() -> i64 {
    let time = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((time.dwHighDateTime as i64) << 32) | time.dwLowDateTime as i64
}

fn read_processes() -> Vec<Process> {
    let mut buffer: Vec<u64> = vec![0; 96 * 1024];
    loop {
        let mut returned = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32, &mut returned)
        };
        if status == STATUS_INFO_LENGTH_MISMATCH && buffer.len() < 8 * 1024 * 1024 {
            // Processes keep starting between two calls: leave room.
            buffer.resize((returned as usize / 8 + 16 * 1024).max(buffer.len() * 2), 0);
            continue;
        }
        if status < 0 { return Vec::new(); }
        break;
    }
    let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 8) };
    let u32_at = |offset: usize| u32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap());
    let u64_at = |offset: usize| u64::from_ne_bytes(bytes[offset..offset + 8].try_into().unwrap());
    let map = crate::runtime::device_map();
    // A command line never changes: keep it per process instead of opening every process on each sample.
    static COMMAND_LINES: Lazy<Mutex<HashMap<(u32, i64), String>>> = Lazy::new(Default::default);
    let mut known = COMMAND_LINES.lock().unwrap();
    let mut alive = HashMap::new();
    let mut rows = Vec::new();
    let mut entry = 0usize;
    // SYSTEM_PROCESS_INFORMATION, x64 field offsets.
    while entry + 256 <= bytes.len() {
        let pid = u64_at(entry + 80) as u32;
        if pid > 4 {
            let created = u64_at(entry + 32) as i64;
            let command_line = known.remove(&(pid, created))
                .unwrap_or_else(|| crate::runtime::read_process(pid, &map).command_line.replace('/', "\\").to_lowercase());
            alive.insert((pid, created), command_line.clone());
            rows.push(Process {
                pid, created, command_line,
                path: image_path(pid, &map).to_lowercase(),
                private_bytes: u64_at(entry + 8),
                cpu_100ns: u64_at(entry + 40) + u64_at(entry + 48),
                read_bytes: u64_at(entry + 232),
                write_bytes: u64_at(entry + 240),
            });
        }
        let next = u32_at(entry) as usize;
        if next == 0 { break; }
        entry += next;
    }
    *known = alive;
    rows
}

/// Full image path without opening the process, so protected processes are covered.
fn image_path(pid: u32, map: &[(String, String)]) -> String {
    let mut text = vec![0u16; 1024];
    let mut query = ProcessIdInformation {
        pid: pid as usize,
        image: UnicodeString { length: 0, maximum: (text.len() * 2) as u16, buffer: text.as_mut_ptr() },
    };
    let status = unsafe {
        NtQuerySystemInformation(SYSTEM_PROCESS_ID_INFORMATION, (&mut query as *mut ProcessIdInformation).cast(),
            std::mem::size_of::<ProcessIdInformation>() as u32, std::ptr::null_mut())
    };
    if status < 0 { return String::new(); }
    crate::runtime::native_to_dos_path(&String::from_utf16_lossy(&text[..query.image.length as usize / 2]), map)
}

fn running_services() -> HashMap<String, u32> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Services::*;
    let mut result = HashMap::new();
    unsafe {
        let Ok(manager) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE) else { return result };
        // 256 KB is the most this call accepts; a longer list continues from `resume`.
        let mut buffer: Vec<u64> = vec![0; 32 * 1024];
        let mut resume = 0u32;
        loop {
            let (mut needed, mut count) = (0u32, 0u32);
            let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 8);
            let outcome = EnumServicesStatusExW(manager, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_ACTIVE,
                Some(bytes), &mut needed, &mut count, Some(&mut resume), PCWSTR::null());
            for row in std::slice::from_raw_parts(buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize) {
                if row.ServiceStatusProcess.dwProcessId != 0 {
                    result.insert(row.lpServiceName.to_string().unwrap_or_default().to_lowercase(), row.ServiceStatusProcess.dwProcessId);
                }
            }
            if outcome.is_ok() || count == 0 { break; }
        }
        let _ = CloseServiceHandle(manager);
    }
    result
}

pub fn format_bytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 { format!("{:.2} GB", mb / 1024.0) }
    else if mb >= 10.0 { format!("{:.0} MB", mb) }
    else if mb >= 0.1 { format!("{:.1} MB", mb) }
    else { format!("{} KB", bytes / 1024) }
}

pub fn format_percent(value: f64) -> String {
    if value >= 10.0 { format!("{:.0}%", value) } else if value >= 0.05 { format!("{:.1}%", value) } else if value > 0.0 { "<0.1%".into() } else { "0%".into() }
}

pub fn format_seconds(seconds: f64) -> String {
    let total = seconds.round() as u64;
    if total >= 3600 { format!("{}h {:02}m", total / 3600, total % 3600 / 60) }
    else if total >= 60 { format!("{}m {:02}s", total / 60, total % 60) }
    else { format!("{:.1}s", seconds) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(source: &str, command: &str, location: &str) -> StartupItem {
        StartupItem { source: source.into(), command: command.into(), location: location.into(), ..Default::default() }
    }

    #[test]
    fn measures_this_process_and_running_services() {
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let snapshot = Snapshot::take();
        let me = snapshot.usage([&item("Registry Run", &format!("\"{}\"", exe), "HKCU")], None);
        assert!(me.pids.contains(&std::process::id()), "{:?}", me);
        assert!(me.private_bytes > 100_000, "{:?}", me);
        let service = item("Windows Service", r"C:\Windows\system32\svchost.exe -k netsvcs -p", r"HKLM\SYSTEM\CurrentControlSet\Services\EventLog");
        assert!(snapshot.usage([&service], None).running(), "EventLog always runs");
    }

    #[test]
    fn an_entry_that_is_not_running_has_no_figures() {
        let usage = Snapshot::take().usage([&item("Registry Run", r"C:\no\such\app-xyz.exe", "HKCU")], None);
        assert!(!usage.running() && usage.private_bytes == 0 && usage.cpu_seconds == 0.0);
    }

    #[test]
    fn shared_hosts_match_by_script_and_wrappers_by_payload() {
        let script = build_matcher(&item("Scheduled Task", r#"wscript.exe //B "D:\my tools\run me.vbs""#, "\\x"));
        assert!(script.executables.is_empty(), "{:?}", script.executables);
        assert_eq!(script.command_line, vec![r"d:\my tools\run me.vbs"]);
        let payload = crate::util::b64("D:\\keys\\main.ahk\n");
        let wrapped = build_matcher(&item("Scheduled Task", &format!(r"C:\a\MichStartupMaster.exe --shell-open {}", payload), "\\x"));
        assert!(wrapped.executables.is_empty(), "{:?}", wrapped.executables);
        assert_eq!(wrapped.command_line, vec![r"d:\keys\main.ahk"]);
    }
}
