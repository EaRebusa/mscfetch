use crate::tui::theme::Theme;
use mscfetch_core::model::{AuthOptions, Format, Track};
use ratatui::layout::Rect;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    SearchQueue,
    Downloads,
    Converter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFocus {
    SearchInput,
    FilterInput,
    ResultsList,
    QueueList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalField {
    Format,
    Quality,
    Numbered,
    Overwrite,
    StartButton,
}

#[derive(Debug, Clone)]
pub struct DownloadModalState {
    pub format_idx: usize,  // 0=mp3, 1=mp4, 2=avi
    pub quality_idx: usize, // index into Format::valid_qualities()
    pub numbered: bool,
    pub overwrite: bool,
    pub focus: ModalField,
}

impl Default for DownloadModalState {
    fn default() -> Self {
        Self {
            format_idx: 0,
            quality_idx: 0,
            numbered: true,
            overwrite: false,
            focus: ModalField::Format,
        }
    }
}

impl DownloadModalState {
    pub fn format(&self) -> Format {
        match self.format_idx {
            1 => Format::Mp4,
            2 => Format::Avi,
            _ => Format::Mp3,
        }
    }

    pub fn quality(&self) -> &'static str {
        let valid = self.format().valid_qualities();
        valid
            .get(self.quality_idx)
            .copied()
            .unwrap_or_else(|| self.format().default_quality())
    }

    pub fn set_format(&mut self, idx: usize) {
        self.format_idx = idx % 3;
        let fmt = self.format();
        let default_q = fmt.default_quality();
        self.quality_idx = fmt
            .valid_qualities()
            .iter()
            .position(|&q| q == default_q)
            .unwrap_or(0);
    }

    pub fn cycle_quality(&mut self, delta: isize) {
        let len = self.format().valid_qualities().len() as isize;
        self.quality_idx = (self.quality_idx as isize + delta).rem_euclid(len) as usize;
    }

    pub fn next_field(&mut self) {
        let is_avi = self.format().is_xvid();
        self.focus = match self.focus {
            ModalField::Format => ModalField::Quality,
            ModalField::Quality => {
                if is_avi {
                    ModalField::Numbered
                } else {
                    ModalField::Overwrite
                }
            }
            ModalField::Numbered => ModalField::Overwrite,
            ModalField::Overwrite => ModalField::StartButton,
            ModalField::StartButton => ModalField::Format,
        };
    }

    pub fn prev_field(&mut self) {
        let is_avi = self.format().is_xvid();
        self.focus = match self.focus {
            ModalField::Format => ModalField::StartButton,
            ModalField::Quality => ModalField::Format,
            ModalField::Numbered => ModalField::Quality,
            ModalField::Overwrite => {
                if is_avi {
                    ModalField::Numbered
                } else {
                    ModalField::Quality
                }
            }
            ModalField::StartButton => ModalField::Overwrite,
        };
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TrackDownloadStatus {
    Queued,
    Downloading {
        percent: f64,
        speed: Option<String>,
        eta: Option<String>,
    },
    Converting,
    Done {
        path: String,
    },
    Skipped {
        path: String,
    },
    Failed {
        error: String,
    },
}

#[derive(Debug, Clone)]
pub struct DownloadItem {
    pub track: Track,
    pub format: Format,
    pub quality: String,
    pub status: TrackDownloadStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConverterField {
    InputDir,
    OutputDir,
    Quality,
    Numbered,
    Overwrite,
    StartButton,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertItemStatus {
    Converting,
    Done,
    Skipped,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct ConvertItem {
    pub filename: String,
    pub output_filename: String,
    pub status: ConvertItemStatus,
}

#[derive(Debug, Clone)]
pub struct ConverterState {
    pub input_dir: String,
    pub output_dir: String,
    pub quality_idx: usize, // index into Format::Avi.valid_qualities()
    pub numbered: bool,
    pub overwrite: bool,
    pub focus: ConverterField,
    pub editing: bool,
    pub is_converting: bool,
    pub total_files: usize,
    pub completed_files: usize,
    pub items: Vec<ConvertItem>,
}

impl ConverterState {
    pub fn new(default_dir: &Path) -> Self {
        let in_str = default_dir.to_string_lossy().to_string();
        let out_str = default_dir.join("Xvid").to_string_lossy().to_string();
        Self {
            input_dir: in_str,
            output_dir: out_str,
            quality_idx: 0, // "best" (Source)
            numbered: true,
            overwrite: false,
            focus: ConverterField::InputDir,
            editing: false,
            is_converting: false,
            total_files: 0,
            completed_files: 0,
            items: Vec::new(),
        }
    }

    pub fn quality_label(&self) -> &'static str {
        let valid = Format::Avi.valid_qualities();
        match valid.get(self.quality_idx).copied().unwrap_or("best") {
            "best" => "Source (original)",
            other => other,
        }
    }

    pub fn quality_value(&self) -> &'static str {
        let valid = Format::Avi.valid_qualities();
        valid.get(self.quality_idx).copied().unwrap_or("best")
    }
}

#[derive(Debug, Clone, Default)]
pub struct LayoutRegions {
    pub tab_rects: [Rect; 3],
    pub search_input_rect: Rect,
    pub results_rect: Rect,
    pub queue_rect: Rect,
}

pub struct AppState {
    pub theme: Theme,
    pub output_dir: PathBuf,
    pub auth: AuthOptions,
    pub active_tab: ActiveTab,

    // Tab 1: Search & Queue
    pub search_focus: SearchFocus,
    pub search_input: String,
    pub filter_input: String,
    pub results: Vec<Track>,
    pub results_cursor: usize,
    pub queue: Vec<Track>,
    pub queue_cursor: usize,
    pub is_searching: bool,

    // Tab 2: Downloads
    pub download_items: Vec<DownloadItem>,
    pub download_cursor: usize,
    pub is_downloading: bool,
    pub last_download_format: Format,
    pub last_download_quality: String,
    pub last_download_numbered: bool,
    pub last_download_overwrite: bool,

    // Tab 3: Converter
    pub converter: ConverterState,

    // Modals
    pub show_download_modal: bool,
    pub download_modal: DownloadModalState,
    pub show_help_modal: bool,
    pub show_ffmpeg_modal: bool,
    pub ffmpeg_install_cmd: String,

    // Footer status message
    pub status_message: String,
    pub status_is_error: bool,
    pub spinner_tick: usize,

    // Mouse hit regions
    pub regions: LayoutRegions,
    pub should_quit: bool,
}

impl AppState {
    pub fn new(
        output_dir: PathBuf,
        auth: AuthOptions,
        ffmpeg_ok: bool,
        ffmpeg_cmd: String,
    ) -> Self {
        let converter = ConverterState::new(&output_dir);
        Self {
            theme: Theme::detect(),
            output_dir,
            auth,
            active_tab: ActiveTab::SearchQueue,
            search_focus: SearchFocus::SearchInput,
            search_input: String::new(),
            filter_input: String::new(),
            results: Vec::new(),
            results_cursor: 0,
            queue: Vec::new(),
            queue_cursor: 0,
            is_searching: false,
            download_items: Vec::new(),
            download_cursor: 0,
            is_downloading: false,
            last_download_format: Format::Mp3,
            last_download_quality: "320k".to_string(),
            last_download_numbered: false,
            last_download_overwrite: false,
            converter,
            show_download_modal: false,
            download_modal: DownloadModalState::default(),
            show_help_modal: false,
            show_ffmpeg_modal: !ffmpeg_ok,
            ffmpeg_install_cmd: ffmpeg_cmd,
            status_message:
                "Type a search query or paste YouTube URL(s) and press Enter. Press ? for help."
                    .to_string(),
            status_is_error: false,
            spinner_tick: 0,
            regions: LayoutRegions::default(),
            should_quit: false,
        }
    }

    pub fn filtered_result_indices(&self) -> Vec<usize> {
        let q = self.filter_input.trim().to_ascii_lowercase();
        if q.is_empty() {
            return (0..self.results.len()).collect();
        }
        self.results
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.title.to_ascii_lowercase().contains(&q)
                    || t.channel.to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn is_in_queue(&self, track: &Track) -> bool {
        self.queue
            .iter()
            .any(|q| (!q.id.is_empty() && q.id == track.id) || q.url == track.url)
    }

    pub fn toggle_track_in_queue(&mut self, track: Track) -> bool {
        if let Some(pos) = self
            .queue
            .iter()
            .position(|q| (!q.id.is_empty() && q.id == track.id) || q.url == track.url)
        {
            self.queue.remove(pos);
            if self.queue_cursor >= self.queue.len() && self.queue_cursor > 0 {
                self.queue_cursor -= 1;
            }
            false
        } else {
            self.queue.push(track);
            true
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_message = msg.into();
        self.status_is_error = is_error;
    }

    pub fn spinner_char(&self) -> &'static str {
        const FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        FRAMES[self.spinner_tick % FRAMES.len()]
    }
}
