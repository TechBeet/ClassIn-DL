//! 剪贴板读写与后台监听。
use anyhow::Result;
use arboard::Clipboard;
use regex::Regex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;

/// 检测到疑似视频内容时发出的事件。
pub const CLIPBOARD_DETECTED_EVENT: &str = "clipboard-detected";

const WATCH_INTERVAL_MS: u64 = 500;
const MAX_CLIPBOARD_LEN: usize = 2 * 1024 * 1024;

static VIDEO_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)https?://[^\s"'<>\\]+\.(?:mp4|m3u8|ts)(?:[?#\s"'<>]|$)"#)
        .expect("valid URL regex")
});
static JSON_URL_KEY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)"(?:url|video|link|src|playurl|videourl|play_url|video_url|playset)"\s*:"#)
        .expect("valid JSON key regex")
});
/// ClassIn 课程响应标记（从抓包样本提取）。
static CLASSIN_MARKER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(lessonData|fileList|playback\.eeo\.cn|getLessonRecordInfo)"#)
        .expect("valid ClassIn marker regex")
});

/// 剪贴板后台监听器句柄。
pub struct ClipboardWatcher {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
    handle: tauri::async_runtime::JoinHandle<()>,
}

impl ClipboardWatcher {
    /// 停止监听任务。
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
        self.handle.abort();
    }
}

/// 在阻塞线程中读取剪贴板文本。
fn read_clipboard_blocking() -> Result<String> {
    let mut clipboard = Clipboard::new()?;
    let text = clipboard.get_text()?;
    Ok(text)
}

/// 读取剪贴板文本（不阻塞异步运行时）。
pub async fn read_clipboard() -> Result<String> {
    tokio::task::spawn_blocking(read_clipboard_blocking).await?
}

/// 写入剪贴板文本（不阻塞异步运行时）。
pub async fn write_clipboard(text: &str) -> Result<()> {
    let owned = text.to_string();
    tokio::task::spawn_blocking(move || {
        let mut clipboard = Clipboard::new()?;
        clipboard.set_text(owned)?;
        Ok(())
    })
    .await?
}

/// 将 ClassIn 筛选关键词复制到剪贴板。
pub async fn copy_get_lesson_record_info_command() -> Result<()> {
    write_clipboard("getLessonRecordInfo").await
}

/// 启发式判断文本是否可能包含视频链接（URL、ClassIn 课程 JSON，或带 URL 字段的 JSON）。
pub fn looks_like_video_content(text: &str) -> bool {
    if VIDEO_URL_RE.is_match(text) {
        return true;
    }
    // ClassIn 课程响应（含 lessonData/fileList/playback.eeo.cn 等标记）
    if CLASSIN_MARKER_RE.is_match(text) {
        return true;
    }
    text.contains('{') && JSON_URL_KEY_RE.is_match(text)
}

/// 判断剪贴板内容是否值得解析（长度与格式双重限制）。
pub fn is_candidate(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty() && trimmed.len() <= MAX_CLIPBOARD_LEN && looks_like_video_content(trimmed)
}

/// 启动后台剪贴板监听任务；仅在内容变化且疑似视频内容时发出事件。
pub fn start_clipboard_watcher(app: AppHandle) -> ClipboardWatcher {
    let cancelled = Arc::new(AtomicBool::new(false));
    let notify = Arc::new(Notify::new());
    let cancelled_bg = cancelled.clone();
    let notify_bg = notify.clone();

    let handle = tauri::async_runtime::spawn(async move {
        log::info!("剪贴板监听已启动（间隔 {WATCH_INTERVAL_MS}ms）");
        let mut last_text = read_clipboard_blocking().unwrap_or_default();

        loop {
            let deadline = tokio::time::Instant::now() + Duration::from_millis(WATCH_INTERVAL_MS);
            while tokio::time::Instant::now() < deadline {
                if cancelled_bg.load(Ordering::SeqCst) {
                    log::info!("剪贴板监听已停止");
                    return;
                }
                let notified = notify_bg.notified();
                tokio::select! {
                    _ = notified => {
                        if cancelled_bg.load(Ordering::SeqCst) {
                            log::info!("剪贴板监听已停止");
                            return;
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                }
            }

            if cancelled_bg.load(Ordering::SeqCst) {
                log::info!("剪贴板监听已停止");
                return;
            }

            let current = match tokio::task::spawn_blocking(read_clipboard_blocking).await {
                Ok(Ok(text)) => text,
                Ok(Err(e)) => {
                    log::debug!("读取剪贴板失败: {e}");
                    continue;
                }
                Err(e) => {
                    log::warn!("剪贴板读取任务异常: {e}");
                    continue;
                }
            };

            if current == last_text {
                continue;
            }
            last_text.clone_from(&current);

            if !is_candidate(&current) {
                continue;
            }
            log::info!("检测到剪贴板视频内容（{} 字符）", current.len());
            if let Err(e) = app.emit(CLIPBOARD_DETECTED_EVENT, current) {
                log::warn!("发送剪贴板事件失败: {e}");
            }
        }
    });

    ClipboardWatcher {
        cancelled,
        notify,
        handle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_looks_like_video_content() {
        assert!(looks_like_video_content("http://a.com/x.mp4"));
        assert!(looks_like_video_content("http://a.com/x.m3u8?token=1"));
        assert!(looks_like_video_content("https://a.com/segment.ts"));
        assert!(looks_like_video_content(r#"{"url":"http://a.com/v"}"#));
        assert!(looks_like_video_content(
            r#"{"data":{"Url":"http://a.com/v"}}"#
        ));
        // ClassIn 课程响应标记
        assert!(looks_like_video_content(
            r#"{"data":{"lessonData":{"fileList":[]}}}"#
        ));
        assert!(looks_like_video_content(
            r#"{"data":{"lessonName":"x","lessonData":{"Playset":[]}}}"#
        ));
        assert!(looks_like_video_content(
            r#"https://playback.eeo.cn/abc/f0.mp4"#
        ));
        assert!(!looks_like_video_content("just some text"));
        assert!(!looks_like_video_content("notes.ts"));
        assert!(!looks_like_video_content(r#"{"foo":"bar"}"#));
        assert!(!looks_like_video_content(""));
    }

    #[test]
    fn test_is_candidate_rejects_empty_and_oversized() {
        assert!(!is_candidate(""));
        assert!(!is_candidate("   "));
        assert!(is_candidate("https://example.com/video.mp4"));
        let huge = format!(
            "https://example.com/video.mp4{}",
            "x".repeat(MAX_CLIPBOARD_LEN)
        );
        assert!(!is_candidate(&huge));
    }

    #[test]
    fn test_event_name() {
        assert_eq!(CLIPBOARD_DETECTED_EVENT, "clipboard-detected");
    }

    #[tokio::test]
    #[ignore = "需要可用的桌面剪贴板环境"]
    async fn test_clipboard_write_read_roundtrip() {
        let text = "classin clipboard roundtrip test";
        write_clipboard(text).await.unwrap();
        assert_eq!(read_clipboard().await.unwrap(), text);
    }
}
