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
  jsRuntimeFound: boolean;
  jsRuntimeKind: string | null;
  jsRuntimePath: string | null;
  jsRuntimeVersion: string | null;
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

export type ProxyMode = "system" | "custom" | "direct";

export interface ProxyTestResult {
  ok: boolean;
  effectiveProxy: string | null;
  latencyMs: number | null;
  message: string;
}

export interface AppSettings {
  autoStart: boolean;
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
  proxyMode: ProxyMode;
  proxyUrl: string;
  proxyUsername: string;
  proxyPassword: string;
  proxyApplyToBt: boolean;
  mediaSniffing: boolean;
  mediaDefaultQuality: string;
  ytdlpPath: string;
  ffmpegPath: string;
  mediaProxyUrl: string;
  mediaDirectCnSites: boolean;
  mediaCookiesBrowser: string;
  tgApiId: number;
  tgApiHash: string;
  tgProxyUrl: string;
  tgDcPoolSize: number;
  tgThreads: number;
  tgUseTakeout: boolean;
  tgFilenameTemplate: string;
  tgRouteRules: TelegramForwardRouteRule[];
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

export interface TelegramDialogItem {
  peerId: number;
  bareId: number;
  dialogKind: "saved" | "channel" | "supergroup" | "group" | "user" | "bot";
  title: string;
  username: string | null;
  unreadCount: number;
  restricted: boolean;
}

export interface TelegramScanFilter {
  peerId?: number | null;
  chatInput?: string | null;
  mediaTypes?: string[];
  keyword?: string | null;
  extensions?: string[];
  minSizeBytes?: number | null;
  maxSizeBytes?: number | null;
  dateFrom?: number | null;
  dateTo?: number | null;
  limit?: number | null;
  offsetId?: number | null;
}

export interface TelegramScannedMedia {
  canonicalUrl: string;
  peerId: number;
  msgId: number;
  date: number;
  mediaType: "video" | "photo" | "audio" | "document" | "voice" | "sticker";
  filename: string;
  ext: string;
  mimeType: string | null;
  size: number;
  dcId: number;
  caption: string;
  groupedId: number | null;
  restricted: boolean;
  thumbDataUrl?: string | null;
  width?: number | null;
  height?: number | null;
  duration?: number | null;
}

export interface TelegramMediaPreview {
  peerId: number;
  msgId: number;
  previewKind: "image" | "video" | "audio" | "text" | "metadata";
  mimeType: string;
  dataUrl: string | null;
  textContent: string | null;
  isThumbnail: boolean;
  truncated: boolean;
  width: number | null;
  height: number | null;
  duration: number | null;
  size: number;
  note: string | null;
}

export interface TelegramScanResult {
  peerId: number;
  peerTitle: string;
  peerUsername: string | null;
  restricted: boolean;
  items: TelegramScannedMedia[];
  scannedMessages: number;
  nextOffsetId: number | null;
  hasMore: boolean;
}

export interface TelegramExportResult {
  filePath: string;
  format: string;
  count: number;
}

export interface TelegramForwardRequest {
  sourcePeerId: number;
  messageIds: number[];
  targetPeer: string;
  mode: "auto" | "direct" | "clone" | "reupload";
  dropAuthor?: boolean;
  dropCaption?: boolean;
}

export interface TelegramForwardResult {
  total: number;
  succeeded: number;
  directCount: number;
  reuploadedCount: number;
  failed: number;
  errors: string[];
}

export interface TelegramForwardRouteRule {
  id: string;
  name: string;
  enabled: boolean;
  mediaTypes: string[];
  extensions: string[];
  keyword: string | null;
  minSizeBytes: number | null;
  maxSizeBytes: number | null;
  action: "forward" | "skip";
  targetPeer: string;
  targetTitle: string;
}

export interface TelegramForwardJob {
  id: string;
  sourcePeerId: number;
  sourceTitle: string;
  targetPeer: string;
  targetTitle: string;
  mode: "auto" | "direct" | "clone" | "reupload";
  dropAuthor: boolean;
  dropCaption: boolean;
  useRouteRules: boolean;
  routeRules: TelegramForwardRouteRule[];
  messageIds: number[];
  completedIds: number[];
  skippedIds: number[];
  failedIds: number[];
  directCount: number;
  reuploadedCount: number;
  routedCount: number;
  status: "queued" | "running" | "paused" | "completed" | "error";
  lastError: string | null;
  errors: string[];
  createdAt: number;
  updatedAt: number;
}

export interface TelegramCreateForwardJobRequest {
  sourcePeerId: number;
  sourceTitle: string;
  messageIds: number[];
  targetPeer: string;
  targetTitle: string;
  mode: "auto" | "direct" | "clone" | "reupload";
  dropAuthor?: boolean;
  dropCaption?: boolean;
  useRouteRules?: boolean;
}

export interface TelegramUploadJob {
  id: string;
  filePath: string;
  filename: string;
  fileSize: number;
  uploadedBytes: number;
  uploadSpeed: number;
  targetPeer: string;
  targetTitle: string;
  caption: string;
  asPhoto: boolean;
  threads: number;
  status: "queued" | "uploading" | "paused" | "completed" | "error";
  errorMessage: string | null;
  createdAt: number;
  updatedAt: number;
}

export interface TelegramUploadRequest {
  filePaths: string[];
  targetPeer: string;
  targetTitle: string;
  caption?: string;
  asPhoto?: boolean;
  threads?: number;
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

export interface AppUpdateInfo {
  currentVersion: string;
  latestVersion: string;
  tagName: string;
  hasUpdate: boolean;
  releaseName: string;
  releaseNotes: string;
  publishedAt: string | null;
  releaseUrl: string;
  assetName: string | null;
  assetDownloadUrl: string | null;
  assetSize: number | null;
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
