pub mod state;
pub mod theme;
pub mod ui;

use crate::tui::state::{
    ActiveTab, AppState, ConvertItem, ConvertItemStatus, ConverterField, DownloadItem, ModalField,
    SearchFocus, TrackDownloadStatus,
};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use mscfetch_core::converter::{convert_directory_to_xvid, ConvertDirOptions};
use mscfetch_core::download::{download_batch, DownloadOptions};
use mscfetch_core::env::{
    auto_update_yt_dlp, get_ffmpeg_install_command, is_ffmpeg_installed,
    resolve_auth_options_from_process_env, should_check_yt_dlp_update, update_stamp_path,
};
use mscfetch_core::model::{
    quality_max_height, ConvertSummary, ConvertUpdate, DownloadResult, DownloadUpdate, FailedUrl,
    Format, Track,
};
use mscfetch_core::paths::get_download_dir;
use mscfetch_core::search::{is_direct_url, search_tracks, SearchOptions};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

enum BgEvent {
    YtDlpUpdated(String),
    SearchFinished(Result<(Vec<Track>, Vec<FailedUrl>), String>),
    DownloadUpdate(DownloadUpdate),
    DownloadBatchDone(Vec<DownloadResult>),
    ConvertUpdate(ConvertUpdate),
    ConvertDone(Result<ConvertSummary, String>),
}

fn rect_contains(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x
        && col < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

pub async fn run_tui(
    output_dir: Option<PathBuf>,
    cookies: Option<String>,
    cookies_from_browser: Option<String>,
) -> Result<(), String> {
    let auth =
        resolve_auth_options_from_process_env(cookies.as_deref(), cookies_from_browser.as_deref())?;
    let target_dir =
        get_download_dir(output_dir.as_deref()).map_err(|e| format!("Output dir error: {e}"))?;
    let ffmpeg_ok = is_ffmpeg_installed();
    let ffmpeg_cmd = get_ffmpeg_install_command().to_string();

    let mut state = AppState::new(target_dir, auth, ffmpeg_ok, ffmpeg_cmd);

    // Install panic hook to always restore terminal
    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
        orig_hook(info);
    }));

    enable_raw_mode().map_err(|e| e.to_string())?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture).map_err(|e| e.to_string())?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).map_err(|e| e.to_string())?;

    let (tx, mut rx) = mpsc::unbounded_channel::<BgEvent>();
    let mut active_cancel: Option<CancellationToken> = None;

    // Background 24h yt-dlp update check
    let stamp = update_stamp_path();
    if should_check_yt_dlp_update(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        &stamp,
    ) {
        let tx_upd = tx.clone();
        tokio::spawn(async move {
            let outcome = auto_update_yt_dlp(false, &stamp).await;
            if outcome.updated {
                let _ = tx_upd.send(BgEvent::YtDlpUpdated(
                    "yt-dlp updated to the latest version.".to_string(),
                ));
            }
        });
    }

    let loop_res =
        run_event_loop(&mut terminal, &mut state, &tx, &mut rx, &mut active_cancel).await;

    // Cancel any active child processes cleanly on exit
    if let Some(tok) = active_cancel.take() {
        tok.cancel();
    }

    let _ = disable_raw_mode();
    let _ = execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    );
    let _ = terminal.show_cursor();

    loop_res
}

async fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    tx: &mpsc::UnboundedSender<BgEvent>,
    rx: &mut mpsc::UnboundedReceiver<BgEvent>,
    active_cancel: &mut Option<CancellationToken>,
) -> Result<(), String> {
    let mut tick_interval = tokio::time::interval(Duration::from_millis(80));

    while !state.should_quit {
        terminal
            .draw(|f| ui::render(f, state))
            .map_err(|e| e.to_string())?;

        // Drain all pending background messages
        while let Ok(msg) = rx.try_recv() {
            handle_bg_event(state, msg, active_cancel);
        }

        // Poll terminal input non-blockingly for up to 50ms
        if event::poll(Duration::from_millis(50)).map_err(|e| e.to_string())? {
            match event::read().map_err(|e| e.to_string())? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    if state.show_ffmpeg_modal {
                        if handle_ffmpeg_modal_key(terminal, state, key)? {
                            continue;
                        }
                    } else {
                        handle_key_event(state, key, tx, active_cancel);
                    }
                }
                Event::Mouse(mouse)
                    if !state.show_download_modal
                        && !state.show_help_modal
                        && !state.show_ffmpeg_modal =>
                {
                    handle_mouse_event(state, mouse);
                }
                _ => {}
            }
        } else {
            tick_interval.tick().await;
            state.spinner_tick = state.spinner_tick.wrapping_add(1);
        }
    }

    Ok(())
}

fn handle_ffmpeg_modal_key(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut AppState,
    key: KeyEvent,
) -> Result<bool, String> {
    match key.code {
        KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
            state.show_ffmpeg_modal = false;
            state.set_status(
                "FFmpeg not installed; audio/video conversion may fail until installed.",
                true,
            );
            Ok(true)
        }
        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
            state.show_ffmpeg_modal = false;
            // Temporarily leave raw/alt screen to run OS package manager interactively
            let _ = disable_raw_mode();
            let _ = execute!(
                terminal.backend_mut(),
                LeaveAlternateScreen,
                DisableMouseCapture
            );
            println!("\nInstalling FFmpeg via: {}\n", state.ffmpeg_install_cmd);

            let status = if cfg!(windows) {
                std::process::Command::new("cmd")
                    .args(["/C", &state.ffmpeg_install_cmd])
                    .status()
            } else {
                std::process::Command::new("sh")
                    .args(["-c", &state.ffmpeg_install_cmd])
                    .status()
            };

            let _ = enable_raw_mode();
            let _ = execute!(
                terminal.backend_mut(),
                EnterAlternateScreen,
                EnableMouseCapture
            );
            let _ = terminal.clear();

            match status {
                Ok(s) if s.success() => {
                    if is_ffmpeg_installed() {
                        state.set_status("FFmpeg installed successfully!", false);
                    } else {
                        state.set_status(
                            "FFmpeg installed! Restart your terminal if PATH has not refreshed yet.",
                            false,
                        );
                    }
                }
                _ => {
                    state.set_status(
                        format!(
                            "Automatic FFmpeg install failed. Run manually: {}",
                            state.ffmpeg_install_cmd
                        ),
                        true,
                    );
                }
            }
            Ok(true)
        }
        _ => Ok(true),
    }
}

