//! `StartupChangeMonitor` — real-time refresh: registry notifications, Startup-folder and Task-catalog
//! watchers, and a cheap fingerprint of every place something can start from. A notification first runs
//! the guard, then a scan when the fingerprint really changed.

use msm_core::reg::{open_subkey, RegRoot, RegView};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Registry::{RegNotifyChangeKeyValue, REG_NOTIFY_FILTER};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

pub const COALESCE_MILLISECONDS: u64 = 1000;
pub const MINIMUM_FIRE_MILLISECONDS: u64 = 5000;
pub const BACKSTOP_MILLISECONDS: u64 = 15000;
/// Nobody is looking: a full scan costs seconds of CPU, so it runs only after a real change (the
/// fingerprint moved), and a program that keeps changing things does not get one for every change.
pub const IDLE_MINIMUM_FIRE_MILLISECONDS: u64 = 10_000;
pub const IDLE_BACKSTOP_MILLISECONDS: u64 = 30 * 60 * 1000;
/// Not every place can notify (services, keys that do not exist yet): the fingerprint looks this often anyway.
pub const FINGERPRINT_MILLISECONDS: u64 = 30_000;

static IDLE: AtomicBool = AtomicBool::new(false);

/// `true` while the window sits hidden in the tray.
pub fn set_idle(idle: bool) { IDLE.store(idle, Ordering::SeqCst); }

/// (shortest pause between two scans, longest time without one), in milliseconds.
fn pace(idle: bool) -> (u64, u64) {
    if idle { (IDLE_MINIMUM_FIRE_MILLISECONDS, IDLE_BACKSTOP_MILLISECONDS) } else { (MINIMUM_FIRE_MILLISECONDS, BACKSTOP_MILLISECONDS) }
}

const REG_NOTIFY_LAST_SET: u32 = 0x0000_0004;
const REG_NOTIFY_NAME: u32 = 0x0000_0001;

pub struct StartupChangeMonitor {
    changed: Arc<dyn Fn() + Send + Sync + 'static>,
    guard: Option<Arc<dyn Fn() + Send + Sync + 'static>>,
    poke_state: Arc<PokeState>,
    stopped: Arc<AtomicBool>,
    threads: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>>,
}

struct PokeState {
    queued: std::sync::Mutex<Option<std::time::Instant>>,
    /// Something moved since the guard last looked.
    unguarded: AtomicBool,
}

impl PokeState {
    fn mark(&self) {
        *self.queued.lock().unwrap() = Some(std::time::Instant::now());
        self.unguarded.store(true, Ordering::SeqCst);
    }
}

