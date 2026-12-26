//! 下载引擎：支持 HTTP 断点续传、HLS 分片并发下载、暂停/取消与自动重试。
use crate::m3u8::{self, M3u8Playlist};
use crate::models::{
    resolve_video_path, DownloadFinished, DownloadResume, DownloadStatus, ProgressUpdate, VideoItem,
};
use anyhow::{anyhow, bail, Context, Result};
use futures_util::stream::StreamExt;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncSeekExt, AsyncWriteExt, SeekFrom};
use tokio::sync::{Mutex, Semaphore};
use url::Url;

const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";
const REFERER: &str = "https://www.eeo.cn/";
const MAX_RETRIES: u32 = 4;
const MAX_HLS_DEPTH: u8 = 3;
const UI_THROTTLE_MS: u128 = 100;
const PAUSE_POLL_MS: u64 = 100;
const CONNECT_TIMEOUT_SECS: u64 = 15;
const READ_TIMEOUT_SECS: u64 = 60;

pub const EVT_PROGRESS: &str = "dl-progress";
pub const EVT_FINISHED: &str = "dl-finished";

/// 用于区分用户取消与真实下载错误。
#[derive(Debug)]
struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "下载已取消")
    }
}

impl std::error::Error for Cancelled {}

fn cancelled_err() -> anyhow::Error {
    Cancelled.into()
}

fn is_cancelled(err: &anyhow::Error) -> bool {
    err.downcast_ref::<Cancelled>().is_some()
}

/// 进度/结束事件接收器，便于在无 Tauri 运行时环境中测试下载核心。
pub trait DownloadReporter: Send + Sync {
    fn progress(&self, update: ProgressUpdate);
    fn finished(&self, result: DownloadFinished);
}

/// Tauri 事件实现。
pub struct TauriReporter {
    app: AppHandle,
}

impl TauriReporter {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl DownloadReporter for TauriReporter {
    fn progress(&self, update: ProgressUpdate) {
        if let Err(e) = self.app.emit(EVT_PROGRESS, update) {
            log::warn!("发送进度事件失败: {e}");
        }
    }

    fn finished(&self, result: DownloadFinished) {
        if let Err(e) = self.app.emit(EVT_FINISHED, result) {
            log::warn!("发送完成事件失败: {e}");
        }
    }
}

#[derive(Default)]
struct TaskControl {
    cancelled: AtomicBool,
    paused: AtomicBool,
}

impl TaskControl {
    fn is_cancelled(&self, global: &AtomicBool) -> bool {
        global.load(Ordering::SeqCst) || self.cancelled.load(Ordering::SeqCst)
    }

    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }
}

#[derive(Debug)]
struct DownloadMeta {
    downloaded: u64,
    total: u64,
}

/// 下载任务管理器（克隆代价很低，内部共享任务表）。
#[derive(Clone, Default)]
pub struct DownloadManager {
    tasks: Arc<Mutex<HashMap<u32, Arc<TaskControl>>>>,
    global_cancel: Arc<AtomicBool>,
}

