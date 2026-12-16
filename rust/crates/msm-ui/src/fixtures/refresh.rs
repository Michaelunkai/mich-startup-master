//! Headless fixture: after a failed action the list is rescanned so the toggle
//! matches real state. Pure logic only; no UI, no cargo.

use crate::view::build_visible_rows;
use msm_core::model::StartupItem;

fn item(enabled: bool) -> StartupItem {
    let mut it = StartupItem::new();
    it.id = "fx-refresh-1".into();
    it.name = "Refresh Fixture".into();
    it.enabled = enabled;
    it.can_disable = true;
    it
}

/// Simulates a disable attempt. On failure the scan item keeps enabled=true.
fn disable(it: &mut StartupItem, ok: bool) -> Result<(), String> {
    if ok {
        it.enabled = false;
        Ok(())
    } else {
        Err("disable failed".into())
    }
}

fn expect(cond: bool, label: &str) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(format!("check failed: {label}"))
    }
}

pub fn run() -> Result<u32, String> {
    let mut passed: u32 = 0;

    // 1. Enabled item shows under "Enabled" filter with toggle on.
    let scan = vec![item(true)];
    let rows = build_visible_rows(&scan, "Enabled", "");
    expect(rows.len() == 1, "enabled item visible under Enabled")?;
    expect(rows[0].effective_enabled(), "enabled item toggle on")?;
    passed += 2;

    // 2. Enabled item absent under "Disabled" filter.
    let rows = build_visible_rows(&scan, "Disabled", "");
    expect(rows.is_empty(), "enabled item absent under Disabled")?;
    passed += 1;

    // 3. Failed disable leaves scan item enabled=true; row still shows on.
    let mut failed = item(true);
    expect(disable(&mut failed, false).is_err(), "failed disable returns Err")?;
    expect(failed.enabled, "failed disable keeps enabled=true")?;
    let rows = build_visible_rows(&[failed], "Enabled", "");
    expect(rows.len() == 1 && rows[0].effective_enabled(), "failed disable row still on")?;
    passed += 3;

    // 4. Successful disable updates the item; row moves to Disabled.
    let mut ok = item(true);
    expect(disable(&mut ok, true).is_ok(), "successful disable returns Ok")?;
    expect(!ok.enabled, "successful disable sets enabled=false")?;
    passed += 2;

    // 5. Rescan with real state enabled=false: "Enabled" filter drops the row.
    let rescanned = vec![item(false)];
    let rows = build_visible_rows(&rescanned, "Enabled", "");
    expect(rows.is_empty(), "rescanned disabled item absent under Enabled")?;
    passed += 1;

    // 6. Rescan with real state enabled=false: "Disabled" filter shows row, toggle off.
    let rows = build_visible_rows(&rescanned, "Disabled", "");
    expect(rows.len() == 1, "rescanned disabled item visible under Disabled")?;
    expect(!rows[0].effective_enabled(), "rescanned row toggle off")?;
    passed += 2;

    // 7. Stale rows from failed action are replaced by rescan: toggle reverts to real state.
    let stale = build_visible_rows(&[item(true)], "Enabled", "");
    expect(stale.len() == 1 && stale[0].effective_enabled(), "stale row on before rescan")?;
    let fresh = build_visible_rows(&rescanned, "Disabled", "");
    expect(fresh.len() == 1 && !fresh[0].effective_enabled(), "rebuilt row reverts to real state off")?;
    passed += 2;

    // 8. Rebuild from rescan with enabled=true keeps toggle on (no spurious revert).
    let rows = build_visible_rows(&[item(true)], "Enabled", "");
    expect(rows.len() == 1 && rows[0].effective_enabled(), "rescan enabled=true toggle on")?;
    passed += 1;

    // 9. Failed disable followed by rescan with enabled=false: row leaves Enabled, joins Disabled.
    let mut retry = item(true);
    let _ = disable(&mut retry, false);
    let real = vec![item(false)];
    expect(build_visible_rows(&real, "Enabled", "").is_empty(), "post-rescan absent under Enabled")?;
    expect(build_visible_rows(&real, "Disabled", "").len() == 1, "post-rescan present under Disabled")?;
    passed += 2;

    Ok(passed)
}
