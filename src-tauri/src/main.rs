//! ClassIn 视频下载工具 - Tauri 2 后端入口。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod downloader;
mod logger;
mod m3u8;
mod models;
mod parser;
mod settings;

use downloader::{DownloadManager, TauriReporter};
use models::{AppSettings, VideoItem};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Emitter, Manager};
use tokio::sync::Mutex;

pub struct AppState {
    pub manager: DownloadManager,
    pub watcher: Mutex<Option<clipboard::ClipboardWatcher>>,
}

#[tauri::command]
fn parse_videos(content: String) -> Vec<VideoItem> {
    let videos = parser::parse_videos(&content);
    log::info!("解析到 {} 个视频链接", videos.len());
    videos
}

#[tauri::command]
async fn read_clipboard() -> Result<String, String> {
    clipboard::read_clipboard().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn write_clipboard(text: String) -> Result<(), String> {
    clipboard::write_clipboard(&text)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn copy_get_lesson_record_info() -> Result<(), String> {
    clipboard::copy_get_lesson_record_info_command()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn start_clipboard_watch(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let mut guard = state.watcher.lock().await;
    if guard.is_some() {
        return Ok(());
    }
    *guard = Some(clipboard::start_clipboard_watcher(app));
    Ok(())
}

#[tauri::command]
async fn stop_clipboard_watch(state: tauri::State<'_, AppState>) -> Result<(), String> {
    if let Some(watcher) = state.watcher.lock().await.take() {
        watcher.cancel();
    }
    Ok(())
}

#[tauri::command]
async fn start_downloads(
    app: tauri::AppHandle,
    videos: Vec<VideoItem>,
    dir: String,
    max_concurrent: usize,
    max_threads: usize,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let reporter: Arc<dyn downloader::DownloadReporter> = Arc::new(TauriReporter::new(app));
    state
        .manager
        .start_downloads(
            reporter,
            videos,
            PathBuf::from(dir),
            max_concurrent,
            max_threads,
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn cancel_download(video_id: u32, state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.manager.cancel_download(video_id).await;
    Ok(())
}

#[tauri::command]
async fn cancel_all_downloads(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.manager.cancel_all().await;
    Ok(())
}

#[tauri::command]
async fn pause_download(video_id: u32, state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.manager.set_paused(video_id, true).await;
    Ok(())
}

#[tauri::command]
async fn resume_download(video_id: u32, state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.manager.set_paused(video_id, false).await;
    Ok(())
}

#[tauri::command]
async fn select_directory() -> Result<String, String> {
    let picked = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_folder())
        .await
        .map_err(|e| e.to_string())?;
    picked
        .map(|path| path.to_string_lossy().to_string())
        .ok_or_else(|| "未选择目录".to_string())
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    DownloadManager::open_download_folder(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_default_dir() -> String {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .map(|dir| dir.join("ClassInDownloads").to_string_lossy().to_string())
        .unwrap_or_else(|| "ClassInDownloads".to_string())
}

#[tauri::command]
fn initialize_log() -> Result<(), String> {
    logger::clear_log().map_err(|e| e.to_string())
}

#[tauri::command]
fn read_logs() -> Result<Vec<String>, String> {
    logger::read_log().map_err(|e| e.to_string())
}

#[tauri::command]
fn load_settings() -> AppSettings {
    settings::load_settings()
}

#[tauri::command]
fn save_settings(new_settings: AppSettings) -> Result<(), String> {
    settings::save_settings(&new_settings).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_version(app: tauri::AppHandle) -> Result<String, String> {
    Ok(app.package_info().version.to_string())
}

#[tauri::command]
fn show_window(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            settings::init(app.handle());
            if let Err(e) = logger::init(app.handle()) {
                eprintln!("初始化日志失败: {e}");
            }

            let watcher = clipboard::start_clipboard_watcher(app.handle().clone());
            app.manage(AppState {
                manager: DownloadManager::new(),
                watcher: Mutex::new(Some(watcher)),
            });

            let _ = app.handle().emit("app-ready", ());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            parse_videos,
            read_clipboard,
            write_clipboard,
            copy_get_lesson_record_info,
            start_clipboard_watch,
            stop_clipboard_watch,
            start_downloads,
            cancel_download,
            cancel_all_downloads,
            pause_download,
            resume_download,
            select_directory,
            open_folder,
            get_default_dir,
            initialize_log,
            read_logs,
            load_settings,
            save_settings,
            get_version,
            show_window,
        ])
        .run(tauri::generate_context!())
        .expect("运行 Tauri 应用失败");
}
