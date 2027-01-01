use crate::env::ensure_yt_dlp_binary;
use crate::model::{AuthOptions, FailedUrl, Track};
use crate::process::{run_tracked_command, RunOptions};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const DEFAULT_SEARCH_TIMEOUT: Duration = Duration::from_secs(45);

fn protocol_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^https?://[^\s/$.?#]\S*$").unwrap())
}

fn www_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^www\.[a-zA-Z0-9-]+\.[a-zA-Z]{2,}(/\S*)?$").unwrap())
}

fn known_media_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:(?:m|music)\.)?(?:youtube\.com|youtu\.be|soundcloud\.com|bandcamp\.com|vimeo\.com|twitch\.tv|dailymotion\.com|bilibili\.com|nicovideo\.jp)/\S+$",
        )
        .unwrap()
    })
}

fn hex_entity_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"&#x([0-9a-fA-F]+);").unwrap())
}

fn dec_entity_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"&#(\d+);").unwrap())
}

fn strip_wrapping_punctuation(token: &str) -> &str {
    token
        .trim()
        .trim_start_matches(['<', '(', '[', '"', '\'', '`'])
        .trim_end_matches(['>', ')', ']', '"', '\'', '.', ',', ';'])
}

fn is_single_url(token: &str) -> bool {
    let cleaned = strip_wrapping_punctuation(token);
    if cleaned.is_empty() || cleaned.chars().any(char::is_whitespace) {
        return false;
    }
    protocol_url_regex().is_match(cleaned)
        || www_url_regex().is_match(cleaned)
        || known_media_url_regex().is_match(cleaned)
}

fn normalize_url(token: &str) -> String {
    let cleaned = strip_wrapping_punctuation(token);
    let lower = cleaned.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        cleaned.to_string()
    } else {
        format!("https://{cleaned}")
    }
}

pub fn is_direct_url(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = trimmed
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return false;
    }
    tokens.iter().all(|t| is_single_url(t))
}

pub fn extract_urls(input: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut urls = Vec::new();
    for token in input
        .trim()
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
    {
        if !is_single_url(token) {
            continue;
        }
        let normalized = normalize_url(token);
        if seen.insert(normalized.clone()) {
            urls.push(normalized);
        }
    }
    urls
}

fn safe_from_code_point(cp: u32, fallback: &str) -> String {
    match char::from_u32(cp) {
        Some(ch) => ch.to_string(),
        None => fallback.to_string(),
    }
}

pub fn clean_html_entities(input: &str) -> String {
    let step1 = input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");

    let step2 = hex_entity_regex().replace_all(&step1, |caps: &regex::Captures| {
        let full = caps.get(0).map(|m| m.as_str()).unwrap_or("");
        let hex_str = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        match u32::from_str_radix(hex_str, 16) {
            Ok(cp) => safe_from_code_point(cp, full),
            Err(_) => full.to_string(),
        }
    });

    dec_entity_regex()
        .replace_all(&step2, |caps: &regex::Captures| {
            let full = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let dec_str = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            match dec_str.parse::<u32>() {
                Ok(cp) => safe_from_code_point(cp, full),
                Err(_) => full.to_string(),
            }
        })
        .into_owned()
}

fn parse_yt_dlp_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return Some(val);
    }
    for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Ok(val) = serde_json::from_str::<Value>(line) {
            if val.get("entries").is_some()
                || val.get("id").is_some()
                || val.get("url").is_some()
                || val.get("webpage_url").is_some()
            {
                return Some(val);
            }
        }
    }
    None
}

