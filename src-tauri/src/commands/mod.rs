use crate::bridge::installer;
use crate::core::{
    AppSettings, BrowserIntegrationStatus, DownloadTask, GlobalTelemetry, MediaProbeResult,
    MediaToolchainStatus, TelegramAuthStepResult, TelegramCreateForwardJobRequest,
    TelegramDialogItem, TelegramExportResult, TelegramForwardJob, TelegramForwardRequest,
    TelegramForwardResult, TelegramQrLoginState, TelegramScanFilter, TelegramScanResult,
    TelegramScannedMedia, TelegramStatus, TelegramUploadJob, TelegramUploadRequest,
};
use crate::state::AppState;
use base64::Engine as _;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub fn list_tasks(state: State<'_, Arc<AppState>>) -> Vec<DownloadTask> {
    state.list_tasks()
}

#[tauri::command]
pub async fn get_telemetry(state: State<'_, Arc<AppState>>) -> Result<GlobalTelemetry, String> {
    Ok(state.get_telemetry().await)
}

#[tauri::command]
pub async fn add_http_task(
    state: State<'_, Arc<AppState>>,
    url: String,
    filename: Option<String>,
    save_dir: Option<String>,
    threads: Option<u32>,
    headers: Option<HashMap<String, String>>,
) -> Result<DownloadTask, String> {
    state
        .add_http_task(url, filename, save_dir, threads, headers.unwrap_or_default())
        .await
}

#[tauri::command]
pub async fn add_magnet_task(
    state: State<'_, Arc<AppState>>,
    magnet: String,
    save_dir: Option<String>,
    sequential: Option<bool>,
) -> Result<DownloadTask, String> {
    state
        .add_magnet_task(magnet, save_dir, sequential.unwrap_or(false))
        .await
}

#[tauri::command]
pub async fn add_torrent_file(
    state: State<'_, Arc<AppState>>,
    file_path: String,
    save_dir: Option<String>,
    sequential: Option<bool>,
) -> Result<DownloadTask, String> {
    let bytes = tokio::fs::read(&file_path)
        .await
        .map_err(|e| format!("读取种子文件失败: {e}"))?;
    let name_hint = std::path::Path::new(&file_path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string());
    state
        .add_torrent_bytes_task(bytes, name_hint, save_dir, sequential.unwrap_or(false))
        .await
}

#[tauri::command]
pub async fn add_torrent_base64(
    state: State<'_, Arc<AppState>>,
    torrent_base64: String,
    filename: Option<String>,
    save_dir: Option<String>,
    sequential: Option<bool>,
) -> Result<DownloadTask, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(torrent_base64.trim())
        .map_err(|e| format!("种子 Base64 解码失败: {e}"))?;
    state
        .add_torrent_bytes_task(bytes, filename, save_dir, sequential.unwrap_or(false))
        .await
}

#[tauri::command]
pub async fn get_media_toolchain_status(
    state: State<'_, Arc<AppState>>,
) -> Result<MediaToolchainStatus, String> {
    Ok(state.get_media_toolchain_status().await)
}

#[tauri::command]
pub async fn install_ytdlp(
    state: State<'_, Arc<AppState>>,
) -> Result<MediaToolchainStatus, String> {
    state.install_ytdlp().await
}

#[tauri::command]
pub async fn install_deno(
    state: State<'_, Arc<AppState>>,
) -> Result<MediaToolchainStatus, String> {
    state.install_deno().await
}

#[tauri::command]
pub async fn install_ffmpeg(
    state: State<'_, Arc<AppState>>,
) -> Result<MediaToolchainStatus, String> {
    state.install_ffmpeg().await
}

#[tauri::command]
pub async fn probe_media_url(
    state: State<'_, Arc<AppState>>,
    url: String,
    headers: Option<HashMap<String, String>>,
    cookies_txt: Option<String>,
) -> Result<MediaProbeResult, String> {
    state
        .probe_media_url(url, headers.unwrap_or_default(), cookies_txt)
        .await
}

