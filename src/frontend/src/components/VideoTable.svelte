<script lang="ts">
  import { formatSize, isActiveStatus, statusColor, statusLabel } from '../lib/format';
  import type { ColumnKey, ColumnWidths, VideoItem } from '../lib/types';

  interface Props {
    videos: VideoItem[];
    widths: ColumnWidths;
    selectedCount: number;
    totalCount: number;
    doneCount: number;
    failedCount: number;
    activeCount: number;
    onResizeStart: (column: ColumnKey, event: MouseEvent) => void;
    onRowClick: (video: VideoItem, index: number, event: MouseEvent) => void;
    onContextMenu: (event: MouseEvent, video: VideoItem | null) => void;
    onCopyUrl: (url: string) => void;
    onRowAction: (video: VideoItem) => void;
    onRemove: (videoId: number) => void;
    onSelectAll: () => void;
    onClearSelection: () => void;
    onClearCompleted: () => void;
    onCancelAll: () => void;
  }

  let {
    videos,
    widths,
    selectedCount,
    totalCount,
    doneCount,
    failedCount,
    activeCount,
    onResizeStart,
    onRowClick,
    onContextMenu,
    onCopyUrl,
    onRowAction,
    onRemove,
    onSelectAll,
    onClearSelection,
    onClearCompleted,
    onCancelAll,
  }: Props = $props();

  const columns: { key: ColumnKey; label: string }[] = [
    { key: 'idx', label: '序号' },
    { key: 'name', label: '课程名称' },
    { key: 'size', label: '文件大小' },
    { key: 'progress', label: '进度' },
    { key: 'status', label: '状态' },
    { key: 'action', label: '操作' },
  ];

  function rowActionLabel(video: VideoItem): string {
    if (video.status === 'Paused') return '继续';
    if (isActiveStatus(video.status)) return '暂停';
    return '下载';
  }
</script>

<div class="table-section">
  <div class="table-header">
    <div class="table-info">
      <span>已选择 <b>{selectedCount}</b> / {totalCount} 个</span>
      <span class="success">✅ 成功 {doneCount}</span>
      <span class="fail">❌ 失败 {failedCount}</span>
    </div>
    <div class="table-actions">
      <button type="button" class="small" onclick={onSelectAll}>全选</button>
      <button type="button" class="small" onclick={onClearSelection}>取消选择</button>
      <button type="button" class="small" onclick={onClearCompleted}>清除已完成</button>
      {#if activeCount > 0}
        <button type="button" class="small danger" onclick={onCancelAll}>取消全部</button>
      {/if}
    </div>
  </div>

  <div class="table-container" role="region" aria-label="视频列表" oncontextmenu={(event) => onContextMenu(event, null)}>
    {#if videos.length === 0}
      <div class="empty-table">
        <p>暂无视频数据，请先执行步骤 1-2 解析视频链接</p>
      </div>
    {:else}
      <table class="video-table">
        <thead>
          <tr>
            {#each columns as column (column.key)}
              <th style="width:{widths[column.key]}px">
                <div class="col-header">{column.label}</div>
                <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
                <div
                  class="col-resize"
                  role="separator"
                  aria-orientation="vertical"
                  aria-label={`调整${column.label}列宽`}
                  onmousedown={(event) => onResizeStart(column.key, event)}
                ></div>
              </th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each videos as video, index (video.id)}
            <tr
              class={video.selected ? 'selected' : ''}
              oncontextmenu={(event) => {
                event.stopPropagation();
                onContextMenu(event, video);
              }}
              onclick={(event) => onRowClick(video, index, event)}
            >
              <td style="width:{widths.idx}px"><div class="vid-num">{video.display_index}</div></td>
              <td style="width:{widths.name}px" title={video.url}><div class="vid-name">{video.name}</div></td>
              <td style="width:{widths.size}px">{formatSize(video.file_size)}</td>
              <td style="width:{widths.progress}px">
                <div class="progress-wrap">
                  <progress value={video.progress} max="100"></progress>
                  <span class="pct">{video.progress.toFixed(1)}%</span>
                </div>
              </td>
              <td style="width:{widths.status}px">
                <span class="badge" style="background:{statusColor(video.status)}">{statusLabel(video.status)}</span>
              </td>
              <td style="width:{widths.action}px">
                <div class="actions">
                  <button
                    type="button"
                    class="btn-sm btn-copy"
                    onclick={(event) => {
                      event.stopPropagation();
                      onCopyUrl(video.url);
                    }}>复制URL</button
                  >
                  <button
                    type="button"
                    class="btn-sm btn-resume"
                    title={rowActionLabel(video)}
                    onclick={(event) => {
                      event.stopPropagation();
                      onRowAction(video);
                    }}>{rowActionLabel(video)}</button
                  >
                  <button
                    type="button"
                    class="btn-sm btn-cancel"
                    title="删除"
                    onclick={(event) => {
                      event.stopPropagation();
                      onRemove(video.id);
                    }}>删除</button
                  >
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>
</div>
