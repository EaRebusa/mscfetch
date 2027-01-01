use crate::tui::state::{
    ActiveTab, AppState, ConvertItemStatus, ConverterField, ModalField, SearchFocus,
    TrackDownloadStatus,
};
use mscfetch_core::model::Format;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, Gauge, List, ListItem, ListState, Paragraph, Row, Table,
    TableState, Wrap,
};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub fn render(f: &mut Frame, state: &mut AppState) {
    let area = f.area();
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header bar
            Constraint::Min(10),   // Main content
            Constraint::Length(2), // Footer status + shortcuts
        ])
        .split(area);

    render_header(f, state, root[0]);

    match state.active_tab {
        ActiveTab::SearchQueue => render_search_queue_tab(f, state, root[1]),
        ActiveTab::Downloads => render_downloads_tab(f, state, root[1]),
        ActiveTab::Converter => render_converter_tab(f, state, root[1]),
    }

    render_footer(f, state, root[2]);

    if state.show_download_modal {
        render_download_modal(f, state, area);
    }
    if state.show_help_modal {
        render_help_modal(f, state, area);
    }
    if state.show_ffmpeg_modal {
        render_ffmpeg_modal(f, state, area);
    }
}

fn render_header(f: &mut Frame, state: &mut AppState, area: Rect) {
    let theme = state.theme;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.border_style(false));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(14), // Brand
            Constraint::Length(56), // Tabs
            Constraint::Min(10),    // Output path
            Constraint::Length(14), // Queue badge
        ])
        .split(inner);

    // Brand
    let brand = Paragraph::new(Line::from(vec![
        Span::styled(" MSCFETCH ", theme.title()),
        Span::styled("v2", theme.accent()),
    ]));
    f.render_widget(brand, cols[0]);

    // Tabs + mouse regions
    let tab_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(20),
            Constraint::Length(16),
            Constraint::Length(20),
        ])
        .split(cols[1]);
    state.regions.tab_rects = [tab_chunks[0], tab_chunks[1], tab_chunks[2]];

    let tab_defs = [
        (ActiveTab::SearchQueue, "[1] Search & Queue"),
        (ActiveTab::Downloads, "[2] Downloads"),
        (ActiveTab::Converter, "[3] Xvid Converter"),
    ];
    for (idx, (tab, label)) in tab_defs.iter().enumerate() {
        let active = state.active_tab == *tab;
        let style = if active {
            if theme.no_color {
                Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else {
                Style::default()
                    .fg(theme.cyan)
                    .bg(theme.highlight_bg)
                    .add_modifier(Modifier::BOLD)
            }
        } else {
            theme.muted_style()
        };
        let p = Paragraph::new(Line::from(Span::styled(format!(" {label} "), style)))
            .alignment(Alignment::Center);
        f.render_widget(p, tab_chunks[idx]);
    }

    // Output dir (truncated from start if needed)
    let path_str = state.output_dir.to_string_lossy().to_string();
    let max_w = cols[2].width.saturating_sub(4) as usize;
    let display_path = truncate_start(&path_str, max_w);
    let path_widget = Paragraph::new(Line::from(vec![
        Span::styled(" -> ", theme.muted_style()),
        Span::styled(display_path, theme.muted_style()),
    ]));
    f.render_widget(path_widget, cols[2]);

    // Queue badge
    let badge_text = format!("[{} queued]", state.queue.len());
    let badge_style = if state.queue.is_empty() {
        theme.muted_style()
    } else {
        theme.badge_ok()
    };
    let badge = Paragraph::new(Line::from(Span::styled(badge_text, badge_style)))
        .alignment(Alignment::Right);
    f.render_widget(badge, cols[3]);
}