fn handle_bg_event(
    state: &mut AppState,
    msg: BgEvent,
    active_cancel: &mut Option<CancellationToken>,
) {
    match msg {
        BgEvent::YtDlpUpdated(msg) => {
            state.set_status(msg, false);
        }
        BgEvent::SearchFinished(res) => {
            state.is_searching = false;
            *active_cancel = None;
            match res {
                Ok((tracks, failed_urls)) => {
                    let count = tracks.len();
                    state.results = tracks;
                    state.results_cursor = 0;
                    state.filter_input.clear();
                    if count == 0 {
                        state.set_status("No tracks found for your query or URL.", true);
                    } else {
                        state.search_focus = SearchFocus::ResultsList;
                        let warn = if failed_urls.is_empty() {
                            String::new()
                        } else {
                            format!(" ({} URL(s) failed)", failed_urls.len())
                        };
                        state.set_status(
                            format!(
                                "Found {count} track(s){warn}. Space/d to queue, D to download."
                            ),
                            false,
                        );
                    }
                }
                Err(err) => {
                    state.set_status(format!("Search failed: {err}"), true);
                }
            }
        }
        BgEvent::DownloadUpdate(upd) => match upd {
            DownloadUpdate::Started { index, .. } => {
                if let Some(item) = state.download_items.get_mut(index) {
                    item.status = TrackDownloadStatus::Downloading {
                        percent: 0.0,
                        speed: None,
                        eta: None,
                    };
                }
            }
            DownloadUpdate::Progress {
                index, progress, ..
            } => {
                if let Some(item) = state.download_items.get_mut(index) {
                    item.status = TrackDownloadStatus::Downloading {
                        percent: progress.percent,
                        speed: progress.speed,
                        eta: progress.eta,
                    };
                }
            }
            DownloadUpdate::Converting { index, .. } => {
                if let Some(item) = state.download_items.get_mut(index) {
                    item.status = TrackDownloadStatus::Converting;
                }
            }
            DownloadUpdate::Completed { index, result, .. } => {
                if let Some(item) = state.download_items.get_mut(index) {
                    if result.success && result.skipped {
                        item.status = TrackDownloadStatus::Skipped {
                            path: result.path.unwrap_or_default(),
                        };
                    } else if result.success {
                        item.status = TrackDownloadStatus::Done {
                            path: result.path.unwrap_or_default(),
                        };
                    } else {
                        item.status = TrackDownloadStatus::Failed {
                            error: result
                                .error
                                .unwrap_or_else(|| "Download failed".to_string()),
                        };
                    }
                }
            }
        },
        BgEvent::DownloadBatchDone(results) => {
            state.is_downloading = false;
            *active_cancel = None;
            let done = results.iter().filter(|r| r.success && !r.skipped).count();
            let skipped = results.iter().filter(|r| r.success && r.skipped).count();
            let failed = results.iter().filter(|r| !r.success).count();
            if failed == 0 {
                state.queue.clear();
                state.queue_cursor = 0;
                state.set_status(
                    format!(
                        "Batch finished: {done} downloaded, {skipped} skipped. Saved to {}",
                        state.output_dir.display()
                    ),
                    false,
                );
            } else {
                state.set_status(
                    format!(
                        "Batch finished: {done} downloaded, {skipped} skipped, {failed} failed. Press r to retry failed."
                    ),
                    true,
                );
            }
        }
        BgEvent::ConvertUpdate(upd) => match upd {
            ConvertUpdate::Started {
                total,
                filename,
                output_path,
                ..
            } => {
                state.converter.total_files = total;
                let out_name = PathBuf::from(&output_path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or(output_path);
                state.converter.items.push(ConvertItem {
                    filename,
                    output_filename: out_name,
                    status: ConvertItemStatus::Converting,
                });
            }
            ConvertUpdate::Completed {
                index,
                output_filename,
                result,
                ..
            } => {
                state.converter.completed_files += 1;
                if let Some(item) = state.converter.items.get_mut(index) {
                    item.output_filename = output_filename;
                    item.status = if result.success && result.skipped {
                        ConvertItemStatus::Skipped
                    } else if result.success {
                        ConvertItemStatus::Done
                    } else {
                        ConvertItemStatus::Failed(
                            result.error.unwrap_or_else(|| "Failed".to_string()),
                        )
                    };
                }
            }
        },
        BgEvent::ConvertDone(res) => {
            state.converter.is_converting = false;
            *active_cancel = None;
            match res {
                Ok(summary) => {
                    if summary.total == 0 {
                        state.set_status(
                            format!("No .mp4 files found in {}.", summary.input_dir),
                            true,
                        );
                    } else {
                        state.set_status(
                            format!(
                                "Xvid conversion done: {} converted, {} skipped, {} failed -> {}",
                                summary.succeeded,
                                summary.skipped,
                                summary.failed,
                                summary.output_dir
                            ),
                            summary.failed > 0,
                        );
                    }
                }
                Err(err) => {
                    state.set_status(format!("Conversion error: {err}"), true);
                }
            }
        }
    }
}

fn handle_key_event(
    state: &mut AppState,
    key: KeyEvent,
    tx: &mpsc::UnboundedSender<BgEvent>,
    active_cancel: &mut Option<CancellationToken>,
) {
    // Ctrl+C always cancels active task or quits
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        if let Some(tok) = active_cancel.take() {
            tok.cancel();
            state.set_status("Canceling active operation...", true);
        } else {
            state.should_quit = true;
        }
        return;
    }

    if state.show_help_modal {
        if matches!(
            key.code,
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q')
        ) {
            state.show_help_modal = false;
        }
        return;
    }

    if state.show_download_modal {
        handle_download_modal_key(state, key, tx, active_cancel);
        return;
    }

    let is_typing = (state.active_tab == ActiveTab::SearchQueue
        && matches!(
            state.search_focus,
            SearchFocus::SearchInput | SearchFocus::FilterInput
        ))
        || (state.active_tab == ActiveTab::Converter && state.converter.editing);

    if !is_typing {
        match key.code {
            KeyCode::Char('q') => {
                state.should_quit = true;
                return;
            }
            KeyCode::Char('?') => {
                state.show_help_modal = true;
                return;
            }
            KeyCode::Char('1') => {
                state.active_tab = ActiveTab::SearchQueue;
                return;
            }
            KeyCode::Char('2') => {
                state.active_tab = ActiveTab::Downloads;
                return;
            }
            KeyCode::Char('3') => {
                state.active_tab = ActiveTab::Converter;
                return;
            }
            _ => {}
        }
    }

    match state.active_tab {
        ActiveTab::SearchQueue => handle_search_tab_key(state, key, tx, active_cancel),
        ActiveTab::Downloads => handle_downloads_tab_key(state, key, tx, active_cancel),
        ActiveTab::Converter => handle_converter_tab_key(state, key, tx, active_cancel),
    }
}

