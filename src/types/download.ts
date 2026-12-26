export type TaskKind = "http" | "magnet" | "torrent" | "media" | "telegram";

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

export interface MediaFormatItem {
  formatId: string;
  ext: string;
  resolution: string;
  width: number | null;
  height: number | null;
  fps: number | null;
  vcodec: string;
  acodec: string;
  abr: number | null;
  tbr: number | null;
  filesize: number | null;
  formatNote: string;
  hasVideo: boolean;
  hasAudio: boolean;
}

export interface MediaProbeResult {
  url: string;
  webpageUrl: string;
  site: string;
  title: string;
  uploader: string | null;
  durationSeconds: number | null;
  thumbnail: string | null;
  extractor: string;
  formats: MediaFormatItem[];
}

export interface MediaToolchainStatus {
  ytdlpFound: boolean;
  ytdlpPath: string | null;
  ytdlpVersion: string | null;
  ffmpegFound: boolean;
  ffmpegPath: string | null;
  ffmpegVersion: string | null;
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
  mediaSite: string | null;
  mediaFormat: string | null;
  mediaAudioOnly: boolean;
  mediaThumbnail: string | null;
  mediaDuration: number | null;
  mediaFormats: MediaFormatItem[];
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
  mediaSniffing: boolean;
  mediaDefaultQuality: string;
  ytdlpPath: string;
  ffmpegPath: string;
  tgApiId: number;
  tgApiHash: string;
  tgProxyUrl: string;
  tgDcPoolSize: number;
  tgThreads: number;
  tgUseTakeout: boolean;
}

export interface TelegramStatus {
  configured: boolean;
  connected: boolean;
  authorized: boolean;
  userId: number | null;
  username: string | null;
  displayName: string | null;
  phone: string | null;
  homeDc: number;
  poolSize: number;
  proxyUrl: string;
  useTakeout: boolean;
}

export interface TelegramQrLoginState {
  status: "pending" | "authorized" | "password_required";
  qrSvg: string | null;
  qrUrl: string | null;
  expiresAt: number | null;
  passwordHint: string | null;
  account: TelegramStatus | null;
}

export interface TelegramAuthStepResult {
  status: "code_sent" | "authorized" | "password_required";
  passwordHint: string | null;
  account: TelegramStatus | null;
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