#[tauri::command]
pub async fn add_media_task(
    state: State<'_, Arc<AppState>>,
    url: String,
    title: Option<String>,
    save_dir: Option<String>,
    media_site: Option<String>,
    format_selector: Option<String>,
    audio_only: Option<bool>,
    select_format: Option<bool>,
    headers: Option<HashMap<String, String>>,
    cookies_txt: Option<String>,
) -> Result<DownloadTask, String> {
    state
        .add_media_task(
            url,
            title,
            save_dir,
            media_site,
            format_selector,
            audio_only.unwrap_or(false),
            select_format.unwrap_or(false),
            headers.unwrap_or_default(),
            cookies_txt,
        )
        .await
}

#[tauri::command]
pub async fn confirm_media_format(
    state: State<'_, Arc<AppState>>,
    task_id: String,
    format_selector: String,
    audio_only: bool,
    custom_name: Option<String>,
) -> Result<(), String> {
    state
        .confirm_media_format(&task_id, format_selector, audio_only, custom_name)
        .await
}

#[tauri::command]
pub async fn add_telegram_tasks(
    state: State<'_, Arc<AppState>>,
    links: String,
    save_dir: Option<String>,
    threads: Option<u32>,
    expand_album: Option<bool>,
) -> Result<Vec<DownloadTask>, String> {
    state
        .add_telegram_tasks(links, save_dir, threads, expand_album.unwrap_or(true))
        .await
}

#[tauri::command]
pub async fn tg_get_status(state: State<'_, Arc<AppState>>) -> Result<TelegramStatus, String> {
    Ok(state.tg_get_status().await)
}

#[tauri::command]
pub async fn tg_poll_qr_login(
    state: State<'_, Arc<AppState>>,
) -> Result<TelegramQrLoginState, String> {
    state.tg_poll_qr_login().await
}

#[tauri::command]
pub async fn tg_request_phone_code(
    state: State<'_, Arc<AppState>>,
    phone: String,
) -> Result<TelegramAuthStepResult, String> {
    state.tg_request_phone_code(&phone).await
}

#[tauri::command]
pub async fn tg_submit_phone_code(
    state: State<'_, Arc<AppState>>,
    code: String,
) -> Result<TelegramAuthStepResult, String> {
    state.tg_submit_phone_code(&code).await
}

#[tauri::command]
pub async fn tg_submit_2fa_password(
    state: State<'_, Arc<AppState>>,
    password: String,
) -> Result<TelegramAuthStepResult, String> {
    state.tg_submit_2fa_password(&password).await
}

#[tauri::command]
pub async fn tg_logout(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.tg_logout().await
}

#[tauri::command]
pub async fn tg_list_dialogs(
    state: State<'_, Arc<AppState>>,
    limit: Option<usize>,
) -> Result<Vec<TelegramDialogItem>, String> {
    state.tg_list_dialogs(limit).await
}

#[tauri::command]
pub async fn tg_scan_chat_media(
    state: State<'_, Arc<AppState>>,
    filter: TelegramScanFilter,
) -> Result<TelegramScanResult, String> {
    state.tg_scan_chat_media(filter).await
}

#[tauri::command]
pub async fn tg_enqueue_scanned_items(
    state: State<'_, Arc<AppState>>,
    items: Vec<TelegramScannedMedia>,
    save_dir: Option<String>,
    threads: Option<u32>,
    peer_label: Option<String>,
    filename_template: Option<String>,
) -> Result<Vec<DownloadTask>, String> {
    state
        .tg_enqueue_scanned_items(items, save_dir, threads, peer_label, filename_template)
        .await
}

#[tauri::command]
pub fn tg_export_scanned_media(
    state: State<'_, Arc<AppState>>,
    items: Vec<TelegramScannedMedia>,
    peer_id: i64,
    format: String,
    dest_path: Option<String>,
) -> Result<TelegramExportResult, String> {
    state.tg_export_scanned_media(items, peer_id, format, dest_path)
}

#[tauri::command]
pub async fn tg_forward_messages(
    state: State<'_, Arc<AppState>>,
    request: TelegramForwardRequest,
) -> Result<TelegramForwardResult, String> {
    state.tg_forward_messages(request).await
}

#[tauri::command]
pub fn tg_list_forward_jobs(state: State<'_, Arc<AppState>>) -> Vec<TelegramForwardJob> {
    state.tg_list_forward_jobs()
}

#[tauri::command]
pub fn tg_create_forward_job(
    state: State<'_, Arc<AppState>>,
    request: TelegramCreateForwardJobRequest,
) -> Result<TelegramForwardJob, String> {
    state.tg_create_forward_job(request)
}

