import { DEFAULT_WIDTHS, type ColumnKey, type ColumnWidths, type DownloadStatus, type PartialColumnWidths } from './types';

const STATUS_META: Record<DownloadStatus, { label: string; color: string }> = {
  Waiting: { label: '等待中', color: '#FF9800' },
  Resolving: { label: '解析中', color: '#9C27B0' },
  Downloading: { label: '下载中', color: '#2196F3' },
  Paused: { label: '已暂停', color: '#FF9800' },
  Completed: { label: '已完成', color: '#4CAF50' },
  Failed: { label: '失败', color: '#F44336' },
  Cancelled: { label: '已取消', color: '#9E9E9E' },
};

export function statusLabel(status: DownloadStatus): string {
  return STATUS_META[status]?.label ?? status;
}

export function statusColor(status: DownloadStatus): string {
  return STATUS_META[status]?.color ?? '#607D8B';
}

export function isActiveStatus(status: DownloadStatus): boolean {
  return status === 'Resolving' || status === 'Downloading';
}

export function isDone(status: DownloadStatus): boolean {
  return status === 'Completed';
}

export function formatSize(bytes: number): string {
  if (!bytes) return '0 B';
  if (bytes >= 1 << 30) return `${(bytes / (1 << 30)).toFixed(2)} GB`;
  if (bytes >= 1 << 20) return `${(bytes / (1 << 20)).toFixed(2)} MB`;
  if (bytes >= 1 << 10) return `${(bytes / (1 << 10)).toFixed(2)} KB`;
  return `${bytes} B`;
}

export function formatSpeed(bps: number): string {
  if (!bps) return '';
  if (bps >= 1 << 30) return `${(bps / (1 << 30)).toFixed(2)} GB/s`;
  if (bps >= 1 << 20) return `${(bps / (1 << 20)).toFixed(2)} MB/s`;
  if (bps >= 1 << 10) return `${(bps / (1 << 10)).toFixed(2)} KB/s`;
  return `${bps.toFixed(2)} B/s`;
}

export function formatTime(seconds: number): string {
  if (!seconds) return '--:--:--';
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const secs = Math.floor(seconds % 60);
  return [hours, minutes, secs].map((value) => String(value).padStart(2, '0')).join(':');
}

export function mergeWidths(partial: PartialColumnWidths | undefined | null): ColumnWidths {
  const merged: ColumnWidths = { ...DEFAULT_WIDTHS };
  if (!partial) return merged;
  for (const key of Object.keys(DEFAULT_WIDTHS) as ColumnKey[]) {
    const value = partial[key];
    if (typeof value === 'number' && Number.isFinite(value) && value >= 40) {
      merged[key] = Math.round(value);
    }
  }
  return merged;
}
