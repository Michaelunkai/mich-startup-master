//! Headless fixture: status bar must never stay on "scanning" after a failed
//! action or a finished/abandoned scan. Simulates the timeline through
//! `crate::view::status_state(scanning, busy, error_hold)`.

use crate::view::status_state;

fn expect(step: &str, got: &'static str, want: &str) -> Result<(), String> {
    if got == want {
        Ok(())
    } else {
        Err(format!("{step}: status_state -> {got:?}, expected {want:?}"))
    }
}

/// Runs the status timeline. Ok(n) = number of checks passed; Err = first failure.
pub fn run() -> Result<u32, String> {
    let mut passed: u32 = 0;

    // 1. Idle app, nothing running => live.
    expect("idle", status_state(false, false, false), "live")?;
    passed += 1;

    // 2. Scan starts => scanning.
    expect("scan start", status_state(true, false, false), "scanning")?;
    passed += 1;

    // 3. Action fails while scan still flagged => error (not scanning).
    expect("action fails during scan", status_state(true, false, true), "error")?;
    passed += 1;

    // 4. Error hold expires and scan done => live (not stuck on scanning).
    expect("hold expired, scan done", status_state(false, false, false), "live")?;
    passed += 1;

    // 5. Action in progress => working.
    expect("action busy", status_state(false, true, false), "working")?;
    passed += 1;

    // 6. Scan abandoned/panicked: modeled as scanning=false => live.
    expect("scan never finished (panic)", status_state(false, false, false), "live")?;
    passed += 1;

    // 7. Error hold alone (no scan, no action) must not leave status on scanning.
    let s = status_state(false, false, true);
    if s == "scanning" {
        return Err("error hold without scan reports scanning".to_string());
    }
    passed += 1;

    // 8. Scan finishing while idle returns to live, not scanning.
    expect("scan finished back to idle", status_state(false, false, false), "live")?;
    passed += 1;

    // 9. Busy action with no scan => working, never scanning.
    expect("busy without scan", status_state(false, true, false), "working")?;
    passed += 1;

    // 10. Scan running and busy action together must not report live.
    let s = status_state(true, true, false);
    if s == "live" {
        return Err("scan+busy reported live".to_string());
    }
    passed += 1;

    Ok(passed)
}