fn render_search_queue_tab(f: &mut Frame, state: &mut AppState, area: Rect) {
    let theme = state.theme;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Smart search / URL bar
            Constraint::Min(6),    // Split pane: Results (60%) | Queue (40%)
        ])
        .split(area);

    // Search input bar
    state.regions.search_input_rect = rows[0];
    let search_focused = state.search_focus == SearchFocus::SearchInput;
    let search_title = if state.is_searching {
        format!(" {} Searching / Fetching... ", state.spinner_char())
    } else {
        " Search YouTube or Paste URL(s) [s to focus, Enter to search] ".to_string()
    };
    let search_block = Block::default()
        .title(Span::styled(
            search_title,
            if search_focused {
                theme.title()
            } else {
                theme.muted_style()
            },
        ))
        .borders(Borders::ALL)
        .border_style(theme.border_style(search_focused));

    let cursor_suffix = if search_focused { "▌" } else { "" };
    let search_display = if state.search_input.is_empty() && !search_focused {
        Span::styled(
            "Enter song title, artist, or YouTube/playlist URL...",
            theme.muted_style(),
        )
    } else {
        Span::styled(
            format!("{}{}", state.search_input, cursor_suffix),
            Style::default().fg(theme.text),
        )
    };
    let search_para = Paragraph::new(Line::from(search_display)).block(search_block);
    f.render_widget(search_para, rows[0]);

    // Split pane: 60% Results | 40% Queue
    let split = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(rows[1]);

    state.regions.results_rect = split[0];
    state.regions.queue_rect = split[1];

    // Left: Results table (+ optional live filter bar)
    let results_focused = matches!(
        state.search_focus,
        SearchFocus::ResultsList | SearchFocus::FilterInput
    );
    let filtered_indices = state.filtered_result_indices();

    let results_title = if state.search_focus == SearchFocus::FilterInput {
        format!(
            " Results ({}/{}) | Filter: {}▌ ",
            filtered_indices.len(),
            state.results.len(),
            state.filter_input
        )
    } else if !state.filter_input.is_empty() {
        format!(
            " Results ({}/{}) | Filter: {} [/ to edit] ",
            filtered_indices.len(),
            state.results.len(),
            state.filter_input
        )
    } else {
        format!(
            " Results ({}) [Space/d: queue, a: all, /: filter] ",
            state.results.len()
        )
    };

    let results_block = Block::default()
        .title(Span::styled(
            results_title,
            if results_focused {
                theme.title()
            } else {
                theme.muted_style()
            },
        ))
        .borders(Borders::ALL)
        .border_style(theme.border_style(results_focused));

    if filtered_indices.is_empty() {
        let empty_msg = if state.results.is_empty() {
            "No results yet. Type a query or URL above and press Enter."
        } else {
            "No results match the current filter. Press Esc to clear filter."
        };
        let empty = Paragraph::new(Span::styled(empty_msg, theme.muted_style()))
            .block(results_block)
            .wrap(Wrap { trim: true });
        f.render_widget(empty, split[0]);
    } else {
        let header = Row::new(vec![
            Cell::from("#").style(theme.accent()),
            Cell::from("Title").style(theme.accent()),
            Cell::from("Channel").style(theme.accent()),
            Cell::from("Dur").style(theme.accent()),
        ])
        .height(1);

        let table_rows: Vec<Row> = filtered_indices
            .iter()
            .enumerate()
            .map(|(vis_idx, &orig_idx)| {
                let track = &state.results[orig_idx];
                let queued = state.is_in_queue(track);
                let marker = if queued { "●" } else { " " };
                let num_cell = Cell::from(format!("{marker}{:>2}", vis_idx + 1)).style(if queued {
                    theme.badge_ok()
                } else {
                    theme.muted_style()
                });
                Row::new(vec![
                    num_cell,
                    Cell::from(track.title.clone()).style(Style::default().fg(theme.text)),
                    Cell::from(track.channel.clone()).style(theme.muted_style()),
                    Cell::from(track.formatted_duration()).style(theme.muted_style()),
                ])
            })
            .collect();

        let table = Table::new(
            table_rows,
            [
                Constraint::Length(4),
                Constraint::Percentage(55),
                Constraint::Percentage(30),
                Constraint::Length(8),
            ],
        )
        .header(header)
        .block(results_block)
        .row_highlight_style(theme.selected_row());

        let mut table_state = TableState::default();
        if !filtered_indices.is_empty() {
            let clamped = state.results_cursor.min(filtered_indices.len() - 1);
            table_state.select(Some(clamped));
        }
        f.render_stateful_widget(table, split[0], &mut table_state);
    }

    // Right: Batch Queue
    let queue_focused = state.search_focus == SearchFocus::QueueList;
    let queue_title = format!(
        " Batch Queue ({}) [D: download, x: remove, c: clear] ",
        state.queue.len()
    );
    let queue_block = Block::default()
        .title(Span::styled(
            queue_title,
            if queue_focused {
                theme.accent()
            } else {
                theme.muted_style()
            },
        ))
        .borders(Borders::ALL)
        .border_style(theme.border_style(queue_focused));

    if state.queue.is_empty() {
        let empty = Paragraph::new(Span::styled(
            "Queue is empty.\nSelect tracks from Results with Space/d or press a to add all.",
            theme.muted_style(),
        ))
        .block(queue_block)
        .wrap(Wrap { trim: true });
        f.render_widget(empty, split[1]);
    } else {
        let items: Vec<ListItem> = state
            .queue
            .iter()
            .enumerate()
            .map(|(idx, t)| {
                let line = Line::from(vec![
                    Span::styled(format!("{:>2}. ", idx + 1), theme.accent()),
                    Span::styled(t.title.clone(), Style::default().fg(theme.text)),
                    Span::styled(
                        format!(" ({})", t.formatted_duration()),
                        theme.muted_style(),
                    ),
                ]);
                ListItem::new(line)
            })
            .collect();

        let list = List::new(items)
            .block(queue_block)
            .highlight_style(theme.selected_row());
        let mut list_state = ListState::default();
        let clamped = state.queue_cursor.min(state.queue.len() - 1);
        list_state.select(Some(clamped));
        f.render_stateful_widget(list, split[1], &mut list_state);
    }
}

