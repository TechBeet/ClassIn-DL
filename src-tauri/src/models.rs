//! 数据模型、设置结构与文件名/路径处理工具。
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

pub const DEFAULT_MAX_CONCURRENT: usize = 5;
pub const MIN_MAX_CONCURRENT: usize = 1;
pub const MAX_MAX_CONCURRENT: usize = 16;
pub const DEFAULT_MAX_THREADS: usize = 32;
pub const MIN_MAX_THREADS: usize = 1;
pub const MAX_MAX_THREADS: usize = 256;

/// 下载状态（IPC 序列化为 PascalCase 字符串，前端按同一枚举映射）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DownloadStatus {
    #[default]
    Waiting,
    Resolving,
    Downloading,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

/// 表格列宽偏好（`None` 表示前端使用默认值）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ColumnWidths {
    pub idx: Option<f64>,
    pub name: Option<f64>,
    pub size: Option<f64>,
    pub progress: Option<f64>,
    pub status: Option<f64>,
    pub action: Option<f64>,
}

/// 持久化到磁盘的用户设置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: String,
    pub column_widths: ColumnWidths,
    pub max_concurrent: usize,
    pub max_threads: usize,
    pub download_dir: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "light".to_string(),
            column_widths: ColumnWidths::default(),
            max_concurrent: DEFAULT_MAX_CONCURRENT,
            max_threads: DEFAULT_MAX_THREADS,
            download_dir: String::new(),
        }
    }
}

impl AppSettings {
    /// 规范化不可信/过期的设置值，避免越界或非法主题。
    pub fn normalized(mut self) -> Self {
        self.theme = if self.theme == "dark" {
            "dark".to_string()
        } else {
            "light".to_string()
        };
        self.max_concurrent = if self.max_concurrent == 0 {
            DEFAULT_MAX_CONCURRENT
        } else {
            self.max_concurrent
                .clamp(MIN_MAX_CONCURRENT, MAX_MAX_CONCURRENT)
        };
        self.max_threads = if self.max_threads == 0 {
            DEFAULT_MAX_THREADS
        } else {
            self.max_threads.clamp(MIN_MAX_THREADS, MAX_MAX_THREADS)
        };
        self.download_dir = self.download_dir.trim().to_string();
        self
    }
}

/// HTTP 断点续传元数据，保存在输出文件旁的 `.json` 侧车文件中。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadResume {
    pub url: String,
    pub total: u64,
    pub downloaded: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoItem {
    pub id: u32,
    pub display_index: String,
    pub name: String,
    pub url: String,
    pub file_size: u64,
    pub downloaded_bytes: u64,
    pub status: DownloadStatus,
    pub progress: f64,
    pub current_speed: f64,
    pub remaining_time_secs: u64,
    pub phase: String,
    pub error_message: String,
    pub paused: bool,
    pub selected: bool,
}

impl VideoItem {
    pub fn new(index: u32, name: String, url: String) -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::SeqCst),
            display_index: format!("{index:02}"),
            name,
            url,
            file_size: 0,
            downloaded_bytes: 0,
            status: DownloadStatus::Waiting,
            progress: 0.0,
            current_speed: 0.0,
            remaining_time_secs: 0,
            phase: "Waiting".to_string(),
            error_message: String::new(),
            paused: false,
            selected: false,
        }
    }
}

/// 下载过程中的进度事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressUpdate {
    pub video_id: u32,
    pub downloaded: u64,
    pub total: u64,
    pub speed: f64,
    pub remaining_secs: u64,
    pub status: DownloadStatus,
    pub phase: String,
    pub percent: f64,
    pub error_message: String,
}

impl ProgressUpdate {
    pub fn new(video_id: u32, status: DownloadStatus, phase: &str) -> Self {
        Self {
            video_id,
            downloaded: 0,
            total: 0,
            speed: 0.0,
            remaining_secs: 0,
            status,
            phase: phase.to_string(),
            percent: 0.0,
            error_message: String::new(),
        }
    }
}

/// 单个视频任务结束时的事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadFinished {
    pub video_id: u32,
    pub status: DownloadStatus,
    pub error_message: String,
    pub downloaded: u64,
    pub total: u64,
}

