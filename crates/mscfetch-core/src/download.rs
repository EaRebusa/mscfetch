use crate::converter::{
    convert_mp4_to_xvid, find_existing_numbered_file, find_next_file_number, ConvertFileOptions,
};
use crate::env::ensure_yt_dlp_binary;
use crate::model::{AuthOptions, DownloadResult, DownloadUpdate, Format, ProgressMetrics, Track};
use crate::paths::{
    compute_max_base_length, get_download_dir, is_yt_dlp_temp_artifact, resolve_unique_filenames,
    sanitize_filename,
};
use crate::process::{parse_yt_dlp_progress_line, run_tracked_command, RunOptions};
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

static XVID_TEMP_SEQ: AtomicUsize = AtomicUsize::new(0);

fn video_media_ext_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\.(mp4|mkv|webm|mov|m4v|flv|ts|avi)$").unwrap())
}

fn http_403_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)HTTP Error 403|403:\s*Forbidden").unwrap())
}

fn auth_required_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)Sign in to confirm you'?re not a bot|Use --cookies-from-browser or --cookies|Login required",
        )
        .unwrap()
    })
}

pub fn is_http_403_error(raw: &str) -> bool {
    http_403_regex().is_match(raw)
}

pub fn is_auth_required_error(raw: &str) -> bool {
    auth_required_regex().is_match(raw)
}

pub fn build_video_format_str(quality: &str) -> &'static str {
    match quality {
        "1080p" => "bestvideo[height<=1080][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=1080]+bestaudio/best[height<=1080]/best",
        "720p" => "bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=720]+bestaudio/best[height<=720]/best",
        "480p" => "bestvideo[height<=480][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=480]+bestaudio/best[height<=480]/best",
        "360p" => "bestvideo[height<=360][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=360]+bestaudio/best[height<=360]/best",
        _ => "bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio/best[ext=mp4]/best",
    }
}

pub struct YtDlpArgParams<'a> {
    pub is_video: bool,
    pub is_xvid: bool,
    pub video_format_str: &'a str,
    pub audio_quality: &'a str,
    pub output_template: &'a str,
    pub overwrite: bool,
    pub extractor_args: Option<&'a str>,
    pub rm_cache_dir: bool,
    pub newline: bool,
    pub auth: &'a AuthOptions,
}

pub fn build_yt_dlp_args(url: &str, params: &YtDlpArgParams<'_>) -> Vec<String> {
    let mut args = Vec::new();

    if params.is_video {
        args.push("--format".to_string());
        args.push(params.video_format_str.to_string());
        args.push("--merge-output-format".to_string());
        args.push("mp4".to_string());
        if !params.is_xvid {
            args.push("--remux-video".to_string());
            args.push("mp4".to_string());
        }
    } else {
        args.push("--extract-audio".to_string());
        args.push("--audio-format".to_string());
        args.push("mp3".to_string());
        args.push("--audio-quality".to_string());
        args.push(params.audio_quality.to_string());
        args.push("--format".to_string());
        args.push("bestaudio/best".to_string());
    }

    args.push("--output".to_string());
    args.push(params.output_template.to_string());
    args.push("--embed-metadata".to_string());
    args.push("--no-warnings".to_string());
    args.push("--no-playlist".to_string());

    if params.is_xvid || params.overwrite {
        args.push("--force-overwrites".to_string());
    } else {
        args.push("--no-overwrites".to_string());
    }

    args.push("--retries".to_string());
    args.push("3".to_string());
    args.push("--fragment-retries".to_string());
    args.push("3".to_string());
    args.push("--sleep-requests".to_string());
    args.push("1".to_string());

    if let Some(ext_args) = params.extractor_args {
        args.push("--extractor-args".to_string());
        args.push(ext_args.to_string());
    }
    if params.rm_cache_dir {
        args.push("--rm-cache-dir".to_string());
    }
    if params.newline {
        args.push("--newline".to_string());
    }
    if let Some(ref cookies) = params.auth.cookies {
        args.push("--cookies".to_string());
        args.push(cookies.to_string_lossy().to_string());
    }
    if let Some(ref browser) = params.auth.cookies_from_browser {
        args.push("--cookies-from-browser".to_string());
        args.push(browser.clone());
    }

    args.push(url.to_string());
    args
}

