use mscfetch_core::converter::{convert_directory_to_xvid, ConvertDirOptions};
use mscfetch_core::download::{download_batch, is_auth_required_error, DownloadOptions};
use mscfetch_core::env::{
    ffmpeg_missing_message, is_ffmpeg_installed, resolve_auth_options_from_process_env,
};
use mscfetch_core::model::{
    quality_max_height, ConvertUpdate, DownloadUpdate, Format, SCHEMA_VERSION,
};
use mscfetch_core::paths::get_download_dir;
use mscfetch_core::search::{is_direct_url, search_tracks, SearchOptions};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn emit_json_line(val: &Value) {
    println!("{val}");
}

fn emit_failure(
    message: &str,
    error_code: &str,
    want_structured: bool,
    ndjson: bool,
    extra: Option<Value>,
) -> i32 {
    if want_structured {
        let mut obj = json!({
            "schemaVersion": SCHEMA_VERSION,
            "success": false,
            "errorCode": error_code,
            "error": message,
        });
        if ndjson {
            obj.as_object_mut()
                .unwrap()
                .insert("event".to_string(), json!("error"));
        }
        if let Some(Value::Object(map)) = extra {
            let target = obj.as_object_mut().unwrap();
            for (k, v) in map {
                target.insert(k, v);
            }
        }
        emit_json_line(&obj);
    } else {
        eprintln!("Error: {message}");
    }
    1
}

fn spawn_ctrl_c_listener(token: CancellationToken) {
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            token.cancel();
        }
    });
}

pub struct ConvertHeadlessArgs {
    pub input_dir: String,
    pub output_dir: Option<PathBuf>,
    pub quality: Option<String>,
    pub numbered: bool,
    pub overwrite: bool,
    pub timeout: Option<Duration>,
    pub json: bool,
    pub ndjson: bool,
}

pub async fn run_convert_headless(args: ConvertHeadlessArgs) -> i32 {
    let want_structured = args.json || args.ndjson;

    if args.input_dir.trim().is_empty() {
        return emit_failure(
            "Missing input directory for --convert.",
            "INVALID_ARGS",
            want_structured,
            args.ndjson,
            None,
        );
    }

    let max_height = if let Some(ref q) = args.quality {
        if !Format::Avi.is_valid_quality(q) {
            let allowed = Format::Avi.valid_qualities().join(", ");
            return emit_failure(
                &format!("Invalid quality \"{q}\" for --convert. Allowed: {allowed}."),
                "INVALID_ARGS",
                want_structured,
                args.ndjson,
                None,
            );
        }
        quality_max_height(q)
    } else {
        None
    };

    if !is_ffmpeg_installed() {
        return emit_failure(
            &ffmpeg_missing_message(),
            "FFMPEG_NOT_FOUND",
            want_structured,
            args.ndjson,
            None,
        );
    }

    let resolved_input = PathBuf::from(args.input_dir.trim());
    let resolved_output = args
        .output_dir
        .clone()
        .unwrap_or_else(|| resolved_input.join("Xvid"));

    if !want_structured {
        println!(
            "Converting MP4 files in {} -> {} (Xvid AVI)...",
            resolved_input.display(),
            resolved_output.display()
        );
    }

    let cancel_token = CancellationToken::new();
    spawn_ctrl_c_listener(cancel_token.clone());

    let ndjson = args.ndjson;
    let json_only = args.json;
    let cb = Arc::new(move |update: ConvertUpdate| match update {
        ConvertUpdate::Started {
            index,
            total,
            filename,
            output_path,
            ..
        } => {
            if ndjson {
                emit_json_line(&json!({
                    "schemaVersion": SCHEMA_VERSION,
                    "event": "started",
                    "index": index,
                    "total": total,
                    "filename": filename,
                    "outputPath": output_path,
                }));
            }
        }
        ConvertUpdate::Completed {
            index,
            total,
            filename,
            output_path,
            result,
            ..
        } => {
            if ndjson {
                emit_json_line(&json!({
                    "schemaVersion": SCHEMA_VERSION,
                    "event": "completed",
                    "index": index,
                    "total": total,
                    "filename": filename,
                    "outputPath": output_path,
                    "result": result,
                }));
            } else if !json_only {
                if result.success && result.skipped {
                    println!("[{}/{total}] Skipped (exists): {output_path}", index + 1);
                } else if result.success {
                    println!("[{}/{total}] Converted: {output_path}", index + 1);
                } else {
                    eprintln!(
                        "[{}/{total}] Failed: {filename} ({})",
                        index + 1,
                        result.error.as_deref().unwrap_or("unknown error")
                    );
                }
            }
        }
    });

    let summary = match convert_directory_to_xvid(
        &resolved_input,
        &resolved_output,
        &ConvertDirOptions {
            numbered: args.numbered,
            overwrite: args.overwrite,
            max_height,
            timeout: args.timeout,
            cancel_token: Some(cancel_token),
        },
        Some(cb),
    )
    .await
    {
        Ok(s) => s,
        Err(err) => {
            return emit_failure(
                &err,
                "CONVERSION_FAILED",
                want_structured,
                args.ndjson,
                None,
            );
        }
    };

    if summary.total == 0 {
        return emit_failure(
            &format!("No .mp4 files found in {}.", summary.input_dir),
            "NO_RESULTS",
            want_structured,
            args.ndjson,
            None,
        );
    }

    let all_succeeded = summary.failed == 0;
    if want_structured {
        let mut val = serde_json::to_value(&summary).unwrap_or_else(|_| json!({}));
        if let Some(map) = val.as_object_mut() {
            map.insert("schemaVersion".to_string(), json!(SCHEMA_VERSION));
            if args.ndjson {
                map.insert("event".to_string(), json!("summary"));
            }
            map.insert("success".to_string(), json!(all_succeeded));
            if !all_succeeded {
                map.insert("errorCode".to_string(), json!("CONVERSION_FAILED"));
            }
        }
        emit_json_line(&val);
    } else {
        println!(
            "Done: {} converted, {} skipped, {} failed. Output: {}",
            summary.succeeded, summary.skipped, summary.failed, summary.output_dir
        );
    }

    if all_succeeded {
        0
    } else {
        1
    }
}

