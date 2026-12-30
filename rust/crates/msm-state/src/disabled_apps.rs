//! Apps the user switched off as a whole. An entry such an app adds later goes off as well.
//! Row: `B64(app key) \t when (Unix milliseconds) \t B64(name)`.

use crate::store;
use msm_core::util::{b64, unb64};
use std::path::PathBuf;

pub fn path() -> PathBuf { PathBuf::from(crate::app_data()).join("disabled-apps.tsv") }

/// App key and the moment it was switched off.
pub fn load() -> Vec<(String, u128)> {
    store::read_all_lines(&path()).iter().filter_map(|line| {
        let mut parts = line.split('\t');
        Some((unb64(parts.next()?), parts.next()?.trim().parse().ok()?))
    }).filter(|(key, _)| !key.is_empty()).collect()
}

/// The name without the suffix that tells two apps of one name apart.
fn label(name: &str) -> String { name.split("  \u{00B7}  ").next().unwrap_or("").trim().to_lowercase() }

fn label_of(line: &str) -> String { label(&unb64(line.split('\t').nth(2).unwrap_or(""))) }

pub fn add(keys: &[String], name: &str) {
    if keys.is_empty() { return; }
    let _ = std::fs::create_dir_all(crate::app_data());
    store::update_lines(&path(), |mut lines| {
        lines.retain(|line| !keys.contains(&unb64(line.split('\t').next().unwrap_or(""))));
        lines.extend(keys.iter().map(|key| format!("{}\t{}\t{}", b64(key), msm_core::util::tick_ms(), b64(name))));
        lines
    });
}

/// Forget every app that one of these keys belongs to: all it was known by goes, not only the keys it still has.
pub fn remove(keys: &[String]) {
    let labels: Vec<String> = store::read_all_lines(&path()).iter()
        .filter(|line| keys.contains(&unb64(line.split('\t').next().unwrap_or("")))).map(|line| label_of(line)).collect();
    labels.iter().for_each(|name| remove_named(name));
}

/// Forget an app by the name it was switched off under.
pub fn remove_named(name: &str) {
    let wanted = label(name);
    if store::read_all_lines(&path()).iter().any(|line| label_of(line) == wanted) {
        store::update_lines(&path(), |lines| lines.into_iter().filter(|line| label_of(line) != wanted).collect());
    }
}