impl DownloadManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// 启动一批下载任务；立即返回，实际调度在后台进行。
    pub async fn start_downloads(
        &self,
        reporter: Arc<dyn DownloadReporter>,
        videos: Vec<VideoItem>,
        dir: PathBuf,
        max_concurrent: usize,
        max_threads: usize,
    ) -> Result<()> {
        if videos.is_empty() {
            bail!("没有可下载的视频");
        }
        if dir.as_os_str().is_empty() {
            bail!("下载目录不能为空");
        }
        for video in &videos {
            let parsed = Url::parse(&video.url).map_err(|_| anyhow!("无效的视频链接"))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                bail!("仅支持 http/https 视频链接");
            }
        }

        tokio::fs::create_dir_all(&dir)
            .await
            .with_context(|| format!("创建下载目录失败: {}", dir.display()))?;
        let dir = tokio::fs::canonicalize(&dir).await.unwrap_or(dir);

        self.global_cancel.store(false, Ordering::SeqCst);
        let max_concurrent = max_concurrent.clamp(1, 16);
        let max_threads = max_threads.clamp(1, 256);
        let client = build_client()?;

        // 预先登记所有任务，使排队中的任务同样支持暂停/取消。
        {
            let mut tasks = self.tasks.lock().await;
            for video in &videos {
                tasks.insert(video.id, Arc::new(TaskControl::default()));
            }
        }

        let manager = self.clone();
        tauri::async_runtime::spawn(async move {
            let semaphore = Arc::new(Semaphore::new(max_concurrent));
            for video in videos {
                let control = { manager.tasks.lock().await.get(&video.id).cloned() };
                let Some(control) = control else { continue };

                let Ok(permit) = semaphore.clone().acquire_owned().await else {
                    break;
                };
                if control.is_cancelled(&manager.global_cancel) {
                    manager
                        .finish_task(
                            &reporter,
                            &video,
                            DownloadStatus::Cancelled,
                            String::new(),
                            0,
                            0,
                        )
                        .await;
                    drop(permit);
                    continue;
                }

                let client = client.clone();
                let dir = dir.clone();
                let reporter = reporter.clone();
                let manager = manager.clone();
                let global = manager.global_cancel.clone();
                tokio::spawn(async move {
                    let is_hls = m3u8::is_m3u8_url(&video.url);
                    let out_path = resolve_video_path(&dir, &video, is_hls);
                    let result = download_one(
                        &client,
                        &video,
                        &out_path,
                        max_threads,
                        &control,
                        &global,
                        &reporter,
                    )
                    .await;
                    drop(permit);
                    match result {
                        Ok(meta) => {
                            log::info!("下载完成: {} -> {}", video.name, out_path.display());
                            manager
                                .finish_task(
                                    &reporter,
                                    &video,
                                    DownloadStatus::Completed,
                                    String::new(),
                                    meta.downloaded,
                                    meta.total,
                                )
                                .await;
                        }
                        Err(err) if is_cancelled(&err) => {
                            log::info!("下载已取消: {}", video.name);
                            manager
                                .finish_task(
                                    &reporter,
                                    &video,
                                    DownloadStatus::Cancelled,
                                    String::new(),
                                    0,
                                    0,
                                )
                                .await;
                        }
                        Err(err) => {
                            log::error!("下载失败: {} ({err:#})", video.name);
                            manager
                                .finish_task(
                                    &reporter,
                                    &video,
                                    DownloadStatus::Failed,
                                    err.to_string(),
                                    0,
                                    0,
                                )
                                .await;
                        }
                    }
                });
            }
        });

        Ok(())
    }

    async fn finish_task(
        &self,
        reporter: &Arc<dyn DownloadReporter>,
        video: &VideoItem,
        status: DownloadStatus,
        error_message: String,
        downloaded: u64,
        total: u64,
    ) {
        self.tasks.lock().await.remove(&video.id);
        reporter.finished(DownloadFinished {
            video_id: video.id,
            status,
            error_message,
            downloaded,
            total,
        });
    }

    pub async fn cancel_download(&self, video_id: u32) {
        if let Some(control) = self.tasks.lock().await.get(&video_id) {
            control.cancelled.store(true, Ordering::SeqCst);
        }
    }

    pub async fn cancel_all(&self) {
        self.global_cancel.store(true, Ordering::SeqCst);
        let tasks = self.tasks.lock().await;
        for control in tasks.values() {
            control.cancelled.store(true, Ordering::SeqCst);
        }
    }

    pub async fn set_paused(&self, video_id: u32, paused: bool) {
        if let Some(control) = self.tasks.lock().await.get(&video_id) {
            control.paused.store(paused, Ordering::SeqCst);
        }
    }

    /// 校验路径为存在的目录后调用系统文件管理器打开。
    pub fn open_download_folder(path: &str) -> Result<()> {
        let path = path.trim();
        if path.is_empty() {
            bail!("目录路径为空");
        }
        let metadata = std::fs::metadata(path).with_context(|| format!("目录不存在: {path}"))?;
        if !metadata.is_dir() {
            bail!("路径不是目录: {path}");
        }
        open::that(path).context("打开下载目录失败")?;
        Ok(())
    }
}

/// 移除 reqwest 错误中的 URL，避免带令牌的链接写入日志。
fn reqwest_error_message(err: reqwest::Error) -> String {
    err.without_url().to_string()
}

fn build_client() -> Result<reqwest::Client> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::REFERER,
        REFERER.parse().context("Referer 请求头无效")?,
    );
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .default_headers(headers)
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .read_timeout(Duration::from_secs(READ_TIMEOUT_SECS))
        .pool_max_idle_per_host(16)
        .build()
        .context("创建 HTTP 客户端失败")
}

async fn download_one(
    client: &reqwest::Client,
    video: &VideoItem,
    out_path: &Path,
    max_threads: usize,
    control: &Arc<TaskControl>,
    global: &Arc<AtomicBool>,
    reporter: &Arc<dyn DownloadReporter>,
) -> Result<DownloadMeta> {
    if control.is_cancelled(global) {
        return Err(cancelled_err());
    }
    let is_hls = m3u8::is_m3u8_url(&video.url);
    reporter.progress(ProgressUpdate::new(
        video.id,
        DownloadStatus::Resolving,
        if is_hls { "解析中" } else { "准备下载" },
    ));
    if is_hls {
        hls_download(
            client,
            video,
            out_path,
            max_threads,
            control,
            global,
            reporter,
        )
        .await
    } else {
        http_download(client, video, out_path, control, global, reporter).await
    }
}

fn resume_path(out_path: &Path) -> PathBuf {
    append_suffix(out_path, ".json")
}

fn parts_dir(out_path: &Path) -> PathBuf {
    let file_name = out_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("video");
    out_path.with_file_name(format!("{file_name}.parts"))
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn percent(downloaded: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (downloaded as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
    }
}

async fn load_resume(out_path: &Path) -> Option<DownloadResume> {
    let data = tokio::fs::read_to_string(resume_path(out_path))
        .await
        .ok()?;
    serde_json::from_str(&data).ok()
}

async fn save_resume(out_path: &Path, url: &str, total: u64, downloaded: u64) {
    let resume = DownloadResume {
        url: url.to_string(),
        total,
        downloaded,
    };
    let Ok(json) = serde_json::to_vec_pretty(&resume) else {
        return;
    };
    let path = resume_path(out_path);
    if let Err(e) = atomic_write(out_path, &path, &json).await {
        log::debug!("写入续传信息失败: {e}");
    }
}

async fn remove_resume(out_path: &Path) {
    let _ = tokio::fs::remove_file(resume_path(out_path)).await;
}

async fn atomic_write(base_path: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = append_suffix(target, ".tmp");
    if let Some(parent) = base_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&tmp, bytes).await?;
    if tokio::fs::rename(&tmp, target).await.is_err() {
        let _ = tokio::fs::remove_file(target).await;
        tokio::fs::rename(&tmp, target).await?;
    }
    Ok(())
}