fn extract_clean_error(raw: &str) -> String {
    let lines: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(err_line) = lines
        .iter()
        .find(|l| l.to_ascii_lowercase().starts_with("error:"))
    {
        return (*err_line).to_string();
    }
    lines
        .last()
        .map(|s| (*s).to_string())
        .unwrap_or_else(|| "Unknown download error".to_string())
}

fn find_temp_media_file(download_dir: &Path, download_base_name: &str) -> Option<PathBuf> {
    let prefix = format!("{download_base_name}.");
    let entries = fs::read_dir(download_dir).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(&prefix) && video_media_ext_regex().is_match(&name) {
            candidates.push(name);
        }
    }
    let chosen = candidates
        .iter()
        .find(|f| f.to_ascii_lowercase().ends_with(".mp4"))
        .or_else(|| candidates.first())?;
    Some(download_dir.join(chosen))
}

fn cleanup_temp_files(
    download_dir: &Path,
    is_xvid: bool,
    download_base_name: &str,
    sanitized_title: &str,
    expected_path: &Path,
) {
    let Ok(entries) = fs::read_dir(download_dir) else {
        return;
    };

    if is_xvid {
        let prefix = format!("{download_base_name}.");
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) {
                let _ = fs::remove_file(entry.path());
            }
        }
        return;
    }

    for entry in entries.flatten() {
        let full = entry.path();
        if full == expected_path {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if is_yt_dlp_temp_artifact(&name, sanitized_title) {
            let _ = fs::remove_file(full);
        }
    }
}

pub type ProgressCallback = Arc<dyn Fn(ProgressMetrics) + Send + Sync>;
pub type ConvertingCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct DownloadOptions {
    pub format: Format,
    pub quality: String,
    pub output_dir: Option<PathBuf>,
    pub overwrite: bool,
    pub numbered: bool,
    pub timeout: Option<Duration>,
    pub concurrency: usize,
    pub batch_delay_ms: Option<u64>,
    pub auth: AuthOptions,
    pub cancel_token: Option<CancellationToken>,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            format: Format::Mp3,
            quality: "320k".to_string(),
            output_dir: None,
            overwrite: false,
            numbered: false,
            timeout: None,
            concurrency: 2,
            batch_delay_ms: None,
            auth: AuthOptions::default(),
            cancel_token: None,
        }
    }
}

