use crate::core::BrowserIntegrationStatus;
use std::path::{Path, PathBuf};

/// Native Messaging Host 唯一标识符（需与浏览器扩展 manifest 与 background.ts 一致）
pub const NATIVE_HOST_ID: &str = "cn.gamefab.turbolane";
pub const FIREFOX_ADDON_ID: &str = "turbolane@gamefab.cn";

/// Chrome/Edge 本地离线加载时由 manifest.json 固定公钥推导的稳定扩展 ID
const CHROME_ALLOWED_ORIGINS: &[&str] = &[
    "chrome-extension://lmeoonoalcgcncagcjlcfmcdfinjmkge/",
];

/// 计算存放用户级离线扩展副本的目录
pub fn user_extension_dir() -> PathBuf {
    dirs::data_local_dir()
        .or_else(dirs::config_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("TurboLane")
        .join("extension")
}

/// 定位内置扩展源目录（优先使用 Tauri resource_dir，其次按 exe 相对路径及开发目录回退）
pub fn locate_bundled_extension_source(resource_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(res_dir) = resource_dir {
        let res_candidates = [
            res_dir.join("resources").join("extension"),
            res_dir.join("extension"),
        ];
        for c in res_candidates {
            if c.join("manifest.json").exists() {
                return Some(c);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidates = [
                dir.join("resources").join("extension"),
                dir.join("../Resources/resources/extension"),
                dir.join("../lib/TurboLane/resources/extension"),
                dir.join("../lib/turbolane/resources/extension"),
                dir.join("../../browser-extension/dist"),
                dir.join("../../../browser-extension/dist"),
            ];
            for c in candidates {
                if c.join("manifest.json").exists() {
                    return Some(c);
                }
            }
        }
    }
    let cwd_candidates = [
        PathBuf::from("src-tauri/resources/extension"),
        PathBuf::from("browser-extension/dist"),
    ];
    for c in cwd_candidates {
        if c.join("manifest.json").exists() {
            return Some(c);
        }
    }
    None
}

/// 将内置扩展资源复制到用户可访问目录，便于浏览器“加载未打包的扩展程序”
pub fn extract_extension_to_user_dir(resource_dir: Option<&Path>) -> Result<PathBuf, String> {
    let dst = user_extension_dir();
    if let Some(src) = locate_bundled_extension_source(resource_dir) {
        copy_dir_recursive(&src, &dst).map_err(|e| format!("释放扩展目录失败: {e}"))?;
    } else if !dst.join("manifest.json").exists() {
        return Err("未找到内置浏览器扩展资源（缺少 manifest.json），请重新安装完整安装包或运行 npm run build:extension".to_string());
    }
    Ok(dst)
}

/// 在系统文件管理器中打开指定目录（Windows 资源管理器 / macOS Finder / Linux xdg-open）
pub fn open_folder_in_file_manager(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开资源管理器失败: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开 Finder 失败: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开文件管理器失败: {e}"))?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Ok(())
}

/// 确保离线扩展已释放并立即在系统文件管理器中打开该目录
pub fn open_extension_directory(resource_dir: Option<&Path>) -> Result<PathBuf, String> {
    let dst = extract_extension_to_user_dir(resource_dir)?;
    open_folder_in_file_manager(&dst)?;
    Ok(dst)
}

/// 在系统文件管理器中定位并选中指定文件；若路径为目录或文件尚未生成，则打开其所在文件夹
pub fn reveal_in_file_manager(save_path: &str, save_dir: &str) -> Result<(), String> {
    let file_path = PathBuf::from(save_path.trim());
    let dir_path = PathBuf::from(save_dir.trim());

    if !save_path.trim().is_empty() && file_path.is_file() {
        #[cfg(target_os = "windows")]
        {
            let normalized = file_path.to_string_lossy().replace('/', "\\");
            std::process::Command::new("explorer.exe")
                .arg("/select,")
                .arg(normalized)
                .spawn()
                .map_err(|e| format!("打开资源管理器并定位文件失败: {e}"))?;
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("open")
                .arg("-R")
                .arg(&file_path)
                .spawn()
                .map_err(|e| format!("在 Finder 中定位文件失败: {e}"))?;
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        {
            let target_dir = file_path.parent().unwrap_or(&dir_path);
            return open_folder_in_file_manager(target_dir);
        }
    }

    if !save_path.trim().is_empty() && file_path.is_dir() {
        return open_folder_in_file_manager(&file_path);
    }

    if !save_dir.trim().is_empty() && dir_path.is_dir() {
        return open_folder_in_file_manager(&dir_path);
    }

    Err("目标文件或保存目录不存在，可能已被移动或删除".to_string())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// 直接指向当前主程序绝对路径作为 Native Messaging Host：
/// Chrome/Edge 启动时会传入 `chrome-extension://<id>/`，Firefox 会传入 manifest 路径与插件 ID，
/// 主程序自动识别进入 stdio Native Host 模式，彻底避免 Windows 下 `.bat` 弹出黑框的问题。
fn ensure_native_host_launcher() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))
}

fn build_chromium_manifest(launcher_path: &Path, custom_extension_id: Option<&str>) -> String {
    let mut origins: Vec<String> = CHROME_ALLOWED_ORIGINS
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(ext_id) = custom_extension_id {
        let trimmed = ext_id.trim();
        if !trimmed.is_empty() {
            let origin = format!("chrome-extension://{trimmed}/");
            if !origins.contains(&origin) {
                origins.push(origin);
            }
        }
    }
    serde_json::to_string_pretty(&serde_json::json!({
        "name": NATIVE_HOST_ID,
        "description": "TurboLane (极道) Native Messaging Host",
        "path": launcher_path.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": origins,
    }))
    .unwrap_or_default()
}

fn build_firefox_manifest(launcher_path: &Path) -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "name": NATIVE_HOST_ID,
        "description": "TurboLane (极道) Native Messaging Host",
        "path": launcher_path.to_string_lossy(),
        "type": "stdio",
        "allowed_extensions": [FIREFOX_ADDON_ID],
    }))
    .unwrap_or_default()
}