fn map_entry_to_track(item: &Value) -> Option<Track> {
    let obj = item.as_object()?;
    let id = obj.get("id").and_then(Value::as_str);
    let url_field = obj.get("url").and_then(Value::as_str);
    let webpage_url = obj.get("webpage_url").and_then(Value::as_str);
    if id.is_none() && url_field.is_none() && webpage_url.is_none() {
        return None;
    }

    if let Some(live) = obj.get("live_status").and_then(Value::as_str) {
        if live == "is_upcoming" || live == "is_live" {
            return None;
        }
    }

    if obj.get("availability").and_then(Value::as_str) == Some("private") {
        return None;
    }

    let raw_title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if matches!(
        raw_title,
        "[Deleted video]" | "[Private video]" | "[Unavailable video]"
    ) {
        return None;
    }

    let title = {
        let cleaned = clean_html_entities(raw_title);
        if cleaned.is_empty() {
            "Unknown Title".to_string()
        } else {
            cleaned
        }
    };

    let raw_channel = obj
        .get("uploader")
        .or_else(|| obj.get("channel"))
        .or_else(|| obj.get("artist"))
        .and_then(Value::as_str)
        .unwrap_or("Unknown Artist");
    let channel = clean_html_entities(raw_channel);

    let url = webpage_url
        .or_else(|| obj.get("original_url").and_then(Value::as_str))
        .or(url_field)
        .map(ToString::to_string)
        .or_else(|| id.map(|i| format!("https://www.youtube.com/watch?v={i}")))?;

    let duration = obj
        .get("duration")
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
        })
        .unwrap_or(0.0);

    let thumbnail = obj
        .get("thumbnails")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|t| t.get("url"))
        .and_then(Value::as_str)
        .or_else(|| obj.get("thumbnail").and_then(Value::as_str))
        .map(ToString::to_string);

    let track_id = id.map(ToString::to_string).unwrap_or_else(|| url.clone());
    Some(Track::new(
        track_id, title, channel, duration, url, thumbnail,
    ))
}

#[derive(Debug, Clone, Default)]
pub struct SearchOptions {
    pub max_results: Option<usize>,
    pub timeout: Option<Duration>,
    pub auth: AuthOptions,
    pub cancel_token: Option<CancellationToken>,
}

#[derive(Debug, Clone)]
pub struct SearchOutcome {
    pub tracks: Vec<Track>,
    pub failed_urls: Vec<FailedUrl>,
}

