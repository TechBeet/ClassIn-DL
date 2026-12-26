//! 用户设置持久化（原子写入 JSON，读取时做规范化校验）。
use crate::models::AppSettings;
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

static SETTINGS_PATH: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn slot() -> &'static RwLock<Option<PathBuf>> {
    SETTINGS_PATH.get_or_init(|| RwLock::new(None))
}

/// 初始化设置文件位置（应用配置目录）。
pub fn init(app: &tauri::AppHandle) {
    use tauri::Manager;

    if slot().read().map(|guard| guard.is_some()).unwrap_or(false) {
        return;
    }
    if let Ok(dir) = app.path().config_dir() {
        if let Ok(mut guard) = slot().write() {
            *guard = Some(dir.join("classin-downloader").join("settings.json"));
        }
    }
}

fn path() -> PathBuf {
    if let Ok(guard) = slot().read() {
        if let Some(path) = guard.as_ref() {
            return path.clone();
        }
    }
    let fallback = dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("classin-downloader")
        .join("settings.json");
    if let Ok(mut guard) = slot().write() {
        if guard.is_none() {
            *guard = Some(fallback.clone());
        }
    }
    fallback
}

/// 加载持久化设置；文件缺失或损坏时回退默认值。
pub fn load_settings() -> AppSettings {
    load_from(&path())
}

/// 保存设置（先写临时文件再原子替换）。
pub fn save_settings(settings: &AppSettings) -> Result<()> {
    save_to(&path(), settings)
}

pub fn load_from(path: &Path) -> AppSettings {
    fs::read_to_string(path)
        .ok()
        .and_then(|data| serde_json::from_str::<AppSettings>(&data).ok())
        .unwrap_or_default()
        .normalized()
}

pub fn save_to(path: &Path, settings: &AppSettings) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let normalized = settings.clone().normalized();
    let json = serde_json::to_string_pretty(&normalized)?;
    atomic_write(path, json.as_bytes())?;
    log::info!("设置已保存到 {}", path.display());
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes).with_context(|| format!("写入临时设置文件失败: {}", tmp.display()))?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).with_context(|| format!("替换设置文件失败: {}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ColumnWidths, DEFAULT_MAX_CONCURRENT, DEFAULT_MAX_THREADS};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_path(name: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "classin-dl-settings-test-{}-{}-{}",
            std::process::id(),
            name,
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        dir.join("settings.json")
    }

    #[test]
    fn test_settings_roundtrip() {
        let path = temp_path("roundtrip");
        let settings = AppSettings {
            theme: "dark".to_string(),
            column_widths: ColumnWidths {
                idx: Some(80.0),
                name: Some(300.0),
                size: Some(120.0),
                progress: Some(240.0),
                status: Some(160.0),
                action: Some(130.0),
            },
            max_concurrent: 8,
            max_threads: 64,
            download_dir: "C:\\Downloads".to_string(),
        };
        save_to(&path, &settings).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.theme, "dark");
        assert_eq!(loaded.max_concurrent, 8);
        assert_eq!(loaded.max_threads, 64);
        assert_eq!(loaded.column_widths.name, Some(300.0));
        assert_eq!(loaded.download_dir, "C:\\Downloads");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_load_missing_file_returns_default() {
        let path = temp_path("missing");
        let loaded = load_from(&path);
        assert_eq!(loaded.theme, "light");
        assert_eq!(loaded.max_concurrent, DEFAULT_MAX_CONCURRENT);
        assert_eq!(loaded.max_threads, DEFAULT_MAX_THREADS);
    }

    #[test]
    fn test_load_corrupted_file_returns_default() {
        let path = temp_path("corrupted");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "not json {{{").unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.theme, "light");
        assert_eq!(loaded.max_concurrent, DEFAULT_MAX_CONCURRENT);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_load_partial_json_uses_defaults_and_normalizes() {
        let path = temp_path("partial");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"theme":"dark","max_concurrent":9999,"max_threads":0}"#,
        )
        .unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.theme, "dark");
        assert_eq!(loaded.max_concurrent, 16);
        assert_eq!(loaded.max_threads, DEFAULT_MAX_THREADS);
        assert!(loaded.download_dir.is_empty());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_save_creates_parent_dir_and_leaves_no_temp_file() {
        let path = temp_path("nested");
        let settings = AppSettings {
            theme: "light".into(),
            ..Default::default()
        };
        save_to(&path, &settings).unwrap();
        assert!(path.exists());
        assert!(!path.with_extension("json.tmp").exists());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
