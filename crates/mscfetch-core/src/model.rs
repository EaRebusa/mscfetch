use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: f64,
    pub url: String,
    pub thumbnail: Option<String>,
}

impl Track {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        channel: impl Into<String>,
        duration: f64,
        url: impl Into<String>,
        thumbnail: Option<String>,
    ) -> Self {
        let title_str = title.into();
        let channel_str = channel.into();
        Self {
            id: id.into(),
            title: if title_str.is_empty() {
                "Unknown Title".to_string()
            } else {
                title_str
            },
            channel: if channel_str.is_empty() {
                "Unknown Channel".to_string()
            } else {
                channel_str
            },
            duration: if duration.is_finite() && duration > 0.0 {
                duration
            } else {
                0.0
            },
            url: url.into(),
            thumbnail,
        }
    }

    pub fn formatted_duration(&self) -> String {
        format_duration(self.duration)
    }
}

pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "Unknown".to_string();
    }
    let total_seconds = seconds.floor() as u64;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let secs = total_seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Mp3,
    Mp4,
    Avi,
}

impl Format {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mp3" => Some(Self::Mp3),
            "mp4" => Some(Self::Mp4),
            "avi" => Some(Self::Avi),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Mp4 => "mp4",
            Self::Avi => "avi",
        }
    }

    pub fn default_quality(&self) -> &'static str {
        match self {
            Self::Mp3 => "320k",
            Self::Mp4 => "best",
            Self::Avi => "360p",
        }
    }

    pub fn valid_qualities(&self) -> &'static [&'static str] {
        match self {
            Self::Mp3 => &["320k", "256k", "192k", "128k"],
            Self::Mp4 | Self::Avi => &["best", "1080p", "720p", "480p", "360p"],
        }
    }

    pub fn is_valid_quality(&self, quality: &str) -> bool {
        let q = quality.trim().to_ascii_lowercase();
        self.valid_qualities().iter().any(|&v| v == q)
    }

    pub fn is_video(&self) -> bool {
        matches!(self, Self::Mp4 | Self::Avi)
    }

    pub fn is_xvid(&self) -> bool {
        matches!(self, Self::Avi)
    }
}

pub fn quality_max_height(quality: &str) -> Option<u32> {
    match quality.trim().to_ascii_lowercase().as_str() {
        "360p" => Some(360),
        "480p" => Some(480),
        "720p" => Some(720),
        "1080p" => Some(1080),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthOptions {
    pub cookies: Option<PathBuf>,
    pub cookies_from_browser: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgressMetrics {
    pub percent: f64,
    pub speed: Option<String>,
    pub eta: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedUrl {
    pub url: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadResult {
    pub success: bool,
    pub skipped: bool,
    pub title: String,
    pub format: String,
    pub quality: String,
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone)]
pub enum DownloadUpdate {
    Started {
        index: usize,
        track: Track,
    },
    Progress {
        index: usize,
        track: Track,
        progress: ProgressMetrics,
    },
    Converting {
        index: usize,
        track: Track,
    },
    Completed {
        index: usize,
        track: Track,
        result: DownloadResult,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_filename: Option<String>,
    pub success: bool,
    pub skipped: bool,
    pub input_path: String,
    pub output_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertSummary {
    pub input_dir: String,
    pub output_dir: String,
    pub total: usize,
    pub succeeded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub results: Vec<ConvertResult>,
}

#[derive(Debug, Clone)]
pub enum ConvertUpdate {
    Started {
        index: usize,
        total: usize,
        filename: String,
        input_path: String,
        output_path: String,
    },
    Completed {
        index: usize,
        total: usize,
        filename: String,
        output_filename: String,
        input_path: String,
        output_path: String,
        result: ConvertResult,
    },
}
