use crate::model::{ConvertResult, ConvertSummary, ConvertUpdate};
use crate::process::{run_tracked_command, RunOptions};
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn leading_number_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(\d+)-").unwrap())
}

fn numbered_file_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(\d+)(-.+)$").unwrap())
}

fn ffmpeg_error_line_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)error|invalid|unable|failed|no such|permission").unwrap())
}

pub fn find_next_file_number(output_dir: &Path) -> u64 {
    let mut highest: u64 = 0;
    if let Ok(entries) = fs::read_dir(output_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(caps) = leading_number_regex().captures(&name) {
                if let Some(num) = caps.get(1).and_then(|m| m.as_str().parse::<u64>().ok()) {
                    if num > highest {
                        highest = num;
                    }
                }
            }
        }
    }
    highest + 1
}

pub fn find_existing_numbered_file(
    output_dir: &Path,
    base_name: &str,
    ext: &str,
) -> Option<PathBuf> {
    if base_name.is_empty() || !output_dir.exists() {
        return None;
    }
    let target_suffix = format!("-{base_name}.{ext}").to_lowercase();
    let entries = fs::read_dir(output_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(caps) = numbered_file_regex().captures(&name) {
            if let Some(suffix) = caps.get(2) {
                if suffix.as_str().to_lowercase() == target_suffix {
                    return Some(output_dir.join(name));
                }
            }
        }
    }
    None
}

pub fn build_xvid_ffmpeg_args(
    input_file: &Path,
    output_file: &Path,
    overwrite: bool,
    max_height: Option<u32>,
) -> Vec<String> {
    let vf_filter = match max_height {
        Some(h) if h > 0 => format!("scale=-2:min({h}\\,trunc(ih/2)*2)"),
        _ => "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string(),
    };

    vec![
        if overwrite { "-y" } else { "-n" }.to_string(),
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-i".to_string(),
        input_file.to_string_lossy().to_string(),
        "-vf".to_string(),
        vf_filter,
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-c:v".to_string(),
        "libxvid".to_string(),
        "-qscale:v".to_string(),
        "5".to_string(),
        "-c:a".to_string(),
        "libmp3lame".to_string(),
        "-qscale:a".to_string(),
        "2".to_string(),
        output_file.to_string_lossy().to_string(),
    ]
}

fn extract_ffmpeg_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    for line in lines.iter().rev() {
        if ffmpeg_error_line_regex().is_match(line) {
            return (*line).to_string();
        }
    }
    lines
        .last()
        .map(|s| (*s).to_string())
        .unwrap_or_else(|| "FFmpeg conversion failed".to_string())
}

