//! 日志模块：实现 `log::Log`，同时输出到 stderr 与按大小轮转的日志文件。
use anyhow::{Context, Result};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LOG_LINES: usize = 500;
const LOG_FILE_NAME: &str = "classin-dl.log";

static ACTIVE_LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

struct FileLogger {
    path: PathBuf,
    max_bytes: u64,
    write_lock: Mutex<()>,
}

impl log::Log for FileLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let line = format!("[{timestamp}] [{}] {}\n", record.level(), record.args());
        eprintln!("{}", line.trim_end());

        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Err(e) = append_line_to(&self.path, &line, self.max_bytes) {
            eprintln!("写入日志文件失败: {e}");
        }
    }

    fn flush(&self) {}
}

fn active_path() -> PathBuf {
    ACTIVE_LOG_PATH
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("classin-dl").join(LOG_FILE_NAME))
}

/// 初始化全局日志器，日志文件位于应用日志目录。
pub fn init(app: &tauri::AppHandle) -> Result<()> {
    use tauri::Manager;

    let dir = app
        .path()
        .app_log_dir()
        .or_else(|_| app.path().app_config_dir())
        .map_err(|e| anyhow::anyhow!("无法获取日志目录: {e}"))?;
    fs::create_dir_all(&dir).with_context(|| format!("创建日志目录失败: {}", dir.display()))?;
    let path = dir.join(LOG_FILE_NAME);
    let _ = ACTIVE_LOG_PATH.set(path.clone());
    let _ = clear_log_file_at(&path);

    let logger = FileLogger {
        path,
        max_bytes: MAX_LOG_BYTES,
        write_lock: Mutex::new(()),
    };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    Ok(())
}

/// 追加一行日志；超过 `max_bytes` 时轮转到 `<path>.old`。
fn append_line_to(path: &Path, line: &str, max_bytes: u64) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Ok(metadata) = fs::metadata(path) {
        if metadata.len().saturating_add(line.len() as u64) > max_bytes {
            rotate_log(path);
        }
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("打开日志文件失败: {}", path.display()))?;
    file.write_all(line.as_bytes())?;
    Ok(())
}

fn rotate_log(path: &Path) {
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".old");
    let backup = PathBuf::from(backup);
    let _ = fs::remove_file(&backup);
    let _ = fs::rename(path, &backup);
}

fn clear_log_file_at(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .with_context(|| format!("清空日志文件失败: {}", path.display()))?;
    Ok(())
}

fn read_log_from(path: &Path) -> Result<Vec<String>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file =
        fs::File::open(path).with_context(|| format!("打开日志文件失败: {}", path.display()))?;
    let reader = BufReader::new(file);
    let mut lines: Vec<String> = reader.lines().map_while(std::result::Result::ok).collect();
    if lines.len() > MAX_LOG_LINES {
        lines = lines.split_off(lines.len() - MAX_LOG_LINES);
    }
    Ok(lines)
}

/// 清空当前日志文件（供前端“初始化日志”使用）。
pub fn clear_log() -> Result<()> {
    clear_log_file_at(&active_path())
}

/// 读取当前日志文件最近 500 行。
pub fn read_log() -> Result<Vec<String>> {
    read_log_from(&active_path())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_log_path(name: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "classin-dl-logger-test-{}-{}-{}",
            std::process::id(),
            name,
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join(LOG_FILE_NAME)
    }

    #[test]
    fn test_append_and_read_log() {
        let path = temp_log_path("basic");
        append_line_to(&path, "[2026-01-01 00:00:00] [INFO] hello\n", MAX_LOG_BYTES).unwrap();
        let entries = read_log_from(&path).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].contains("hello"));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_clear_log_file() {
        let path = temp_log_path("clear");
        append_line_to(&path, "first message\n", MAX_LOG_BYTES).unwrap();
        clear_log_file_at(&path).unwrap();
        assert!(read_log_from(&path).unwrap().is_empty());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_multiple_writes_accumulate() {
        let path = temp_log_path("accumulate");
        append_line_to(&path, "msg1\n", MAX_LOG_BYTES).unwrap();
        append_line_to(&path, "msg2\n", MAX_LOG_BYTES).unwrap();
        append_line_to(&path, "msg3\n", MAX_LOG_BYTES).unwrap();
        let entries = read_log_from(&path).unwrap();
        assert_eq!(entries, vec!["msg1", "msg2", "msg3"]);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_read_missing_log_returns_empty() {
        let path = temp_log_path("missing");
        assert!(read_log_from(&path).unwrap().is_empty());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_read_log_limits_recent_lines() {
        let path = temp_log_path("limit");
        for i in 0..(MAX_LOG_LINES + 50) {
            append_line_to(&path, &format!("line-{i}\n"), MAX_LOG_BYTES).unwrap();
        }
        let entries = read_log_from(&path).unwrap();
        assert_eq!(entries.len(), MAX_LOG_LINES);
        assert_eq!(entries[0], "line-50");
        assert_eq!(
            entries.last().unwrap(),
            &format!("line-{}", MAX_LOG_LINES + 49)
        );
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_log_rotation_creates_backup() {
        let path = temp_log_path("rotate");
        append_line_to(&path, "first-line\n", 20).unwrap();
        append_line_to(&path, "second-line-is-longer\n", 20).unwrap();
        let backup = append_suffix_for_test(&path, ".old");
        assert!(backup.exists());
        assert_eq!(fs::read_to_string(&backup).unwrap(), "first-line\n");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "second-line-is-longer\n"
        );
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    fn append_suffix_for_test(path: &Path, suffix: &str) -> PathBuf {
        let mut value = path.as_os_str().to_os_string();
        value.push(suffix);
        PathBuf::from(value)
    }
}