pub async fn download_track(
    track: &Track,
    options: &DownloadOptions,
    filename_override: Option<&str>,
    on_progress: Option<ProgressCallback>,
    on_converting: Option<ConvertingCallback>,
) -> DownloadResult {
    let format = options.format;
    let format_str = format.as_str().to_string();
    let quality = if options.quality.is_empty() {
        format.default_quality().to_string()
    } else {
        options.quality.clone()
    };

    if track.url.trim().is_empty() {
        return DownloadResult {
            success: false,
            skipped: false,
            title: track.title.clone(),
            format: format_str,
            quality,
            path: None,
            error: Some("Missing track URL".to_string()),
            error_code: Some("MISSING_URL".to_string()),
        };
    }

    let download_dir = match get_download_dir(options.output_dir.as_deref()) {
        Ok(d) => d,
        Err(e) => {
            return DownloadResult {
                success: false,
                skipped: false,
                title: track.title.clone(),
                format: format_str,
                quality,
                path: None,
                error: Some(format!("Cannot prepare output directory: {e}")),
                error_code: Some("DOWNLOAD_FAILED".to_string()),
            };
        }
    };

    let is_video = format.is_video();
    let is_xvid = format.is_xvid();
    let max_base_len = compute_max_base_length(
        &download_dir,
        format.as_str(),
        if is_xvid { 32 } else { 20 },
    );
    let sanitized_title = match filename_override {
        Some(ov) => ov.to_string(),
        None => sanitize_filename(&track.title, max_base_len),
    };
    let expected_path = download_dir.join(format!("{sanitized_title}.{}", format.as_str()));

    if !options.overwrite && expected_path.exists() {
        return DownloadResult {
            success: true,
            skipped: true,
            title: track.title.clone(),
            format: format_str,
            quality,
            path: Some(expected_path.to_string_lossy().to_string()),
            error: None,
            error_code: None,
        };
    }

    let bin = match ensure_yt_dlp_binary().await {
        Ok(b) => b,
        Err(e) => {
            return DownloadResult {
                success: false,
                skipped: false,
                title: track.title.clone(),
                format: format_str,
                quality,
                path: None,
                error: Some(e),
                error_code: Some("DOWNLOAD_FAILED".to_string()),
            };
        }
    };

    let seq = XVID_TEMP_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let temp_tag = format!("{}_{}", std::process::id(), seq);
    let download_base_name = if is_xvid {
        format!("{sanitized_title}.__tmp_xvid_{temp_tag}")
    } else {
        sanitized_title.clone()
    };

    let safe_dir = download_dir.to_string_lossy().replace('%', "%%");
    let safe_name = download_base_name.replace('%', "%%");
    let output_template = PathBuf::from(safe_dir)
        .join(format!("{safe_name}.%(ext)s"))
        .to_string_lossy()
        .to_string();

    let video_format_str = build_video_format_str(&quality);
    let audio_quality = match quality.as_str() {
        "256k" => "2",
        "192k" => "4",
        "128k" => "5",
        _ => "0",
    };

    let attempts: [(Option<&str>, bool, u64); 3] = [
        (None, false, 0),
        (Some("youtube:player_client=android,web"), true, 1500),
        (Some("youtube:player_client=tv,web"), false, 2000),
    ];

    let mut last_err = None;
    for (idx, (extractor_args, rm_cache_dir, wait_ms)) in attempts.iter().enumerate() {
        if *wait_ms > 0 {
            if let Some(ref token) = options.cancel_token {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(*wait_ms)) => {}
                    _ = token.cancelled() => {
                        cleanup_temp_files(&download_dir, is_xvid, &download_base_name, &sanitized_title, &expected_path);
                        return DownloadResult {
                            success: false,
                            skipped: false,
                            title: track.title.clone(),
                            format: format_str,
                            quality,
                            path: None,
                            error: Some("Operation canceled".to_string()),
                            error_code: Some("CANCELED".to_string()),
                        };
                    }
                }
            } else {
                tokio::time::sleep(Duration::from_millis(*wait_ms)).await;
            }
        }

        let args = build_yt_dlp_args(
            &track.url,
            &YtDlpArgParams {
                is_video,
                is_xvid,
                video_format_str,
                audio_quality,
                output_template: &output_template,
                overwrite: options.overwrite,
                extractor_args: *extractor_args,
                rm_cache_dir: *rm_cache_dir,
                newline: on_progress.is_some(),
                auth: &options.auth,
            },
        );

        let line_cb = on_progress.as_ref().map(|cb| {
            let cb = cb.clone();
            Arc::new(move |line: &str| {
                if let Some(metrics) = parse_yt_dlp_progress_line(line) {
                    cb(metrics);
                }
            }) as crate::process::LineCallback
        });

        let res = run_tracked_command(
            &bin,
            &args,
            RunOptions {
                timeout: options.timeout,
                cancel_token: options.cancel_token.clone(),
                on_stdout_line: line_cb.clone(),
                on_stderr_line: line_cb,
            },
        )
        .await;

        match res {
            Ok(_) => {
                last_err = None;
                break;
            }
            Err(err) => {
                cleanup_temp_files(
                    &download_dir,
                    is_xvid,
                    &download_base_name,
                    &sanitized_title,
                    &expected_path,
                );
                let combined = format!("{}\n{}", err.stderr, err.message);
                let should_stop = err.timed_out
                    || err.aborted
                    || is_auth_required_error(&combined)
                    || !is_http_403_error(&combined)
                    || idx == attempts.len() - 1;
                last_err = Some(err);
                if should_stop {
                    break;
                }
            }
        }
    }

    if let Some(err) = last_err {
        cleanup_temp_files(
            &download_dir,
            is_xvid,
            &download_base_name,
            &sanitized_title,
            &expected_path,
        );
        let combined = format!("{}\n{}", err.stderr, err.message);
        let is_auth = is_auth_required_error(&combined);
        let error_code = if err.timed_out {
            "TIMEOUT"
        } else if err.aborted {
            "CANCELED"
        } else if is_auth {
            "AUTH_REQUIRED"
        } else if is_http_403_error(&combined) {
            "HTTP_403"
        } else {
            "DOWNLOAD_FAILED"
        };
        let message = if is_auth {
            "YouTube requested sign-in verification (temporary IP/rate limit). Wait a minute and retry, or pass --cookies / --cookies-from-browser.".to_string()
        } else {
            extract_clean_error(&combined)
        };
        return DownloadResult {
            success: false,
            skipped: false,
            title: track.title.clone(),
            format: format_str,
            quality,
            path: None,
            error: Some(message),
            error_code: Some(error_code.to_string()),
        };
    }

    let result = if is_xvid {
        if let Some(ref cb) = on_converting {
            cb();
        }
        match find_temp_media_file(&download_dir, &download_base_name) {
            None => DownloadResult {
                success: false,
                skipped: false,
                title: track.title.clone(),
                format: format_str,
                quality,
                path: None,
                error: Some("Temporary video file was not created by yt-dlp".to_string()),
                error_code: Some("DOWNLOAD_FAILED".to_string()),
            },
            Some(temp_path) => {
                let conv = convert_mp4_to_xvid(
                    &temp_path,
                    &expected_path,
                    &ConvertFileOptions {
                        overwrite: options.overwrite,
                        max_height: None,
                        timeout: options.timeout,
                        cancel_token: options.cancel_token.clone(),
                    },
                )
                .await;
                if conv.success {
                    DownloadResult {
                        success: true,
                        skipped: false,
                        title: track.title.clone(),
                        format: format_str,
                        quality,
                        path: Some(expected_path.to_string_lossy().to_string()),
                        error: None,
                        error_code: None,
                    }
                } else {
                    DownloadResult {
                        success: false,
                        skipped: false,
                        title: track.title.clone(),
                        format: format_str,
                        quality,
                        path: None,
                        error: conv.error,
                        error_code: conv
                            .error_code
                            .or_else(|| Some("CONVERSION_FAILED".to_string())),
                    }
                }
            }
        }
    } else if expected_path.exists() {
        DownloadResult {
            success: true,
            skipped: false,
            title: track.title.clone(),
            format: format_str,
            quality,
            path: Some(expected_path.to_string_lossy().to_string()),
            error: None,
            error_code: None,
        }
    } else {
        DownloadResult {
            success: false,
            skipped: false,
            title: track.title.clone(),
            format: format_str,
            quality,
            path: None,
            error: Some(format!(
                "Download finished but expected output file was not found: {}",
                expected_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default()
            )),
            error_code: Some("DOWNLOAD_FAILED".to_string()),
        }
    };

    cleanup_temp_files(
        &download_dir,
        is_xvid,
        &download_base_name,
        &sanitized_title,
        &expected_path,
    );
    result
}