fn cleanup_partial_file(path: &Path) {
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

#[derive(Clone, Default)]
pub struct ConvertFileOptions {
    pub overwrite: bool,
    pub max_height: Option<u32>,
    pub timeout: Option<Duration>,
    pub cancel_token: Option<CancellationToken>,
}

pub async fn convert_mp4_to_xvid(
    input_file: &Path,
    output_file: &Path,
    options: &ConvertFileOptions,
) -> ConvertResult {
    let input_str = input_file.to_string_lossy().to_string();
    let output_str = output_file.to_string_lossy().to_string();

    if !input_file.exists() {
        return ConvertResult {
            filename: None,
            output_filename: None,
            success: false,
            skipped: false,
            input_path: input_str.clone(),
            output_path: output_str,
            error: Some(format!("Input file not found: {input_str}")),
            error_code: None,
        };
    }

    if let Some(parent) = output_file.parent() {
        if !parent.exists() {
            if let Err(e) = fs::create_dir_all(parent) {
                return ConvertResult {
                    filename: None,
                    output_filename: None,
                    success: false,
                    skipped: false,
                    input_path: input_str,
                    output_path: output_str,
                    error: Some(format!("Failed to create output directory: {e}")),
                    error_code: None,
                };
            }
        }
    }

    if !options.overwrite && output_file.exists() {
        return ConvertResult {
            filename: None,
            output_filename: None,
            success: true,
            skipped: true,
            input_path: input_str,
            output_path: output_str,
            error: None,
            error_code: None,
        };
    }

    let args = build_xvid_ffmpeg_args(
        input_file,
        output_file,
        options.overwrite,
        options.max_height,
    );

    let res = run_tracked_command(
        "ffmpeg",
        &args,
        RunOptions {
            timeout: options.timeout,
            cancel_token: options.cancel_token.clone(),
            ..Default::default()
        },
    )
    .await;

    match res {
        Ok(_) => {
            if output_file.exists() {
                ConvertResult {
                    filename: None,
                    output_filename: None,
                    success: true,
                    skipped: false,
                    input_path: input_str,
                    output_path: output_str,
                    error: None,
                    error_code: None,
                }
            } else {
                cleanup_partial_file(output_file);
                ConvertResult {
                    filename: None,
                    output_filename: None,
                    success: false,
                    skipped: false,
                    input_path: input_str,
                    output_path: output_str,
                    error: Some("FFmpeg exited 0 but output file was not created".to_string()),
                    error_code: None,
                }
            }
        }
        Err(err) => {
            cleanup_partial_file(output_file);
            let error_code = if err.timed_out {
                Some("TIMEOUT".to_string())
            } else if err.aborted {
                Some("CANCELED".to_string())
            } else {
                None
            };
            let error = if err.timed_out || err.aborted {
                err.message
            } else if !err.stderr.trim().is_empty() {
                extract_ffmpeg_error(&err.stderr)
            } else {
                err.message
            };
            ConvertResult {
                filename: None,
                output_filename: None,
                success: false,
                skipped: false,
                input_path: input_str,
                output_path: output_str,
                error: Some(error),
                error_code,
            }
        }
    }
}

#[derive(Clone)]
pub struct ConvertDirOptions {
    pub numbered: bool,
    pub overwrite: bool,
    pub max_height: Option<u32>,
    pub timeout: Option<Duration>,
    pub cancel_token: Option<CancellationToken>,
}

impl Default for ConvertDirOptions {
    fn default() -> Self {
        Self {
            numbered: true,
            overwrite: false,
            max_height: None,
            timeout: None,
            cancel_token: None,
        }
    }
}

pub type ConvertUpdateCallback = Arc<dyn Fn(ConvertUpdate) + Send + Sync>;

pub async fn convert_directory_to_xvid(
    input_dir: &Path,
    output_dir: &Path,
    options: &ConvertDirOptions,
    on_update: Option<ConvertUpdateCallback>,
) -> Result<ConvertSummary, String> {
    let resolved_input = if input_dir.is_absolute() {
        input_dir.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(input_dir)
    };
    let resolved_output = if output_dir.is_absolute() {
        output_dir.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(output_dir)
    };

    if !resolved_input.exists() || !resolved_input.is_dir() {
        return Err(format!(
            "Input directory does not exist: {}",
            resolved_input.display()
        ));
    }

    if !resolved_output.exists() {
        fs::create_dir_all(&resolved_output)
            .map_err(|e| format!("Failed to create output directory: {e}"))?;
    }

    let mut mp4_files: Vec<String> = fs::read_dir(&resolved_input)
        .map_err(|e| format!("Failed to read input directory: {e}"))?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name.to_ascii_lowercase().ends_with(".mp4") {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    mp4_files.sort_by_key(|a| a.to_lowercase());

    if mp4_files.is_empty() {
        return Ok(ConvertSummary {
            input_dir: resolved_input.to_string_lossy().to_string(),
            output_dir: resolved_output.to_string_lossy().to_string(),
            total: 0,
            succeeded: 0,
            skipped: 0,
            failed: 0,
            results: vec![],
        });
    }

    let mut next_num = if options.numbered {
        Some(find_next_file_number(&resolved_output))
    } else {
        None
    };

    let total = mp4_files.len();
    let mut results = Vec::with_capacity(total);

    for (idx, filename) in mp4_files.into_iter().enumerate() {
        if let Some(ref token) = options.cancel_token {
            if token.is_cancelled() {
                break;
            }
        }

        let input_path = resolved_input.join(&filename);
        let base_name = Path::new(&filename)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| filename.clone());

        let (output_filename, output_path, reused_existing) = if options.numbered {
            if let Some(existing) = find_existing_numbered_file(&resolved_output, &base_name, "avi")
            {
                let fname = existing
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| format!("{base_name}.avi"));
                (fname, existing, true)
            } else {
                let n = next_num.unwrap_or(1);
                let fname = format!("{n}-{base_name}.avi");
                let out = resolved_output.join(&fname);
                (fname, out, false)
            }
        } else {
            let fname = format!("{base_name}.avi");
            let out = resolved_output.join(&fname);
            (fname, out, false)
        };

        if let Some(ref cb) = on_update {
            cb(ConvertUpdate::Started {
                index: idx,
                total,
                filename: filename.clone(),
                input_path: input_path.to_string_lossy().to_string(),
                output_path: output_path.to_string_lossy().to_string(),
            });
        }

        let mut res = if reused_existing && !options.overwrite {
            ConvertResult {
                filename: None,
                output_filename: None,
                success: true,
                skipped: true,
                input_path: input_path.to_string_lossy().to_string(),
                output_path: output_path.to_string_lossy().to_string(),
                error: None,
                error_code: None,
            }
        } else {
            convert_mp4_to_xvid(
                &input_path,
                &output_path,
                &ConvertFileOptions {
                    overwrite: options.overwrite,
                    max_height: options.max_height,
                    timeout: options.timeout,
                    cancel_token: options.cancel_token.clone(),
                },
            )
            .await
        };

        res.filename = Some(filename.clone());
        res.output_filename = Some(output_filename.clone());

        if options.numbered && !reused_existing && res.success && !res.skipped {
            if let Some(ref mut n) = next_num {
                *n += 1;
            }
        }

        if let Some(ref cb) = on_update {
            cb(ConvertUpdate::Completed {
                index: idx,
                total,
                filename,
                output_filename,
                input_path: input_path.to_string_lossy().to_string(),
                output_path: output_path.to_string_lossy().to_string(),
                result: res.clone(),
            });
        }

        let was_canceled = res.error_code.as_deref() == Some("CANCELED");
        results.push(res);
        if was_canceled {
            break;
        }
    }

    let succeeded = results.iter().filter(|r| r.success && !r.skipped).count();
    let skipped = results.iter().filter(|r| r.success && r.skipped).count();
    let failed = results.iter().filter(|r| !r.success).count();

    Ok(ConvertSummary {
        input_dir: resolved_input.to_string_lossy().to_string(),
        output_dir: resolved_output.to_string_lossy().to_string(),
        total: results.len(),
        succeeded,
        skipped,
        failed,
        results,
    })
}