/// 检测当前系统上 Chrome / Edge / Brave / Firefox 浏览器以及 Native Messaging 与协议注册状态
pub fn detect_integration_status(native_host_running: bool) -> BrowserIntegrationStatus {
    let ext_dir = user_extension_dir().to_string_lossy().to_string();

    #[cfg(target_os = "linux")]
    {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let chrome_manifest = home
            .join(".config/google-chrome/NativeMessagingHosts")
            .join(format!("{NATIVE_HOST_ID}.json"));
        let chromium_manifest = home
            .join(".config/chromium/NativeMessagingHosts")
            .join(format!("{NATIVE_HOST_ID}.json"));
        let edge_manifest = home
            .join(".config/microsoft-edge/NativeMessagingHosts")
            .join(format!("{NATIVE_HOST_ID}.json"));
        let brave_manifest = home
            .join(".config/BraveSoftware/Brave-Browser/NativeMessagingHosts")
            .join(format!("{NATIVE_HOST_ID}.json"));
        let firefox_manifest = home
            .join(".mozilla/native-messaging-hosts")
            .join(format!("{NATIVE_HOST_ID}.json"));
        let desktop_file = home.join(".local/share/applications/turbolane-magnet.desktop");

        BrowserIntegrationStatus {
            chrome_detected: home.join(".config/google-chrome").exists()
                || home.join(".config/chromium").exists()
                || which_exists("google-chrome")
                || which_exists("chromium"),
            chrome_host_installed: chrome_manifest.exists() || chromium_manifest.exists(),
            edge_detected: home.join(".config/microsoft-edge").exists()
                || which_exists("microsoft-edge"),
            edge_host_installed: edge_manifest.exists(),
            brave_detected: home.join(".config/BraveSoftware/Brave-Browser").exists()
                || which_exists("brave-browser")
                || which_exists("brave"),
            brave_host_installed: brave_manifest.exists(),
            firefox_detected: home.join(".mozilla").exists() || which_exists("firefox"),
            firefox_host_installed: firefox_manifest.exists(),
            magnet_protocol_registered: desktop_file.exists(),
            torrent_association_registered: desktop_file.exists(),
            extension_dir: ext_dir,
            native_host_running,
        }
    }

    #[cfg(target_os = "macos")]
    {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let chrome_manifest = home
            .join("Library/Application Support/Google/Chrome/NativeMessagingHosts")
            .join(format!("{NATIVE_HOST_ID}.json"));
        let edge_manifest = home
            .join("Library/Application Support/Microsoft Edge/NativeMessagingHosts")
            .join(format!("{NATIVE_HOST_ID}.json"));
        let brave_manifest = home
            .join("Library/Application Support/BraveSoftware/Brave-Browser/NativeMessagingHosts")
            .join(format!("{NATIVE_HOST_ID}.json"));
        let firefox_manifest = home
            .join("Library/Application Support/Mozilla/NativeMessagingHosts")
            .join(format!("{NATIVE_HOST_ID}.json"));

        BrowserIntegrationStatus {
            chrome_detected: Path::new("/Applications/Google Chrome.app").exists(),
            chrome_host_installed: chrome_manifest.exists(),
            edge_detected: Path::new("/Applications/Microsoft Edge.app").exists(),
            edge_host_installed: edge_manifest.exists(),
            brave_detected: Path::new("/Applications/Brave Browser.app").exists(),
            brave_host_installed: brave_manifest.exists(),
            firefox_detected: Path::new("/Applications/Firefox.app").exists(),
            firefox_host_installed: firefox_manifest.exists(),
            magnet_protocol_registered: true,
            torrent_association_registered: true,
            extension_dir: ext_dir,
            native_host_running,
        }
    }

    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let chrome_host = hkcu
            .open_subkey(format!(
                r"Software\Google\Chrome\NativeMessagingHosts\{NATIVE_HOST_ID}"
            ))
            .is_ok();
        let edge_host = hkcu
            .open_subkey(format!(
                r"Software\Microsoft\Edge\NativeMessagingHosts\{NATIVE_HOST_ID}"
            ))
            .is_ok();
        let brave_host = hkcu
            .open_subkey(format!(
                r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\{NATIVE_HOST_ID}"
            ))
            .is_ok();
        let firefox_host = hkcu
            .open_subkey(format!(
                r"Software\Mozilla\NativeMessagingHosts\{NATIVE_HOST_ID}"
            ))
            .is_ok();
        let magnet_reg = hkcu.open_subkey(r"Software\Classes\magnet").is_ok();
        let torrent_reg = hkcu.open_subkey(r"Software\Classes\.torrent").is_ok();

        BrowserIntegrationStatus {
            chrome_detected: hkcu.open_subkey(r"Software\Google\Chrome").is_ok(),
            chrome_host_installed: chrome_host,
            edge_detected: hkcu.open_subkey(r"Software\Microsoft\Edge").is_ok(),
            edge_host_installed: edge_host,
            brave_detected: hkcu
                .open_subkey(r"Software\BraveSoftware\Brave-Browser")
                .is_ok(),
            brave_host_installed: brave_host,
            firefox_detected: hkcu.open_subkey(r"Software\Mozilla\Firefox").is_ok(),
            firefox_host_installed: firefox_host,
            magnet_protocol_registered: magnet_reg,
            torrent_association_registered: torrent_reg,
            extension_dir: ext_dir,
            native_host_running,
        }
    }
}