impl StartupChangeMonitor {
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> StartupChangeMonitor {
        StartupChangeMonitor {
            changed: Arc::new(changed),
            guard: None,
            poke_state: Arc::new(PokeState { queued: std::sync::Mutex::new(None), unguarded: AtomicBool::new(false) }),
            stopped: Arc::new(AtomicBool::new(false)),
            threads: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Runs within a second of any change, before the scan: it switches off what must stay off.
    pub fn with_guard(mut self, guard: impl Fn() + Send + Sync + 'static) -> StartupChangeMonitor {
        self.guard = Some(Arc::new(guard));
        self
    }

    /// Arm every watched surface (C# `Start`): both views on HKLM, native view on HKCU.
    pub fn start(&self) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let mut machine_keys: Vec<String> = Vec::new();
        for key in RUN_KEY_FAMILY {
            machine_keys.push(key.to_string());
        }
        machine_keys.push(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon".into());
        machine_keys.push(r"SOFTWARE\Microsoft\Active Setup\Installed Components".into());
        for kind in STARTUP_APPROVED_KINDS {
            machine_keys.push(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{}", kind));
        }
        let mut user_keys: Vec<String> = machine_keys.clone();
        user_keys.push("Environment".into());
        user_keys.push(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData".into());
        user_keys.push(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages".into());
        for key in RUN_KEY_FAMILY { machine_keys.push(key.replacen("Software\\", "Software\\WOW6432Node\\", 1)); }
        machine_keys.push(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options".into());
        machine_keys.push(r"SYSTEM\CurrentControlSet\Control\Lsa".into());
        for key in &machine_keys {
            self.watch_registry(RegRoot::LocalMachine, key);
        }
        // Only services that appear or go: their values change all day long.
        self.watch_registry_names(RegRoot::LocalMachine, r"SYSTEM\CurrentControlSet\Services");
        for key in &user_keys {
            self.watch_registry(RegRoot::CurrentUser, key);
        }
        self.watch_folder(&msm_core::scan_folders::user_startup_folder(), false);
        self.watch_folder(&msm_core::scan_folders::common_startup_folder(), false);
        let task_catalog = format!("{}\\Tasks", msm_core::paths::system_dir());
        self.watch_folder(&task_catalog, true);
        self.spawn_coalesce_timer(Some(Arc::new(msm_core::fingerprint::take)), || IDLE.load(Ordering::SeqCst));
    }

    /// `fingerprint`: how to tell a real change from noise. Without one every notification counts.
    fn spawn_coalesce_timer(&self, fingerprint: Option<Arc<dyn Fn() -> u64 + Send + Sync>>, is_idle: fn() -> bool) {
        let guard = self.guard.clone();
        let poke_state = self.poke_state.clone();
        let changed = self.changed.clone();
        let stopped = self.stopped.clone();
        if let Ok(handle) = std::thread::Builder::new().name("change-coalesce".into()).spawn(move || {
            let mut last_fire: Option<std::time::Instant> = None;
            let mut last_check = std::time::Instant::now();
            let mut known = fingerprint.as_ref().map(|take| take());
            let mut last_look = std::time::Instant::now();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let idle = is_idle();
                let (minimum_fire, backstop) = pace(idle);
                if poke_state.unguarded.swap(false, Ordering::SeqCst) {
                    if let Some(guard) = &guard { guard(); }
                }
                if let Some(take) = &fingerprint {
                    if last_look.elapsed().as_millis() as u64 >= FINGERPRINT_MILLISECONDS {
                        last_look = std::time::Instant::now();
                        if known != Some(take()) { poke_state.mark(); }
                    }
                }
                // Safety net: a lost OS notification can never hide a change for
                // longer than the backstop; latch the pending marker.
                if last_check.elapsed().as_millis() as u64 >= backstop {
                    last_check = std::time::Instant::now();
                    let mut q = poke_state.queued.lock().unwrap();
                    if q.is_none() { *q = Some(std::time::Instant::now() - std::time::Duration::from_millis(COALESCE_MILLISECONDS)); }
                }
                let queued = *poke_state.queued.lock().unwrap();
                if let Some(queued_at) = queued {
                    if queued_at.elapsed().as_millis() as u64 >= COALESCE_MILLISECONDS {
                        if let Some(last) = last_fire {
                            if (last.elapsed().as_millis() as u64) < minimum_fire {
                                continue;
                            }
                        }
                        // Constant noise costs one look every few seconds, not one per notification.
                        if idle && fingerprint.is_some() && last_look.elapsed().as_millis() < 1000 { continue; }
                        *poke_state.queued.lock().unwrap() = None;
                        if let Some(take) = &fingerprint {
                            last_look = std::time::Instant::now();
                            let now = take();
                            // Hidden, and nothing that starts with Windows changed: no scan. The backstop scans anyway.
                            if idle && known == Some(now) && last_check.elapsed().as_millis() > 1000 { continue; }
                            known = Some(now);
                        }
                        last_fire = Some(std::time::Instant::now());
                        changed();
                    }
                }
            }
        }) {
            self.threads.lock().unwrap().push(handle);
        }
    }

    fn watch_registry(&self, root: RegRoot, sub_key: &str) {
        self.watch_key(root, sub_key, true, REG_NOTIFY_LAST_SET | REG_NOTIFY_NAME);
    }

    fn watch_registry_names(&self, root: RegRoot, sub_key: &str) {
        self.watch_key(root, sub_key, false, REG_NOTIFY_NAME);
    }

    fn watch_key(&self, root: RegRoot, sub_key: &str, below: bool, filter: u32) {
        // Key handles stay open for the monitor lifetime (C# parity).
        let Some(handle) = open_subkey(root, sub_key, RegView::Default) else { return };
        let raw = handle.0;
        std::mem::forget(handle);
        let Some(event) = (unsafe { CreateEventW(None, false, false, PCWSTR::null()).ok() }) else { return };
        let poke_state = self.poke_state.clone();
        let stopped = self.stopped.clone();
        let raw_key = raw.0 as usize; // HKEY is a pointer; carry it as usize across threads
        let event_addr = event.0 as usize;
        let arm = move |raw_key: usize, event_addr: usize| unsafe {
            RegNotifyChangeKeyValue(windows::Win32::System::Registry::HKEY(raw_key as *mut _), below,
                REG_NOTIFY_FILTER(filter),
                Some(windows::Win32::Foundation::HANDLE(event_addr as *mut _)), true)
        };
        unsafe { arm(raw_key, event_addr) };
        if let Ok(thread) = std::thread::Builder::new().name("registry-watch".into()).spawn(move || {
            let event = windows::Win32::Foundation::HANDLE(event_addr as *mut _);
            let key = windows::Win32::System::Registry::HKEY(raw_key as *mut _);
            loop {
                if stopped.load(Ordering::SeqCst) { break }
                let result = unsafe { WaitForSingleObject(event, 2000) };
                if result == WAIT_OBJECT_0 {
                    poke_state.mark();
                    unsafe { arm(raw_key, event_addr) };
                }
            }
            unsafe {
                let _ = CloseHandle(event);
                let _ = windows::Win32::System::Registry::RegCloseKey(key);
            }
        }) {
            self.threads.lock().unwrap().push(thread);
        }
    }

    fn watch_folder(&self, path: &str, recursive: bool) {
        if path.trim().is_empty() || !std::path::Path::new(path).is_dir() {
            return;
        }
        let poke_state = self.poke_state.clone();
        let stopped = self.stopped.clone();
        let path_owned = path.to_string();
        if let Ok(handle) = std::thread::Builder::new().name("folder-watch".into()).spawn(move || {
            watch_directory(&path_owned, recursive, &stopped, &poke_state);
        }) {
            self.threads.lock().unwrap().push(handle);
        }
    }

    /// Any watched surface changed (C# `Poke`).
    pub fn poke(&self) {
        self.poke_state.mark();
    }
}

impl Drop for StartupChangeMonitor {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        for thread in self.threads.lock().unwrap().drain(..) {
            let _ = thread.join();
        }
    }
}

const RUN_KEY_FAMILY: [&str; 6] = [
    r"Software\Microsoft\Windows\CurrentVersion\Run",
    r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
    r"Software\Microsoft\Windows\CurrentVersion\RunServices",
    r"Software\Microsoft\Windows\CurrentVersion\RunServicesOnce",
    r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
    r"Software\Microsoft\Windows\CurrentVersion\RunOnceEx",
];

const STARTUP_APPROVED_KINDS: [&str; 5] = ["Run", "Run32", "StartupFolder", "StartupFolder32", "StartupTasks"];

type PokePair = Arc<PokeState>;

/// `ReadDirectoryChangesW` loop for one watched folder (64 KiB buffer, C# parity).
fn watch_directory(path: &str, recursive: bool, stopped: &AtomicBool, poke_state: &PokePair) {
    use windows::Win32::Storage::FileSystem::{
        ReadDirectoryChangesW, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_DIR_NAME,
        FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_LIST_DIRECTORY,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_SHARE_DELETE, OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    };
    use windows::Win32::System::IO::OVERLAPPED;
    let wide_path = msm_core::paths::to_wide(path);
    let directory = unsafe {
        windows::Win32::Storage::FileSystem::CreateFileW(
            PCWSTR(wide_path.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    };
    let Ok(directory) = directory else { return };
    let Some(event) = (unsafe { CreateEventW(None, false, false, PCWSTR::null()).ok() }) else {
        unsafe { let _ = CloseHandle(directory); }
        return;
    };
    let mut buffer = vec![0u8; 64 * 1024];
    let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
    overlapped.hEvent = event;
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
    loop {
        if stopped.load(Ordering::SeqCst) { break }
        let pending = unsafe {
            ReadDirectoryChangesW(directory, buffer.as_mut_ptr() as *mut core::ffi::c_void,
                buffer.len() as u32, recursive, filter, None,
                Some(&mut overlapped), None)
        };
        if pending.is_err() {
            break;
        }
        loop {
            if stopped.load(Ordering::SeqCst) {
                unsafe { let _ = CloseHandle(directory); let _ = CloseHandle(event); }
                return;
            }
            let result = unsafe { WaitForSingleObject(event, 2000) };
            if result == WAIT_OBJECT_0 {
                poke_state.mark();
                break;
            }
        }
    }
    unsafe { let _ = CloseHandle(directory); let _ = CloseHandle(event); }
}

#[cfg(test)]
mod coalesce_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    fn counting_monitor() -> (StartupChangeMonitor, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let monitor = StartupChangeMonitor::new(move || { seen.fetch_add(1, Ordering::SeqCst); });
        monitor.spawn_coalesce_timer(None, || false);
        (monitor, count)
    }

    fn wait_for(count: &AtomicUsize, target: usize, timeout: Duration) -> bool {
        let began = Instant::now();
        while began.elapsed() < timeout {
            if count.load(Ordering::SeqCst) >= target { return true }
            std::thread::sleep(Duration::from_millis(50));
        }
        count.load(Ordering::SeqCst) >= target
    }

    #[test]
    fn backstop_fires_without_any_poke() {
        let (_monitor, count) = counting_monitor();
        assert!(wait_for(&count, 1, Duration::from_secs(19)), "15s backstop did not fire");
    }

    #[test]
    fn burst_of_pokes_yields_one_callback() {
        let (monitor, count) = counting_monitor();
        for _ in 0..50 { monitor.poke(); }
        assert!(wait_for(&count, 1, Duration::from_secs(4)));
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn poke_after_fire_yields_exactly_one_followup() {
        let (monitor, count) = counting_monitor();
        monitor.poke();
        assert!(wait_for(&count, 1, Duration::from_secs(4)));
        for _ in 0..10 { monitor.poke(); }
        // Latched until the 5s throttle elapses; must not fire early.
        std::thread::sleep(Duration::from_millis(2500));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(wait_for(&count, 2, Duration::from_secs(8)));
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn recursive_directory_write_pokes_monitor() {
        let root = std::env::temp_dir().join(format!("msm-watch-test-{}", std::process::id()));
        let nested = root.join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        let (monitor, count) = counting_monitor();
        monitor.watch_folder(root.to_str().unwrap(), true);
        std::thread::sleep(Duration::from_millis(500));
        std::fs::write(nested.join("task.txt"), b"x").unwrap();
        let fired = wait_for(&count, 1, Duration::from_secs(6));
        drop(monitor);
        let _ = std::fs::remove_dir_all(&root);
        assert!(fired, "recursive write did not poke monitor");
    }

    #[test]
    fn a_hidden_window_scans_rarely() {
        assert_eq!(pace(false), (MINIMUM_FIRE_MILLISECONDS, BACKSTOP_MILLISECONDS));
        let (minimum, backstop) = pace(true);
        assert!(minimum >= 10_000 && backstop >= 60_000 * 10);
    }

    #[test]
    fn the_guard_runs_at_once_and_noise_causes_no_scan_while_hidden() {
        use std::sync::atomic::AtomicU64;
        let (scans, guards, print) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicU64::new(1)));
        let (s, g, p) = (scans.clone(), guards.clone(), print.clone());
        let monitor = StartupChangeMonitor::new(move || { s.fetch_add(1, Ordering::SeqCst); }).with_guard(move || { g.fetch_add(1, Ordering::SeqCst); });
        monitor.spawn_coalesce_timer(Some(Arc::new(move || p.load(Ordering::SeqCst))), || true);
        std::thread::sleep(Duration::from_millis(1200));
        monitor.poke();
        let guarded = wait_for(&guards, 1, Duration::from_millis(900));
        std::thread::sleep(Duration::from_millis(1500));
        let noise = scans.load(Ordering::SeqCst);
        print.store(2, Ordering::SeqCst);
        monitor.poke();
        let scanned = wait_for(&scans, 1, Duration::from_secs(4));
        assert!(guarded && noise == 0 && scanned, "guarded={} noise={} scanned={}", guarded, noise, scanned);
    }

    #[test]
    fn startup_approved_kinds_cover_run_and_startup_folder() {
        assert!(STARTUP_APPROVED_KINDS.contains(&"Run"));
        assert!(STARTUP_APPROVED_KINDS.contains(&"StartupFolder"));
    }
}