async fn truncate_file(path: &Path, len: u64) -> Result<()> {
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)
        .await?;
    if file.metadata().await?.len() != len {
        file.set_len(len).await?;
    }
    Ok(())
}

fn parse_content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers.get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?;
    let (_, total) = value.rsplit_once('/')?;
    total.trim().parse::<u64>().ok()
}

async fn head_content_length(client: &reqwest::Client, url: &str) -> u64 {
    match client.head(url).send().await {
        Ok(response) if response.status().is_success() => response.content_length().unwrap_or(0),
        _ => 0,
    }
}

async fn wait_while_paused(
    control: &TaskControl,
    global: &AtomicBool,
    reporter: &dyn DownloadReporter,
    video_id: u32,
    downloaded: u64,
    total: u64,
    phase_on_resume: &str,
) -> Result<()> {
    if !control.is_paused() {
        return Ok(());
    }
    let current_percent = percent(downloaded, total);
    reporter.progress(ProgressUpdate {
        video_id,
        downloaded,
        total,
        speed: 0.0,
        remaining_secs: 0,
        status: DownloadStatus::Paused,
        phase: "已暂停".to_string(),
        percent: current_percent,
        error_message: String::new(),
    });
    while control.is_paused() {
        if control.is_cancelled(global) {
            return Err(cancelled_err());
        }
        tokio::time::sleep(Duration::from_millis(PAUSE_POLL_MS)).await;
    }
    if control.is_cancelled(global) {
        return Err(cancelled_err());
    }
    reporter.progress(ProgressUpdate {
        video_id,
        downloaded,
        total,
        speed: 0.0,
        remaining_secs: 0,
        status: DownloadStatus::Downloading,
        phase: phase_on_resume.to_string(),
        percent: current_percent,
        error_message: String::new(),
    });
    Ok(())
}