fn handle_search_tab_key(
    state: &mut AppState,
    key: KeyEvent,
    tx: &mpsc::UnboundedSender<BgEvent>,
    active_cancel: &mut Option<CancellationToken>,
) {
    match state.search_focus {
        SearchFocus::SearchInput => match key.code {
            KeyCode::Esc => {
                if state.is_searching {
                    if let Some(tok) = active_cancel.take() {
                        tok.cancel();
                    }
                    state.is_searching = false;
                    state.set_status("Search canceled.", true);
                } else {
                    state.search_focus = SearchFocus::ResultsList;
                }
            }
            KeyCode::Tab => {
                state.search_focus = SearchFocus::ResultsList;
            }
            KeyCode::Enter => {
                let query = state.search_input.trim().to_string();
                if query.is_empty() || state.is_searching {
                    return;
                }
                state.is_searching = true;
                let msg = if is_direct_url(&query) {
                    "Fetching media from URL(s)..."
                } else {
                    "Searching YouTube (up to 25 results)..."
                };
                state.set_status(msg, false);
                let token = CancellationToken::new();
                *active_cancel = Some(token.clone());
                let auth = state.auth.clone();
                let tx_s = tx.clone();
                tokio::spawn(async move {
                    let res = search_tracks(
                        &query,
                        25,
                        &SearchOptions {
                            max_results: None,
                            timeout: None,
                            auth,
                            cancel_token: Some(token),
                        },
                    )
                    .await
                    .map(|o| (o.tracks, o.failed_urls))
                    .map_err(|e| e.message);
                    let _ = tx_s.send(BgEvent::SearchFinished(res));
                });
            }
            KeyCode::Backspace => {
                state.search_input.pop();
            }
            KeyCode::Char(c) => {
                state.search_input.push(c);
            }
            _ => {}
        },
        SearchFocus::FilterInput => match key.code {
            KeyCode::Esc => {
                state.filter_input.clear();
                state.results_cursor = 0;
                state.search_focus = SearchFocus::ResultsList;
            }
            KeyCode::Enter => {
                state.search_focus = SearchFocus::ResultsList;
            }
            KeyCode::Backspace => {
                state.filter_input.pop();
                state.results_cursor = 0;
            }
            KeyCode::Char(c) => {
                state.filter_input.push(c);
                state.results_cursor = 0;
            }
            _ => {}
        },
        SearchFocus::ResultsList => match key.code {
            KeyCode::Char('s') => state.search_focus = SearchFocus::SearchInput,
            KeyCode::Char('/') => state.search_focus = SearchFocus::FilterInput,
            KeyCode::Tab => state.search_focus = SearchFocus::QueueList,
            KeyCode::Esc => {
                if !state.filter_input.is_empty() {
                    state.filter_input.clear();
                    state.results_cursor = 0;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let len = state.filtered_result_indices().len();
                if len > 0 {
                    state.results_cursor = (state.results_cursor + 1) % len;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let len = state.filtered_result_indices().len();
                if len > 0 {
                    state.results_cursor = state.results_cursor.checked_sub(1).unwrap_or(len - 1);
                }
            }
            KeyCode::Char(' ') | KeyCode::Char('d') | KeyCode::Enter => {
                let indices = state.filtered_result_indices();
                if let Some(&orig_idx) = indices.get(state.results_cursor) {
                    let track = state.results[orig_idx].clone();
                    let title = track.title.clone();
                    let added = state.toggle_track_in_queue(track);
                    state.set_status(
                        if added {
                            format!("Added to queue: {title}")
                        } else {
                            format!("Removed from queue: {title}")
                        },
                        false,
                    );
                }
            }
            KeyCode::Char('a') => {
                let indices = state.filtered_result_indices();
                let mut added_count = 0;
                for orig_idx in indices {
                    let track = state.results[orig_idx].clone();
                    if !state.is_in_queue(&track) {
                        state.queue.push(track);
                        added_count += 1;
                    }
                }
                state.set_status(
                    format!(
                        "Added {added_count} track(s) to queue. Total: {}",
                        state.queue.len()
                    ),
                    false,
                );
            }
            KeyCode::Char('D') => {
                if state.queue.is_empty() {
                    state.set_status("Queue is empty. Add tracks first with Space/d.", true);
                } else {
                    state.show_download_modal = true;
                    state.download_modal.focus = ModalField::Format;
                }
            }
            _ => {}
        },
        SearchFocus::QueueList => match key.code {
            KeyCode::Char('s') => state.search_focus = SearchFocus::SearchInput,
            KeyCode::Tab | KeyCode::Esc => state.search_focus = SearchFocus::ResultsList,
            KeyCode::Down | KeyCode::Char('j') => {
                if !state.queue.is_empty() {
                    state.queue_cursor = (state.queue_cursor + 1) % state.queue.len();
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if !state.queue.is_empty() {
                    state.queue_cursor = state
                        .queue_cursor
                        .checked_sub(1)
                        .unwrap_or(state.queue.len() - 1);
                }
            }
            KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => {
                if !state.queue.is_empty() {
                    let removed = state.queue.remove(state.queue_cursor);
                    if state.queue_cursor >= state.queue.len() && state.queue_cursor > 0 {
                        state.queue_cursor -= 1;
                    }
                    state.set_status(format!("Removed from queue: {}", removed.title), false);
                }
            }
            KeyCode::Char('c') => {
                state.queue.clear();
                state.queue_cursor = 0;
                state.set_status("Queue cleared.", false);
            }
            KeyCode::Char('D') | KeyCode::Enter => {
                if state.queue.is_empty() {
                    state.set_status("Queue is empty. Add tracks first.", true);
                } else {
                    state.show_download_modal = true;
                    state.download_modal.focus = ModalField::Format;
                }
            }
            _ => {}
        },
    }
}

fn handle_download_modal_key(
    state: &mut AppState,
    key: KeyEvent,
    tx: &mpsc::UnboundedSender<BgEvent>,
    active_cancel: &mut Option<CancellationToken>,
) {
    match key.code {
        KeyCode::Esc => {
            state.show_download_modal = false;
            state.set_status("Download options canceled.", false);
        }
        KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
            state.download_modal.next_field();
        }
        KeyCode::Up | KeyCode::Char('k') => {
            state.download_modal.prev_field();
        }
        KeyCode::Left | KeyCode::Char('h') => match state.download_modal.focus {
            ModalField::Format => {
                let next = (state.download_modal.format_idx + 2) % 3;
                state.download_modal.set_format(next);
            }
            ModalField::Quality => state.download_modal.cycle_quality(-1),
            ModalField::Numbered => state.download_modal.numbered = !state.download_modal.numbered,
            ModalField::Overwrite => {
                state.download_modal.overwrite = !state.download_modal.overwrite;
            }
            ModalField::StartButton => {}
        },
        KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => {
            match state.download_modal.focus {
                ModalField::Format => {
                    let next = (state.download_modal.format_idx + 1) % 3;
                    state.download_modal.set_format(next);
                }
                ModalField::Quality => state.download_modal.cycle_quality(1),
                ModalField::Numbered => {
                    state.download_modal.numbered = !state.download_modal.numbered;
                }
                ModalField::Overwrite => {
                    state.download_modal.overwrite = !state.download_modal.overwrite;
                }
                ModalField::StartButton => {
                    start_download_batch(state, state.queue.clone(), tx, active_cancel);
                }
            }
        }
        KeyCode::Enter => {
            start_download_batch(state, state.queue.clone(), tx, active_cancel);
        }
        _ => {}
    }
}

fn start_download_batch(
    state: &mut AppState,
    tracks: Vec<Track>,
    tx: &mpsc::UnboundedSender<BgEvent>,
    active_cancel: &mut Option<CancellationToken>,
) {
    if tracks.is_empty() || state.is_downloading {
        return;
    }
    let fmt = state.download_modal.format();
    let quality = state.download_modal.quality().to_string();
    let numbered = state.download_modal.numbered;
    let overwrite = state.download_modal.overwrite;

    state.show_download_modal = false;
    state.active_tab = ActiveTab::Downloads;
    state.is_downloading = true;
    state.last_download_format = fmt;
    state.last_download_quality = quality.clone();
    state.last_download_numbered = numbered;
    state.last_download_overwrite = overwrite;

    state.download_items = tracks
        .iter()
        .map(|t| DownloadItem {
            track: t.clone(),
            format: fmt,
            quality: quality.clone(),
            status: TrackDownloadStatus::Queued,
        })
        .collect();
    state.download_cursor = 0;

    state.set_status(
        format!(
            "Downloading {} track(s) as {} ({quality})...",
            tracks.len(),
            fmt.as_str().to_uppercase()
        ),
        false,
    );

    let token = CancellationToken::new();
    *active_cancel = Some(token.clone());

    let opts = DownloadOptions {
        format: fmt,
        quality,
        output_dir: Some(state.output_dir.clone()),
        overwrite,
        numbered,
        timeout: None,
        concurrency: 2,
        batch_delay_ms: None,
        auth: state.auth.clone(),
        cancel_token: Some(token),
    };

    let tx_dl = tx.clone();
    tokio::spawn(async move {
        let tx_cb = tx_dl.clone();
        let cb = Arc::new(move |upd: DownloadUpdate| {
            let _ = tx_cb.send(BgEvent::DownloadUpdate(upd));
        });
        let results = download_batch(&tracks, &opts, Some(cb)).await;
        let _ = tx_dl.send(BgEvent::DownloadBatchDone(results));
    });
}

fn handle_downloads_tab_key(
    state: &mut AppState,
    key: KeyEvent,
    tx: &mpsc::UnboundedSender<BgEvent>,
    active_cancel: &mut Option<CancellationToken>,
) {
    match key.code {
        KeyCode::Down | KeyCode::Char('j') => {
            if !state.download_items.is_empty() {
                state.download_cursor = (state.download_cursor + 1) % state.download_items.len();
            }
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if !state.download_items.is_empty() {
                state.download_cursor = state
                    .download_cursor
                    .checked_sub(1)
                    .unwrap_or(state.download_items.len() - 1);
            }
        }
        KeyCode::Esc => {
            if state.is_downloading {
                if let Some(tok) = active_cancel.take() {
                    tok.cancel();
                }
                state.set_status("Canceling active downloads...", true);
            }
        }
        KeyCode::Char('r') => {
            if state.is_downloading {
                return;
            }
            let failed_tracks: Vec<Track> = state
                .download_items
                .iter()
                .filter(|i| matches!(i.status, TrackDownloadStatus::Failed { .. }))
                .map(|i| i.track.clone())
                .collect();
            if failed_tracks.is_empty() {
                state.set_status("No failed tracks to retry.", false);
            } else {
                start_download_batch(state, failed_tracks, tx, active_cancel);
            }
        }
        _ => {}
    }
}

fn handle_converter_tab_key(
    state: &mut AppState,
    key: KeyEvent,
    tx: &mpsc::UnboundedSender<BgEvent>,
    active_cancel: &mut Option<CancellationToken>,
) {
    let conv = &mut state.converter;
    if conv.editing {
        match key.code {
            KeyCode::Esc | KeyCode::Enter => {
                conv.editing = false;
            }
            KeyCode::Backspace => match conv.focus {
                ConverterField::InputDir => {
                    conv.input_dir.pop();
                }
                ConverterField::OutputDir => {
                    conv.output_dir.pop();
                }
                _ => {}
            },
            KeyCode::Char(c) => match conv.focus {
                ConverterField::InputDir => conv.input_dir.push(c),
                ConverterField::OutputDir => conv.output_dir.push(c),
                _ => {}
            },
            _ => {}
        }
        return;
    }

    match key.code {
        KeyCode::Esc => {
            if conv.is_converting {
                if let Some(tok) = active_cancel.take() {
                    tok.cancel();
                }
                state.set_status("Canceling Xvid conversion...", true);
            }
        }
        KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
            conv.focus = match conv.focus {
                ConverterField::InputDir => ConverterField::OutputDir,
                ConverterField::OutputDir => ConverterField::Quality,
                ConverterField::Quality => ConverterField::Numbered,
                ConverterField::Numbered => ConverterField::Overwrite,
                ConverterField::Overwrite => ConverterField::StartButton,
                ConverterField::StartButton => ConverterField::InputDir,
            };
        }
        KeyCode::Up | KeyCode::Char('k') => {
            conv.focus = match conv.focus {
                ConverterField::InputDir => ConverterField::StartButton,
                ConverterField::OutputDir => ConverterField::InputDir,
                ConverterField::Quality => ConverterField::OutputDir,
                ConverterField::Numbered => ConverterField::Quality,
                ConverterField::Overwrite => ConverterField::Numbered,
                ConverterField::StartButton => ConverterField::Overwrite,
            };
        }
        KeyCode::Left | KeyCode::Char('h') => {
            if conv.focus == ConverterField::Quality {
                let len = Format::Avi.valid_qualities().len();
                conv.quality_idx = (conv.quality_idx + len - 1) % len;
            }
        }
        KeyCode::Right | KeyCode::Char('l') => {
            if conv.focus == ConverterField::Quality {
                let len = Format::Avi.valid_qualities().len();
                conv.quality_idx = (conv.quality_idx + 1) % len;
            }
        }
        KeyCode::Enter | KeyCode::Char(' ') => match conv.focus {
            ConverterField::InputDir | ConverterField::OutputDir => {
                conv.editing = true;
            }
            ConverterField::Quality => {
                let len = Format::Avi.valid_qualities().len();
                conv.quality_idx = (conv.quality_idx + 1) % len;
            }
            ConverterField::Numbered => conv.numbered = !conv.numbered,
            ConverterField::Overwrite => conv.overwrite = !conv.overwrite,
            ConverterField::StartButton => {
                if conv.is_converting {
                    return;
                }
                let in_dir = PathBuf::from(conv.input_dir.trim());
                let out_dir = PathBuf::from(conv.output_dir.trim());
                let max_height = quality_max_height(conv.quality_value());
                let numbered = conv.numbered;
                let overwrite = conv.overwrite;

                conv.is_converting = true;
                conv.items.clear();
                conv.total_files = 0;
                conv.completed_files = 0;

                state.set_status(
                    format!(
                        "Converting MP4s in {} -> {}...",
                        in_dir.display(),
                        out_dir.display()
                    ),
                    false,
                );

                let token = CancellationToken::new();
                *active_cancel = Some(token.clone());

                let tx_c = tx.clone();
                tokio::spawn(async move {
                    let tx_cb = tx_c.clone();
                    let cb = Arc::new(move |upd: ConvertUpdate| {
                        let _ = tx_cb.send(BgEvent::ConvertUpdate(upd));
                    });
                    let res = convert_directory_to_xvid(
                        &in_dir,
                        &out_dir,
                        &ConvertDirOptions {
                            numbered,
                            overwrite,
                            max_height,
                            timeout: None,
                            cancel_token: Some(token),
                        },
                        Some(cb),
                    )
                    .await;
                    let _ = tx_c.send(BgEvent::ConvertDone(res));
                });
            }
        },
        _ => {}
    }
}

fn handle_mouse_event(state: &mut AppState, mouse: MouseEvent) {
    let col = mouse.column;
    let row = mouse.row;
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            // Check tab clicks
            if rect_contains(state.regions.tab_rects[0], col, row) {
                state.active_tab = ActiveTab::SearchQueue;
                return;
            }
            if rect_contains(state.regions.tab_rects[1], col, row) {
                state.active_tab = ActiveTab::Downloads;
                return;
            }
            if rect_contains(state.regions.tab_rects[2], col, row) {
                state.active_tab = ActiveTab::Converter;
                return;
            }

            if state.active_tab == ActiveTab::SearchQueue {
                if rect_contains(state.regions.search_input_rect, col, row) {
                    state.search_focus = SearchFocus::SearchInput;
                } else if rect_contains(state.regions.results_rect, col, row) {
                    state.search_focus = SearchFocus::ResultsList;
                    let rel_y = row.saturating_sub(state.regions.results_rect.y + 2) as usize;
                    let len = state.filtered_result_indices().len();
                    if rel_y < len {
                        state.results_cursor = rel_y;
                    }
                } else if rect_contains(state.regions.queue_rect, col, row) {
                    state.search_focus = SearchFocus::QueueList;
                    let rel_y = row.saturating_sub(state.regions.queue_rect.y + 1) as usize;
                    if rel_y < state.queue.len() {
                        state.queue_cursor = rel_y;
                    }
                }
            }
        }
        MouseEventKind::ScrollDown => match state.active_tab {
            ActiveTab::SearchQueue => match state.search_focus {
                SearchFocus::QueueList => {
                    if !state.queue.is_empty() {
                        state.queue_cursor = (state.queue_cursor + 1).min(state.queue.len() - 1);
                    }
                }
                _ => {
                    let len = state.filtered_result_indices().len();
                    if len > 0 {
                        state.results_cursor = (state.results_cursor + 1).min(len - 1);
                    }
                }
            },
            ActiveTab::Downloads => {
                if !state.download_items.is_empty() {
                    state.download_cursor =
                        (state.download_cursor + 1).min(state.download_items.len() - 1);
                }
            }
            ActiveTab::Converter => {}
        },
        MouseEventKind::ScrollUp => match state.active_tab {
            ActiveTab::SearchQueue => match state.search_focus {
                SearchFocus::QueueList => {
                    state.queue_cursor = state.queue_cursor.saturating_sub(1);
                }
                _ => {
                    state.results_cursor = state.results_cursor.saturating_sub(1);
                }
            },
            ActiveTab::Downloads => {
                state.download_cursor = state.download_cursor.saturating_sub(1);
            }
            ActiveTab::Converter => {}
        },
        _ => {}
    }
}
