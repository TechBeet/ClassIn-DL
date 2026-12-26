export type DownloadStatus =
  | 'Waiting'
  | 'Resolving'
  | 'Downloading'
  | 'Paused'
  | 'Completed'
  | 'Failed'
  | 'Cancelled';

export interface VideoItem {
  id: number;
  display_index: string;
  name: string;
  url: string;
  file_size: number;
  downloaded_bytes: number;
  status: DownloadStatus;
  progress: number;
  current_speed: number;
  remaining_time_secs: number;
  phase: string;
  error_message: string;
  paused: boolean;
  selected: boolean;
}

export interface ProgressUpdate {
  video_id: number;
  downloaded: number;
  total: number;
  speed: number;
  remaining_secs: number;
  status: DownloadStatus;
  phase: string;
  percent: number;
  error_message: string;
}

export interface DownloadFinished {
  video_id: number;
  status: DownloadStatus;
  error_message: string;
  downloaded: number;
  total: number;
}

export interface ColumnWidths {
  idx: number;
  name: number;
  size: number;
  progress: number;
  status: number;
  action: number;
}

export type ColumnKey = keyof ColumnWidths;

export type PartialColumnWidths = Partial<Record<ColumnKey, number | null>>;

export interface AppSettings {
  theme: string;
  column_widths: PartialColumnWidths;
  max_concurrent: number;
  max_threads: number;
  download_dir: string;
}

export interface ContextMenuState {
  x: number;
  y: number;
  video: VideoItem | null;
}

export const DEFAULT_WIDTHS: ColumnWidths = {
  idx: 60,
  name: 150,
  size: 120,
  progress: 250,
  status: 120,
  action: 150,
};