fn render_downloads_tab(f: &mut Frame, state: &mut AppState, area: Rect) {
    let theme = state.theme;
    let total = state.download_items.len();
    let done = state
        .download_items
        .iter()
        .filter(|i| matches!(i.status, TrackDownloadStatus::Done { .. }))
        .count();
    let skipped = state
        .download_items
        .iter()
        .filter(|i| matches!(i.status, TrackDownloadStatus::Skipped { .. }))
        .count();
    let failed = state
        .download_items
        .iter()
        .filter(|i| matches!(i.status, TrackDownloadStatus::Failed { .. }))
        .count();

    let title = if state.is_downloading {
        format!(
            " {} Live Downloads ({}/{} complete, {} skipped, {} failed) [Esc: cancel] ",
            state.spinner_char(),
            done + skipped,
            total,
            skipped,
            failed
        )
    } else {
        format!(" Downloads ({done} done, {skipped} skipped, {failed} failed) [r: retry failed] ")
    };

    let outer = Block::default()
        .title(Span::styled(title, theme.title()))
        .borders(Borders::ALL)
        .border_style(theme.border_style(true));
    let inner = outer.inner(area);
    f.render_widget(outer, area);

    if state.download_items.is_empty() {
        let p = Paragraph::new(Span::styled(
            "No active or recent downloads.\nAdd tracks in [1] Search & Queue and press D to start a batch.",
            theme.muted_style(),
        ));
        f.render_widget(p, inner);
        return;
    }

    // Render each track with a 2-line card (title + status + gauge)
    let card_height = 2u16;
    let max_cards = (inner.height / card_height).max(1) as usize;
    let start_idx = if state.download_cursor >= max_cards {
        state.download_cursor + 1 - max_cards
    } else {
        0
    };
    let end_idx = (start_idx + max_cards).min(state.download_items.len());

    let mut constraints = Vec::with_capacity(end_idx - start_idx + 1);
    for _ in start_idx..end_idx {
        constraints.push(Constraint::Length(card_height));
    }
    constraints.push(Constraint::Min(0));

    let slots = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(inner);

    for (slot_idx, item_idx) in (start_idx..end_idx).enumerate() {
        let item = &state.download_items[item_idx];
        let is_selected = item_idx == state.download_cursor;
        let card_rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Length(1)])
            .split(slots[slot_idx]);

        let (badge_text, badge_style, ratio, gauge_label) = match &item.status {
            TrackDownloadStatus::Queued => (
                "Queued".to_string(),
                theme.muted_style(),
                0.0,
                "Waiting...".to_string(),
            ),
            TrackDownloadStatus::Downloading {
                percent,
                speed,
                eta,
            } => {
                let sp = speed.as_deref().unwrap_or("...");
                let et = eta.as_deref().unwrap_or("...");
                (
                    "Downloading".to_string(),
                    Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
                    (*percent / 100.0).clamp(0.0, 1.0),
                    format!("{percent:5.1}%  {sp}  ETA {et}"),
                )
            }
            TrackDownloadStatus::Converting => (
                "Converting".to_string(),
                theme.accent(),
                1.0,
                "FFmpeg Xvid AVI...".to_string(),
            ),
            TrackDownloadStatus::Done { .. } => (
                "Done".to_string(),
                theme.badge_ok(),
                1.0,
                "100%".to_string(),
            ),
            TrackDownloadStatus::Skipped { .. } => (
                "Skipped".to_string(),
                theme.badge_warn(),
                1.0,
                "Already exists".to_string(),
            ),
            TrackDownloadStatus::Failed { error } => {
                ("Failed".to_string(), theme.badge_err(), 0.0, error.clone())
            }
        };

        let prefix = if is_selected { "> " } else { "  " };
        let header_line = Line::from(vec![
            Span::styled(
                format!("{prefix}{:>2}. ", item_idx + 1),
                if is_selected {
                    theme.title()
                } else {
                    theme.muted_style()
                },
            ),
            Span::styled(format!("[{badge_text:<11}] "), badge_style),
            Span::styled(
                format!(
                    "[{} {}] ",
                    item.format.as_str().to_uppercase(),
                    item.quality
                ),
                theme.muted_style(),
            ),
            Span::styled(item.track.title.clone(), Style::default().fg(theme.text)),
        ]);
        f.render_widget(Paragraph::new(header_line), card_rows[0]);

        let gauge_color = match &item.status {
            TrackDownloadStatus::Done { .. } => theme.emerald,
            TrackDownloadStatus::Skipped { .. } => theme.amber,
            TrackDownloadStatus::Failed { .. } => theme.rose,
            TrackDownloadStatus::Converting => theme.violet,
            _ => theme.cyan,
        };
        let gauge = Gauge::default()
            .ratio(ratio)
            .label(Span::styled(gauge_label, Style::default().fg(theme.text)))
            .gauge_style(if theme.no_color {
                Style::default()
            } else {
                Style::default().fg(gauge_color).bg(theme.highlight_bg)
            });
        f.render_widget(gauge, card_rows[1]);
    }
}