async fn http_download(
    client: &reqwest::Client,
    video: &VideoItem,
    out_path: &Path,
    control: &Arc<TaskControl>,
    global: &Arc<AtomicBool>,
    reporter: &Arc<dyn DownloadReporter>,
) -> Result<DownloadMeta> {
    let url = video.url.as_str();
    let head_total = head_content_length(client, url).await;
    let resume = load_resume(out_path).await;

    let mut downloaded = match &resume {
        Some(r) if r.url == url => r.downloaded,
        _ => 0,
    };
    let file_len = tokio::fs::metadata(out_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if downloaded > file_len {
        downloaded = file_len;
    }

    let mut total = head_total;
    if total == 0 {
        if let Some(r) = &resume {
            if r.url == url {
                total = r.total;
            }
        }
    }
    if total > 0 && downloaded > total {
        downloaded = total;
    }

    if total > 0 && downloaded >= total && file_len >= total {
        remove_resume(out_path).await;
        return Ok(DownloadMeta {
            downloaded: total,
            total,
        });
    }

    truncate_file(out_path, downloaded).await?;

    let mut attempt: u32 = 0;
    let mut last_error = String::new();

    loop {
        if control.is_cancelled(global) {
            save_resume(out_path, url, total, downloaded).await;
            return Err(cancelled_err());
        }
        wait_while_paused(
            control,
            global,
            reporter.as_ref(),
            video.id,
            downloaded,
            total,
            "下载中",
        )
        .await?;

        attempt += 1;
        if attempt > MAX_RETRIES {
            return Err(anyhow!("下载失败（已重试 {MAX_RETRIES} 次）: {last_error}"));
        }
        if attempt > 1 {
            let backoff = 1u64 << (attempt - 2).min(3);
            tokio::time::sleep(Duration::from_secs(backoff)).await;
        }

        let mut request = client.get(url);
        if downloaded > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={downloaded}-"));
        }
        let response = match request.send().await {
            Ok(response) => response,
            Err(e) => {
                let message = reqwest_error_message(e);
                last_error = message.clone();
                log::debug!("请求失败（第 {attempt} 次）: {message}");
                continue;
            }
        };

        let status = response.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            if total > 0 && downloaded >= total {
                remove_resume(out_path).await;
                return Ok(DownloadMeta { downloaded, total });
            }
            downloaded = 0;
            total = head_total;
            truncate_file(out_path, 0).await?;
            last_error = "Range 不可满足，已从头开始".to_string();
            continue;
        }
        if !status.is_success() {
            last_error = format!("HTTP {status}");
            log::warn!("服务器返回 HTTP {status}（第 {attempt} 次尝试）");
            continue;
        }

        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            if let Some(parsed_total) = parse_content_range_total(response.headers()) {
                total = parsed_total;
            } else if total == 0 {
                total = response
                    .content_length()
                    .map(|len| downloaded.saturating_add(len))
                    .unwrap_or(0);
            }
        } else {
            // 服务器忽略 Range 返回 200，需要清空文件从头写入，避免拼接重复内容。
            if downloaded > 0 {
                downloaded = 0;
                truncate_file(out_path, 0).await?;
            }
            total = response.content_length().unwrap_or(head_total);
        }
        if total == 0 {
            if let Some(len) = response.content_length() {
                total = downloaded.saturating_add(len);
            }
        }

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(out_path)
            .await
            .with_context(|| format!("打开输出文件失败: {}", out_path.display()))?;
        file.seek(SeekFrom::Start(downloaded)).await?;

        let mut stream = response.bytes_stream();
        let mut last_emit = Instant::now();
        let mut last_bytes = downloaded;
        let mut last_instant = Instant::now();
        let mut stream_error: Option<String> = None;

        while let Some(chunk) = stream.next().await {
            if control.is_cancelled(global) {
                let _ = file.flush().await;
                save_resume(out_path, url, total, downloaded).await;
                return Err(cancelled_err());
            }
            if control.is_paused() {
                let _ = file.flush().await;
                save_resume(out_path, url, total, downloaded).await;
                wait_while_paused(
                    control,
                    global,
                    reporter.as_ref(),
                    video.id,
                    downloaded,
                    total,
                    "下载中",
                )
                .await?;
            }

            let bytes = match chunk {
                Ok(bytes) => bytes,
                Err(e) => {
                    stream_error = Some(reqwest_error_message(e));
                    break;
                }
            };
            file.write_all(&bytes).await?;
            downloaded = downloaded.saturating_add(bytes.len() as u64);

            let now = Instant::now();
            if now.duration_since(last_emit).as_millis() >= UI_THROTTLE_MS {
                let elapsed = now.duration_since(last_instant).as_secs_f64().max(0.001);
                let speed = downloaded.saturating_sub(last_bytes) as f64 / elapsed;
                let remaining = if speed > 0.0 && total > downloaded {
                    ((total - downloaded) as f64 / speed).ceil() as u64
                } else {
                    0
                };
                reporter.progress(ProgressUpdate {
                    video_id: video.id,
                    downloaded,
                    total,
                    speed,
                    remaining_secs: remaining,
                    status: DownloadStatus::Downloading,
                    phase: "下载中".to_string(),
                    percent: percent(downloaded, total),
                    error_message: String::new(),
                });
                last_emit = now;
                last_bytes = downloaded;
                last_instant = now;
            }
        }

        if let Some(err) = stream_error {
            last_error = err;
            let _ = file.flush().await;
            save_resume(out_path, url, total, downloaded).await;
            log::debug!("传输中断（第 {attempt} 次）: {last_error}");
            continue;
        }

        let _ = file.flush().await;
        if total > 0 && downloaded < total {
            last_error = format!("连接提前结束（{downloaded}/{total}）");
            save_resume(out_path, url, total, downloaded).await;
            continue;
        }

        remove_resume(out_path).await;
        let final_total = if total == 0 { downloaded } else { total };
        return Ok(DownloadMeta {
            downloaded,
            total: final_total,
        });
    }
}

async fn fetch_text_with_retry(
    client: &reqwest::Client,
    url: &str,
    control: &Arc<TaskControl>,
    global: &Arc<AtomicBool>,
) -> Result<String> {
    let mut last_error = String::new();
    for attempt in 1..=MAX_RETRIES {
        if control.is_cancelled(global) {
            return Err(cancelled_err());
        }
        if attempt > 1 {
            tokio::time::sleep(Duration::from_millis(300 * (1u64 << (attempt - 2).min(3)))).await;
        }
        match client.get(url).send().await {
            Ok(response) if response.status().is_success() => match response.text().await {
                Ok(text) => return Ok(text),
                Err(e) => last_error = reqwest_error_message(e),
            },
            Ok(response) => last_error = format!("HTTP {}", response.status()),
            Err(e) => last_error = reqwest_error_message(e),
        }
    }
    Err(anyhow!("获取播放列表失败: {last_error}"))
}

async fn fetch_media_playlist(
    client: &reqwest::Client,
    url: &str,
    control: &Arc<TaskControl>,
    global: &Arc<AtomicBool>,
) -> Result<M3u8Playlist> {
    let mut current = url.to_string();
    for depth in 0..=MAX_HLS_DEPTH {
        if control.is_cancelled(global) {
            return Err(cancelled_err());
        }
        let text = fetch_text_with_retry(client, &current, control, global).await?;
        let playlist = M3u8Playlist::parse(&text, &current).context("解析 M3U8 播放列表失败")?;
        if playlist.encrypted {
            return Ok(playlist);
        }
        if !playlist.is_master {
            return Ok(playlist);
        }
        if depth == MAX_HLS_DEPTH {
            bail!("M3U8 主播放列表嵌套层级过深");
        }
        let variant = playlist
            .best_variant()
            .ok_or_else(|| anyhow!("主播放列表中没有可用码率"))?;
        current = variant.uri.clone();
    }
    unreachable!("循环在达到最大深度前一定返回")
}

