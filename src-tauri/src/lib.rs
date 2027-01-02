pub mod bridge;
pub mod commands;
pub mod core;
pub mod db;
pub mod state;

use crate::bridge::native_host::{self, NativeMessage};
use crate::state::AppState;
use base64::Engine as _;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Emitter, Manager};

/// 解析命令行传入的 `magnet:` 链接或本地 `.torrent` 路径，转化为统一 IPC 消息
fn parse_cli_launch_arg(arg: &str) -> Option<NativeMessage> {
    let trimmed = arg.trim();
    if trimmed.to_ascii_lowercase().starts_with("magnet:?") {
        return Some(NativeMessage {
            version: 1,
            msg_type: "ADD_TASK".to_string(),
            payload: serde_json::json!({
                "kind": "magnet",
                "url": trimmed,
            }),
        });
    }
    if trimmed.to_ascii_lowercase().ends_with(".torrent") && std::path::Path::new(trimmed).exists()
    {
        if let Ok(bytes) = std::fs::read(trimmed) {
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            let filename = std::path::Path::new(trimmed)
                .file_name()
                .map(|s| s.to_string_lossy().to_string());
            return Some(NativeMessage {
                version: 1,
                msg_type: "ADD_TASK".to_string(),
                payload: serde_json::json!({
                    "kind": "torrent_base64",
                    "filename": filename,
                    "torrentBase64": b64,
                }),
            });
        }
    }
    None
}

fn install_panic_logger() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = dirs::data_local_dir().or_else(dirs::config_dir) {
            let log_dir = dir.join("TurboLane");
            let _ = std::fs::create_dir_all(&log_dir);
            let log_path = log_dir.join("crash.log");
            let ts = chrono::Utc::now().to_rfc3339();
            let entry = format!("[{ts}] PANIC: {info}\n");
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
            {
                use std::io::Write;
                let _ = file.write_all(entry.as_bytes());
            }
        }
        prev(info);
    }));
}

