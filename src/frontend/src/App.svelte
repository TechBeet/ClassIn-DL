<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import Sidebar from './components/Sidebar.svelte';
  import VideoTable from './components/VideoTable.svelte';
  import LogPanel from './components/LogPanel.svelte';
  import StatusBar from './components/StatusBar.svelte';
  import ContextMenu from './components/ContextMenu.svelte';
  import { api } from './lib/api';
  import { DEFAULT_WIDTHS, type AppSettings, type ColumnKey, type ColumnWidths, type ContextMenuState, type DownloadFinished, type ProgressUpdate, type VideoItem } from './lib/types';
  import { isActiveStatus, isDone, mergeWidths } from './lib/format';

  let videos = $state<VideoItem[]>([]);
  let statusText = $state('就绪');
  let downloadDir = $state('');
  let maxConcurrent = $state(5);
  let maxThreads = $state(32);
  let isParsing = $state(false);
  let startPending = $state(false);
  let errorBox = $state('');
  let logs = $state<string[]>([]);
  let widths = $state<ColumnWidths>({ ...DEFAULT_WIDTHS });
  let parseProgress = $state(0);
  let lastSelectedIndex = $state(-1);
  let contextMenu = $state<ContextMenuState | null>(null);
  let draggingCol = $state<ColumnKey | null>(null);
  let dragStartX = $state(0);
  let dragStartW = $state(0);

  let unlisteners: UnlistenFn[] = [];
  let logTimer: ReturnType<typeof setInterval> | undefined;
  let persistTimer: ReturnType<typeof setTimeout> | undefined;

  const totalCount = $derived(videos.length);
  const doneCount = $derived(videos.filter((video) => video.status === 'Completed').length);
  const failedCount = $derived(videos.filter((video) => video.status === 'Failed').length);
  const activeCount = $derived(videos.filter((video) => isActiveStatus(video.status)).length);
  const pausedCount = $derived(videos.filter((video) => video.status === 'Paused').length);
  const busyCount = $derived(activeCount + pausedCount);
  const selectedCount = $derived(videos.filter((video) => video.selected).length);
  const isDownloading = $derived(busyCount > 0 || startPending);
  const overallSpeed = $derived(
    videos.reduce((sum, video) => sum + (isActiveStatus(video.status) ? video.current_speed : 0), 0),
  );

  onMount(async () => {
    try {
      await api.showWindow();
    } catch (error) {
      console.error(error);
    }
    await loadSettings();
    await initApp();

    try {
      unlisteners.push(await listen<ProgressUpdate>('dl-progress', (event) => applyProgress(event.payload)));
      unlisteners.push(await listen<DownloadFinished>('dl-finished', (event) => applyFinished(event.payload)));
      unlisteners.push(
        await listen<string>('clipboard-detected', (event) => {
          if (!isParsing && !isDownloading) {
            statusText = '检测到剪贴板内容，正在解析...';
            void parseContent(event.payload);
          }
        }),
      );
      unlisteners.push(
        await listen('app-ready', () => {
          statusText = '就绪';
          void api.showWindow().catch(console.error);
        }),
      );
    } catch (error) {
      console.error(error);
    }
  });

  onDestroy(() => {
    unlisteners.forEach((unlisten) => unlisten());
    if (logTimer) clearInterval(logTimer);
    if (persistTimer) clearTimeout(persistTimer);
  });

  async function loadSettings() {
    try {
      const settings = await api.loadSettings();
      widths = mergeWidths(settings.column_widths);
      if (settings.max_concurrent > 0) maxConcurrent = settings.max_concurrent;
      if (settings.max_threads > 0) maxThreads = settings.max_threads;
      if (settings.download_dir) downloadDir = settings.download_dir;
    } catch (error) {
      console.error(error);
    }
  }

  async function initApp() {
    try {
      const defaultDir = await api.getDefaultDir();
      if (!downloadDir) downloadDir = defaultDir;
    } catch (error) {
      console.error(error);
    }
    try {
      await api.initializeLog();
    } catch (error) {
      console.error(error);
    }
    await refreshLogs();
    logTimer = setInterval(() => void refreshLogs(), 2000);
  }

  async function refreshLogs() {
    try {
      logs = (await api.readLogs()) ?? [];
    } catch {
      // 日志文件可能尚未创建，忽略读取错误
    }
  }

  function schedulePersist() {
    if (persistTimer) clearTimeout(persistTimer);
    persistTimer = setTimeout(() => void persistSettings(), 300);
  }

  async function persistSettings() {
    const payload: AppSettings = {
      theme: 'light',
      column_widths: { ...widths },
      max_concurrent: maxConcurrent,
      max_threads: maxThreads,
      download_dir: downloadDir,
    };
    try {
      await api.saveSettings(payload);
    } catch (error) {
      console.error(error);
    }
  }

  function applyProgress(update: ProgressUpdate) {
    const video = videos.find((item) => item.id === update.video_id);
    if (!video) return;
    startPending = false;
    video.downloaded_bytes = update.downloaded;
    if (update.total > 0) video.file_size = update.total;
    video.current_speed = update.speed;
    video.remaining_time_secs = update.remaining_secs;
    video.status = update.status;
    video.phase = update.phase;
    video.error_message = update.error_message;
    video.paused = update.status === 'Paused';
    if (update.percent > 0 || update.status === 'Completed') {
      video.progress = Math.min(100, update.percent);
    }
  }

  function applyFinished(result: DownloadFinished) {
    const video = videos.find((item) => item.id === result.video_id);
    if (!video) return;
    startPending = false;
    video.status = result.status;
    video.error_message = result.error_message;
    video.current_speed = 0;
    video.remaining_time_secs = 0;
    video.paused = false;

    if (result.status === 'Completed') {
      video.progress = 100;
      video.phase = '已完成';
      if (result.total > 0) {
        video.file_size = result.total;
        video.downloaded_bytes = result.downloaded;
      }
    } else if (result.status === 'Failed') {
      video.phase = '失败';
    } else if (result.status === 'Cancelled') {
      video.phase = '已取消';
    }

    const remainingActive = videos.filter((item) => isActiveStatus(item.status)).length;
    if (remainingActive === 0) {
      if (result.status === 'Failed') {
        statusText = `下载失败：${result.error_message || '未知错误'}`;
      } else {
        const done = videos.filter((item) => item.status === 'Completed').length;
        statusText = `下载结束 (${done}/${videos.length})`;
      }
    }
  }

  async function copyCommand() {
    isParsing = true;
    errorBox = '';
    try {
      await api.copyFilterKeyword();
      statusText = '筛选文本已成功复制到剪贴板';
    } catch {
      errorBox = '复制失败，请手动复制命令';
      statusText = '复制失败';
    } finally {
      isParsing = false;
    }
  }

  async function parseFromClipboard() {
    isParsing = true;
    errorBox = '';
    parseProgress = 20;
    try {
      const clip = await api.readClipboard();
      parseProgress = 60;
      await parseContent(clip);
    } catch (error) {
      isParsing = false;
      parseProgress = 0;
      errorBox = `读取剪贴板失败：${String(error)}`;
      statusText = '解析失败';
    }
  }

  async function parseContent(content: string) {
    if (!content.trim()) {
      errorBox = '剪贴板内容为空';
      statusText = '未找到视频';
      return;
    }
    isParsing = true;
    errorBox = '';
    parseProgress = 60;
    try {
      const parsed = await api.parseVideos(content);
      parseProgress = 100;
      videos = parsed.map((video, index) => ({
        ...video,
        display_index: video.display_index || String(index + 1),
        selected: false,
      }));
      lastSelectedIndex = -1;
      if (parsed.length === 0) {
        errorBox = '未在内容中找到视频链接';
        statusText = '未找到视频';
      } else {
        statusText = `已解析 ${parsed.length} 个视频`;
      }
    } catch (error) {
      errorBox = `解析失败：${String(error)}`;
      statusText = '解析失败';
    } finally {
      isParsing = false;
      parseProgress = 0;
    }
  }

  async function startDownloads() {
    if (videos.length === 0) {
      errorBox = '没有可下载的视频';
      return;
    }
    if (!downloadDir.trim()) {
      errorBox = '请先选择下载目录';
      return;
    }
    errorBox = '';
    startPending = true;
    statusText = '下载中...';
    try {
      await api.startDownloads(videos, downloadDir, maxConcurrent, maxThreads);
      schedulePersist();
    } catch (error) {
      startPending = false;
      errorBox = `下载错误：${String(error)}`;
      statusText = '下载失败';
    }
  }

  async function startSingle(video: VideoItem) {
    if (!downloadDir.trim()) {
      errorBox = '请先选择下载目录';
      return;
    }
    errorBox = '';
    startPending = true;
    try {
      await api.startDownloads([video], downloadDir, maxConcurrent, maxThreads);
    } catch (error) {
      startPending = false;
      errorBox = `下载错误：${String(error)}`;
    }
  }

  async function pauseOne(videoId: number) {
    try {
      await api.pauseDownload(videoId);
      const video = videos.find((item) => item.id === videoId);
      if (video) {
        video.status = 'Paused';
        video.paused = true;
        video.current_speed = 0;
      }
    } catch (error) {
      console.error(error);
    }
  }

  async function resumeOne(videoId: number) {
    try {
      await api.resumeDownload(videoId);
      const video = videos.find((item) => item.id === videoId);
      if (video) {
        video.status = 'Downloading';
        video.paused = false;
      }
    } catch (error) {
      console.error(error);
    }
  }

  async function handleRowAction(video: VideoItem) {
    if (video.status === 'Paused') {
      await resumeOne(video.id);
    } else if (isActiveStatus(video.status)) {
      await pauseOne(video.id);
    } else {
      await startSingle(video);
    }
  }

  async function cancelAll() {
    try {
      await api.cancelAllDownloads();
      startPending = false;
      statusText = '已请求取消';
    } catch (error) {
      console.error(error);
    }
  }

  async function selectDirectory() {
    try {
      downloadDir = await api.selectDirectory();
      void persistSettings();
    } catch {
      // 用户取消选择目录
    }
  }

  async function openFolder() {
    try {
      await api.openFolder(downloadDir);
    } catch (error) {
      errorBox = `打开目录失败：${String(error)}`;
    }
  }

  async function copyUrl(url: string) {
    try {
      await api.writeClipboard(url);
      statusText = '已复制链接';
    } catch (error) {
      console.error(error);
    }
  }

  async function removeVideo(videoId: number) {
    try {
      await api.cancelDownload(videoId);
    } catch {
      // 任务可能已结束
    }
    videos = videos.filter((video) => video.id !== videoId);
  }

  function clearCompleted() {
    videos = videos.filter((video) => !isDone(video.status));
  }

  function selectAll() {
    videos.forEach((video) => {
      video.selected = true;
    });
  }

  function clearSelection() {
    videos.forEach((video) => {
      video.selected = false;
    });
  }

  function handleRowClick(video: VideoItem, index: number, event: MouseEvent) {
    if (event.ctrlKey || event.metaKey) {
      video.selected = !video.selected;
    } else if (event.shiftKey && lastSelectedIndex >= 0) {
      const [start, end] = lastSelectedIndex < index ? [lastSelectedIndex, index] : [index, lastSelectedIndex];
      for (let i = start; i <= end; i += 1) {
        if (videos[i]) videos[i].selected = true;
      }
    } else {
      videos.forEach((item) => {
        item.selected = false;
      });
      video.selected = true;
    }
    lastSelectedIndex = index;
  }

  function startResize(column: ColumnKey, event: MouseEvent) {
    event.preventDefault();
    event.stopPropagation();
    draggingCol = column;
    dragStartX = event.clientX;
    dragStartW = widths[column];
    const onMove = (moveEvent: MouseEvent) => {
      if (!draggingCol) return;
      const delta = moveEvent.clientX - dragStartX;
      widths = { ...widths, [draggingCol]: Math.max(40, Math.round(dragStartW + delta)) };
    };
    const onUp = () => {
      draggingCol = null;
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', onUp);
      schedulePersist();
    };
    window.addEventListener('mousemove', onMove);
    window.addEventListener('mouseup', onUp);
  }

  function onContextMenu(event: MouseEvent, video: VideoItem | null) {
    event.preventDefault();
    contextMenu = { x: event.clientX, y: event.clientY, video };
  }

  function closeContextMenu() {
    contextMenu = null;
  }

  function downloadById(videoId: number) {
    const video = videos.find((item) => item.id === videoId);
    if (video) void startSingle(video);
  }