const MAX_FILENAME_CHARS: usize = 120;
const MAX_FILENAME_BYTES: usize = 180;

const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// 清理文件名，使其在所有平台上安全可用，并防止路径穿越与保留设备名。
pub fn sanitize_filename(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();

    let trimmed = replaced
        .trim()
        .trim_matches('.')
        .trim_end_matches(['.', ' ', '_'])
        .trim();

    // 按字符与字节双重限制，避免截断多字节 UTF-8 字符导致 panic。
    let mut result: String = trimmed.chars().take(MAX_FILENAME_CHARS).collect();
    while result.len() > MAX_FILENAME_BYTES {
        result.pop();
    }
    let result = result.trim_end_matches(['.', ' ', '_']).trim().to_string();

    if result.is_empty() {
        return "video".to_string();
    }

    let stem = result.split('.').next().unwrap_or(&result);
    if RESERVED_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        return format!("_{result}");
    }
    result
}

/// 计算视频输出文件路径。HLS 输出 `.ts`，渐进式下载输出 `.mp4`。
pub fn resolve_video_path(dir: &Path, video: &VideoItem, is_hls: bool) -> PathBuf {
    let safe = sanitize_filename(&video.name);
    let stem = Path::new(&safe)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let stem = sanitize_filename(stem);
    let extension = if is_hls { "ts" } else { "mp4" };
    dir.join(format!("{stem}.{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename_basic() {
        assert_eq!(sanitize_filename("normal_name"), "normal_name");
        assert_eq!(sanitize_filename("with spaces"), "with spaces");
    }

    #[test]
    fn test_sanitize_filename_special_chars() {
        assert_eq!(sanitize_filename("bad:name"), "bad_name");
        assert_eq!(sanitize_filename("bad/name"), "bad_name");
        assert_eq!(sanitize_filename("bad\\name"), "bad_name");
        assert_eq!(sanitize_filename("bad|name"), "bad_name");
        assert_eq!(sanitize_filename("bad<name>"), "bad_name");
        assert_eq!(sanitize_filename("bad?name*"), "bad_name");
        assert_eq!(sanitize_filename("bad\"name"), "bad_name");
    }

    #[test]
    fn test_sanitize_filename_control_chars() {
        assert_eq!(sanitize_filename("bad\x01char"), "bad_char");
        assert_eq!(sanitize_filename("line\nbreak"), "line_break");
    }

    #[test]
    fn test_sanitize_filename_trimming() {
        assert_eq!(sanitize_filename("  trimmed  "), "trimmed");
        assert_eq!(sanitize_filename(".hidden."), "hidden");
        assert_eq!(sanitize_filename("trailing..."), "trailing");
    }

    #[test]
    fn test_sanitize_filename_empty_or_dots() {
        assert_eq!(sanitize_filename(""), "video");
        assert_eq!(sanitize_filename("   "), "video");
        assert_eq!(sanitize_filename("..."), "video");
        assert_eq!(sanitize_filename(".."), "video");
    }

    #[test]
    fn test_sanitize_filename_path_traversal_blocked() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "_.._etc_passwd");
        assert!(!sanitize_filename("../evil").contains('/'));
        assert!(!sanitize_filename("..\\evil").contains('\\'));
    }

    #[test]
    fn test_sanitize_filename_max_length_ascii() {
        let long = "a".repeat(200);
        assert_eq!(sanitize_filename(&long).len(), 120);
    }

    #[test]
    fn test_sanitize_filename_max_bytes_multibyte() {
        let long = "课".repeat(200);
        let result = sanitize_filename(&long);
        assert!(result.len() <= MAX_FILENAME_BYTES);
        assert!(result.chars().all(|c| c == '课'));
    }

    #[test]
    fn test_sanitize_filename_reserved_device_names() {
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("nul.mp4"), "_nul.mp4");
        assert_eq!(sanitize_filename("COM1"), "_COM1");
        assert_eq!(sanitize_filename("console"), "console");
    }

    #[test]
    fn test_resolve_video_path_basic() {
        let video = VideoItem::new(
            1,
            "test_video".into(),
            "http://example.com/video.mp4".into(),
        );
        let dir = Path::new("C:\\Downloads");
        assert_eq!(
            resolve_video_path(dir, &video, false),
            dir.join("test_video.mp4")
        );
    }

    #[test]
    fn test_resolve_video_path_m3u8() {
        let video = VideoItem::new(
            1,
            "test_stream".into(),
            "http://example.com/stream.m3u8".into(),
        );
        let dir = Path::new("C:\\Downloads");
        assert_eq!(
            resolve_video_path(dir, &video, true),
            dir.join("test_stream.ts")
        );
    }

    #[test]
    fn test_resolve_video_path_sanitization() {
        let video = VideoItem::new(1, "bad:name".into(), "http://example.com/test.mp4".into());
        let dir = Path::new("C:\\Downloads");
        assert_eq!(
            resolve_video_path(dir, &video, false),
            dir.join("bad_name.mp4")
        );
    }

    #[test]
    fn test_resolve_video_path_keeps_existing_extension_as_stem() {
        let video = VideoItem::new(
            1,
            "lecture.mp4".into(),
            "http://example.com/test.mp4".into(),
        );
        let dir = Path::new("D:\\Downloads");
        assert_eq!(
            resolve_video_path(dir, &video, false),
            dir.join("lecture.mp4")
        );
    }

    #[test]
    fn test_video_item_new() {
        let video = VideoItem::new(1, "test".into(), "http://example.com/test.mp4".into());
        assert_eq!(video.name, "test");
        assert_eq!(video.url, "http://example.com/test.mp4");
        assert_eq!(video.display_index, "01");
        assert_eq!(video.status, DownloadStatus::Waiting);
        assert_eq!(video.progress, 0.0);
        assert!(!video.paused);
        assert!(!video.selected);
    }

    #[test]
    fn test_video_item_id_increments() {
        let v1 = VideoItem::new(1, "test1".into(), "url1".into());
        let v2 = VideoItem::new(2, "test2".into(), "url2".into());
        assert!(v2.id > v1.id);
    }

    #[test]
    fn test_app_settings_default_and_normalized() {
        let settings = AppSettings::default();
        assert_eq!(settings.theme, "light");
        assert_eq!(settings.max_concurrent, DEFAULT_MAX_CONCURRENT);
        assert_eq!(settings.max_threads, DEFAULT_MAX_THREADS);
        assert_eq!(settings.download_dir, "");
    }

    #[test]
    fn test_app_settings_normalization_clamps_values() {
        let settings = AppSettings {
            theme: "dark".into(),
            max_concurrent: 999,
            max_threads: 0,
            download_dir: "  C:\\Downloads  ".into(),
            ..Default::default()
        }
        .normalized();
        assert_eq!(settings.theme, "dark");
        assert_eq!(settings.max_concurrent, MAX_MAX_CONCURRENT);
        assert_eq!(settings.max_threads, DEFAULT_MAX_THREADS);
        assert_eq!(settings.download_dir, "C:\\Downloads");

        let invalid_theme = AppSettings {
            theme: "rainbow".into(),
            max_concurrent: 0,
            ..Default::default()
        }
        .normalized();
        assert_eq!(invalid_theme.theme, "light");
        assert_eq!(invalid_theme.max_concurrent, DEFAULT_MAX_CONCURRENT);
    }

    #[test]
    fn test_download_status_terminal() {
        assert!(DownloadStatus::Completed.is_terminal());
        assert!(DownloadStatus::Failed.is_terminal());
        assert!(DownloadStatus::Cancelled.is_terminal());
        assert!(!DownloadStatus::Waiting.is_terminal());
        assert!(!DownloadStatus::Downloading.is_terminal());
        assert!(!DownloadStatus::Paused.is_terminal());
    }

    #[test]
    fn test_progress_update_new() {
        let update = ProgressUpdate::new(1, DownloadStatus::Waiting, "Waiting");
        assert_eq!(update.video_id, 1);
        assert_eq!(update.speed, 0.0);
        assert_eq!(update.phase, "Waiting");
        assert_eq!(update.percent, 0.0);
    }
}