#[cfg(target_os = "linux")]
fn which_exists(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file())
        })
        .unwrap_or(false)
}

/// 一键为指定浏览器（"chrome" | "edge" | "brave" | "firefox"）注册 Native Messaging Host、释放并打开内置扩展目录
pub fn install_browser_integration(
    browser: &str,
    custom_extension_id: Option<&str>,
    resource_dir: Option<&Path>,
) -> Result<String, String> {
    let launcher = ensure_native_host_launcher()?;
    let ext_dir = extract_extension_to_user_dir(resource_dir)?;
    let is_firefox = browser.eq_ignore_ascii_case("firefox");
    let manifest_json = if is_firefox {
        build_firefox_manifest(&launcher)
    } else {
        build_chromium_manifest(&launcher, custom_extension_id)
    };

    #[cfg(target_os = "linux")]
    {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let dirs_to_write: Vec<PathBuf> = match browser.to_ascii_lowercase().as_str() {
            "chrome" => vec![
                home.join(".config/google-chrome/NativeMessagingHosts"),
                home.join(".config/chromium/NativeMessagingHosts"),
            ],
            "edge" => vec![home.join(".config/microsoft-edge/NativeMessagingHosts")],
            "brave" => vec![home.join(".config/BraveSoftware/Brave-Browser/NativeMessagingHosts")],
            "firefox" => vec![home.join(".mozilla/native-messaging-hosts")],
            other => return Err(format!("不支持的浏览器标识: {other}")),
        };
        for dir in dirs_to_write {
            std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
            let target = dir.join(format!("{NATIVE_HOST_ID}.json"));
            std::fs::write(&target, &manifest_json)
                .map_err(|e| format!("写入 Native Host 清单失败: {e}"))?;
        }
    }

    #[cfg(target_os = "macos")]
    {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let dir = match browser.to_ascii_lowercase().as_str() {
            "chrome" => home.join("Library/Application Support/Google/Chrome/NativeMessagingHosts"),
            "edge" => home.join("Library/Application Support/Microsoft Edge/NativeMessagingHosts"),
            "brave" => {
                home.join("Library/Application Support/BraveSoftware/Brave-Browser/NativeMessagingHosts")
            }
            "firefox" => home.join("Library/Application Support/Mozilla/NativeMessagingHosts"),
            other => return Err(format!("不支持的浏览器标识: {other}")),
        };
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
        let target = dir.join(format!("{NATIVE_HOST_ID}.json"));
        std::fs::write(&target, &manifest_json)
            .map_err(|e| format!("写入 Native Host 清单失败: {e}"))?;
    }

    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let host_dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("TurboLane")
            .join("native-host");
        std::fs::create_dir_all(&host_dir).map_err(|e| e.to_string())?;
        let manifest_path = host_dir.join(format!("{NATIVE_HOST_ID}.{browser}.json"));
        std::fs::write(&manifest_path, &manifest_json)
            .map_err(|e| format!("写入 Native Host 清单失败: {e}"))?;

        // Windows 下 Brave 同时支持自身注册表路径与 Chrome 回退路径，双写确保全版本 Brave 均可立即连通
        let subkeys: Vec<String> = match browser.to_ascii_lowercase().as_str() {
            "chrome" => vec![format!(
                r"Software\Google\Chrome\NativeMessagingHosts\{NATIVE_HOST_ID}"
            )],
            "edge" => vec![format!(
                r"Software\Microsoft\Edge\NativeMessagingHosts\{NATIVE_HOST_ID}"
            )],
            "brave" => vec![
                format!(r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\{NATIVE_HOST_ID}"),
                format!(r"Software\Google\Chrome\NativeMessagingHosts\{NATIVE_HOST_ID}"),
            ],
            "firefox" => vec![format!(
                r"Software\Mozilla\NativeMessagingHosts\{NATIVE_HOST_ID}"
            )],
            other => return Err(format!("不支持的浏览器标识: {other}")),
        };

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let manifest_str = manifest_path.to_string_lossy().to_string();
        for subkey in subkeys {
            let (key, _) = hkcu
                .create_subkey(&subkey)
                .map_err(|e| format!("写入 Windows 注册表失败: {e}"))?;
            key.set_value("", &manifest_str)
                .map_err(|e| format!("设置注册表默认值失败: {e}"))?;
        }
    }

    // 自动打开离线扩展目录，方便用户直接拖入或在浏览器「加载未打包的扩展程序」中选择
    let _ = open_folder_in_file_manager(&ext_dir);

    let ext_page_hint = match browser.to_ascii_lowercase().as_str() {
        "brave" => "brave://extensions",
        "edge" => "edge://extensions",
        "firefox" => "about:debugging#/runtime/this-firefox",
        _ => "chrome://extensions",
    };

    Ok(format!(
        "已为 {} 注册 Native Host 并打开扩展目录！请在 {} 中开启开发者模式并加载: {}",
        browser.to_uppercase(),
        ext_page_hint,
        ext_dir.display()
    ))
}

