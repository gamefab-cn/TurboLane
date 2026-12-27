use std::path::{Path, PathBuf};

/// 开机自启动注册表项 / 桌面项应用名与 Bundle 标识
pub const AUTOSTART_APP_NAME: &str = "TurboLane";
pub const AUTOSTART_BUNDLE_ID: &str = "cn.gamefab.turbolane";
pub const LINUX_DESKTOP_FILENAME: &str = "turbolane.desktop";

/// 获取用于开机自启动的可执行文件路径
/// Linux AppImage 运行时优先使用 `APPIMAGE` 环境变量（避免指向临时 `/tmp/.mount_*` 挂载点）
fn resolve_autostart_exe_path() -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    {
        if let Some(appimage) = std::env::var_os("APPIMAGE") {
            let p = PathBuf::from(appimage);
            if !p.as_os_str().is_empty() {
                return Ok(p);
            }
        }
    }

    std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))
}

#[allow(dead_code)]
fn format_windows_run_value(exe_path: &Path) -> String {
    let raw = exe_path.to_string_lossy().replace('"', "");
    format!("\"{raw}\"")
}

#[allow(dead_code)]
fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[allow(dead_code)]
fn build_macos_launch_agent_plist(exe_path: &Path) -> String {
    let escaped_exe = escape_xml(&exe_path.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{AUTOSTART_BUNDLE_ID}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{escaped_exe}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
    )
}

#[allow(dead_code)]
fn escape_desktop_exec_arg(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '"' | '`' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

#[allow(dead_code)]
fn build_linux_desktop_entry(exe_path: &Path) -> String {
    let escaped_exe = escape_desktop_exec_arg(&exe_path.to_string_lossy());
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName={AUTOSTART_APP_NAME}\nComment=TurboLane Desktop Downloader\nExec=\"{escaped_exe}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    )
}

#[allow(dead_code)]
fn is_linux_desktop_entry_enabled(content: &str) -> bool {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, val)) = line.split_once('=') {
            let k = key.trim();
            let v = val.trim();
            if k.eq_ignore_ascii_case("Hidden") && v.eq_ignore_ascii_case("true") {
                return false;
            }
            if k.eq_ignore_ascii_case("X-GNOME-Autostart-enabled")
                && v.eq_ignore_ascii_case("false")
            {
                return false;
            }
        }
    }
    true
}

#[cfg(target_os = "macos")]
fn macos_launch_agent_path() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "无法定位当前用户主目录".to_string())?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{AUTOSTART_BUNDLE_ID}.plist")))
}

#[cfg(target_os = "linux")]
fn linux_autostart_file_path() -> Result<PathBuf, String> {
    let config_dir = dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .ok_or_else(|| "无法定位 XDG 配置目录".to_string())?;
    Ok(config_dir.join("autostart").join(LINUX_DESKTOP_FILENAME))
}

#[allow(dead_code)]
fn set_file_autostart_at(path: &Path, content: Option<&str>) -> Result<(), String> {
    match content {
        Some(body) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建开机自启动目录失败: {e}"))?;
            }
            std::fs::write(path, body).map_err(|e| format!("写入开机自启动配置失败: {e}"))?;
            Ok(())
        }
        None => match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("移除开机自启动配置失败: {e}")),
        },
    }
}

/// 查询当前操作系统中 TurboLane 开机自启动是否已开启
pub fn is_autostart_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(run_key) = hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run") {
            if let Ok(val) = run_key.get_value::<String, _>(AUTOSTART_APP_NAME) {
                return !val.trim().is_empty();
            }
        }
        false
    }

    #[cfg(target_os = "macos")]
    {
        macos_launch_agent_path()
            .map(|p| p.is_file())
            .unwrap_or(false)
    }

    #[cfg(target_os = "linux")]
    {
        let Ok(path) = linux_autostart_file_path() else {
            return false;
        };
        if !path.is_file() {
            return false;
        }
        std::fs::read_to_string(&path)
            .map(|c| is_linux_desktop_entry_enabled(&c))
            .unwrap_or(false)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        false
    }
}

