use mscfetch_core::converter::{
    build_xvid_ffmpeg_args, convert_directory_to_xvid, find_existing_numbered_file,
    find_next_file_number, ConvertDirOptions,
};
use mscfetch_core::download::{
    build_yt_dlp_args, is_auth_required_error, is_http_403_error, YtDlpArgParams,
};
use mscfetch_core::env::{
    parse_sha256_for_asset, resolve_auth_options, should_check_yt_dlp_update,
};
use mscfetch_core::model::{AuthOptions, ProgressMetrics, Track};
use mscfetch_core::paths::{
    is_yt_dlp_temp_artifact, resolve_unique_filenames, sanitize_filename, MAX_FILENAME_LENGTH,
};
use mscfetch_core::process::{
    get_active_child_count, parse_yt_dlp_progress_line, run_tracked_command, RunOptions,
};
use mscfetch_core::search::{clean_html_entities, extract_urls, is_direct_url};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Duration;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

#[test]
fn track_formatted_duration_under_1_hour() {
    let t = Track::new("1", "Song", "Ch", 285.0, "https://youtu.be/1", None);
    assert_eq!(t.formatted_duration(), "4:45");
}

#[test]
fn track_formatted_duration_over_1_hour() {
    let t = Track::new("2", "Mix", "Ch", 3665.0, "https://youtu.be/2", None);
    assert_eq!(t.formatted_duration(), "1:01:05");
}

#[test]
fn track_formatted_duration_missing_or_zero() {
    let t = Track::new("4", "None", "Ch", 0.0, "https://youtu.be/4", None);
    assert_eq!(t.formatted_duration(), "Unknown");
}

#[test]
fn sanitize_filename_strips_illegal_and_control_chars() {
    assert_eq!(
        sanitize_filename("Song: \"Live\" <2026>?\x07  ", MAX_FILENAME_LENGTH),
        "Song Live 2026"
    );
}

#[test]
fn sanitize_filename_guards_windows_reserved_names() {
    assert_eq!(sanitize_filename("CON", MAX_FILENAME_LENGTH), "_CON");
    assert_eq!(
        sanitize_filename("nul.txt", MAX_FILENAME_LENGTH),
        "_nul.txt"
    );
    assert_eq!(sanitize_filename("COM1", MAX_FILENAME_LENGTH), "_COM1");
}

#[test]
fn sanitize_filename_caps_length_to_180() {
    let long = "A".repeat(250);
    assert_eq!(sanitize_filename(&long, MAX_FILENAME_LENGTH).len(), 180);
}

#[test]
fn resolve_unique_filenames_deduplicates_colliding_titles() {
    let names =
        resolve_unique_filenames(&["My Song?", "My Song!", "My Song:"], MAX_FILENAME_LENGTH);
    assert_eq!(names, vec!["My Song", "My Song!", "My Song (2)"]);
}

#[test]
fn resolve_unique_filenames_avoids_secondary_collisions() {
    let names = resolve_unique_filenames(&["Song", "Song (2)", "Song"], MAX_FILENAME_LENGTH);
    assert_eq!(names, vec!["Song", "Song (2)", "Song (3)"]);
}

#[test]
fn resolve_unique_filenames_respects_max_length_with_suffix() {
    let long = "A".repeat(40);
    let names = resolve_unique_filenames(&[long.as_str(), long.as_str()], 20);
    assert_eq!(names[0].len(), 20);
    assert!(names[1].len() <= 20);
    assert_ne!(names[0], names[1]);
}

#[test]
fn identifies_strict_yt_dlp_temp_artifacts() {
    assert!(is_yt_dlp_temp_artifact("My Song.mp3.part", "My Song"));
    assert!(is_yt_dlp_temp_artifact("My Song.mp3.ytdl", "My Song"));
    assert!(is_yt_dlp_temp_artifact("My Song.temp.mp3", "My Song"));
    assert!(is_yt_dlp_temp_artifact("My Song.f251.webm", "My Song"));
    assert!(is_yt_dlp_temp_artifact("My Song.mp4.part-Frag3", "My Song"));
    assert!(!is_yt_dlp_temp_artifact("My Song.mp3", "My Song"));
    assert!(!is_yt_dlp_temp_artifact("My Song.mp4", "My Song"));
    assert!(!is_yt_dlp_temp_artifact("My Song.flac", "My Song"));
    assert!(!is_yt_dlp_temp_artifact("Other Song.mp3.part", "My Song"));
}