/// 注册系统级 `magnet:` 协议与 `.torrent` 文件关联（无需管理员权限）
pub fn register_system_protocols() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径: {e}"))?;

    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (magnet_key, _) = hkcu
            .create_subkey(r"Software\Classes\magnet")
            .map_err(|e| format!("注册 magnet 协议失败: {e}"))?;
        magnet_key
            .set_value("", &"URL:Magnet Protocol (TurboLane)")
            .map_err(|e| e.to_string())?;
        magnet_key
            .set_value("URL Protocol", &"")
            .map_err(|e| e.to_string())?;

        let (cmd_key, _) = hkcu
            .create_subkey(r"Software\Classes\magnet\shell\open\command")
            .map_err(|e| e.to_string())?;
        cmd_key
            .set_value("", &format!("\"{}\" \"%1\"", exe.display()))
            .map_err(|e| e.to_string())?;

        // 可选 .torrent 关联
        let (dot_torrent, _) = hkcu
            .create_subkey(r"Software\Classes\.torrent")
            .map_err(|e| e.to_string())?;
        dot_torrent
            .set_value("", &"TurboLane.Torrent")
            .map_err(|e| e.to_string())?;
        let (torrent_cmd, _) = hkcu
            .create_subkey(r"Software\Classes\TurboLane.Torrent\shell\open\command")
            .map_err(|e| e.to_string())?;
        torrent_cmd
            .set_value("", &format!("\"{}\" \"%1\"", exe.display()))
            .map_err(|e| e.to_string())?;

        Ok("已在当前用户注册表完成 magnet: 协议与 .torrent 关联".to_string())
    }

    #[cfg(target_os = "linux")]
    {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let apps_dir = home.join(".local/share/applications");
        std::fs::create_dir_all(&apps_dir).map_err(|e| e.to_string())?;
        let desktop_path = apps_dir.join("turbolane-magnet.desktop");
        let desktop_content = format!(
            "[Desktop Entry]\nType=Application\nName=TurboLane\nExec=\"{}\" %u\nTerminal=false\nNoDisplay=true\nMimeType=x-scheme-handler/magnet;application/x-bittorrent;\n",
            exe.display()
        );
        std::fs::write(&desktop_path, desktop_content).map_err(|e| e.to_string())?;

        let _ = std::process::Command::new("xdg-mime")
            .args([
                "default",
                "turbolane-magnet.desktop",
                "x-scheme-handler/magnet",
            ])
            .status();
        let _ = std::process::Command::new("xdg-mime")
            .args([
                "default",
                "turbolane-magnet.desktop",
                "application/x-bittorrent",
            ])
            .status();

        Ok(format!(
            "已写入 XDG 协议桌面项并注册 magnet: 与 .torrent 关联 ({})",
            desktop_path.display()
        ))
    }

    #[cfg(target_os = "macos")]
    {
        let _ = exe;
        Ok("macOS 应用包已通过 Info.plist 声明 magnet: 与 .torrent 关联".to_string())
    }
}
