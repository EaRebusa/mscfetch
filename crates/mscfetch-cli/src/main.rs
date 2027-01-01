mod headless;
mod tui;

use clap::Parser;
use mscfetch_core::SCHEMA_VERSION;
use serde_json::json;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser, Debug)]
#[command(
    name = "mscfetch",
    version = env!("CARGO_PKG_VERSION"),
    disable_version_flag = true,
    about = "Interactive terminal music search, batch downloader, and Xvid converter",
    long_about = "Run without arguments (or with -o <dir>) to launch the interactive terminal UI.\nPass a query, URL, or --convert <dir> to run in non-interactive (headless) mode."
)]
struct Cli {
    /// Positional search query or URL(s)
    #[arg(value_name = "QUERY_OR_URL")]
    positionals: Vec<String>,

    /// Search query or direct URL(s)
    #[arg(short = 'q', long = "query", value_name = "TEXT")]
    query: Option<String>,

    /// Output directory (default: ~/Downloads/MusicDownloads)
    #[arg(short = 'o', long = "output", value_name = "DIR")]
    output: Option<PathBuf>,

    /// Output format: mp3 | mp4 | avi (default: mp3)
    #[arg(short = 'f', long = "format", value_name = "FMT")]
    format: Option<String>,

    /// Quality tier (mp3: 320k..128k; mp4/avi: best, 1080p..360p)
    #[arg(short = 'Q', long = "quality", value_name = "TIER")]
    quality: Option<String>,

    /// Max tracks to download/return
    #[arg(short = 'n', long = "limit", value_name = "COUNT")]
    limit: Option<String>,

    /// Batch-convert all .mp4 files in <dir> to Xvid .avi
    #[arg(short = 'c', long = "convert", value_name = "DIR")]
    convert: Option<String>,

    /// Auto-number downloaded AVI files (e.g. 1-song.avi)
    #[arg(long = "numbered")]
    numbered: bool,

    /// Disable auto-numbering during --convert
    #[arg(long = "no-numbered")]
    no_numbered: bool,

    /// Return search results without downloading
    #[arg(long = "search-only")]
    search_only: bool,

    /// Overwrite existing files (default: skip existing)
    #[arg(long = "overwrite")]
    overwrite: bool,

    /// Per-operation timeout in seconds
    #[arg(long = "timeout", value_name = "SEC", allow_hyphen_values = true)]
    timeout: Option<String>,

    /// Max parallel downloads (default: 2)
    #[arg(long = "concurrency", value_name = "N", allow_hyphen_values = true)]
    concurrency: Option<String>,

    /// Path to Netscape cookies.txt (or env MSCFETCH_COOKIES)
    #[arg(long = "cookies", value_name = "FILE")]
    cookies: Option<String>,

    /// Browser profile for cookies (or env MSCFETCH_COOKIES_FROM_BROWSER)
    #[arg(long = "cookies-from-browser", value_name = "NAME")]
    cookies_from_browser: Option<String>,

    /// Output single machine-readable JSON object to stdout
    #[arg(long = "json")]
    json: bool,

    /// Stream newline-delimited JSON progress & summary events
    #[arg(long = "ndjson")]
    ndjson: bool,

    /// Force non-interactive mode
    #[arg(short = 'y', long = "yes")]
    yes: bool,

    /// Print version
    #[arg(short = 'v', short_alias = 'V', long = "version", action = clap::ArgAction::Version)]
    version: Option<bool>,
}

fn emit_cli_error(message: &str, want_structured: bool, error_code: &str, is_ndjson: bool) {
    if want_structured {
        let mut obj = json!({
            "schemaVersion": SCHEMA_VERSION,
            "success": false,
            "errorCode": error_code,
            "error": message,
        });
        if is_ndjson {
            obj.as_object_mut()
                .unwrap()
                .insert("event".to_string(), json!("error"));
        }
        println!("{obj}");
    } else {
        eprintln!("Error: {message}");
    }
}