fn render_converter_tab(f: &mut Frame, state: &mut AppState, area: Rect) {
    let theme = state.theme;
    let conv = &state.converter;

    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(10), // Config form
            Constraint::Min(6),     // Live conversion progress list
        ])
        .split(area);

    let form_block = Block::default()
        .title(Span::styled(
            " Xvid AVI Batch Converter [↑↓: select, Enter: edit/toggle/start, ←→: quality] ",
            theme.title(),
        ))
        .borders(Borders::ALL)
        .border_style(theme.border_style(!conv.is_converting));
    let form_inner = form_block.inner(split[0]);
    f.render_widget(form_block, split[0]);

    let make_row = |field: ConverterField, label: &str, value: String| -> Line<'static> {
        let focused = conv.focus == field;
        let marker = if focused { "> " } else { "  " };
        let edit_cursor = if focused && conv.editing { "▌" } else { "" };
        let label_style = if focused {
            theme.title()
        } else {
            theme.muted_style()
        };
        let val_style = if focused {
            theme.selected_row()
        } else {
            Style::default().fg(theme.text)
        };
        Line::from(vec![
            Span::styled(format!("{marker}{label:<18}"), label_style),
            Span::styled(format!(" {value}{edit_cursor} "), val_style),
        ])
    };

    let start_label = if conv.is_converting {
        format!("{} Converting... (Esc to cancel)", state.spinner_char())
    } else {
        "[ Start Xvid Conversion ]".to_string()
    };

    let lines = vec![
        make_row(
            ConverterField::InputDir,
            "Input Directory:",
            conv.input_dir.clone(),
        ),
        make_row(
            ConverterField::OutputDir,
            "Output Directory:",
            conv.output_dir.clone(),
        ),
        make_row(
            ConverterField::Quality,
            "Max Quality:",
            format!("< {} >", conv.quality_label()),
        ),
        make_row(
            ConverterField::Numbered,
            "Auto-Numbering:",
            if conv.numbered {
                "[x] Enabled (1-song.avi)"
            } else {
                "[ ] Disabled"
            }
            .to_string(),
        ),
        make_row(
            ConverterField::Overwrite,
            "Overwrite Existing:",
            if conv.overwrite {
                "[x] Yes"
            } else {
                "[ ] No (skip existing)"
            }
            .to_string(),
        ),
        Line::from(""),
        make_row(ConverterField::StartButton, "Action:", start_label),
    ];

    f.render_widget(Paragraph::new(lines), form_inner);

    // Bottom: Conversion progress
    let prog_title = if conv.total_files > 0 {
        format!(
            " Conversion Log ({}/{}) ",
            conv.completed_files, conv.total_files
        )
    } else {
        " Conversion Log ".to_string()
    };
    let prog_block = Block::default()
        .title(Span::styled(prog_title, theme.accent()))
        .borders(Borders::ALL)
        .border_style(theme.border_style(conv.is_converting));

    if conv.items.is_empty() {
        let p = Paragraph::new(Span::styled(
            "Select an input folder containing .mp4 files and activate Start Xvid Conversion.",
            theme.muted_style(),
        ))
        .block(prog_block);
        f.render_widget(p, split[1]);
    } else {
        let items: Vec<ListItem> = conv
            .items
            .iter()
            .map(|item| {
                let (badge, style) = match &item.status {
                    ConvertItemStatus::Converting => ("Converting", theme.accent()),
                    ConvertItemStatus::Done => ("Converted", theme.badge_ok()),
                    ConvertItemStatus::Skipped => ("Skipped", theme.badge_warn()),
                    ConvertItemStatus::Failed(_) => ("Failed", theme.badge_err()),
                };
                let detail = match &item.status {
                    ConvertItemStatus::Failed(e) => format!("{} ({e})", item.filename),
                    _ => format!("{} -> {}", item.filename, item.output_filename),
                };
                ListItem::new(Line::from(vec![
                    Span::styled(format!("[{badge:<10}] "), style),
                    Span::styled(detail, Style::default().fg(theme.text)),
                ]))
            })
            .collect();
        let list = List::new(items).block(prog_block);
        f.render_widget(list, split[1]);
    }
}

