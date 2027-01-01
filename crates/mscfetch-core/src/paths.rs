use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const MAX_FILENAME_LENGTH: usize = 180;
const WINDOWS_SAFE_PATH_BUDGET: usize = 240;

fn windows_reserved_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\..*)?$").unwrap())
}

fn temp_part_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:^|\.)(?:part|ytdl|aria2)(?:-Frag\d+)?$").unwrap())
}

fn temp_mid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^temp\.[^.]+$|\.temp\.[^.]+$").unwrap())
}

fn temp_frag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^f\d+\.[^.]+$").unwrap())
}

pub fn get_download_dir(custom_dir: Option<&Path>) -> Result<PathBuf, std::io::Error> {
    let target = match custom_dir {
        Some(dir) => {
            if dir.is_absolute() {
                dir.to_path_buf()
            } else {
                std::env::current_dir()?.join(dir)
            }
        }
        None => dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Downloads")
            .join("MusicDownloads"),
    };
    if !target.exists() {
        fs::create_dir_all(&target)?;
    }
    Ok(target)
}

pub fn compute_max_base_length(download_dir: &Path, ext: &str, reserved_suffix: usize) -> usize {
    if !cfg!(windows) {
        return MAX_FILENAME_LENGTH;
    }
    let dir_len = download_dir.to_string_lossy().chars().count() + 1;
    let ext_len = ext.chars().count() + 1;
    let used = dir_len + ext_len + reserved_suffix;
    if used >= WINDOWS_SAFE_PATH_BUDGET {
        24
    } else {
        (WINDOWS_SAFE_PATH_BUDGET - used).clamp(24, MAX_FILENAME_LENGTH)
    }
}

pub fn is_yt_dlp_temp_artifact(filename: &str, base_name: &str) -> bool {
    if filename.is_empty() || base_name.is_empty() {
        return false;
    }
    let prefix = format!("{base_name}.");
    let Some(suffix) = filename.strip_prefix(&prefix) else {
        return false;
    };
    temp_part_regex().is_match(suffix)
        || temp_mid_regex().is_match(suffix)
        || temp_frag_regex().is_match(suffix)
}

pub fn sanitize_filename(title: &str, max_length: usize) -> String {
    if title.is_empty() {
        return "untitled_track".to_string();
    }

    let cleaned: String = title
        .chars()
        .filter(|&c| {
            let code = c as u32;
            if code <= 0x1f || code == 0x7f {
                return false;
            }
            !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();

    // Collapse whitespace
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut stripped = collapsed
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' '])
        .to_string();

    if stripped.is_empty() {
        return "untitled_track".to_string();
    }

    if windows_reserved_regex().is_match(&stripped) {
        stripped = format!("_{stripped}");
    }

    let effective_max = max_length.max(1);
    if stripped.chars().count() > effective_max {
        stripped = stripped
            .chars()
            .take(effective_max)
            .collect::<String>()
            .trim_end_matches(['.', ' '])
            .to_string();
    }

    if stripped.is_empty() {
        "untitled_track".to_string()
    } else {
        stripped
    }
}

pub fn resolve_unique_filenames<S: AsRef<str>>(titles: &[S], max_length: usize) -> Vec<String> {
    let mut used: HashSet<String> = HashSet::new();
    let effective_max = max_length.max(12);

    titles
        .iter()
        .map(|title| {
            let base = sanitize_filename(title.as_ref(), effective_max);
            let lower = base.to_lowercase();
            if !used.contains(&lower) {
                used.insert(lower);
                return base;
            }

            let mut suffix_num: usize = 2;
            loop {
                let suffix = format!(" ({suffix_num})");
                let budget = effective_max.saturating_sub(suffix.chars().count()).max(1);
                let truncated_base = base
                    .chars()
                    .take(budget)
                    .collect::<String>()
                    .trim_end_matches(['.', ' '])
                    .to_string();
                let stem = if truncated_base.is_empty() {
                    "untitled_track".to_string()
                } else {
                    truncated_base
                };
                let candidate = format!("{stem}{suffix}");
                let cand_lower = candidate.to_lowercase();
                if !used.contains(&cand_lower) {
                    used.insert(cand_lower);
                    return candidate;
                }
                suffix_num += 1;
            }
        })
        .collect()
}