#[test]
fn yt_dlp_args_overwrite_and_sleep_and_cookies_contract() {
    let auth = AuthOptions::default();

    let xvid_args = build_yt_dlp_args(
        "https://youtu.be/abc",
        &YtDlpArgParams {
            is_video: true,
            is_xvid: true,
            video_format_str: "best",
            audio_quality: "0",
            output_template: "out.%(ext)s",
            overwrite: false,
            extractor_args: None,
            rm_cache_dir: false,
            newline: false,
            auth: &auth,
        },
    );
    assert!(!xvid_args.contains(&"--no-overwrites".to_string()));
    assert!(xvid_args.contains(&"--force-overwrites".to_string()));
    assert!(!xvid_args.contains(&"--remux-video".to_string()));

    let mp4_args = build_yt_dlp_args(
        "https://youtu.be/abc",
        &YtDlpArgParams {
            is_video: true,
            is_xvid: false,
            video_format_str: "best",
            audio_quality: "0",
            output_template: "out.%(ext)s",
            overwrite: false,
            extractor_args: None,
            rm_cache_dir: false,
            newline: false,
            auth: &auth,
        },
    );
    assert!(mp4_args.contains(&"--remux-video".to_string()));

    let mp3_auth = AuthOptions {
        cookies: None,
        cookies_from_browser: Some("firefox".to_string()),
    };
    let mp3_args = build_yt_dlp_args(
        "https://youtu.be/abc",
        &YtDlpArgParams {
            is_video: false,
            is_xvid: false,
            video_format_str: "best",
            audio_quality: "0",
            output_template: "out.%(ext)s",
            overwrite: false,
            extractor_args: Some("youtube:player_client=android,web"),
            rm_cache_dir: true,
            newline: true,
            auth: &mp3_auth,
        },
    );
    assert!(mp3_args.contains(&"--no-overwrites".to_string()));
    assert!(mp3_args.contains(&"--sleep-requests".to_string()));
    assert!(mp3_args.contains(&"--cookies-from-browser".to_string()));
    assert!(mp3_args.contains(&"firefox".to_string()));
    assert!(mp3_args.contains(&"--rm-cache-dir".to_string()));
    assert!(mp3_args.contains(&"--newline".to_string()));
}

#[test]
fn detects_http_403_and_auth_required_errors() {
    assert!(is_http_403_error(
        "ERROR: unable to download video data: HTTP Error 403: Forbidden"
    ));
    assert!(!is_http_403_error("ERROR: Video unavailable"));
    assert!(is_auth_required_error(
        "ERROR: [youtube] abc: Sign in to confirm you're not a bot."
    ));
    assert!(!is_auth_required_error("ERROR: Video unavailable"));
}

#[test]
fn resolves_auth_options_cli_precedence_and_validation() {
    let mut env_browser = HashMap::new();
    env_browser.insert(
        "MSCFETCH_COOKIES_FROM_BROWSER".to_string(),
        "firefox".to_string(),
    );
    let res = resolve_auth_options(None, None, &env_browser).unwrap();
    assert_eq!(res.cookies, None);
    assert_eq!(res.cookies_from_browser.as_deref(), Some("firefox"));

    let mut env_bad_cookies = HashMap::new();
    env_bad_cookies.insert(
        "MSCFETCH_COOKIES".to_string(),
        "nonexistent-env-cookies.txt".to_string(),
    );
    let res2 = resolve_auth_options(None, Some("firefox"), &env_bad_cookies).unwrap();
    assert_eq!(res2.cookies, None);
    assert_eq!(res2.cookies_from_browser.as_deref(), Some("firefox"));

    assert!(resolve_auth_options(Some(""), None, &env_browser)
        .unwrap_err()
        .contains("Empty path"));
    assert!(
        resolve_auth_options(Some("a.txt"), Some("firefox"), &HashMap::new())
            .unwrap_err()
            .contains("Cannot combine")
    );
    assert!(resolve_auth_options(
        Some("nonexistent-cookies-file-12345.txt"),
        None,
        &HashMap::new()
    )
    .unwrap_err()
    .contains("Cookies file not found"));
}

