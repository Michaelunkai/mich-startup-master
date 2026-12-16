//! Dev harness (box 28): run full scans in a loop and print private bytes, to find a per-scan leak.
//! usage: leakloop [iterations] [warmup]
use std::ffi::c_void;

#[repr(C)]
struct Counters {
    cb: u32, page_faults: u32, peak_ws: usize, ws: usize, qpp: usize, qp: usize, qpnp: usize, qnp: usize,
    pagefile: usize, peak_pagefile: usize, private: usize,
}
extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn K32GetProcessMemoryInfo(p: *mut c_void, c: *mut Counters, cb: u32) -> i32;
}
fn private_mb() -> f64 {
    unsafe {
        let mut c: Counters = std::mem::zeroed();
        c.cb = std::mem::size_of::<Counters>() as u32;
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
        c.private as f64 / 1048576.0
    }
}
fn stages() {
    use msm_core::model::StartupItem;
    let list: Vec<(&str, Box<dyn Fn(&mut Vec<StartupItem>)>)> = vec![
        ("common-registry", Box::new(|i| msm_core::scan_registry::add_common_registry_startup(i))),
        ("registry-ext", Box::new(|i| msm_core::scan_registry::add_registry_startup_extensions(i))),
        ("user-registry", Box::new(|i| msm_core::scan_registry::add_loaded_user_registry_startup(i))),
        ("folders", Box::new(|i| msm_core::scan_folders::add_all_startup_folders(i))),
        ("wmi-startup", Box::new(|i| msm_core::wmi_scan::add_wmi_startup_commands(i))),
        ("task-com", Box::new(|i| msm_core::tasks_com::enumerate_scheduled_tasks_com(i))),
        ("group-policy", Box::new(|i| msm_core::scan_registry::add_group_policy_scripts(i))),
        ("services", Box::new(|i| msm_core::services::add_configured_service_entries(i, false))),
        ("drivers", Box::new(|i| msm_core::services::add_configured_service_entries(i, true))),
        ("boot", Box::new(|i| msm_core::scan_registry::add_system_boot_entries(i))),
        ("extended", Box::new(|i| msm_core::scan_extensions::add_extended_autorun_sources(i))),
        ("wmi-consumers", Box::new(|i| msm_core::wmi_scan::add_executable_wmi_consumers(i))),
        ("packaged", Box::new(|i| msm_core::packaged::collect_packaged_startup_tasks(i, false))),
        ("hydrate", Box::new(|i| msm_core::humans::hydrate_human_names(i))),
        ("runtime", Box::new(|i| msm_core::runtime::apply_runtime_evidence(i))),
    ];
    let mut seed: Vec<StartupItem> = Vec::new();
    msm_core::scan_registry::add_common_registry_startup(&mut seed);
    msm_core::scan_folders::add_all_startup_folders(&mut seed);
    let only = std::env::var("STAGE_ONLY").ok();
    for (name, f) in list.iter() {
        if let Some(o) = &only { if o != name { continue; } }
        for _ in 0..3 { let mut v = seed.clone(); f(&mut v); }
        let before = private_mb();
        for _ in 0..20 { let mut v = seed.clone(); f(&mut v); }
        let after = private_mb();
        println!("STAGE {:<16} +{:.2} MB over 20 runs = {:.3} MB/run", name, after - before, (after - before) / 20.0);
        if let Ok(extra) = std::env::var("STAGE_CHUNKS") {
            let chunks: usize = extra.parse().unwrap_or(0);
            let start = private_mb();
            for c in 1..=chunks {
                for _ in 0..20 { let mut v = seed.clone(); f(&mut v); }
                println!("CHUNK {:>3} (+{} runs) private={:.1}MB (+{:.1} since start)", c, c * 20, private_mb(), private_mb() - start);
            }
        }
    }
}
fn main() {
    if let Some(exe) = std::env::var_os("MSM_WALK_EXE") { msm_core::tasks_com::set_task_walk_helper(exe.into()); }
    if std::env::args().nth(1).as_deref() == Some("parity") {
        let mut a = Vec::new();
        msm_core::tasks_com::enumerate_scheduled_tasks_com(&mut a);
        let mut b = Vec::new();
        msm_core::tasks_com::enumerate_scheduled_tasks_com_in_process_pub(&mut b);
        let (ja, jb) = (serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap());
        println!("PARITY via-helper={} in-process={} identical={}", a.len(), b.len(), ja == jb);
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|a| a == "stages").unwrap_or(false) { stages(); return; }
    let iterations: usize = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(20);
    let warmup: usize = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(3);
    let mut base = 0.0;
    for i in 0..iterations {
        let t = std::time::Instant::now();
        let n = msm_core::scan::scan_all().len();
        let p = private_mb();
        if i + 1 == warmup { base = p; }
        println!("scan {:>3} rows={} {:>5.1}s private={:.1}MB", i + 1, n, t.elapsed().as_secs_f64(), p);
    }
    let last = private_mb();
    println!("DRIFT after warmup {} scans: {:.1} MB over {} scans = {:.2} MB/scan", warmup, last - base, iterations - warmup, (last - base) / (iterations - warmup).max(1) as f64);
}
