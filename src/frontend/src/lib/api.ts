import { invoke } from '@tauri-apps/api/core';
import type { AppSettings, VideoItem } from './types';

export const api = {
  parseVideos: (content: string) => invoke<VideoItem[]>('parse_videos', { content }),
  readClipboard: () => invoke<string>('read_clipboard'),
  writeClipboard: (text: string) => invoke<void>('write_clipboard', { text }),
  copyFilterKeyword: () => invoke<void>('copy_get_lesson_record_info'),
  startDownloads: (
    videos: VideoItem[],
    dir: string,
    maxConcurrent: number,
    maxThreads: number,
  ) => invoke<void>('start_downloads', { videos, dir, maxConcurrent, maxThreads }),
  cancelDownload: (videoId: number) => invoke<void>('cancel_download', { videoId }),
  cancelAllDownloads: () => invoke<void>('cancel_all_downloads'),
  pauseDownload: (videoId: number) => invoke<void>('pause_download', { videoId }),
  resumeDownload: (videoId: number) => invoke<void>('resume_download', { videoId }),
  selectDirectory: () => invoke<string>('select_directory'),
  openFolder: (path: string) => invoke<void>('open_folder', { path }),
  getDefaultDir: () => invoke<string>('get_default_dir'),
  readLogs: () => invoke<string[]>('read_logs'),
  initializeLog: () => invoke<void>('initialize_log'),
  loadSettings: () => invoke<AppSettings>('load_settings'),
  saveSettings: (newSettings: AppSettings) => invoke<void>('save_settings', { newSettings }),
  showWindow: () => invoke<void>('show_window'),
};