fn render_footer(f: &mut Frame, state: &AppState, area: Rect) {
    let theme = state.theme;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(area);

    let msg_style = if state.status_is_error {
        theme.badge_err()
    } else {
        Style::default().fg(theme.text)
    };
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(" {}", state.status_message),
            msg_style,
        ))),
        rows[0],
    );

    let hints = match state.active_tab {
        ActiveTab::SearchQueue => {
            " [1/2/3] Tabs  [s] Search  [Tab] Switch Pane  [Space/d] Queue  [a] All  [/] Filter  [D] Download  [?] Help  [q] Quit"
        }
        ActiveTab::Downloads => {
            " [1/2/3] Tabs  [↑↓/jk] Scroll  [r] Retry Failed  [Esc] Cancel Active  [?] Help  [q] Quit"
        }
        ActiveTab::Converter => {
            " [1/2/3] Tabs  [↑↓] Field  [Enter] Edit/Toggle/Start  [←→] Quality  [Esc] Cancel  [?] Help  [q] Quit"
        }
    };
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(hints, theme.muted_style()))),
        rows[1],
    );
}

fn render_download_modal(f: &mut Frame, state: &AppState, area: Rect) {
    let theme = state.theme;
    let modal = centered_rect(58, 13, area);
    f.render_widget(Clear, modal);

    let block = Block::default()
        .title(Span::styled(
            format!(
                " Download Options ({} track{}) ",
                state.queue.len(),
                if state.queue.len() == 1 { "" } else { "s" }
            ),
            theme.title(),
        ))
        .borders(Borders::ALL)
        .border_style(theme.border_style(true));
    let inner = block.inner(modal);
    f.render_widget(block, modal);

    let dm = &state.download_modal;
    let fmt_str = match dm.format() {
        Format::Mp3 => "MP3 (Audio)",
        Format::Mp4 => "MP4 (Video)",
        Format::Avi => "AVI (Xvid Video)",
    };

    let row = |field: ModalField, label: &str, val: String| -> Line<'static> {
        let active = dm.focus == field;
        let prefix = if active { "> " } else { "  " };
        Line::from(vec![
            Span::styled(
                format!("{prefix}{label:<16}"),
                if active {
                    theme.title()
                } else {
                    theme.muted_style()
                },
            ),
            Span::styled(
                format!(" {val} "),
                if active {
                    theme.selected_row()
                } else {
                    Style::default().fg(theme.text)
                },
            ),
        ])
    };

    let mut lines = vec![
        Line::from(""),
        row(ModalField::Format, "Format:", format!("< {fmt_str} >")),
        row(
            ModalField::Quality,
            "Quality:",
            format!("< {} >", dm.quality()),
        ),
    ];
    if dm.format().is_xvid() {
        lines.push(row(
            ModalField::Numbered,
            "Auto-Number:",
            if dm.numbered {
                "[x] 1-song.avi"
            } else {
                "[ ] song.avi"
            }
            .to_string(),
        ));
    }
    lines.push(row(
        ModalField::Overwrite,
        "Overwrite:",
        if dm.overwrite {
            "[x] Yes"
        } else {
            "[ ] Skip existing"
        }
        .to_string(),
    ));
    lines.push(Line::from(""));
    lines.push(row(
        ModalField::StartButton,
        "Confirm:",
        "[ Start Download ]".to_string(),
    ));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "  ↑↓: move  ←→/Space: change  Enter: start  Esc: cancel",
        theme.muted_style(),
    )));

    f.render_widget(Paragraph::new(lines), inner);
}