#[tauri::command]
pub fn tg_pause_forward_job(
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state.tg_pause_forward_job(&job_id)
}

#[tauri::command]
pub fn tg_resume_forward_job(
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state.tg_resume_forward_job(&job_id)
}

#[tauri::command]
pub fn tg_delete_forward_job(
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state.tg_delete_forward_job(&job_id)
}

#[tauri::command]
pub fn tg_list_upload_jobs(state: State<'_, Arc<AppState>>) -> Vec<TelegramUploadJob> {
    state.tg_list_upload_jobs()
}

#[tauri::command]
pub fn tg_create_upload_jobs(
    state: State<'_, Arc<AppState>>,
    request: TelegramUploadRequest,
) -> Result<Vec<TelegramUploadJob>, String> {
    state.tg_create_upload_jobs(request)
}

#[tauri::command]
pub fn tg_pause_upload_job(
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state.tg_pause_upload_job(&job_id)
}

#[tauri::command]
pub fn tg_resume_upload_job(
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state.tg_resume_upload_job(&job_id)
}

#[tauri::command]
pub fn tg_delete_upload_job(
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state.tg_delete_upload_job(&job_id)
}

#[tauri::command]
pub async fn confirm_bt_files(
    state: State<'_, Arc<AppState>>,
    task_id: String,
    selected_indices: Vec<usize>,
    sequential: bool,
) -> Result<(), String> {
    state
        .confirm_bt_files(&task_id, selected_indices, sequential)
        .await
}

#[tauri::command]
pub async fn pause_task(state: State<'_, Arc<AppState>>, task_id: String) -> Result<(), String> {
    state.pause_task(&task_id).await
}

#[tauri::command]
pub async fn resume_task(state: State<'_, Arc<AppState>>, task_id: String) -> Result<(), String> {
    state.resume_task(&task_id).await
}

#[tauri::command]
pub async fn delete_task(
    state: State<'_, Arc<AppState>>,
    task_id: String,
    delete_files: bool,
) -> Result<(), String> {
    state.delete_task(&task_id, delete_files).await
}

#[tauri::command]
pub fn open_task_folder(state: State<'_, Arc<AppState>>, task_id: String) -> Result<(), String> {
    state.open_task_folder(&task_id)
}

#[tauri::command]
pub async fn refresh_task_link(
    state: State<'_, Arc<AppState>>,
    task_id: String,
    new_url: String,
    headers: Option<HashMap<String, String>>,
) -> Result<(), String> {
    state
        .refresh_task_link(&task_id, new_url, headers.unwrap_or_default())
        .await
}

#[tauri::command]
pub fn get_settings(state: State<'_, Arc<AppState>>) -> AppSettings {
    state.get_settings()
}

#[tauri::command]
pub fn update_settings(
    state: State<'_, Arc<AppState>>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state.update_settings(settings)
}

#[tauri::command]
pub fn get_browser_integration_status(
    state: State<'_, Arc<AppState>>,
) -> BrowserIntegrationStatus {
    let running = state.native_host_running.load(Ordering::Relaxed);
    installer::detect_integration_status(running)
}

#[tauri::command]
pub fn install_browser_extension(
    app: tauri::AppHandle,
    browser: String,
    custom_extension_id: Option<String>,
) -> Result<String, String> {
    use tauri::Manager;
    let res_dir = app.path().resource_dir().ok();
    installer::install_browser_integration(
        &browser,
        custom_extension_id.as_deref(),
        res_dir.as_deref(),
    )
}

#[tauri::command]
pub fn register_system_protocols() -> Result<String, String> {
    installer::register_system_protocols()
}

#[tauri::command]
pub fn extract_extension_bundle(app: tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;
    let res_dir = app.path().resource_dir().ok();
    let dir = installer::extract_extension_to_user_dir(res_dir.as_deref())?;
    Ok(dir.to_string_lossy().to_string())
}

#[tauri::command]
pub fn open_extension_directory(app: tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;
    let res_dir = app.path().resource_dir().ok();
    let dir = installer::open_extension_directory(res_dir.as_deref())?;
    Ok(dir.to_string_lossy().to_string())
}
