<script lang="ts">
  interface Props {
    isParsing: boolean;
    isDownloading: boolean;
    hasVideos: boolean;
    maxConcurrent: number;
    maxThreads: number;
    downloadDir: string;
    errorBox: string;
    onCopyCommand: () => void;
    onParseClipboard: () => void;
    onStartDownloads: () => void;
    onOpenFolder: () => void;
    onSelectDirectory: () => void;
    onSettingsChange: () => void;
  }

  let {
    isParsing,
    isDownloading,
    hasVideos,
    maxConcurrent = $bindable(),
    maxThreads = $bindable(),
    downloadDir,
    errorBox,
    onCopyCommand,
    onParseClipboard,
    onStartDownloads,
    onOpenFolder,
    onSelectDirectory,
    onSettingsChange,
  }: Props = $props();
</script>

<aside class="left-panel">
  <div class="panel-section">
    <h3 class="panel-title">操作步骤</h3>
    <div class="step-buttons">
      <button
        type="button"
        class="step-btn primary-btn {isParsing ? 'active' : ''}"
        onclick={onCopyCommand}
        disabled={isParsing}
      >
        1. 复制筛选关键词至剪贴板
      </button>
      <button
        type="button"
        class="step-btn teal-btn {isParsing ? 'active' : ''}"
        onclick={onParseClipboard}
        disabled={isParsing || isDownloading}
      >
        2. 解析剪贴板中的请求头
      </button>
      <button
        type="button"
        class="step-btn success-btn {isDownloading ? 'active' : ''}"
        onclick={onStartDownloads}
        disabled={!hasVideos || isDownloading}
      >
        3. 下载全部视频
      </button>
      <button type="button" class="step-btn purple-btn" onclick={onOpenFolder}>
        4. 打开下载目录
      </button>
    </div>
  </div>

  <div class="panel-section settings-section">
    <h3 class="panel-title">下载设置</h3>
    <div class="slider-group">
      <label for="max-concurrent">最大同时下载视频数量</label>
      <input
        id="max-concurrent"
        type="range"
        bind:value={maxConcurrent}
        min={1}
        max={16}
        step={1}
        oninput={onSettingsChange}
      />
      <span class="slider-value">当前值: {maxConcurrent}</span>
    </div>
    <div class="slider-group">
      <label for="max-threads">最大下载可用线程数量</label>
      <input
        id="max-threads"
        type="range"
        bind:value={maxThreads}
        min={1}
        max={256}
        step={1}
        oninput={onSettingsChange}
      />
      <span class="slider-value">当前值: {maxThreads}</span>
    </div>

    <div class="download-path-section">
      <label for="download-dir-display">下载目录：</label>
      <div class="path-control">
        <span id="download-dir-display" class="download-path" title={downloadDir}>{downloadDir || '下载目录'}</span>
        <button type="button" class="btn-change" onclick={onSelectDirectory}>更改</button>
      </div>
    </div>
  </div>

  {#if errorBox}
    <div class="error-box" role="alert">
      <span class="error-icon">⚠️</span>
      <span>{errorBox}</span>
    </div>
  {/if}
</aside>
