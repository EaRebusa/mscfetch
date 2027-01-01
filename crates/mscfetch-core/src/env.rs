use crate::model::AuthOptions;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const UPDATE_INTERVAL_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Serialize, Deserialize)]
struct UpdateStamp {
    #[serde(rename = "lastCheck")]
    last_check: u64,
}

pub fn resolve_auth_options(
    cookies: Option<&str>,
    cookies_from_browser: Option<&str>,
    env_vars: &HashMap<String, String>,
) -> Result<AuthOptions, String> {
    if cookies.is_some() && cookies_from_browser.is_some() {
        return Err("Cannot combine --cookies and --cookies-from-browser.".to_string());
    }

    if let Some(raw) = cookies {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Empty path provided for --cookies.".to_string());
        }
        let resolved = resolve_abs_path(trimmed);
        if !resolved.exists() {
            return Err(format!("Cookies file not found: {}", resolved.display()));
        }
        return Ok(AuthOptions {
            cookies: Some(resolved),
            cookies_from_browser: None,
        });
    }

    if let Some(raw) = cookies_from_browser {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Empty browser name provided for --cookies-from-browser.".to_string());
        }
        return Ok(AuthOptions {
            cookies: None,
            cookies_from_browser: Some(trimmed.to_string()),
        });
    }

    if let Some(env_cookies) = env_vars.get("MSCFETCH_COOKIES") {
        let trimmed = env_cookies.trim();
        if !trimmed.is_empty() {
            let resolved = resolve_abs_path(trimmed);
            if !resolved.exists() {
                return Err(format!("Cookies file not found: {}", resolved.display()));
            }
            return Ok(AuthOptions {
                cookies: Some(resolved),
                cookies_from_browser: None,
            });
        }
    }

    if let Some(env_browser) = env_vars.get("MSCFETCH_COOKIES_FROM_BROWSER") {
        let trimmed = env_browser.trim();
        if !trimmed.is_empty() {
            return Ok(AuthOptions {
                cookies: None,
                cookies_from_browser: Some(trimmed.to_string()),
            });
        }
    }

    Ok(AuthOptions::default())
}

pub fn resolve_auth_options_from_process_env(
    cookies: Option<&str>,
    cookies_from_browser: Option<&str>,
) -> Result<AuthOptions, String> {
    let env_map: HashMap<String, String> = std::env::vars().collect();
    resolve_auth_options(cookies, cookies_from_browser, &env_map)
}

fn resolve_abs_path(p: &str) -> PathBuf {
    let pb = PathBuf::from(p);
    if pb.is_absolute() {
        pb
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(pb)
    }
}

pub fn managed_yt_dlp_path() -> PathBuf {
    let cache_base = dirs::cache_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let bin_name = if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };
    cache_base.join("mscfetch").join("bin").join(bin_name)
}

pub fn update_stamp_path() -> PathBuf {
    std::env::temp_dir().join("mscfetch-ytdlp-update.json")
}