#[tokio::main]
async fn main() {
    let raw_args: Vec<String> = std::env::args().collect();
    let raw_want_ndjson = raw_args.iter().any(|a| a == "--ndjson");
    let raw_want_json = raw_args.iter().any(|a| a == "--json");
    let raw_want_structured = raw_want_json || raw_want_ndjson;

    let cli = match Cli::try_parse_from(&raw_args) {
        Ok(c) => c,
        Err(err) => {
            use clap::error::ErrorKind;
            match err.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
                    let _ = err.print();
                    std::process::exit(0);
                }
                _ => {
                    emit_cli_error(
                        &err.to_string().trim().replace('\n', " "),
                        raw_want_structured,
                        "INVALID_ARGS",
                        raw_want_ndjson && !raw_want_json,
                    );
                    std::process::exit(1);
                }
            }
        }
    };

    let want_structured = cli.json || cli.ndjson;
    let is_ndjson = cli.ndjson;

    if cli.numbered && cli.no_numbered {
        emit_cli_error(
            "Cannot combine --numbered and --no-numbered.",
            want_structured,
            "INVALID_ARGS",
            is_ndjson,
        );
        std::process::exit(1);
    }

    if cli.json && cli.ndjson {
        emit_cli_error(
            "Cannot combine --json and --ndjson.",
            true,
            "INVALID_ARGS",
            false,
        );
        std::process::exit(1);
    }

    if cli.cookies.is_some() && cli.cookies_from_browser.is_some() {
        emit_cli_error(
            "Cannot combine --cookies and --cookies-from-browser.",
            want_structured,
            "INVALID_ARGS",
            is_ndjson,
        );
        std::process::exit(1);
    }

    let timeout = if let Some(ref raw_t) = cli.timeout {
        match raw_t.parse::<f64>() {
            Ok(secs) if secs.is_finite() && secs > 0.0 => {
                Some(Duration::from_millis((secs * 1000.0).round() as u64))
            }
            _ => {
                emit_cli_error(
                    &format!("Invalid timeout \"{raw_t}\". Expected a positive number of seconds."),
                    want_structured,
                    "INVALID_ARGS",
                    is_ndjson,
                );
                std::process::exit(1);
            }
        }
    } else {
        None
    };

    let concurrency = if let Some(ref raw_c) = cli.concurrency {
        match raw_c.parse::<usize>() {
            Ok(n) if n >= 1 => Some(n),
            _ => {
                emit_cli_error(
                    &format!("Invalid concurrency \"{raw_c}\". Expected a positive integer."),
                    want_structured,
                    "INVALID_ARGS",
                    is_ndjson,
                );
                std::process::exit(1);
            }
        }
    } else {
        None
    };

    if let Some(ref convert_dir) = cli.convert {
        let code = headless::run_convert_headless(headless::ConvertHeadlessArgs {
            input_dir: convert_dir.clone(),
            output_dir: cli.output.clone(),
            quality: cli.quality.clone(),
            numbered: !cli.no_numbered,
            overwrite: cli.overwrite,
            timeout,
            json: cli.json,
            ndjson: cli.ndjson,
        })
        .await;
        std::process::exit(code);
    }

    let positional_query = cli.positionals.join(" ").trim().to_string();
    let query = cli
        .query
        .clone()
        .or_else(|| (!positional_query.is_empty()).then_some(positional_query));

    let is_headless = query.is_some()
        || cli.yes
        || cli.json
        || cli.ndjson
        || cli.search_only
        || cli.format.is_some()
        || cli.quality.is_some()
        || cli.limit.is_some();

    if is_headless {
        let limit = if let Some(ref raw_l) = cli.limit {
            match raw_l.parse::<usize>() {
                Ok(n) if n >= 1 => Some(n),
                _ => {
                    emit_cli_error(
                        &format!("Invalid limit \"{raw_l}\". Expected a positive integer."),
                        want_structured,
                        "INVALID_ARGS",
                        is_ndjson,
                    );
                    std::process::exit(1);
                }
            }
        } else {
            None
        };

        let code = headless::run_headless(headless::HeadlessArgs {
            query,
            output_dir: cli.output,
            format: cli.format,
            quality: cli.quality,
            limit,
            search_only: cli.search_only,
            overwrite: cli.overwrite,
            numbered: cli.numbered,
            timeout,
            concurrency,
            cookies: cli.cookies,
            cookies_from_browser: cli.cookies_from_browser,
            json: cli.json,
            ndjson: cli.ndjson,
        })
        .await;
        std::process::exit(code);
    }

    if !std::io::stdin().is_terminal() {
        emit_cli_error(
            "No query provided and stdin is not a TTY. Pass a query/URL or --convert <dir> for headless mode.",
            want_structured,
            "INVALID_ARGS",
            is_ndjson,
        );
        std::process::exit(1);
    }

    if let Err(err) = tui::run_tui(cli.output, cli.cookies, cli.cookies_from_browser).await {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}
