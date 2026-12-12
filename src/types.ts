export type DownloadStatus =
  | "active"
  | "waiting"
  | "paused"
  | "complete"
  | "error"
  | "removed";

export interface Download {
  gid: string;
  uri: string;
  filename: string;
  dir: string;
  status: DownloadStatus;
  total_length: number;
  completed_length: number;
  download_speed: number;
  upload_speed: number;
  progress: number;
  eta_secs: number | null;
  error_message: string | null;
  created_at: number;
  connections: number;
}

export interface GlobalStat {
  download_speed: number;
  upload_speed: number;
  num_active: number;
  num_waiting: number;
  num_stopped: number;
}

export interface Snapshot {
  downloads: Download[];
  global: GlobalStat;
  aria2_version: string | null;
  startup_error: string | null;
}

export type FilterKey =
  | "all"
  | "active"
  | "waiting"
  | "paused"
  | "complete"
  | "error";

export type SortKey = "newest" | "name" | "size" | "speed" | "progress";

export interface Settings {
  default_dir: string;
  default_split: number;
  max_concurrent_downloads: number;
  global_speed_limit: number;
  notify_on_complete: boolean;
  watch_clipboard: boolean;
  auto_categorize: boolean;
  schedule_enabled: boolean;
  schedule_start_time: string;
  schedule_stop_time: string;
  shutdown_on_finish: boolean;
  close_to_tray: boolean;
  global_proxy: string;
  aria2_options: Record<string, string>;
  youtube_cookie: string;
}

export type Aria2OptionKind = "boolean" | "number" | "select" | "text";

export interface Aria2Option {
  name: string;
  short: string | null;
  kind: Aria2OptionKind;
  possible: string | null;
  default: string | null;
  description: string;
  tags: string[];
  managed: boolean;
  restart: boolean;
}

export interface StreamFormat {
  format_id: string;
  ext: string;
  resolution: string | null;
  note: string | null;
  url: string;
}

export interface StreamMetadata {
  title: string;
  formats: StreamFormat[];
}
