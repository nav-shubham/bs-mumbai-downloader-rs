use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::normalize_paper_id;

pub fn paper_display_name(paper_id: &str) -> Option<&'static str> {
    match paper_id {
        "bs" => Some("Business Standard"),
        "ie" => Some("Indian Express"),
        "mint" => Some("Live Mint"),
        "hindu" => Some("The Hindu"),
        "et" => Some("Economic Times"),
        "fe" => Some("Financial Express"),
        _ => None,
    }
}

/// Generate the full path for a downloaded edition based on date and pattern.
pub fn get_target_filepath(
    target_folder: &Path,
    filename_pattern: &str,
    date_str: &str,
) -> PathBuf {
    let filename = filename_pattern.replace("{date}", date_str);
    target_folder.join(filename)
}

/// Check if the target file has already been downloaded and is non-empty.
pub fn is_already_downloaded(target_path: &Path) -> bool {
    fs::metadata(target_path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

/// Identify which newspaper a file belongs to based on its name.
pub fn identify_paper(filename: &str) -> &'static str {
    let fn_lower = filename.to_lowercase();
    if fn_lower.starts_with("bs_")
        || fn_lower.contains("business_standard")
        || fn_lower.contains("business standard")
    {
        return "Business Standard";
    }
    if fn_lower.starts_with("ie_")
        || fn_lower.contains("indian_express")
        || fn_lower.contains("indian express")
    {
        return "Indian Express";
    }
    if fn_lower.starts_with("mint_")
        || fn_lower.contains("livemint")
        || fn_lower.contains("live_mint")
        || fn_lower.contains("live mint")
    {
        return "Live Mint";
    }
    if fn_lower.starts_with("th_")
        || fn_lower.starts_with("hindu_")
        || fn_lower.contains("the_hindu")
        || fn_lower.contains("the hindu")
    {
        return "The Hindu";
    }
    if fn_lower.starts_with("et_")
        || fn_lower.contains("economic_times")
        || fn_lower.contains("economic times")
    {
        return "Economic Times";
    }
    if fn_lower.starts_with("fe_")
        || fn_lower.contains("financial_express")
        || fn_lower.contains("financial express")
    {
        return "Financial Express";
    }
    "Other"
}

/// List downloaded PDF files in `target_folder`, optionally filtered by `paper_id`.
/// Sorted by modification time, newest first.
pub fn list_downloaded_files(target_folder: &Path, paper_id: Option<&str>) -> Vec<PathBuf> {
    if !target_folder.exists() {
        return Vec::new();
    }

    let filter_name = paper_id.and_then(|pid| {
        let canonical = normalize_paper_id(pid);
        paper_display_name(&canonical)
    });

    let Ok(entries) = fs::read_dir(target_folder) else {
        return Vec::new();
    };

    let mut files: Vec<(PathBuf, SystemTime)> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        })
        .filter(|p| match filter_name {
            Some(display) => p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| identify_paper(n) == display),
            None => true,
        })
        .map(|p| {
            let mtime = fs::metadata(&p)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (p, mtime)
        })
        .collect();

    files.sort_by_key(|a| std::cmp::Reverse(a.1));
    files.into_iter().map(|(p, _)| p).collect()
}

/// Open a file in the system default application (e.g. default PDF viewer).
pub fn open_file_in_viewer(file_path: &Path) -> bool {
    if !file_path.exists() {
        log::error!("Cannot open non-existent file: {}", file_path.display());
        return false;
    }

    let resolved = fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    match open::that_detached(&resolved) {
        Ok(()) => true,
        Err(e) => {
            log::error!("Failed to open file '{}': {e}", file_path.display());
            false
        }
    }
}