pub fn run() {
    install_panic_logger();
    // 显式安装 rustls 默认加密提供者，避免 ring 与 aws-lc-rs 共存时在 HTTPS/BT 阶段 panic
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let args: Vec<String> = std::env::args().collect();

    // 1. Native Messaging stdio 模式（支持 --native-host 及 Chrome/Edge/Firefox 直接拉起主程序时传入的扩展参数）
    let is_native_host = args.iter().skip(1).any(|a| {
        a == "--native-host"
            || a.starts_with("chrome-extension://")
            || a.starts_with("moz-extension://")
            || a == crate::bridge::installer::FIREFOX_ADDON_ID
            || a.ends_with(&format!(
                "{}.json",
                crate::bridge::installer::NATIVE_HOST_ID
            ))
    });
    if is_native_host {
        let code = native_host::run_native_host_stdio();
        std::process::exit(code);
    }

    // 2. 单实例唤醒检测：若已有实例在运行且 CLI 传入了 magnet/.torrent，则转发后立即退出
    let cli_messages: Vec<NativeMessage> = args
        .iter()
        .skip(1)
        .filter_map(|a| parse_cli_launch_arg(a))
        .collect();

    if !cli_messages.is_empty() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        if let Ok(rt) = rt {
            let forwarded = rt.block_on(async {
                let mut ok_any = false;
                for msg in &cli_messages {
                    if native_host::send_to_running_instance(msg).await.is_ok() {
                        ok_any = true;
                    }
                }
                ok_any
            });
            if forwarded {
                return;
            }
        }
    }

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "turbolane=info".into()),
        )
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            // Tauri v2 setup() 运行在主线程（非 Tokio 上下文），必须先进入 Tauri 内置 Tokio 运行时，
            // 否则 BufferPool / 遥测循环 / Named Pipe / Unix Socket 调用 tokio::spawn 或 IO 驱动会直接 panic 导致秒退
            let rt_handle = tauri::async_runtime::handle();
            let _tokio_guard = rt_handle.inner().enter();

            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from(".turbolane-data"));

            let state = AppState::initialize(data_dir)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
            state
                .media_engine
                .set_resource_dir(app.path().resource_dir().ok());

            // 启动本地单实例 IPC 服务端（Unix Socket / Windows Named Pipe）
            let ipc_state = state.clone();
            let app_handle = app.handle().clone();
            let ipc_started = native_host::spawn_ipc_server(move |msg| {
                let st = ipc_state.clone();
                let handle = app_handle.clone();
                async move {
                    let resp = st.handle_ipc_message(msg).await;
                    // 收到外部扩展或协议任务时，自动将主窗口提到前台并通知前端刷新
                    if resp.ok && resp.resp_type != "PONG" {
                        if let Some(win) = handle.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                        let _ = handle.emit("turbolane://tasks-updated", ());
                    }
                    resp
                }
            });
            state.native_host_running.store(ipc_started, Ordering::Relaxed);

            // 若首次启动携带了 CLI magnet/.torrent 参数，自动入队
            if !cli_messages.is_empty() {
                let boot_state = state.clone();
                tauri::async_runtime::spawn(async move {
                    for msg in cli_messages {
                        let _ = boot_state.handle_ipc_message(msg).await;
                    }
                });
            }

            // 窗口左上角标题栏自动附带当前版本号，便于直观确认运行版本
            let app_title = format!("TurboLane 极道 v{}", env!("CARGO_PKG_VERSION"));
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_title(&app_title);
            }

            // 系统托盘（最小化常驻、快速唤起与退出）
            if let Ok(show_item) = MenuItem::with_id(app, "show", "显示 TurboLane", true, None::<&str>) {
                if let Ok(quit_item) = MenuItem::with_id(app, "quit", "退出", true, None::<&str>) {
                    if let Ok(menu) = Menu::with_items(app, &[&show_item, &quit_item]) {
                        let mut tray_builder = TrayIconBuilder::new()
                            .menu(&menu)
                            .tooltip(&app_title)
                            .on_menu_event(|app, event| match event.id.as_ref() {
                                "show" => {
                                    if let Some(win) = app.get_webview_window("main") {
                                        let _ = win.show();
                                        let _ = win.unminimize();
                                        let _ = win.set_focus();
                                    }
                                }
                                "quit" => {
                                    app.exit(0);
                                }
                                _ => {}
                            });
                        if let Some(icon) = app.default_window_icon() {
                            tray_builder = tray_builder.icon(icon.clone());
                        }
                        let _ = tray_builder.build(app);
                    }
                }
            }

            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_tasks,
            commands::get_telemetry,
            commands::add_http_task,
            commands::add_magnet_task,
            commands::add_torrent_file,
            commands::add_torrent_base64,
            commands::get_media_toolchain_status,
            commands::install_ytdlp,
            commands::install_deno,
            commands::install_ffmpeg,
            commands::probe_media_url,
            commands::add_media_task,
            commands::confirm_media_format,
            commands::add_telegram_tasks,
            commands::tg_get_status,
            commands::tg_poll_qr_login,
            commands::tg_request_phone_code,
            commands::tg_submit_phone_code,
            commands::tg_submit_2fa_password,
            commands::tg_logout,
            commands::tg_list_dialogs,
            commands::tg_scan_chat_media,
            commands::tg_fetch_media_preview,
            commands::tg_enqueue_scanned_items,
            commands::tg_export_scanned_media,
            commands::tg_forward_messages,
            commands::tg_list_forward_jobs,
            commands::tg_create_forward_job,
            commands::tg_pause_forward_job,
            commands::tg_resume_forward_job,
            commands::tg_delete_forward_job,
            commands::tg_list_upload_jobs,
            commands::tg_create_upload_jobs,
            commands::tg_pause_upload_job,
            commands::tg_resume_upload_job,
            commands::tg_delete_upload_job,
            commands::confirm_bt_files,
            commands::pause_task,
            commands::resume_task,
            commands::delete_task,
            commands::open_task_folder,
            commands::open_task_file,
            commands::refresh_task_link,
            commands::get_settings,
            commands::update_settings,
            commands::detect_system_proxy,
            commands::test_proxy_connection,
            commands::check_github_update,
            commands::open_external_url,
            commands::get_browser_integration_status,
            commands::install_browser_extension,
            commands::register_system_protocols,
            commands::extract_extension_bundle,
            commands::open_extension_directory,
        ])
        .run(tauri::generate_context!())
        .expect("error while running TurboLane desktop application");
}