pub type BatchUpdateCallback = Arc<dyn Fn(DownloadUpdate) + Send + Sync>;

pub async fn download_batch(
    tracks: &[Track],
    options: &DownloadOptions,
    on_update: Option<BatchUpdateCallback>,
) -> Vec<DownloadResult> {
    if tracks.is_empty() {
        return Vec::new();
    }

    let target_dir =
        get_download_dir(options.output_dir.as_deref()).unwrap_or_else(|_| PathBuf::from("."));
    let max_base_len = compute_max_base_length(
        &target_dir,
        options.format.as_str(),
        if options.format.is_xvid() { 32 } else { 20 },
    );
    let titles: Vec<&str> = tracks.iter().map(|t| t.title.as_str()).collect();
    let base_names = resolve_unique_filenames(&titles, max_base_len);

    let unique_names: Vec<String> = if options.format.is_xvid() && options.numbered {
        let mut next_num = find_next_file_number(&target_dir);
        base_names
            .into_iter()
            .map(|name| {
                if let Some(existing) = find_existing_numbered_file(&target_dir, &name, "avi") {
                    existing
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or(name)
                } else {
                    let n = next_num;
                    next_num += 1;
                    format!("{n}-{name}")
                }
            })
            .collect()
    } else {
        base_names
    };

    let concurrency = options.concurrency.max(1).min(tracks.len());
    let batch_delay_ms = options
        .batch_delay_ms
        .unwrap_or(if tracks.len() > 1 { 800 } else { 0 });

    let next_index = Arc::new(AtomicUsize::new(0));
    let batch_canceled = Arc::new(AtomicBool::new(false));
    let results: Arc<tokio::sync::Mutex<Vec<Option<DownloadResult>>>> =
        Arc::new(tokio::sync::Mutex::new(vec![None; tracks.len()]));

    let tracks_arc = Arc::new(tracks.to_vec());
    let names_arc = Arc::new(unique_names);
    let mut handles = Vec::with_capacity(concurrency);

    for _ in 0..concurrency {
        let next_index = next_index.clone();
        let batch_canceled = batch_canceled.clone();
        let results = results.clone();
        let tracks_arc = tracks_arc.clone();
        let names_arc = names_arc.clone();
        let opts = options.clone();
        let on_update = on_update.clone();

        handles.push(tokio::spawn(async move {
            loop {
                if batch_canceled.load(Ordering::SeqCst) {
                    break;
                }
                if let Some(ref token) = opts.cancel_token {
                    if token.is_cancelled() {
                        batch_canceled.store(true, Ordering::SeqCst);
                        break;
                    }
                }
                let idx = next_index.fetch_add(1, Ordering::SeqCst);
                if idx >= tracks_arc.len() {
                    break;
                }
                if idx > 0 && batch_delay_ms > 0 {
                    if let Some(ref token) = opts.cancel_token {
                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_millis(batch_delay_ms)) => {}
                            _ = token.cancelled() => {
                                batch_canceled.store(true, Ordering::SeqCst);
                                break;
                            }
                        }
                    } else {
                        tokio::time::sleep(Duration::from_millis(batch_delay_ms)).await;
                    }
                }
                if batch_canceled.load(Ordering::SeqCst) {
                    break;
                }

                let track = tracks_arc[idx].clone();
                if let Some(ref cb) = on_update {
                    cb(DownloadUpdate::Started {
                        index: idx,
                        track: track.clone(),
                    });
                }

                let prog_cb = on_update.as_ref().map(|cb| {
                    let cb = cb.clone();
                    let t = track.clone();
                    Arc::new(move |progress: ProgressMetrics| {
                        cb(DownloadUpdate::Progress {
                            index: idx,
                            track: t.clone(),
                            progress,
                        });
                    }) as ProgressCallback
                });

                let conv_cb = on_update.as_ref().map(|cb| {
                    let cb = cb.clone();
                    let t = track.clone();
                    Arc::new(move || {
                        cb(DownloadUpdate::Converting {
                            index: idx,
                            track: t.clone(),
                        });
                    }) as ConvertingCallback
                });

                let res =
                    download_track(&track, &opts, Some(&names_arc[idx]), prog_cb, conv_cb).await;

                if res.error_code.as_deref() == Some("CANCELED") {
                    batch_canceled.store(true, Ordering::SeqCst);
                }

                {
                    let mut guard = results.lock().await;
                    guard[idx] = Some(res.clone());
                }

                if let Some(ref cb) = on_update {
                    cb(DownloadUpdate::Completed {
                        index: idx,
                        track,
                        result: res,
                    });
                }
            }
        }));
    }

    for h in handles {
        let _ = h.await;
    }

    let guard = results.lock().await;
    guard
        .iter()
        .enumerate()
        .map(|(i, slot)| {
            slot.clone().unwrap_or_else(|| DownloadResult {
                success: false,
                skipped: false,
                title: tracks[i].title.clone(),
                format: options.format.as_str().to_string(),
                quality: options.quality.clone(),
                path: None,
                error: Some("Operation canceled".to_string()),
                error_code: Some("CANCELED".to_string()),
            })
        })
        .collect()
}
