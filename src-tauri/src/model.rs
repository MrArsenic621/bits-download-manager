use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Download {
    pub gid: String,
    pub uri: String,
    pub filename: String,
    pub dir: String,
    /// one of: active, waiting, paused, complete, error, removed
    pub status: String,
    pub total_length: u64,
    pub completed_length: u64,
    pub download_speed: u64,
    pub upload_speed: u64,
    pub progress: f64,
    pub eta_secs: Option<u64>,
    pub error_message: Option<String>,
    pub created_at: u64,
    pub connections: u32,
}

impl Download {
    pub fn file_path(&self) -> String {
        if self.dir.is_empty() {
            return self.filename.clone();
        }
        std::path::Path::new(&self.dir)
            .join(&self.filename)
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalStat {
    pub download_speed: u64,
    pub upload_speed: u64,
    pub num_active: u64,
    pub num_waiting: u64,
    pub num_stopped: u64,
}

impl Default for GlobalStat {
    fn default() -> Self {
        Self {
            download_speed: 0,
            upload_speed: 0,
            num_active: 0,
            num_waiting: 0,
            num_stopped: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Empty string means "system Downloads folder".
    pub default_dir: String,
    pub default_split: u32,
    pub max_concurrent_downloads: u32,
    /// Global overall download speed limit in bytes/sec. 0 = unlimited.
    pub global_speed_limit: u64,
    pub notify_on_complete: bool,
    pub watch_clipboard: bool,
    pub auto_categorize: bool,
    pub schedule_enabled: bool,
    pub schedule_start_time: String,
    pub schedule_stop_time: String,
    pub shutdown_on_finish: bool,
    pub close_to_tray: bool,
    pub global_proxy: String,
    /// Extra aria2 options, keyed by their command-line name (without `--`).
    /// Applied at daemon startup and on save via `aria2.changeGlobalOption`.
    pub aria2_options: BTreeMap<String, String>,
    /// Netscape cookies.txt contents / path / browser name used automatically for
    /// yt-dlp stream requests (mainly YouTube). Empty = no saved cookie.
    pub youtube_cookie: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_dir: String::new(),
            default_split: 16,
            max_concurrent_downloads: 3,
            global_speed_limit: 0,
            notify_on_complete: true,
            watch_clipboard: true,
            auto_categorize: true,
            schedule_enabled: false,
            schedule_start_time: "01:00".into(),
            schedule_stop_time: "07:00".into(),
            shutdown_on_finish: false,
            close_to_tray: true,
            global_proxy: String::new(),
            aria2_options: BTreeMap::new(),
            youtube_cookie: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Aria2OptionKind {
    Boolean,
    Number,
    Select,
    Text,
}

/// One configurable aria2 option, parsed from `aria2c --help=#all`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Aria2Option {
    pub name: String,
    pub short: Option<char>,
    pub kind: Aria2OptionKind,
    pub possible: Option<String>,
    pub default: Option<String>,
    pub description: String,
    pub tags: Vec<String>,
    /// Option is owned by the app and cannot be edited.
    pub managed: bool,
    /// Option only takes effect after the daemon restarts.
    pub restart: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultEntry {
    pub domain: String,
    pub auth_user: Option<String>,
    pub auth_pass: Option<String>,
    pub cookies: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Vault(pub Vec<VaultEntry>);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamFormat {
    pub format_id: String,
    pub ext: String,
    pub resolution: Option<String>,
    pub note: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamMetadata {
    pub title: String,
    pub formats: Vec<StreamFormat>,
}


pub fn detect_category(filename_or_uri: &str) -> Option<&'static str> {
    let clean = filename_or_uri.split('?').next().unwrap_or(filename_or_uri);
    let clean = clean.split('#').next().unwrap_or(clean);
    let ext = std::path::Path::new(clean)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())?;

    match ext.as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "ts" | "3gp" => {
            Some("Videos")
        }
        "mp3" | "flac" | "wav" | "aac" | "ogg" | "m4a" | "wma" | "opus" => Some("Audio"),
        "pdf" | "docx" | "doc" | "xlsx" | "xls" | "pptx" | "ppt" | "txt" | "epub" | "csv"
        | "md" | "rtf" => Some("Documents"),
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "dmg" => Some("Archives"),
        "exe" | "msi" | "apk" | "deb" | "rpm" | "appimage" => Some("Programs"),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub downloads: Vec<Download>,
    pub global: GlobalStat,
    pub aria2_version: Option<String>,
    /// Set when the aria2 engine failed to start; cleared once it reports.
    pub startup_error: Option<String>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            downloads: Vec::new(),
            global: GlobalStat::default(),
            aria2_version: None,
            startup_error: None,
        }
    }
}
