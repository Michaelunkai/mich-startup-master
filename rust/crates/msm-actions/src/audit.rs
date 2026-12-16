//! One-line-per-operation audit log for enable/disable with per-stage results.
//! Path: `MSM_ACTION_AUDIT_LOG` (absolute) when set, else `<state root>\action-audit.log`
//! (state root itself is redirectable with `MSM_STATE_ROOT`), so tests never touch live logs.

use msm_core::model::StartupItem;
use std::io::Write;
use std::path::PathBuf;

pub fn audit_log_path() -> PathBuf {
    if let Ok(over) = std::env::var("MSM_ACTION_AUDIT_LOG") {
        let p = PathBuf::from(over.trim().trim_matches('"'));
        if p.is_absolute() { return p; }
    }
    PathBuf::from(msm_core::paths::state_root()).join("action-audit.log")
}

fn clean(s: &str) -> String {
    s.chars().map(|c| if c == '\t' || c == '\r' || c == '\n' { ' ' } else { c }).collect()
}

/// Append `ts<TAB>op<TAB>id<TAB>route<TAB>stages` as exactly one line. Best effort: never fails the action.
pub fn record(operation: &str, item: &StartupItem, stages: &str) {
    let path = audit_log_path();
    if let Some(dir) = path.parent() { let _ = std::fs::create_dir_all(dir); }
    let route = if item.location.is_empty() { &item.id } else { &item.location };
    let line = format!("{}\t{}\t{}\t{}\t{}\n", msm_core::util::tick_ms(), clean(operation), clean(&item.id), clean(route), clean(stages));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

pub fn stage_text(mutate: &Result<(), String>, rollback_errors: Option<&[String]>) -> String {
    let m = match mutate { Ok(()) => "mutate=ok".to_string(), Err(e) => format!("mutate=err({})", e) };
    match rollback_errors {
        None => m,
        Some(r) if r.is_empty() => format!("{};rollback=ok", m),
        Some(r) => format!("{};rollback=incomplete({})", m, r.join(" | ")),
    }
}
