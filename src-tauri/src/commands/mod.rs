use crate::bridge::installer;
use crate::core::{
    is_newer_version, AppSettings, AppUpdateInfo, BrowserIntegrationStatus, DownloadTask,
    GlobalTelemetry, MediaProbeResult, MediaToolchainStatus, TelegramAuthStepResult,
    TelegramCreateForwardJobRequest, TelegramDialogItem, TelegramExportResult, TelegramForwardJob,
    TelegramForwardRequest, TelegramForwardResult, TelegramMediaPreview, TelegramQrLoginState,
    TelegramScanFilter, TelegramScanResult, TelegramScannedMedia, TelegramStatus,
    TelegramUploadJob, TelegramUploadRequest,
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
pub async fn tg_fetch_media_preview(
    state: State<'_, Arc<AppState>>,
    peer_id: i64,
    msg_id: i32,
) -> Result<TelegramMediaPreview, String> {
    state.tg_fetch_media_preview(peer_id, msg_id).await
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
pub fn open_task_file(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    task_id: String,
) -> Result<(), String> {
    let target_path = state.resolve_openable_task_path(&task_id)?;
    #[cfg(target_os = "linux")]
    {
        if target_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("appimage"))
            .unwrap_or(false)
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(&target_path) {
                let mut perms = meta.permissions();
                let mode = perms.mode();
                if mode & 0o111 == 0 {
                    perms.set_mode(mode | 0o755);
                    let _ = std::fs::set_permissions(&target_path, perms);
                }
            }
        }
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(target_path.to_string_lossy().as_ref(), None::<&str>)
        .map_err(|e| format!("打开文件失败: {e}"))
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
    state.get_settings_synced()
}

#[tauri::command]
pub fn update_settings(
    state: State<'_, Arc<AppState>>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state.update_settings(settings)
}

#[tauri::command]
pub fn detect_system_proxy() -> Option<String> {
    crate::core::proxy::detect_system_proxy().map(|u| crate::core::proxy::mask_proxy_url(&u))
}

#[tauri::command]
pub async fn test_proxy_connection(settings: AppSettings) -> crate::core::ProxyTestResult {
    crate::core::proxy::test_proxy_connection(&settings).await
}

const GITHUB_REPO: &str = "gamefab-cn/TurboLane";

#[tauri::command]
pub async fn check_github_update(
    state: State<'_, Arc<AppState>>,
) -> Result<AppUpdateInfo, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let settings = state.get_settings();
    let effective = crate::core::proxy::resolve_media_effective_proxy(&settings).unwrap_or(None);
    let client = crate::core::proxy::build_reqwest_client_for_proxy(
        effective.as_ref(),
        &format!("TurboLane/{current_version}"),
        std::time::Duration::from_secs(10),
        Some(std::time::Duration::from_secs(15)),
    )?;

    let api_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let api_resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await;

    if let Ok(resp) = api_resp {
        if resp.status().is_success() {
            let json: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| format!("解析 GitHub Release 响应失败: {e}"))?;
            let tag_name = json
                .get("tag_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if !tag_name.is_empty() {
                let latest_version = tag_name.trim_start_matches(['v', 'V']).to_string();
                let has_update = is_newer_version(&current_version, &latest_version);
                let release_name = json
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&tag_name)
                    .to_string();
                let release_notes = json
                    .get("body")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let published_at = json
                    .get("published_at")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let release_url = json
                    .get("html_url")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag_name}")
                    });

                let (asset_name, asset_download_url, asset_size) =
                    pick_platform_release_asset(json.get("assets").and_then(|v| v.as_array()));

                return Ok(AppUpdateInfo {
                    current_version,
                    latest_version,
                    tag_name,
                    has_update,
                    release_name,
                    release_notes,
                    published_at,
                    release_url,
                    asset_name,
                    asset_download_url,
                    asset_size,
                });
            }
        }
    }

    // 兜底：若 GitHub API 触发匿名限流 (403)，通过网页 latest 重定向获取最新标签并解析 expanded_assets
    let latest_web = format!("https://github.com/{GITHUB_REPO}/releases/latest");
    let resp = client
        .get(&latest_web)
        .send()
        .await
        .map_err(|e| format!("连接 GitHub 检查更新失败（如无法直连可在设置中配置代理）: {e}"))?;
    let final_url = resp.url().as_str().to_string();
    let tag_name = final_url
        .split("/releases/tag/")
        .nth(1)
        .map(|s| s.split(['?', '#', '/']).next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "暂未在 GitHub Releases 检测到正式发布版本".to_string())?;
    let latest_version = tag_name.trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(&current_version, &latest_version);

    let expanded_url =
        format!("https://github.com/{GITHUB_REPO}/releases/expanded_assets/{tag_name}");
    let (asset_name, asset_download_url, asset_size) = match client.get(&expanded_url).send().await {
        Ok(assets_resp) if assets_resp.status().is_success() => match assets_resp.text().await {
            Ok(html) => {
                let entries = extract_expanded_assets_from_html(&html, &tag_name);
                pick_platform_release_asset_from_entries(&entries)
            }
            Err(_) => (None, None, None),
        },
        _ => (None, None, None),
    };

    Ok(AppUpdateInfo {
        current_version,
        latest_version,
        tag_name: tag_name.clone(),
        has_update,
        release_name: format!("TurboLane {tag_name}"),
        release_notes: String::new(),
        published_at: None,
        release_url: format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag_name}"),
        asset_name,
        asset_download_url,
        asset_size,
    })
}