/// Checks if a binary is reachable on system PATH.
pub fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let candidates: Vec<String> = if cfg!(windows) {
        if binary.to_ascii_lowercase().ends_with(".exe") {
            vec![binary.to_string()]
        } else {
            vec![
                format!("{binary}.exe"),
                format!("{binary}.cmd"),
                binary.to_string(),
            ]
        }
    } else {
        vec![binary.to_string()]
    };

    for dir in std::env::split_paths(&path_var) {
        for cand in &candidates {
            let full = dir.join(cand);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

/// Tier 1 & 2 synchronous resolution: system PATH -> managed cache (`~/.cache/mscfetch/bin/yt-dlp`).
pub fn resolve_yt_dlp_binary() -> Option<PathBuf> {
    if let Some(in_path) = find_in_path("yt-dlp") {
        return Some(in_path);
    }
    let managed = managed_yt_dlp_path();
    if managed.is_file() {
        return Some(managed);
    }
    None
}

fn yt_dlp_release_asset_name() -> &'static str {
    if cfg!(windows) {
        "yt-dlp.exe"
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else if cfg!(target_arch = "aarch64") {
        "yt-dlp_linux_aarch64"
    } else {
        "yt-dlp_linux"
    }
}

/// Tier 1 -> Tier 2 -> Tier 3 (auto-download + SHA-256 verification).
pub async fn ensure_yt_dlp_binary() -> Result<PathBuf, String> {
    if let Some(existing) = resolve_yt_dlp_binary() {
        return Ok(existing);
    }

    let asset = yt_dlp_release_asset_name();
    let base_url = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
    let bin_url = format!("{base_url}/{asset}");
    let sums_url = format!("{base_url}/SHA2-256SUMS");

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent("mscfetch/2")
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {e}"))?;

    let sums_text = client
        .get(&sums_url)
        .send()
        .await
        .map_err(|e| format!("Failed to fetch yt-dlp SHA2-256SUMS: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Failed to fetch yt-dlp SHA2-256SUMS: {e}"))?
        .text()
        .await
        .map_err(|e| format!("Failed to read yt-dlp SHA2-256SUMS: {e}"))?;

    let expected_hash = parse_sha256_for_asset(&sums_text, asset)
        .ok_or_else(|| format!("SHA-256 checksum for {asset} not found in SHA2-256SUMS"))?;

    let bytes = client
        .get(&bin_url)
        .send()
        .await
        .map_err(|e| format!("Failed to download yt-dlp ({asset}): {e}"))?
        .error_for_status()
        .map_err(|e| format!("Failed to download yt-dlp ({asset}): {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("Failed to read yt-dlp download stream: {e}"))?;

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual_hash = hex::encode(hasher.finalize());

    if !actual_hash.eq_ignore_ascii_case(&expected_hash) {
        return Err(format!(
            "SHA-256 mismatch for {asset}: expected {expected_hash}, got {actual_hash}"
        ));
    }

    let dest = managed_yt_dlp_path();
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create cache dir {}: {e}", parent.display()))?;
    }
    let tmp_dest = dest.with_extension("download");
    fs::write(&tmp_dest, &bytes)
        .map_err(|e| format!("Failed to write {}: {e}", tmp_dest.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_dest, fs::Permissions::from_mode(0o755));
    }

    fs::rename(&tmp_dest, &dest).map_err(|e| {
        let _ = fs::remove_file(&tmp_dest);
        format!("Failed to finalize {}: {e}", dest.display())
    })?;

    Ok(dest)
}

pub fn parse_sha256_for_asset(sums_text: &str, asset: &str) -> Option<String> {
    for line in sums_text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let clean_name = name.trim_start_matches('*');
        if clean_name == asset && hash.len() == 64 {
            return Some(hash.to_lowercase());
        }
    }
    None
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn should_check_yt_dlp_update(now_secs: u64, stamp_path: &Path) -> bool {
    let Ok(content) = fs::read_to_string(stamp_path) else {
        return true;
    };
    let Ok(stamp) = serde_json::from_str::<UpdateStamp>(&content) else {
        return true;
    };
    now_secs.saturating_sub(stamp.last_check) >= UPDATE_INTERVAL_SECS
}

fn write_update_stamp(stamp_path: &Path) {
    let stamp = UpdateStamp {
        last_check: now_epoch_secs(),
    };
    if let Ok(json) = serde_json::to_string(&stamp) {
        let _ = fs::write(stamp_path, json);
    }
}

pub struct UpdateOutcome {
    pub checked: bool,
    pub updated: bool,
    pub message: Option<String>,
}

/// Checks for yt-dlp updates at most once every 24h (only writes stamp after a successful check).
pub async fn auto_update_yt_dlp(force: bool, stamp_path: &Path) -> UpdateOutcome {
    if !force && !should_check_yt_dlp_update(now_epoch_secs(), stamp_path) {
        return UpdateOutcome {
            checked: false,
            updated: false,
            message: None,
        };
    }

    let Some(bin_path) = resolve_yt_dlp_binary() else {
        return UpdateOutcome {
            checked: false,
            updated: false,
            message: None,
        };
    };

    let res = crate::process::run_tracked_command(
        &bin_path,
        &["-U".to_string()],
        crate::process::RunOptions {
            timeout: Some(Duration::from_secs(15)),
            ..Default::default()
        },
    )
    .await;

    match res {
        Ok(out) => {
            write_update_stamp(stamp_path);
            let combined = format!("{}\n{}", out.stdout, out.stderr);
            let lower = combined.to_ascii_lowercase();
            let updated = lower.contains("updating to") || lower.contains("updated yt-dlp");
            UpdateOutcome {
                checked: true,
                updated,
                message: Some(out.stdout.trim().to_string()),
            }
        }
        Err(err) => UpdateOutcome {
            checked: true,
            updated: false,
            message: Some(err.message),
        },
    }
}

pub fn is_ffmpeg_installed() -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

pub fn get_ffmpeg_install_command() -> &'static str {
    if cfg!(windows) {
        "winget install Gyan.FFmpeg --accept-package-agreements --accept-source-agreements"
    } else if cfg!(target_os = "macos") {
        "brew install ffmpeg"
    } else if find_in_path("apt-get").is_some() {
        "sudo apt-get update && sudo apt-get install -y ffmpeg"
    } else if find_in_path("dnf").is_some() {
        "sudo dnf install -y ffmpeg"
    } else if find_in_path("pacman").is_some() {
        "sudo pacman -S --noconfirm ffmpeg"
    } else if find_in_path("apk").is_some() {
        "sudo apk add ffmpeg"
    } else if find_in_path("zypper").is_some() {
        "sudo zypper install -y ffmpeg"
    } else {
        "sudo apt-get update && sudo apt-get install -y ffmpeg"
    }
}

pub fn ffmpeg_missing_message() -> String {
    format!(
        "FFmpeg is required but was not found in system PATH. Install it with: {}",
        get_ffmpeg_install_command()
    )
}