#[derive(Debug, Clone)]
pub struct SearchError {
    pub message: String,
    pub timed_out: bool,
    pub aborted: bool,
    pub failed_urls: Vec<FailedUrl>,
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for SearchError {}

fn build_search_args(target: &str, playlist_end: Option<usize>, auth: &AuthOptions) -> Vec<String> {
    let mut args = vec![
        "--dump-single-json".to_string(),
        "--flat-playlist".to_string(),
        "--no-warnings".to_string(),
    ];
    if let Some(end) = playlist_end {
        if end > 0 {
            args.push("--playlist-end".to_string());
            args.push(end.to_string());
        }
    }
    if let Some(ref cookies) = auth.cookies {
        args.push("--cookies".to_string());
        args.push(cookies.to_string_lossy().to_string());
    }
    if let Some(ref browser) = auth.cookies_from_browser {
        args.push("--cookies-from-browser".to_string());
        args.push(browser.clone());
    }
    args.push(target.to_string());
    args
}

pub async fn fetch_tracks_from_urls(
    input: &str,
    options: &SearchOptions,
) -> Result<SearchOutcome, SearchError> {
    let urls = extract_urls(input);
    if urls.is_empty() {
        return Err(SearchError {
            message: "No valid URL provided".to_string(),
            timed_out: false,
            aborted: false,
            failed_urls: vec![],
        });
    }

    let bin = ensure_yt_dlp_binary().await.map_err(|e| SearchError {
        message: e,
        timed_out: false,
        aborted: false,
        failed_urls: vec![],
    })?;

    let mut collected = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut failed_urls = Vec::new();
    let timeout = options.timeout.unwrap_or(DEFAULT_SEARCH_TIMEOUT);

    for url in urls {
        let args = build_search_args(&url, options.max_results, &options.auth);
        let res = run_tracked_command(
            &bin,
            &args,
            RunOptions {
                timeout: Some(timeout),
                cancel_token: options.cancel_token.clone(),
                ..Default::default()
            },
        )
        .await;

        match res {
            Ok(out) => match parse_yt_dlp_json(&out.stdout) {
                Some(parsed) => {
                    if let Some(entries) = parsed.get("entries").and_then(Value::as_array) {
                        for entry in entries {
                            if let Some(track) = map_entry_to_track(entry) {
                                let key = if track.id.is_empty() {
                                    track.url.clone()
                                } else {
                                    track.id.clone()
                                };
                                if seen_ids.insert(key) {
                                    collected.push(track);
                                }
                            }
                        }
                    } else if let Some(track) = map_entry_to_track(&parsed) {
                        let key = if track.id.is_empty() {
                            track.url.clone()
                        } else {
                            track.id.clone()
                        };
                        if seen_ids.insert(key) {
                            collected.push(track);
                        }
                    }
                }
                None => {
                    failed_urls.push(FailedUrl {
                        url,
                        error: "Unable to parse metadata response".to_string(),
                    });
                }
            },
            Err(err) => {
                if err.aborted {
                    return Err(SearchError {
                        message: "Operation canceled".to_string(),
                        timed_out: false,
                        aborted: true,
                        failed_urls,
                    });
                }
                failed_urls.push(FailedUrl {
                    url,
                    error: err.message,
                });
            }
        }
    }

    if collected.is_empty() && !failed_urls.is_empty() {
        let summary = failed_urls
            .iter()
            .map(|f| format!("\"{}\": {}", f.url, f.error))
            .collect::<Vec<_>>()
            .join("; ");
        let all_timed_out = failed_urls
            .iter()
            .all(|f| f.error.to_ascii_lowercase().contains("timed out"));
        return Err(SearchError {
            message: format!("Failed to fetch media from URL(s): {summary}"),
            timed_out: all_timed_out,
            aborted: false,
            failed_urls,
        });
    }

    Ok(SearchOutcome {
        tracks: collected,
        failed_urls,
    })
}

pub async fn search_tracks(
    query: &str,
    default_max_results: usize,
    options: &SearchOptions,
) -> Result<SearchOutcome, SearchError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(SearchError {
            message: "Valid search query required".to_string(),
            timed_out: false,
            aborted: false,
            failed_urls: vec![],
        });
    }

    let sanitized = trimmed
        .trim_start_matches(['"', '\''])
        .trim_end_matches(['"', '\''])
        .trim();

    if is_direct_url(sanitized) {
        return fetch_tracks_from_urls(sanitized, options).await;
    }

    let bin = ensure_yt_dlp_binary().await.map_err(|e| SearchError {
        message: e,
        timed_out: false,
        aborted: false,
        failed_urls: vec![],
    })?;

    let max_n = options.max_results.unwrap_or(default_max_results).max(1);
    let target = format!("ytsearch{max_n}:{sanitized}");
    let args = build_search_args(&target, None, &options.auth);
    let timeout = options.timeout.unwrap_or(DEFAULT_SEARCH_TIMEOUT);

    let out = run_tracked_command(
        &bin,
        &args,
        RunOptions {
            timeout: Some(timeout),
            cancel_token: options.cancel_token.clone(),
            ..Default::default()
        },
    )
    .await
    .map_err(|err| SearchError {
        message: format!("Search operation failed: {}", err.message),
        timed_out: err.timed_out,
        aborted: err.aborted,
        failed_urls: vec![],
    })?;

    let Some(parsed) = parse_yt_dlp_json(&out.stdout) else {
        return Ok(SearchOutcome {
            tracks: vec![],
            failed_urls: vec![],
        });
    };

    let mut seen_ids = HashSet::new();
    let mut tracks = Vec::new();
    if let Some(entries) = parsed.get("entries").and_then(Value::as_array) {
        for entry in entries {
            if let Some(track) = map_entry_to_track(entry) {
                let key = if track.id.is_empty() {
                    track.url.clone()
                } else {
                    track.id.clone()
                };
                if seen_ids.insert(key) {
                    tracks.push(track);
                }
            }
        }
    }

    Ok(SearchOutcome {
        tracks,
        failed_urls: vec![],
    })
}