fn extract_expanded_assets_from_html(
    html: &str,
    tag_name: &str,
) -> Vec<(String, String, Option<u64>)> {
    let prefix = format!("/{GITHUB_REPO}/releases/download/{tag_name}/");
    let mut entries = Vec::new();
    let mut rest = html;

    while let Some(pos) = rest.find(&prefix) {
        let after = &rest[pos..];
        let end = after
            .find(['"', '\'', '<', '>', ' ', '\n', '\r'])
            .unwrap_or(after.len());
        let rel_path = &after[..end];
        if let Some(raw_name) = rel_path.strip_prefix(&prefix) {
            let name = raw_name.split(['?', '#']).next().unwrap_or("").trim();
            if !name.is_empty() && !name.contains('/') {
                let full_url = format!("https://github.com{rel_path}");
                if !entries.iter().any(|(n, _, _)| n == name) {
                    entries.push((name.to_string(), full_url, None));
                }
            }
        }
        rest = &after[end.max(1)..];
    }

    entries
}

fn pick_platform_release_asset(
    assets: Option<&Vec<serde_json::Value>>,
) -> (Option<String>, Option<String>, Option<u64>) {
    let Some(list) = assets else {
        return (None, None, None);
    };
    let entries: Vec<(String, String, Option<u64>)> = list
        .iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(|v| v.as_str())?;
            let url = item.get("browser_download_url").and_then(|v| v.as_str())?;
            let size = item.get("size").and_then(|v| v.as_u64());
            Some((name.to_string(), url.to_string(), size))
        })
        .collect();
    pick_platform_release_asset_from_entries(&entries)
}

fn pick_platform_release_asset_from_entries(
    entries: &[(String, String, Option<u64>)],
) -> (Option<String>, Option<String>, Option<u64>) {
    let mut best: Option<(i32, String, String, Option<u64>)> = None;

    for (name, url, size) in entries {
        let low = name.to_ascii_lowercase();

        let score = if cfg!(target_os = "windows") {
            if low.ends_with("-setup.exe") || low.ends_with("_x64-setup.exe") {
                100
            } else if low.ends_with(".exe") {
                90
            } else if low.ends_with(".msi") {
                80
            } else {
                0
            }
        } else if cfg!(target_os = "macos") {
            let arch_match = if cfg!(target_arch = "aarch64") {
                low.contains("aarch64") || low.contains("arm64")
            } else {
                low.contains("x64") || low.contains("x86_64") || low.contains("intel")
            };
            if low.ends_with(".dmg") && arch_match {
                100
            } else if low.ends_with(".dmg") {
                70
            } else if low.ends_with(".app.tar.gz") && arch_match {
                60
            } else {
                0
            }
        } else if low.ends_with(".appimage") {
            100
        } else if low.ends_with(".deb") {
            90
        } else if low.ends_with(".rpm") {
            80
        } else {
            0
        };

        if score > 0 && best.as_ref().map(|b| score > b.0).unwrap_or(true) {
            best = Some((score, name.clone(), url.clone(), *size));
        }
    }

    match best {
        Some((_, n, u, s)) => (Some(n), Some(u), s),
        None => (None, None, None),
    }
}

#[tauri::command]
pub fn open_external_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://github.com/") || trimmed.starts_with("http://")) {
        return Err("仅允许打开受信任的外部网页链接".to_string());
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(trimmed, None::<&str>)
        .map_err(|e| format!("打开浏览器失败: {e}"))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_expanded_assets_from_html() {
        let html = r#"
            <ul>
              <li><a href="/gamefab-cn/TurboLane/releases/download/v0.2.4/TurboLane_0.2.4_x64-setup.exe">win</a></li>
              <li><a href="/gamefab-cn/TurboLane/releases/download/v0.2.4/TurboLane_0.2.4_aarch64.dmg">mac</a></li>
              <li><a href="/gamefab-cn/TurboLane/releases/download/v0.2.4/TurboLane_0.2.4_amd64.AppImage">linux</a></li>
              <li><a href="/gamefab-cn/TurboLane/releases/download/v0.2.4/turbolane-browser-extension-mv3.zip">ext</a></li>
            </ul>
        "#;
        let entries = extract_expanded_assets_from_html(html, "v0.2.4");
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].0, "TurboLane_0.2.4_x64-setup.exe");
        assert_eq!(
            entries[0].1,
            "https://github.com/gamefab-cn/TurboLane/releases/download/v0.2.4/TurboLane_0.2.4_x64-setup.exe"
        );
        let (picked_name, picked_url, _) = pick_platform_release_asset_from_entries(&entries);
        assert!(picked_name.is_some());
        assert!(picked_url.is_some());
    }
}