/// 在当前操作系统开启或关闭开机自启动（Windows HKCU Run / macOS LaunchAgents / Linux XDG autostart）
pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
        if enabled {
            let exe = resolve_autostart_exe_path()?;
            let (run_key, _) = hkcu
                .create_subkey(RUN_SUBKEY)
                .map_err(|e| format!("打开 Windows 开机启动注册表项失败: {e}"))?;
            run_key
                .set_value(AUTOSTART_APP_NAME, &format_windows_run_value(&exe))
                .map_err(|e| format!("写入 Windows 开机启动注册表失败: {e}"))?;
        } else {
            match hkcu.open_subkey_with_flags(RUN_SUBKEY, KEY_SET_VALUE) {
                Ok(run_key) => match run_key.delete_value(AUTOSTART_APP_NAME) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("移除 Windows 开机启动注册表失败: {e}")),
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("打开 Windows 开机启动注册表项失败: {e}")),
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let plist_path = macos_launch_agent_path()?;
        if enabled {
            let exe = resolve_autostart_exe_path()?;
            let plist = build_macos_launch_agent_plist(&exe);
            set_file_autostart_at(&plist_path, Some(&plist))
        } else {
            set_file_autostart_at(&plist_path, None)
        }
    }

    #[cfg(target_os = "linux")]
    {
        let desktop_path = linux_autostart_file_path()?;
        if enabled {
            let exe = resolve_autostart_exe_path()?;
            let entry = build_linux_desktop_entry(&exe);
            set_file_autostart_at(&desktop_path, Some(&entry))
        } else {
            set_file_autostart_at(&desktop_path, None)
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = enabled;
        Err("当前操作系统暂不支持开机自启动配置".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_windows_run_value_quotes_path_with_spaces() {
        let p = Path::new(r"C:\Program Files\TurboLane\TurboLane.exe");
        assert_eq!(
            format_windows_run_value(p),
            r#""C:\Program Files\TurboLane\TurboLane.exe""#
        );
    }

    #[test]
    fn test_build_macos_launch_agent_plist_escapes_xml() {
        let p = Path::new("/Applications/Turbo & Lane.app/Contents/MacOS/turbolane");
        let plist = build_macos_launch_agent_plist(p);
        assert!(plist.contains("<string>cn.gamefab.turbolane</string>"));
        assert!(plist.contains("<string>/Applications/Turbo &amp; Lane.app/Contents/MacOS/turbolane</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>"));
        assert!(plist.contains("<true/>"));
    }

    #[test]
    fn test_build_linux_desktop_entry_and_enabled_detection() {
        let p = Path::new("/opt/TurboLane/TurboLane$1.AppImage");
        let entry = build_linux_desktop_entry(p);
        assert!(entry.contains("Name=TurboLane"));
        assert!(entry.contains(r#"Exec="/opt/TurboLane/TurboLane\$1.AppImage""#));
        assert!(is_linux_desktop_entry_enabled(&entry));

        assert!(!is_linux_desktop_entry_enabled(
            "[Desktop Entry]\nHidden=true\n"
        ));
        assert!(!is_linux_desktop_entry_enabled(
            "[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n"
        ));
    }

    #[test]
    fn test_file_autostart_enable_disable_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let desktop_path = dir.path().join("autostart").join(LINUX_DESKTOP_FILENAME);
        let content = build_linux_desktop_entry(Path::new("/usr/bin/turbolane"));

        set_file_autostart_at(&desktop_path, Some(&content)).unwrap();
        assert!(desktop_path.is_file());
        let saved = std::fs::read_to_string(&desktop_path).unwrap();
        assert!(is_linux_desktop_entry_enabled(&saved));

        set_file_autostart_at(&desktop_path, None).unwrap();
        assert!(!desktop_path.exists());

        // 重复关闭应幂等成功
        set_file_autostart_at(&desktop_path, None).unwrap();
    }
}