#[test]
fn detects_direct_urls_and_rejects_domain_like_queries() {
    assert!(is_direct_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
    assert!(is_direct_url("youtu.be/dQw4w9WgXcQ"));
    assert!(is_direct_url("https://youtu.be/a https://youtu.be/b"));
    assert!(!is_direct_url("will.i.am"));
    assert!(!is_direct_url("last.fm top hits"));
    assert!(!is_direct_url("best songs on youtube.com/watch"));
}

#[test]
fn extracts_and_normalizes_urls_wrapped_in_punctuation() {
    let urls = extract_urls("(https://youtu.be/abc), www.youtube.com/watch?v=123.");
    assert_eq!(
        urls,
        vec![
            "https://youtu.be/abc".to_string(),
            "https://www.youtube.com/watch?v=123".to_string(),
        ]
    );
}

#[test]
fn decodes_html_entities_safely_without_panicking() {
    assert_eq!(
        clean_html_entities("Rock &amp; Roll &#x27;99 &#39;Live&#39;"),
        "Rock & Roll '99 'Live'"
    );
    assert_eq!(
        clean_html_entities("Bad &#99999999; &#x110000; &#xD800; &#57343;"),
        "Bad &#99999999; &#x110000; &#xD800; &#57343;"
    );
}

#[test]
fn xvid_numbering_and_existing_file_lookup() {
    let tmp = tempdir().unwrap();
    assert_eq!(find_next_file_number(tmp.path()), 1);
    fs::write(tmp.path().join("12-first.avi"), "").unwrap();
    fs::write(tmp.path().join("46-second.avi"), "").unwrap();
    fs::write(tmp.path().join("notes.txt"), "").unwrap();
    assert_eq!(find_next_file_number(tmp.path()), 47);
    assert_eq!(
        find_existing_numbered_file(tmp.path(), "first", "avi"),
        Some(tmp.path().join("12-first.avi"))
    );
    assert_eq!(
        find_existing_numbered_file(tmp.path(), "missing", "avi"),
        None
    );
}

#[test]
fn builds_xvid_ffmpeg_args_with_yuv420p_and_even_dimensions() {
    let args = build_xvid_ffmpeg_args(Path::new("in.mp4"), Path::new("out.avi"), false, None);
    assert!(args.contains(&"-pix_fmt".to_string()));
    assert!(args.contains(&"yuv420p".to_string()));
    assert!(args.contains(&"scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string()));
}

#[tokio::test]
async fn convert_directory_skips_already_numbered_avi_without_duplicates() {
    let tmp_in = tempdir().unwrap();
    let tmp_out = tempdir().unwrap();
    fs::write(tmp_in.path().join("song.mp4"), "dummy").unwrap();
    fs::write(tmp_out.path().join("12-song.avi"), "existing").unwrap();

    let summary = convert_directory_to_xvid(
        tmp_in.path(),
        tmp_out.path(),
        &ConvertDirOptions {
            numbered: true,
            overwrite: false,
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();

    assert_eq!(summary.total, 1);
    assert_eq!(summary.skipped, 1);
    assert_eq!(summary.succeeded, 0);
    assert_eq!(summary.failed, 0);
    assert_eq!(
        summary.results[0].output_filename.as_deref(),
        Some("12-song.avi")
    );
    assert!(!tmp_out.path().join("13-song.avi").exists());
}

#[test]
fn parses_yt_dlp_progress_lines() {
    let parsed = parse_yt_dlp_progress_line("[download]  42.5% of 4.12MiB at 2.10MiB/s ETA 00:02");
    assert_eq!(
        parsed,
        Some(ProgressMetrics {
            percent: 42.5,
            speed: Some("2.10MiB/s".to_string()),
            eta: Some("00:02".to_string()),
        })
    );
    assert_eq!(
        parse_yt_dlp_progress_line("[ffmpeg] Destination: test.mp3"),
        None
    );
}

#[test]
fn parses_sha256_sums_and_24h_update_stamp() {
    let fake_hash = "a".repeat(64);
    let sums = format!("{fake_hash}  yt-dlp.exe\n");
    assert_eq!(parse_sha256_for_asset(&sums, "yt-dlp.exe"), Some(fake_hash));
    assert_eq!(parse_sha256_for_asset(&sums, "missing"), None);

    let tmp = tempdir().unwrap();
    let stamp = tmp.path().join("stamp.json");
    assert!(should_check_yt_dlp_update(100_000, &stamp));
    fs::write(&stamp, r#"{"lastCheck":100000}"#).unwrap();
    assert!(!should_check_yt_dlp_update(100_500, &stamp));
    assert!(should_check_yt_dlp_update(100_000 + 86_400, &stamp));
}

#[tokio::test]
async fn terminates_timed_out_and_canceled_child_processes_cleanly() {
    #[cfg(windows)]
    let (prog, args) = (
        "node",
        vec!["-e".to_string(), "setTimeout(() => {}, 5000)".to_string()],
    );
    #[cfg(not(windows))]
    let (prog, args) = ("sleep", vec!["5".to_string()]);

    let err = run_tracked_command(
        prog,
        &args,
        RunOptions {
            timeout: Some(Duration::from_millis(200)),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(err.timed_out);
    assert_eq!(get_active_child_count(), 0);

    let token = CancellationToken::new();
    let token_clone = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        token_clone.cancel();
    });
    let err2 = run_tracked_command(
        prog,
        &args,
        RunOptions {
            cancel_token: Some(token),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(err2.aborted);
    assert_eq!(get_active_child_count(), 0);
}