pub struct HeadlessArgs {
    pub query: Option<String>,
    pub output_dir: Option<PathBuf>,
    pub format: Option<String>,
    pub quality: Option<String>,
    pub limit: Option<usize>,
    pub search_only: bool,
    pub overwrite: bool,
    pub numbered: bool,
    pub timeout: Option<Duration>,
    pub concurrency: Option<usize>,
    pub cookies: Option<String>,
    pub cookies_from_browser: Option<String>,
    pub json: bool,
    pub ndjson: bool,
}

pub async fn run_headless(args: HeadlessArgs) -> i32 {
    let want_structured = args.json || args.ndjson;
    let raw_format = args.format.as_deref().unwrap_or("mp3");

    let query = match args.query.as_deref().map(str::trim) {
        Some(q) if !q.is_empty() => q.to_string(),
        _ => {
            return emit_failure(
                "Missing search query or URL. Pass a query/URL or run without flags for interactive mode.",
                "INVALID_ARGS",
                want_structured,
                args.ndjson,
                None,
            );
        }
    };

    let Some(format) = Format::parse(raw_format) else {
        return emit_failure(
            &format!("Invalid format \"{raw_format}\". Expected \"mp3\", \"mp4\", or \"avi\"."),
            "INVALID_ARGS",
            want_structured,
            args.ndjson,
            None,
        );
    };

    let resolved_quality = args
        .quality
        .as_deref()
        .unwrap_or(format.default_quality())
        .to_ascii_lowercase();

    if !format.is_valid_quality(&resolved_quality) {
        let allowed = format.valid_qualities().join(", ");
        return emit_failure(
            &format!(
                "Invalid quality \"{resolved_quality}\" for {}. Allowed: {allowed}.",
                format.as_str()
            ),
            "INVALID_ARGS",
            want_structured,
            args.ndjson,
            None,
        );
    }

    if !args.search_only && !is_ffmpeg_installed() {
        return emit_failure(
            &ffmpeg_missing_message(),
            "FFMPEG_NOT_FOUND",
            want_structured,
            args.ndjson,
            None,
        );
    }

    let auth = match resolve_auth_options_from_process_env(
        args.cookies.as_deref(),
        args.cookies_from_browser.as_deref(),
    ) {
        Ok(a) => a,
        Err(msg) => {
            return emit_failure(&msg, "INVALID_ARGS", want_structured, args.ndjson, None);
        }
    };

    let cancel_token = CancellationToken::new();
    spawn_ctrl_c_listener(cancel_token.clone());

    let direct = is_direct_url(&query);
    let default_limit = if args.search_only { 5 } else { 1 };
    let search_max = if direct {
        args.limit
    } else {
        Some(args.limit.unwrap_or(default_limit).max(5))
    };

    let outcome = match search_tracks(
        &query,
        default_limit,
        &SearchOptions {
            max_results: search_max,
            timeout: args.timeout,
            auth: auth.clone(),
            cancel_token: Some(cancel_token.clone()),
        },
    )
    .await
    {
        Ok(o) => o,
        Err(err) => {
            let code = if err.timed_out {
                "TIMEOUT"
            } else if err.aborted {
                "CANCELED"
            } else if is_auth_required_error(&err.message) {
                "AUTH_REQUIRED"
            } else {
                "SEARCH_FAILED"
            };
            let extra = if !err.failed_urls.is_empty() {
                Some(json!({ "failedUrls": err.failed_urls }))
            } else {
                None
            };
            return emit_failure(&err.message, code, want_structured, args.ndjson, extra);
        }
    };

    if outcome.tracks.is_empty() {
        return emit_failure(
            "No tracks found for the provided query or URL.",
            "NO_RESULTS",
            want_structured,
            args.ndjson,
            Some(json!({ "failedUrls": outcome.failed_urls })),
        );
    }

    let effective_limit = args.limit.unwrap_or(if direct {
        outcome.tracks.len()
    } else {
        default_limit
    });
    let selected: Vec<_> = outcome.tracks.into_iter().take(effective_limit).collect();

    if args.search_only {
        let formatted: Vec<Value> = selected
            .iter()
            .enumerate()
            .map(|(idx, t)| {
                json!({
                    "index": idx + 1,
                    "id": t.id,
                    "title": t.title,
                    "channel": t.channel,
                    "duration": t.duration,
                    "durationFormatted": t.formatted_duration(),
                    "url": t.url,
                    "thumbnail": t.thumbnail,
                })
            })
            .collect();

        if want_structured {
            let mut obj = json!({
                "schemaVersion": SCHEMA_VERSION,
                "success": true,
                "query": query,
                "total": formatted.len(),
                "results": formatted,
                "failedUrls": outcome.failed_urls,
            });
            if args.ndjson {
                obj.as_object_mut()
                    .unwrap()
                    .insert("event".to_string(), json!("summary"));
            }
            emit_json_line(&obj);
        } else {
            for (idx, t) in selected.iter().enumerate() {
                println!(
                    "{}. {} | {} | {} | {}",
                    idx + 1,
                    t.title,
                    t.channel,
                    t.formatted_duration(),
                    t.url
                );
            }
        }
        return 0;
    }

    let target_dir = match get_download_dir(args.output_dir.as_deref()) {
        Ok(d) => d,
        Err(err) => {
            return emit_failure(
                &format!("Cannot prepare output directory: {err}"),
                "INVALID_ARGS",
                want_structured,
                args.ndjson,
                None,
            );
        }
    };

    if !want_structured {
        println!(
            "Downloading {} track(s) as {} ({}) to {}...",
            selected.len(),
            format.as_str().to_uppercase(),
            resolved_quality,
            target_dir.display()
        );
    }

    let total_tracks = selected.len();
    let ndjson = args.ndjson;
    let json_only = args.json;

    let cb = Arc::new(move |update: DownloadUpdate| match update {
        DownloadUpdate::Started { index, track } => {
            if ndjson {
                emit_json_line(&json!({
                    "schemaVersion": SCHEMA_VERSION,
                    "event": "started",
                    "index": index,
                    "total": total_tracks,
                    "title": track.title,
                    "url": track.url,
                }));
            }
        }
        DownloadUpdate::Progress {
            index,
            track,
            progress,
        } => {
            if ndjson {
                emit_json_line(&json!({
                    "schemaVersion": SCHEMA_VERSION,
                    "event": "progress",
                    "index": index,
                    "total": total_tracks,
                    "title": track.title,
                    "percent": progress.percent,
                    "speed": progress.speed,
                    "eta": progress.eta,
                }));
            }
        }
        DownloadUpdate::Converting { index, track } => {
            if ndjson {
                emit_json_line(&json!({
                    "schemaVersion": SCHEMA_VERSION,
                    "event": "converting",
                    "index": index,
                    "total": total_tracks,
                    "title": track.title,
                }));
            }
        }
        DownloadUpdate::Completed {
            index,
            track,
            result,
        } => {
            if ndjson {
                emit_json_line(&json!({
                    "schemaVersion": SCHEMA_VERSION,
                    "event": "completed",
                    "index": index,
                    "total": total_tracks,
                    "result": result,
                }));
            } else if !json_only {
                if result.success && result.skipped {
                    println!(
                        "[{}/{total_tracks}] Skipped (exists): {}",
                        index + 1,
                        result.path.as_deref().unwrap_or("")
                    );
                } else if result.success {
                    println!(
                        "[{}/{total_tracks}] Downloaded: {}",
                        index + 1,
                        result.path.as_deref().unwrap_or("")
                    );
                } else {
                    eprintln!(
                        "[{}/{total_tracks}] Failed: {} ({})",
                        index + 1,
                        track.title,
                        result.error.as_deref().unwrap_or("unknown error")
                    );
                }
            }
        }
    });

    let results = download_batch(
        &selected,
        &DownloadOptions {
            format,
            quality: resolved_quality.clone(),
            output_dir: Some(target_dir.clone()),
            overwrite: args.overwrite,
            numbered: args.numbered,
            timeout: args.timeout,
            concurrency: args.concurrency.unwrap_or(2),
            batch_delay_ms: None,
            auth,
            cancel_token: Some(cancel_token),
        },
        Some(cb),
    )
    .await;

    let downloaded = results.iter().filter(|r| r.success && !r.skipped).count();
    let skipped = results.iter().filter(|r| r.success && r.skipped).count();
    let succeeded = downloaded + skipped;
    let failed = results.len() - succeeded;
    let all_succeeded = failed == 0 && succeeded > 0;
    let first_err = results.iter().find(|r| !r.success);

    if want_structured {
        let mut obj = json!({
            "schemaVersion": SCHEMA_VERSION,
            "success": all_succeeded,
            "query": query,
            "outputDir": target_dir.to_string_lossy().to_string(),
            "format": format.as_str(),
            "quality": resolved_quality,
            "total": results.len(),
            "succeeded": succeeded,
            "downloaded": downloaded,
            "skipped": skipped,
            "failed": failed,
            "failedUrls": outcome.failed_urls,
            "results": results,
        });
        if args.ndjson {
            obj.as_object_mut()
                .unwrap()
                .insert("event".to_string(), json!("summary"));
        }
        if !all_succeeded {
            let map = obj.as_object_mut().unwrap();
            map.insert(
                "errorCode".to_string(),
                json!(first_err
                    .and_then(|r| r.error_code.as_deref())
                    .unwrap_or("DOWNLOAD_FAILED")),
            );
            map.insert(
                "error".to_string(),
                json!(first_err
                    .and_then(|r| r.error.as_deref())
                    .unwrap_or("One or more downloads failed")),
            );
        }
        emit_json_line(&obj);
    } else {
        let skip_text = if skipped > 0 {
            format!(", {skipped} skipped")
        } else {
            String::new()
        };
        println!(
            "Done: {downloaded} downloaded{skip_text}, {failed} failed. Output: {}",
            target_dir.display()
        );
    }

    if all_succeeded {
        0
    } else {
        1
    }
}
