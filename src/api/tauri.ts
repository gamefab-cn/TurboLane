import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  AppUpdateInfo,
  BrowserIntegrationStatus,
  DownloadTask,
  GlobalTelemetry,
  MediaProbeResult,
  MediaToolchainStatus,
  ProxyTestResult,
  TelegramAuthStepResult,
  TelegramCreateForwardJobRequest,
  TelegramDialogItem,
  TelegramExportResult,
  TelegramForwardJob,
  TelegramForwardRequest,
  TelegramForwardResult,
  TelegramMediaPreview,
  TelegramQrLoginState,
  TelegramScanFilter,
  TelegramScanResult,
  TelegramScannedMedia,
  TelegramStatus,
  TelegramUploadJob,
  TelegramUploadRequest,
} from "../types/download";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export const api = {
  listTasks(): Promise<DownloadTask[]> {
    return invoke<DownloadTask[]>("list_tasks");
  },

  getTelemetry(): Promise<GlobalTelemetry> {
    return invoke<GlobalTelemetry>("get_telemetry");
  },

  addHttpTask(params: {
    url: string;
    filename?: string;
    saveDir?: string;
    threads?: number;
    headers?: Record<string, string>;
  }): Promise<DownloadTask> {
    return invoke<DownloadTask>("add_http_task", {
      url: params.url,
      filename: params.filename || null,
      saveDir: params.saveDir || null,
      threads: params.threads ?? null,
      headers: params.headers ?? null,
    });
  },

  addMagnetTask(params: {
    magnet: string;
    saveDir?: string;
    sequential?: boolean;
  }): Promise<DownloadTask> {
    return invoke<DownloadTask>("add_magnet_task", {
      magnet: params.magnet,
      saveDir: params.saveDir || null,
      sequential: params.sequential ?? false,
    });
  },

  addTorrentFile(params: {
    filePath: string;
    saveDir?: string;
    sequential?: boolean;
  }): Promise<DownloadTask> {
    return invoke<DownloadTask>("add_torrent_file", {
      filePath: params.filePath,
      saveDir: params.saveDir || null,
      sequential: params.sequential ?? false,
    });
  },

  addTorrentBase64(params: {
    torrentBase64: string;
    filename?: string;
    saveDir?: string;
    sequential?: boolean;
  }): Promise<DownloadTask> {
    return invoke<DownloadTask>("add_torrent_base64", {
      torrentBase64: params.torrentBase64,
      filename: params.filename || null,
      saveDir: params.saveDir || null,
      sequential: params.sequential ?? false,
    });
  },

  getMediaToolchainStatus(): Promise<MediaToolchainStatus> {
    return invoke<MediaToolchainStatus>("get_media_toolchain_status");
  },

  installYtdlp(): Promise<MediaToolchainStatus> {
    return invoke<MediaToolchainStatus>("install_ytdlp");
  },

  installDeno(): Promise<MediaToolchainStatus> {
    return invoke<MediaToolchainStatus>("install_deno");
  },

  installFfmpeg(): Promise<MediaToolchainStatus> {
    return invoke<MediaToolchainStatus>("install_ffmpeg");
  },

  probeMediaUrl(params: {
    url: string;
    headers?: Record<string, string>;
    cookiesTxt?: string;
  }): Promise<MediaProbeResult> {
    return invoke<MediaProbeResult>("probe_media_url", {
      url: params.url,
      headers: params.headers ?? null,
      cookiesTxt: params.cookiesTxt ?? null,
    });
  },

  addMediaTask(params: {
    url: string;
    title?: string;
    saveDir?: string;
    mediaSite?: string;
    formatSelector?: string;
    audioOnly?: boolean;
    selectFormat?: boolean;
    headers?: Record<string, string>;
    cookiesTxt?: string;
  }): Promise<DownloadTask> {
    return invoke<DownloadTask>("add_media_task", {
      url: params.url,
      title: params.title || null,
      saveDir: params.saveDir || null,
      mediaSite: params.mediaSite || null,
      formatSelector: params.formatSelector || null,
      audioOnly: params.audioOnly ?? false,
      selectFormat: params.selectFormat ?? false,
      headers: params.headers ?? null,
      cookiesTxt: params.cookiesTxt ?? null,
    });
  },

  confirmMediaFormat(params: {
    taskId: string;
    formatSelector: string;
    audioOnly: boolean;
    customName?: string;
  }): Promise<void> {
    return invoke<void>("confirm_media_format", {
      taskId: params.taskId,
      formatSelector: params.formatSelector,
      audioOnly: params.audioOnly,
      customName: params.customName || null,
    });
  },

  addTelegramTasks(params: {
    links: string;
    saveDir?: string;
    threads?: number;
    expandAlbum?: boolean;
  }): Promise<DownloadTask[]> {
    return invoke<DownloadTask[]>("add_telegram_tasks", {
      links: params.links,
      saveDir: params.saveDir || null,
      threads: params.threads ?? null,
      expandAlbum: params.expandAlbum ?? true,
    });
  },

  tgGetStatus(): Promise<TelegramStatus> {
    return invoke<TelegramStatus>("tg_get_status");
  },

  tgPollQrLogin(): Promise<TelegramQrLoginState> {
    return invoke<TelegramQrLoginState>("tg_poll_qr_login");
  },

  tgRequestPhoneCode(phone: string): Promise<TelegramAuthStepResult> {
    return invoke<TelegramAuthStepResult>("tg_request_phone_code", { phone });
  },

  tgSubmitPhoneCode(code: string): Promise<TelegramAuthStepResult> {
    return invoke<TelegramAuthStepResult>("tg_submit_phone_code", { code });
  },

  tgSubmit2faPassword(password: string): Promise<TelegramAuthStepResult> {
    return invoke<TelegramAuthStepResult>("tg_submit_2fa_password", { password });
  },

  tgLogout(): Promise<void> {
    return invoke<void>("tg_logout");
  },

  tgListDialogs(limit?: number): Promise<TelegramDialogItem[]> {
    return invoke<TelegramDialogItem[]>("tg_list_dialogs", {
      limit: limit ?? null,
    });
  },

  tgScanChatMedia(filter: TelegramScanFilter): Promise<TelegramScanResult> {
    return invoke<TelegramScanResult>("tg_scan_chat_media", { filter });
  },

  tgFetchMediaPreview(peerId: number, msgId: number): Promise<TelegramMediaPreview> {
    return invoke<TelegramMediaPreview>("tg_fetch_media_preview", {
      peerId,
      msgId,
    });
  },

  tgEnqueueScannedItems(params: {
    items: TelegramScannedMedia[];
    saveDir?: string;
    threads?: number;
    peerLabel?: string;
    filenameTemplate?: string;
  }): Promise<DownloadTask[]> {
    return invoke<DownloadTask[]>("tg_enqueue_scanned_items", {
      items: params.items,
      saveDir: params.saveDir || null,
      threads: params.threads ?? null,
      peerLabel: params.peerLabel || null,
      filenameTemplate: params.filenameTemplate || null,
    });
  },

  tgExportScannedMedia(params: {
    items: TelegramScannedMedia[];
    peerId: number;
    format: "json" | "tdl_json" | "links";
    destPath?: string;
  }): Promise<TelegramExportResult> {
    return invoke<TelegramExportResult>("tg_export_scanned_media", {
      items: params.items,
      peerId: params.peerId,
      format: params.format,
      destPath: params.destPath || null,
    });
  },

  tgForwardMessages(request: TelegramForwardRequest): Promise<TelegramForwardResult> {
    return invoke<TelegramForwardResult>("tg_forward_messages", { request });
  },

  tgListForwardJobs(): Promise<TelegramForwardJob[]> {
    return invoke<TelegramForwardJob[]>("tg_list_forward_jobs");
  },

  tgCreateForwardJob(
    request: TelegramCreateForwardJobRequest
  ): Promise<TelegramForwardJob> {
    return invoke<TelegramForwardJob>("tg_create_forward_job", { request });
  },

  tgPauseForwardJob(jobId: string): Promise<void> {
    return invoke<void>("tg_pause_forward_job", { jobId });
  },

  tgResumeForwardJob(jobId: string): Promise<void> {
    return invoke<void>("tg_resume_forward_job", { jobId });
  },

  tgDeleteForwardJob(jobId: string): Promise<void> {
    return invoke<void>("tg_delete_forward_job", { jobId });
  },

  tgListUploadJobs(): Promise<TelegramUploadJob[]> {
    return invoke<TelegramUploadJob[]>("tg_list_upload_jobs");
  },

  tgCreateUploadJobs(request: TelegramUploadRequest): Promise<TelegramUploadJob[]> {
    return invoke<TelegramUploadJob[]>("tg_create_upload_jobs", { request });
  },

  tgPauseUploadJob(jobId: string): Promise<void> {
    return invoke<void>("tg_pause_upload_job", { jobId });
  },

  tgResumeUploadJob(jobId: string): Promise<void> {
    return invoke<void>("tg_resume_upload_job", { jobId });
  },

  tgDeleteUploadJob(jobId: string): Promise<void> {
    return invoke<void>("tg_delete_upload_job", { jobId });
  },

  confirmBtFiles(params: {
    taskId: string;
    selectedIndices: number[];
    sequential: boolean;
  }): Promise<void> {
    return invoke<void>("confirm_bt_files", {
      taskId: params.taskId,
      selectedIndices: params.selectedIndices,
      sequential: params.sequential,
    });
  },

  pauseTask(taskId: string): Promise<void> {
    return invoke<void>("pause_task", { taskId });
  },

  resumeTask(taskId: string): Promise<void> {
    return invoke<void>("resume_task", { taskId });
  },

  deleteTask(taskId: string, deleteFiles: boolean): Promise<void> {
    return invoke<void>("delete_task", { taskId, deleteFiles });
  },

  openTaskFolder(taskId: string): Promise<void> {
    return invoke<void>("open_task_folder", { taskId });
  },

  openTaskFile(taskId: string): Promise<void> {
    return invoke<void>("open_task_file", { taskId });
  },

  refreshTaskLink(params: {
    taskId: string;
    newUrl: string;
    headers?: Record<string, string>;
  }): Promise<void> {
    return invoke<void>("refresh_task_link", {
      taskId: params.taskId,
      newUrl: params.newUrl,
      headers: params.headers ?? null,
    });
  },

  getSettings(): Promise<AppSettings> {
    return invoke<AppSettings>("get_settings");
  },

  updateSettings(settings: AppSettings): Promise<AppSettings> {
    return invoke<AppSettings>("update_settings", { settings });
  },

  detectSystemProxy(): Promise<string | null> {
    return invoke<string | null>("detect_system_proxy");
  },

  testProxyConnection(settings: AppSettings): Promise<ProxyTestResult> {
    return invoke<ProxyTestResult>("test_proxy_connection", { settings });
  },

  checkGithubUpdate(): Promise<AppUpdateInfo> {
    return invoke<AppUpdateInfo>("check_github_update");
  },

  openExternalUrl(url: string): Promise<void> {
    return invoke<void>("open_external_url", { url });
  },

  getBrowserIntegrationStatus(): Promise<BrowserIntegrationStatus> {
    return invoke<BrowserIntegrationStatus>("get_browser_integration_status");
  },

  installBrowserExtension(
    browser: "chrome" | "edge" | "brave" | "firefox",
    customExtensionId?: string
  ): Promise<string> {
    return invoke<string>("install_browser_extension", {
      browser,
      customExtensionId: customExtensionId || null,
    });
  },

  registerSystemProtocols(): Promise<string> {
    return invoke<string>("register_system_protocols");
  },

  extractExtensionBundle(): Promise<string> {
    return invoke<string>("extract_extension_bundle");
  },

  openExtensionDirectory(): Promise<string> {
    return invoke<string>("open_extension_directory");
  },
};