async fn download_segment(
    client: &reqwest::Client,
    uri: &str,
    part_path: &Path,
    control: &Arc<TaskControl>,
    global: &Arc<AtomicBool>,
    reporter: &Arc<dyn DownloadReporter>,
    video_id: u32,
) -> Result<()> {
    let mut last_error = String::new();
    for attempt in 1..=MAX_RETRIES {
        if control.is_cancelled(global) {
            return Err(cancelled_err());
        }
        wait_while_paused(
            control,
            global,
            reporter.as_ref(),
            video_id,
            0,
            0,
            "分段下载",
        )
        .await?;
        if attempt > 1 {
            tokio::time::sleep(Duration::from_millis(300 * (1u64 << (attempt - 2).min(3)))).await;
        }
        match client.get(uri).send().await {
            Ok(response) if response.status().is_success() => match response.bytes().await {
                Ok(bytes) if !bytes.is_empty() => {
                    let tmp = append_suffix(part_path, ".tmp");
                    tokio::fs::write(&tmp, &bytes).await?;
                    if tokio::fs::rename(&tmp, part_path).await.is_err() {
                        let _ = tokio::fs::remove_file(part_path).await;
                        tokio::fs::rename(&tmp, part_path).await?;
                    }
                    return Ok(());
                }
                Ok(_) => last_error = "分片内容为空".to_string(),
                Err(e) => last_error = reqwest_error_message(e),
            },
            Ok(response) => last_error = format!("HTTP {}", response.status()),
            Err(e) => last_error = reqwest_error_message(e),
        }
        log::debug!("分片下载重试（第 {attempt} 次）: {last_error}");
    }
    Err(anyhow!("分片下载失败: {last_error}"))
}