</script>

<ContextMenu
  menu={contextMenu}
  onClose={closeContextMenu}
  onPause={(videoId) => void pauseOne(videoId)}
  onResume={(videoId) => void resumeOne(videoId)}
  onDownload={downloadById}
  onCopyUrl={(url) => void copyUrl(url)}
  onRemove={(videoId) => void removeVideo(videoId)}
  onSelectAll={selectAll}
  onClearSelection={clearSelection}
  onClearCompleted={clearCompleted}
/>

<div class="app">
  <header class="header">
    <div class="header-title">
      <span class="title-text">ClassIn 视频下载工具</span>
    </div>
  </header>

  <div class="main-content">
    <Sidebar
      {isParsing}
      {isDownloading}
      hasVideos={videos.length > 0}
      bind:maxConcurrent
      bind:maxThreads
      {downloadDir}
      {errorBox}
      onCopyCommand={() => void copyCommand()}
      onParseClipboard={() => void parseFromClipboard()}
      onStartDownloads={() => void startDownloads()}
      onOpenFolder={() => void openFolder()}
      onSelectDirectory={() => void selectDirectory()}
      onSettingsChange={schedulePersist}
    />

    <main class="right-panel">
      <VideoTable
        {videos}
        {widths}
        {selectedCount}
        {totalCount}
        {doneCount}
        {failedCount}
        activeCount={busyCount}
        onResizeStart={startResize}
        onRowClick={handleRowClick}
        onContextMenu={onContextMenu}
        onCopyUrl={(url) => void copyUrl(url)}
        onRowAction={(video) => void handleRowAction(video)}
        onRemove={(videoId) => void removeVideo(videoId)}
        onSelectAll={selectAll}
        onClearSelection={clearSelection}
        onClearCompleted={clearCompleted}
        onCancelAll={() => void cancelAll()}
      />
      <LogPanel {logs} />
    </main>
  </div>

  <StatusBar {statusText} {parseProgress} {overallSpeed} {doneCount} {totalCount} />
</div>