fn render_help_modal(f: &mut Frame, state: &AppState, area: Rect) {
    let theme = state.theme;
    let modal = centered_rect(64, 16, area);
    f.render_widget(Clear, modal);

    let block = Block::default()
        .title(Span::styled(" Keyboard & Mouse Shortcuts ", theme.title()))
        .borders(Borders::ALL)
        .border_style(theme.border_style(true));
    let inner = block.inner(modal);
    f.render_widget(block, modal);

    let lines = vec![
        Line::from(Span::styled(" Global", theme.accent())),
        Line::from("  1 / 2 / 3        Switch tabs (or click tab headers)"),
        Line::from("  ?                Toggle this help overlay"),
        Line::from("  q / Ctrl+C       Quit (cancels active downloads cleanly)"),
        Line::from(""),
        Line::from(Span::styled(" Tab 1: Search & Queue", theme.accent())),
        Line::from("  s                Focus search/URL bar (Enter to search)"),
        Line::from("  /                Live filter current search results"),
        Line::from("  Tab              Toggle focus between Results and Queue"),
        Line::from("  Space / d        Toggle track in/out of Queue"),
        Line::from("  a                Add all visible results to Queue"),
        Line::from("  x / Del / c      Remove track / Clear Queue"),
        Line::from("  D                Open Download Options modal"),
        Line::from(""),
        Line::from(Span::styled(
            " Press Esc or ? to close",
            theme.muted_style(),
        )),
    ];
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_ffmpeg_modal(f: &mut Frame, state: &AppState, area: Rect) {
    let theme = state.theme;
    let modal = centered_rect(68, 11, area);
    f.render_widget(Clear, modal);

    let block = Block::default()
        .title(Span::styled(" FFmpeg Not Found ", theme.badge_warn()))
        .borders(Borders::ALL)
        .border_style(theme.border_style(true));
    let inner = block.inner(modal);
    f.render_widget(block, modal);

    let lines = vec![
        Line::from(" FFmpeg is required for MP3/MP4/Xvid conversion, but was not found on PATH."),
        Line::from(""),
        Line::from(vec![
            Span::styled(" Install command: ", theme.muted_style()),
            Span::styled(state.ffmpeg_install_cmd.clone(), theme.title()),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(" [y / Enter] ", theme.badge_ok()),
            Span::raw("Run install command now   "),
            Span::styled(" [n / Esc] ", theme.badge_warn()),
            Span::raw("Continue without FFmpeg"),
        ]),
    ];
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width.saturating_sub(2));
    let h = height.min(area.height.saturating_sub(2));
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect::new(x, y, w, h)
}

fn truncate_start(s: &str, max_width: usize) -> String {
    if max_width <= 3 || UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut acc = String::new();
    let mut width = 1; // for '…'
    for &ch in chars.iter().rev() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
        if width + cw > max_width {
            break;
        }
        width += cw;
        acc.push(ch);
    }
    let rev: String = acc.chars().rev().collect();
    format!("…{rev}")
}