async fn hls_download(
    client: &reqwest::Client,
    video: &VideoItem,
    out_path: &Path,
    max_threads: usize,
    control: &Arc<TaskControl>,
    global: &Arc<AtomicBool>,
    reporter: &Arc<dyn DownloadReporter>,
) -> Result<DownloadMeta> {
    let playlist = fetch_media_playlist(client, &video.url, control, global).await?;
    if playlist.encrypted {
        bail!("暂不支持加密的 HLS（AES-128）流");
    }
    let segments = playlist.segments;
    let total_segments = segments.len();
    let parts = parts_dir(out_path);
    tokio::fs::create_dir_all(&parts).await?;

    let completed = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let downloaded_bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut pending: Vec<(usize, m3u8::TsSegment, PathBuf)> = Vec::new();
    let mut existing_bytes = 0u64;

    for (index, segment) in segments.into_iter().enumerate() {
        let part_path = parts.join(format!("{index:05}.ts"));
        let existing = tokio::fs::metadata(&part_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if existing > 0 {
            completed.fetch_add(1, Ordering::SeqCst);
            existing_bytes = existing_bytes.saturating_add(existing);
        } else {
            pending.push((index, segment, part_path));
        }
    }
    downloaded_bytes.store(existing_bytes, Ordering::SeqCst);

    let initial_done = completed.load(Ordering::SeqCst);
    reporter.progress(ProgressUpdate {
        video_id: video.id,
        downloaded: existing_bytes,
        total: 0,
        speed: 0.0,
        remaining_secs: 0,
        status: DownloadStatus::Downloading,
        phase: format!("分段下载 {initial_done}/{total_segments}"),
        percent: percent(initial_done, total_segments as u64),
        error_message: String::new(),
    });

    let semaphore = Arc::new(Semaphore::new(max_threads.max(1)));
    let mut handles = Vec::with_capacity(pending.len());
    for (_index, segment, part_path) in pending {
        if control.is_cancelled(global) {
            break;
        }
        let Ok(permit) = semaphore.clone().acquire_owned().await else {
            break;
        };
        let client = client.clone();
        let control = control.clone();
        let global = global.clone();
        let reporter = reporter.clone();
        let completed = completed.clone();
        let downloaded_bytes = downloaded_bytes.clone();
        let video_id = video.id;
        handles.push(tokio::spawn(async move {
            let result = download_segment(
                &client,
                &segment.uri,
                &part_path,
                &control,
                &global,
                &reporter,
                video_id,
            )
            .await;
            drop(permit);
            if result.is_ok() {
                let size = tokio::fs::metadata(&part_path)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(0);
                let done = completed.fetch_add(1, Ordering::SeqCst) + 1;
                let bytes = downloaded_bytes.fetch_add(size, Ordering::SeqCst) + size;
                reporter.progress(ProgressUpdate {
                    video_id,
                    downloaded: bytes,
                    total: 0,
                    speed: 0.0,
                    remaining_secs: 0,
                    status: DownloadStatus::Downloading,
                    phase: format!("分段下载 {done}/{total_segments}"),
                    percent: percent(done, total_segments as u64),
                    error_message: String::new(),
                });
            }
            result
        }));
    }

    let mut first_error: Option<anyhow::Error> = None;
    for handle in handles {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(anyhow!("分片任务异常终止: {err}"));
                }
            }
        }
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    if control.is_cancelled(global) {
        return Err(cancelled_err());
    }
    if completed.load(Ordering::SeqCst) < total_segments as u64 {
        bail!("分片下载不完整");
    }

    reporter.progress(ProgressUpdate::new(
        video.id,
        DownloadStatus::Downloading,
        "合并分片中",
    ));
    let tmp_out = append_suffix(out_path, ".tmp");
    {
        let mut output = File::create(&tmp_out)
            .await
            .with_context(|| format!("创建输出文件失败: {}", tmp_out.display()))?;
        for index in 0..total_segments {
            let part_path = parts.join(format!("{index:05}.ts"));
            let mut part = File::open(&part_path)
                .await
                .with_context(|| format!("打开分片失败: {}", part_path.display()))?;
            tokio::io::copy(&mut part, &mut output).await?;
        }
        output.flush().await?;
    }
    if tokio::fs::rename(&tmp_out, out_path).await.is_err() {
        let _ = tokio::fs::remove_file(out_path).await;
        tokio::fs::rename(&tmp_out, out_path).await?;
    }
    let _ = tokio::fs::remove_dir_all(&parts).await;

    let downloaded = downloaded_bytes.load(Ordering::SeqCst);
    Ok(DownloadMeta {
        downloaded,
        total: downloaded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[derive(Default)]
    struct RecordingReporter {
        progress: std::sync::Mutex<Vec<ProgressUpdate>>,
        finished: std::sync::Mutex<Vec<DownloadFinished>>,
    }

    impl DownloadReporter for RecordingReporter {
        fn progress(&self, update: ProgressUpdate) {
            self.progress.lock().unwrap().push(update);
        }

        fn finished(&self, result: DownloadFinished) {
            self.finished.lock().unwrap().push(result);
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "classin-dl-downloader-test-{}-{}-{}",
            std::process::id(),
            name,
            id
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_resume_path_and_parts_dir() {
        let path = PathBuf::from("video.mp4");
        assert_eq!(resume_path(&path), PathBuf::from("video.mp4.json"));
        assert_eq!(parts_dir(&path), PathBuf::from("video.mp4.parts"));
    }

    #[test]
    fn test_build_client_creates_successfully() {
        assert!(build_client().is_ok());
    }

    #[tokio::test]
    async fn test_download_manager_new_is_empty() {
        let manager = DownloadManager::new();
        assert!(manager.tasks.lock().await.is_empty());
    }

    #[tokio::test]
    async fn test_cancel_download_sets_flag() {
        let manager = DownloadManager::new();
        let control = Arc::new(TaskControl::default());
        manager.tasks.lock().await.insert(1, control.clone());
        manager.cancel_download(1).await;
        assert!(control.cancelled.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn test_cancel_all_sets_flags() {
        let manager = DownloadManager::new();
        let control = Arc::new(TaskControl::default());
        manager.tasks.lock().await.insert(1, control.clone());
        assert!(!manager.global_cancel.load(Ordering::SeqCst));
        manager.cancel_all().await;
        assert!(manager.global_cancel.load(Ordering::SeqCst));
        assert!(control.cancelled.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn test_set_paused_updates_task() {
        let manager = DownloadManager::new();
        let control = Arc::new(TaskControl::default());
        manager.tasks.lock().await.insert(1, control.clone());
        manager.set_paused(1, true).await;
        assert!(control.paused.load(Ordering::SeqCst));
        manager.set_paused(1, false).await;
        assert!(!control.paused.load(Ordering::SeqCst));
    }

    #[test]
    fn test_parse_content_range_total() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::CONTENT_RANGE,
            "bytes 100-199/1000".parse().unwrap(),
        );
        assert_eq!(parse_content_range_total(&headers), Some(1000));
        headers.insert(
            reqwest::header::CONTENT_RANGE,
            "bytes 0-99/*".parse().unwrap(),
        );
        assert_eq!(parse_content_range_total(&headers), None);
    }

    #[test]
    fn test_percent_clamps() {
        assert_eq!(percent(0, 0), 0.0);
        assert_eq!(percent(50, 100), 50.0);
        assert_eq!(percent(150, 100), 100.0);
    }

    #[tokio::test]
    async fn test_save_and_load_resume() {
        let dir = temp_dir("resume");
        let out = dir.join("video.mp4");
        save_resume(&out, "https://example.com/video.mp4", 1000, 400).await;
        let resume = load_resume(&out).await.unwrap();
        assert_eq!(resume.url, "https://example.com/video.mp4");
        assert_eq!(resume.total, 1000);
        assert_eq!(resume.downloaded, 400);
        remove_resume(&out).await;
        assert!(load_resume(&out).await.is_none());
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[test]
    fn test_open_download_folder_rejects_missing_path() {
        assert!(DownloadManager::open_download_folder("").is_err());
        assert!(
            DownloadManager::open_download_folder("Z:\\definitely-missing-classin-dir").is_err()
        );
    }

    /// 简易本地 HTTP 测试服务器，支持 Range 与多路径文件。
    struct TestServer {
        base_url: String,
        range_seen: Arc<AtomicBool>,
        requests: Arc<std::sync::Mutex<Vec<String>>>,
    }

    async fn spawn_file_server(files: HashMap<String, Vec<u8>>, support_range: bool) -> TestServer {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let files = Arc::new(files);
        let range_seen = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let range_seen_bg = range_seen.clone();
        let requests_bg = requests.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let files = files.clone();
                let range_seen = range_seen_bg.clone();
                let requests = requests_bg.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    loop {
                        let Ok(n) = socket.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let request = String::from_utf8_lossy(&buf);
                    let mut lines = request.lines();
                    let request_line = lines.next().unwrap_or("");
                    let mut parts = request_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let target = parts.next().unwrap_or("/");
                    let path = target.split('?').next().unwrap_or(target);
                    let range_start = lines
                        .filter_map(|line| {
                            let lower = line.to_ascii_lowercase();
                            lower
                                .strip_prefix("range: bytes=")
                                .and_then(|v| v.split('-').next())
                                .and_then(|s| s.parse::<u64>().ok())
                        })
                        .next();
                    requests
                        .lock()
                        .unwrap()
                        .push(format!("{method} {path} range={range_start:?}"));

                    let Some(body) = files.get(path) else {
                        let response = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(response.as_bytes()).await;
                        return;
                    };
                    let total = body.len() as u64;
                    if method == "HEAD" {
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                        );
                        let _ = socket.write_all(response.as_bytes()).await;
                        return;
                    }
                    if let Some(start) = range_start.filter(|s| *s > 0) {
                        if support_range && start < total {
                            range_seen.store(true, Ordering::SeqCst);
                            let slice = &body[start as usize..];
                            let header = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                                slice.len(),
                                start,
                                total - 1,
                                total
                            );
                            let _ = socket.write_all(header.as_bytes()).await;
                            let _ = socket.write_all(slice).await;
                            return;
                        }
                        if support_range && start >= total {
                            let response = format!(
                                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = socket.write_all(response.as_bytes()).await;
                            return;
                        }
                    }
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(body).await;
                });
            }
        });
        TestServer {
            base_url: format!("http://{addr}"),
            range_seen,
            requests,
        }
    }

    #[tokio::test]
    async fn test_http_download_completes() {
        let content: Vec<u8> = b"0123456789abcdef"
            .iter()
            .copied()
            .cycle()
            .take(4096)
            .collect();
        let mut files = HashMap::new();
        files.insert("/video.mp4".to_string(), content.clone());
        let server = spawn_file_server(files, true).await;
        let dir = temp_dir("http-complete");
        let out = dir.join("video.mp4");
        let video = VideoItem::new(1, "video".into(), format!("{}/video.mp4", server.base_url));
        let control = Arc::new(TaskControl::default());
        let global = Arc::new(AtomicBool::new(false));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());

        let meta = http_download(
            &build_client().unwrap(),
            &video,
            &out,
            &control,
            &global,
            &reporter,
        )
        .await
        .unwrap();
        assert_eq!(meta.total, content.len() as u64);
        assert_eq!(meta.downloaded, content.len() as u64);
        assert_eq!(tokio::fs::read(&out).await.unwrap(), content);
        assert!(!resume_path(&out).exists());
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn test_http_download_resumes_with_range() {
        let content: Vec<u8> = b"abcdefghij".iter().copied().cycle().take(2000).collect();
        let mut files = HashMap::new();
        files.insert("/video.mp4".to_string(), content.clone());
        let server = spawn_file_server(files, true).await;
        let dir = temp_dir("http-resume");
        let out = dir.join("video.mp4");
        let url = format!("{}/video.mp4", server.base_url);
        tokio::fs::write(&out, &content[..600]).await.unwrap();
        save_resume(&out, &url, content.len() as u64, 600).await;

        let video = VideoItem::new(1, "video".into(), url);
        let control = Arc::new(TaskControl::default());
        let global = Arc::new(AtomicBool::new(false));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());
        http_download(
            &build_client().unwrap(),
            &video,
            &out,
            &control,
            &global,
            &reporter,
        )
        .await
        .unwrap();
        assert_eq!(tokio::fs::read(&out).await.unwrap(), content);
        assert!(server.range_seen.load(Ordering::SeqCst));
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn test_http_download_restarts_when_server_ignores_range() {
        let content: Vec<u8> = b"0123456789".iter().copied().cycle().take(1500).collect();
        let mut files = HashMap::new();
        files.insert("/video.mp4".to_string(), content.clone());
        let server = spawn_file_server(files, false).await;
        let dir = temp_dir("http-no-range");
        let out = dir.join("video.mp4");
        let url = format!("{}/video.mp4", server.base_url);
        tokio::fs::write(&out, &content[..500]).await.unwrap();
        save_resume(&out, &url, content.len() as u64, 500).await;

        let video = VideoItem::new(1, "video".into(), url);
        let control = Arc::new(TaskControl::default());
        let global = Arc::new(AtomicBool::new(false));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());
        http_download(
            &build_client().unwrap(),
            &video,
            &out,
            &control,
            &global,
            &reporter,
        )
        .await
        .unwrap();
        // 必须重头写入而不是把完整文件追加到旧数据后面
        assert_eq!(tokio::fs::read(&out).await.unwrap(), content);
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn test_http_download_cancelled_before_start() {
        let dir = temp_dir("http-cancel");
        let out = dir.join("video.mp4");
        let video = VideoItem::new(1, "video".into(), "http://127.0.0.1:1/video.mp4".into());
        let control = Arc::new(TaskControl::default());
        let global = Arc::new(AtomicBool::new(true));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());
        let err = http_download(
            &build_client().unwrap(),
            &video,
            &out,
            &control,
            &global,
            &reporter,
        )
        .await
        .unwrap_err();
        assert!(is_cancelled(&err));
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn test_hls_download_merges_segments() {
        let mut files = HashMap::new();
        files.insert(
            "/hls/index.m3u8".to_string(),
            b"#EXTM3U\n#EXTINF:1.0,\nseg0.ts\n#EXTINF:1.0,\nseg1.ts\n".to_vec(),
        );
        files.insert("/hls/seg0.ts".to_string(), b"AAA".to_vec());
        files.insert("/hls/seg1.ts".to_string(), b"BBB".to_vec());
        let server = spawn_file_server(files, true).await;
        let dir = temp_dir("hls");
        let out = dir.join("stream.ts");
        let video = VideoItem::new(
            1,
            "stream".into(),
            format!("{}/hls/index.m3u8", server.base_url),
        );
        let control = Arc::new(TaskControl::default());
        let global = Arc::new(AtomicBool::new(false));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());

        let meta = hls_download(
            &build_client().unwrap(),
            &video,
            &out,
            2,
            &control,
            &global,
            &reporter,
        )
        .await
        .unwrap();
        assert_eq!(tokio::fs::read(&out).await.unwrap(), b"AAABBB");
        assert_eq!(meta.total, 6);
        assert!(!parts_dir(&out).exists());
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn test_hls_download_reuses_existing_parts() {
        let mut files = HashMap::new();
        files.insert(
            "/hls/index.m3u8".to_string(),
            b"#EXTM3U\n#EXTINF:1.0,\nseg0.ts\n#EXTINF:1.0,\nseg1.ts\n".to_vec(),
        );
        files.insert("/hls/seg0.ts".to_string(), b"AAA".to_vec());
        files.insert("/hls/seg1.ts".to_string(), b"BBB".to_vec());
        let server = spawn_file_server(files, true).await;
        let dir = temp_dir("hls-resume");
        let out = dir.join("stream.ts");
        let parts = parts_dir(&out);
        tokio::fs::create_dir_all(&parts).await.unwrap();
        tokio::fs::write(parts.join("00000.ts"), b"AAA")
            .await
            .unwrap();

        let video = VideoItem::new(
            1,
            "stream".into(),
            format!("{}/hls/index.m3u8", server.base_url),
        );
        let control = Arc::new(TaskControl::default());
        let global = Arc::new(AtomicBool::new(false));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());
        hls_download(
            &build_client().unwrap(),
            &video,
            &out,
            2,
            &control,
            &global,
            &reporter,
        )
        .await
        .unwrap();
        assert_eq!(tokio::fs::read(&out).await.unwrap(), b"AAABBB");
        // 已存在的分片不应被重新下载
        let requests = server.requests.lock().unwrap().clone();
        assert!(!requests.iter().any(|r| r.contains("/hls/seg0.ts")));
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn test_hls_download_selects_best_variant() {
        let mut files = HashMap::new();
        files.insert(
            "/master.m3u8".to_string(),
            b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=900\nhigh.m3u8\n".to_vec(),
        );
        files.insert(
            "/low.m3u8".to_string(),
            b"#EXTM3U\n#EXTINF:1.0,\nlow.ts\n".to_vec(),
        );
        files.insert(
            "/high.m3u8".to_string(),
            b"#EXTM3U\n#EXTINF:1.0,\nhigh.ts\n".to_vec(),
        );
        files.insert("/low.ts".to_string(), b"LOW".to_vec());
        files.insert("/high.ts".to_string(), b"HIGH".to_vec());
        let server = spawn_file_server(files, true).await;
        let dir = temp_dir("hls-master");
        let out = dir.join("stream.ts");
        let video = VideoItem::new(
            1,
            "stream".into(),
            format!("{}/master.m3u8", server.base_url),
        );
        let control = Arc::new(TaskControl::default());
        let global = Arc::new(AtomicBool::new(false));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());
        hls_download(
            &build_client().unwrap(),
            &video,
            &out,
            2,
            &control,
            &global,
            &reporter,
        )
        .await
        .unwrap();
        assert_eq!(tokio::fs::read(&out).await.unwrap(), b"HIGH");
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn test_hls_download_rejects_encrypted_stream() {
        let mut files = HashMap::new();
        files.insert(
            "/enc.m3u8".to_string(),
            b"#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key\"\n#EXTINF:1.0,\nseg.ts\n".to_vec(),
        );
        files.insert("/seg.ts".to_string(), b"DATA".to_vec());
        let server = spawn_file_server(files, true).await;
        let dir = temp_dir("hls-enc");
        let out = dir.join("stream.ts");
        let video = VideoItem::new(1, "stream".into(), format!("{}/enc.m3u8", server.base_url));
        let control = Arc::new(TaskControl::default());
        let global = Arc::new(AtomicBool::new(false));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());
        let err = hls_download(
            &build_client().unwrap(),
            &video,
            &out,
            2,
            &control,
            &global,
            &reporter,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("加密"));
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn test_wait_while_paused_resumes() {
        let control = Arc::new(TaskControl::default());
        control.paused.store(true, Ordering::SeqCst);
        let global = Arc::new(AtomicBool::new(false));
        let reporter: Arc<dyn DownloadReporter> = Arc::new(RecordingReporter::default());
        let control2 = control.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            control2.paused.store(false, Ordering::SeqCst);
        });
        wait_while_paused(&control, &global, reporter.as_ref(), 1, 10, 100, "下载中")
            .await
            .unwrap();
        assert!(!control.paused.load(Ordering::SeqCst));
    }
}
