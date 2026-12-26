export type TaskKind = "http" | "magnet" | "torrent";

export type TaskStatus =
  | "queued"
  | "metadata_fetching"
  | "awaiting_file_selection"
  | "downloading"
  | "paused"
  | "seeding"
  | "completed"
  | "need_refresh"
  | "error";

export type ChunkCellState = "flushed" | "downloading" | "buffered" | "pending";

export interface SegmentState {
  id: number;
  start: number;
  current: number;
  end: number;
  completed: boolean;
  speedBps: number;
}

export interface TaskFileEntry {
  index: number;
  path: string;
  size: number;
  downloaded: number;
  selected: boolean;
}

export interface TrackerInfo {
  url: string;
  status: string;
  peers: number;
}

export interface DownloadTask {
  id: string;
  kind: TaskKind;
  name: string;
  url: string;
  saveDir: string;
  savePath: string;
  totalSize: number;
  downloadedSize: number;
  uploadedSize: number;
  downloadSpeed: number;
  uploadSpeed: number;
  diskWriteSpeed: number;
  etaSeconds: number | null;
  status: TaskStatus;
  errorMessage: string | null;
  threads: number;
  activeThreads: number;
  supportsRange: boolean;
  etag: string | null;
  lastModified: string | null;
  headers: Record<string, string>;
  segments: SegmentState[];
  chunkMap: ChunkCellState[];
  speedHistory: number[];
  bufferedBytes: number;
  infoHash: string | null;
  isPrivate: boolean;
  sequential: boolean;
  peers: number;
  seeds: number;
  files: TaskFileEntry[];
  trackers: TrackerInfo[];
  createdAt: number;
  updatedAt: number;
}

export interface AppSettings {
  downloadDir: string;
  maxConcurrentTasks: number;
  defaultThreads: number;
  bufferPoolMb: number;
  blockSizeMb: number;
  maxDownloadSpeedKbps: number;
  maxUploadSpeedKbps: number;
  btAutoSelectAll: boolean;
  btEnableDht: boolean;
  btEnablePex: boolean;
  btEnableLsd: boolean;
  smartMagnetDetect: boolean;
  takeoverBrowserDownloads: boolean;
  minTakeoverSizeKb: number;
}

export interface GlobalTelemetry {
  totalDownloadSpeed: number;
  totalUploadSpeed: number;
  diskWriteSpeed: number;
  bufferUsedBytes: number;
  bufferCapacityBytes: number;
  bufferActiveBlocks: number;
  bufferPendingFlushes: number;
  totalFlushedBytes: number;
  dhtNodes: number;
  dhtStatus: string;
  nativeMessagingRunning: boolean;
  speedSparkline: number[];
}

export interface BrowserIntegrationStatus {
  chromeDetected: boolean;
  chromeHostInstalled: boolean;
  edgeDetected: boolean;
  edgeHostInstalled: boolean;
  braveDetected: boolean;
  braveHostInstalled: boolean;
  firefoxDetected: boolean;
  firefoxHostInstalled: boolean;
  magnetProtocolRegistered: boolean;
  torrentAssociationRegistered: boolean;
  extensionDir: string;
  nativeHostRunning: boolean;
}
