//! Dev harness (box 28): memory growth of the per-scan state calls (first_seen::observe, known::detect_new_with).
use std::ffi::c_void;
#[repr(C)]
struct Counters { cb: u32, pf: u32, a: usize, ws: usize, b: usize, c: usize, d: usize, e: usize, f: usize, g: usize, private: usize }
extern "system" { fn GetCurrentProcess() -> *mut c_void; fn K32GetProcessMemoryInfo(p: *mut c_void, c: *mut Counters, cb: u32) -> i32; }
fn private_mb() -> f64 { unsafe { let mut c: Counters = std::mem::zeroed(); c.cb = std::mem::size_of::<Counters>() as u32; K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb); c.private as f64 / 1048576.0 } }
fn main() {
    let items = msm_core::scan::scan_all();
    for _ in 0..3 { msm_state::first_seen::observe(&items); let _ = msm_state::known::detect_new_with(&items); }
    let b = private_mb();
    for _ in 0..60 { msm_state::first_seen::observe(&items); }
    let m = private_mb();
    for _ in 0..60 { let _ = msm_state::known::detect_new_with(&items); }
    let a = private_mb();
    println!("STATE observe x60 +{:.2} MB ({:.3}/call); detect_new_with x60 +{:.2} MB ({:.3}/call)", m - b, (m - b) / 60.0, a - m, (a - m) / 60.0);
}
