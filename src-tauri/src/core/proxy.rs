use crate::core::{AppSettings, ProxyTestResult};
use std::time::{Duration, Instant};

/// 解析后的实际生效代理（包含真实带认证 URL 与脱敏展示 URL）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveProxy {
    pub url: String,
    pub display_url: String,
    pub source: &'static str,
}

/// 代理传递给 yt-dlp 的模式
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YtdlpProxyArg {
    /// 强制直连（传递 `--proxy ""` 以绕过环境变量与系统代理）
    Direct,
    /// 指定代理 URL（传递 `--proxy <url>`）
    Url(String),
    /// 未检测到系统代理，不额外传参（由 yt-dlp 默认直连）
    None,
}

/// 脱敏代理 URL 中的用户名与密码，防止敏感凭据泄露到日志或 UI
pub fn mask_proxy_url(raw: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(raw.trim()) else {
        return raw.trim().to_string();
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        let _ = parsed.set_username("***");
        let _ = parsed.set_password(Some("***"));
    }
    parsed.to_string().trim_end_matches('/').to_string()
}

/// 规范化代理地址并注入可选账号密码：
/// - 省略协议前缀（如 `127.0.0.1:7890`）时自动补全 `http://`
/// - 支持 `http://`、`https://`、`socks5://`、`socks5h://`、`socks4://`
pub fn normalize_proxy_url(
    raw_url: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<String, String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err("代理地址不能为空".to_string());
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };

    let mut parsed = url::Url::parse(&with_scheme)
        .map_err(|e| format!("代理地址格式非法（示例: http://127.0.0.1:7890 或 socks5h://127.0.0.1:7891）: {e}"))?;

    let scheme = parsed.scheme().to_ascii_lowercase();
    if !matches!(
        scheme.as_str(),
        "http" | "https" | "socks5" | "socks5h" | "socks4"
    ) {
        return Err(format!(
            "不支持的代理协议 `{scheme}`，仅支持 http / https / socks5 / socks5h"
        ));
    }

    if parsed.host_str().is_none() {
        return Err("代理地址缺少主机名或 IP".to_string());
    }

    // 仅当 URL 本身未内嵌用户名时注入表单账号密码
    if parsed.username().is_empty() {
        if let Some(user) = username.map(str::trim).filter(|s| !s.is_empty()) {
            parsed
                .set_username(user)
                .map_err(|_| "代理用户名包含非法字符".to_string())?;
            if let Some(pass) = password.filter(|s| !s.is_empty()) {
                parsed
                    .set_password(Some(pass))
                    .map_err(|_| "代理密码包含非法字符".to_string())?;
            }
        }
    }

    Ok(parsed.to_string().trim_end_matches('/').to_string())
}

/// 解析 Windows 注册表 `ProxyServer` 字段（支持 `127.0.0.1:7890` 与 `http=...;https=...;socks=...`）
pub fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if !trimmed.contains('=') {
        return normalize_proxy_url(trimmed, None, None).ok();
    }

    let mut https_proxy = None;
    let mut http_proxy = None;
    let mut socks_proxy = None;

    for part in trimmed.split(';') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "https" => {
                let candidate = if val.contains("://") {
                    val.to_string()
                } else {
                    format!("http://{val}")
                };
                https_proxy = normalize_proxy_url(&candidate, None, None).ok();
            }
            "http" => {
                let candidate = if val.contains("://") {
                    val.to_string()
                } else {
                    format!("http://{val}")
                };
                http_proxy = normalize_proxy_url(&candidate, None, None).ok();
            }
            "socks" | "socks5" => {
                let candidate = if val.contains("://") {
                    val.to_string()
                } else {
                    format!("socks5h://{val}")
                };
                socks_proxy = normalize_proxy_url(&candidate, None, None).ok();
            }
            _ => {}
        }
    }

    https_proxy.or(http_proxy).or(socks_proxy)
}

/// 解析 macOS `scutil --proxy` 输出
pub fn parse_macos_scutil_proxy(output: &str) -> Option<String> {
    let mut map = std::collections::HashMap::new();
    for line in output.lines() {
        if let Some((k, v)) = line.split_once(':') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }

    if map.get("HTTPSEnable").map(String::as_str) == Some("1") {
        if let (Some(host), Some(port)) = (map.get("HTTPSProxy"), map.get("HTTPSPort")) {
            if !host.is_empty() && !port.is_empty() && port != "0" {
                return normalize_proxy_url(&format!("http://{host}:{port}"), None, None).ok();
            }
        }
    }
    if map.get("HTTPEnable").map(String::as_str) == Some("1") {
        if let (Some(host), Some(port)) = (map.get("HTTPProxy"), map.get("HTTPPort")) {
            if !host.is_empty() && !port.is_empty() && port != "0" {
                return normalize_proxy_url(&format!("http://{host}:{port}"), None, None).ok();
            }
        }
    }
    if map.get("SOCKSEnable").map(String::as_str) == Some("1") {
        if let (Some(host), Some(port)) = (map.get("SOCKSProxy"), map.get("SOCKSPort")) {
            if !host.is_empty() && !port.is_empty() && port != "0" {
                return normalize_proxy_url(&format!("socks5h://{host}:{port}"), None, None).ok();
            }
        }
    }
    None
}

fn detect_env_proxy() -> Option<String> {
    for key in [
        "ALL_PROXY",
        "all_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ] {
        if let Ok(val) = std::env::var(key) {
            if !val.trim().is_empty() {
                if let Ok(norm) = normalize_proxy_url(&val, None, None) {
                    return Some(norm);
                }
            }
        }
    }
    None
}

/// 跨平台自动探测操作系统当前启用的系统代理（Windows 注册表 / macOS scutil / Linux 环境变量与 GNOME）
pub fn detect_system_proxy() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(inet) =
            hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        {
            let enabled: u32 = inet.get_value("ProxyEnable").unwrap_or(0);
            if enabled != 0 {
                if let Ok(server) = inet.get_value::<String, _>("ProxyServer") {
                    if let Some(url) = parse_windows_proxy_server(&server) {
                        return Some(url);
                    }
                }
            }
        }
        return detect_env_proxy();
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("scutil")
            .arg("--proxy")
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(url) = parse_macos_scutil_proxy(&text) {
                    return Some(url);
                }
            }
        }
        return detect_env_proxy();
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(env_p) = detect_env_proxy() {
            return Some(env_p);
        }
        // 回退尝试读取 GNOME 桌面手动代理配置
        if let Ok(mode_out) = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.system.proxy", "mode"])
            .output()
        {
            let mode = String::from_utf8_lossy(&mode_out.stdout);
            if mode.contains("manual") {
                for (schema, scheme) in [
                    ("org.gnome.system.proxy.https", "http"),
                    ("org.gnome.system.proxy.http", "http"),
                    ("org.gnome.system.proxy.socks", "socks5h"),
                ] {
                    let host = std::process::Command::new("gsettings")
                        .args(["get", schema, "host"])
                        .output()
                        .ok()
                        .map(|o| {
                            String::from_utf8_lossy(&o.stdout)
                                .trim()
                                .trim_matches('\'')
                                .to_string()
                        })
                        .unwrap_or_default();
                    let port = std::process::Command::new("gsettings")
                        .args(["get", schema, "port"])
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .unwrap_or_default();
                    if !host.is_empty() && !port.is_empty() && port != "0" {
                        if let Ok(url) =
                            normalize_proxy_url(&format!("{scheme}://{host}:{port}"), None, None)
                        {
                            return Some(url);
                        }
                    }
                }
            }
        }
        None
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        detect_env_proxy()
    }
}

/// 根据全局应用设置计算最终生效代理
pub fn resolve_effective_proxy(settings: &AppSettings) -> Result<Option<EffectiveProxy>, String> {
    match settings.proxy_mode.trim().to_ascii_lowercase().as_str() {
        "direct" | "off" | "none" => Ok(None),
        "custom" => {
            let url = normalize_proxy_url(
                &settings.proxy_url,
                Some(&settings.proxy_username),
                Some(&settings.proxy_password),
            )?;
            let display_url = mask_proxy_url(&url);
            Ok(Some(EffectiveProxy {
                url,
                display_url,
                source: "custom",
            }))
        }
        _ => {
            // 默认 "system"：自动跟随系统代理（未开启系统代理时直连）
            if let Some(url) = detect_system_proxy() {
                let display_url = mask_proxy_url(&url);
                Ok(Some(EffectiveProxy {
                    url,
                    display_url,
                    source: "system",
                }))
            } else {
                Ok(None)
            }
        }
    }
}

/// 构造传递给 `yt-dlp` 的全局代理参数（不考虑单模块覆写）
pub fn resolve_ytdlp_proxy_arg(settings: &AppSettings) -> Result<YtdlpProxyArg, String> {
    if matches!(
        settings.proxy_mode.trim().to_ascii_lowercase().as_str(),
        "direct" | "off" | "none"
    ) {
        return Ok(YtdlpProxyArg::Direct);
    }
    match resolve_effective_proxy(settings)? {
        Some(p) => Ok(YtdlpProxyArg::Url(p.url)),
        None => Ok(YtdlpProxyArg::None),
    }
}

/// 解析在线音视频/工具链安装/更新检查的实际生效代理：
/// 若用户单独填写了 `media_proxy_url` 则优先使用该专用代理，否则回退至全局网络代理配置
pub fn resolve_media_effective_proxy(
    settings: &AppSettings,
) -> Result<Option<EffectiveProxy>, String> {
    let media_override = settings.media_proxy_url.trim();
    if !media_override.is_empty() {
        let url = normalize_proxy_url(media_override, None, None)?;
        let display_url = mask_proxy_url(&url);
        return Ok(Some(EffectiveProxy {
            url,
            display_url,
            source: "media_override",
        }));
    }
    resolve_effective_proxy(settings)
}

/// 构造在线音视频引擎传递给 `yt-dlp` 的代理参数（优先 `media_proxy_url`，否则跟随全局代理）
pub fn resolve_media_proxy_arg(settings: &AppSettings) -> Result<YtdlpProxyArg, String> {
    let media_override = settings.media_proxy_url.trim();
    if !media_override.is_empty() {
        let url = normalize_proxy_url(media_override, None, None)?;
        return Ok(YtdlpProxyArg::Url(url));
    }
    resolve_ytdlp_proxy_arg(settings)
}

/// 构造传递给 BT/磁力（`librqbit`）的 SOCKS5 代理 URL（仅当开启 `proxy_apply_to_bt` 且为 SOCKS5 代理时生效）
pub fn resolve_bt_socks_proxy(settings: &AppSettings) -> Option<String> {
    if !settings.proxy_apply_to_bt {
        return None;
    }
    let effective = resolve_effective_proxy(settings).ok()??;
    let lower = effective.url.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("socks5h://") {
        // librqbit SocksProxyConfig 接受 socks5:// 前缀
        let orig_rest = &effective.url["socks5h://".len()..];
        let _ = rest;
        Some(format!("socks5://{orig_rest}"))
    } else if lower.starts_with("socks5://") {
        Some(effective.url)
    } else {
        None
    }
}

/// 按指定生效代理构造支持 HTTP / HTTPS / SOCKS5 代理的 `reqwest::Client`（自动绕过回环地址）
pub fn build_reqwest_client_for_proxy(
    effective: Option<&EffectiveProxy>,
    user_agent: &str,
    connect_timeout: Duration,
    total_timeout: Option<Duration>,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .user_agent(user_agent)
        .connect_timeout(connect_timeout)
        .pool_max_idle_per_host(32);

    if let Some(t) = total_timeout {
        builder = builder.timeout(t);
    }

    match effective {
        Some(p) => {
            let proxy = reqwest::Proxy::all(&p.url)
                .map_err(|e| format!("初始化代理配置失败 ({}): {e}", p.display_url))?
                .no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,::1"));
            builder = builder.proxy(proxy);
        }
        None => {
            builder = builder.no_proxy();
        }
    }

    builder
        .build()
        .map_err(|e| format!("构建 HTTP 客户端失败: {e}"))
}

/// 按当前设置构造支持 HTTP / HTTPS / SOCKS5 代理的 `reqwest::Client`
pub fn build_reqwest_client(
    settings: &AppSettings,
    user_agent: &str,
    connect_timeout: Duration,
    total_timeout: Option<Duration>,
) -> Result<reqwest::Client, String> {
    let effective = resolve_effective_proxy(settings)?;
    build_reqwest_client_for_proxy(effective.as_ref(), user_agent, connect_timeout, total_timeout)
}

/// 测试当前代理配置的连通性与延迟
pub async fn test_proxy_connection(settings: &AppSettings) -> ProxyTestResult {
    let effective = match resolve_effective_proxy(settings) {
        Ok(e) => e,
        Err(err) => {
            return ProxyTestResult {
                ok: false,
                effective_proxy: None,
                latency_ms: None,
                message: err,
            };
        }
    };

    let client = match build_reqwest_client(
        settings,
        &format!("TurboLane/{}", env!("CARGO_PKG_VERSION")),
        Duration::from_secs(8),
        Some(Duration::from_secs(12)),
    ) {
        Ok(c) => c,
        Err(err) => {
            return ProxyTestResult {
                ok: false,
                effective_proxy: effective.map(|p| p.display_url),
                latency_ms: None,
                message: err,
            };
        }
    };

    let test_urls = [
        "https://www.gstatic.com/generate_204",
        "https://www.apple.com/library/test/success.html",
        "https://api.github.com",
    ];

    let started = Instant::now();
    let mut last_err = String::new();

    for url in test_urls {
        match client.head(url).send().await {
            Ok(resp) if resp.status().is_success() || resp.status().as_u16() == 204 => {
                let latency_ms = started.elapsed().as_millis() as u64;
                let desc = match &effective {
                    Some(p) => format!("代理连接成功 ({})", p.display_url),
                    None => "直连网络正常（当前未启用代理）".to_string(),
                };
                return ProxyTestResult {
                    ok: true,
                    effective_proxy: effective.map(|p| p.display_url),
                    latency_ms: Some(latency_ms),
                    message: desc,
                };
            }
            Ok(resp) => {
                last_err = format!("测试站点返回 HTTP {}", resp.status());
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
    }

    ProxyTestResult {
        ok: false,
        effective_proxy: effective.map(|p| p.display_url),
        latency_ms: None,
        message: format!("代理连接测试失败: {last_err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_and_mask_proxy_url() {
        assert_eq!(
            normalize_proxy_url("127.0.0.1:7890", None, None).unwrap(),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            normalize_proxy_url("socks5h://127.0.0.1:7891", Some("alice"), Some("secret")).unwrap(),
            "socks5h://alice:secret@127.0.0.1:7891"
        );
        assert_eq!(
            mask_proxy_url("socks5h://alice:secret@127.0.0.1:7891"),
            "socks5h://***:***@127.0.0.1:7891"
        );
        assert!(normalize_proxy_url("ftp://127.0.0.1:21", None, None).is_err());
    }

    #[test]
    fn test_parse_windows_and_macos_system_proxy() {
        assert_eq!(
            parse_windows_proxy_server("127.0.0.1:7890").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7891")
                .as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            parse_windows_proxy_server("socks=127.0.0.1:1080").as_deref(),
            Some("socks5h://127.0.0.1:1080")
        );

        let scutil_out = "
<dictionary> {
  HTTPEnable : 1
  HTTPPort : 7890
  HTTPProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 7891
  SOCKSProxy : 127.0.0.1
}
";
        assert_eq!(
            parse_macos_scutil_proxy(scutil_out).as_deref(),
            Some("http://127.0.0.1:7890")
        );
    }

    #[test]
    fn test_resolve_bt_and_ytdlp_proxy() {
        let mut s = AppSettings::default();
        s.proxy_mode = "direct".into();
        assert_eq!(resolve_ytdlp_proxy_arg(&s).unwrap(), YtdlpProxyArg::Direct);
        assert_eq!(resolve_bt_socks_proxy(&s), None);

        s.proxy_mode = "custom".into();
        s.proxy_url = "socks5h://127.0.0.1:7891".into();
        s.proxy_apply_to_bt = true;
        assert_eq!(
            resolve_ytdlp_proxy_arg(&s).unwrap(),
            YtdlpProxyArg::Url("socks5h://127.0.0.1:7891".into())
        );
        assert_eq!(
            resolve_bt_socks_proxy(&s).as_deref(),
            Some("socks5://127.0.0.1:7891")
        );

        // HTTP 代理不会误传给仅支持 SOCKS5 的 BT 会话
        s.proxy_url = "http://127.0.0.1:7890".into();
        assert_eq!(resolve_bt_socks_proxy(&s), None);

        // 在线音视频独立代理覆写优先于全局代理
        s.proxy_mode = "direct".into();
        s.media_proxy_url = "127.0.0.1:7890".into();
        assert_eq!(
            resolve_media_proxy_arg(&s).unwrap(),
            YtdlpProxyArg::Url("http://127.0.0.1:7890".into())
        );
        assert_eq!(
            resolve_media_effective_proxy(&s).unwrap().unwrap().source,
            "media_override"
        );

        // 留空 media_proxy_url 时回退到全局代理（包括 direct）
        s.media_proxy_url.clear();
        assert_eq!(resolve_media_proxy_arg(&s).unwrap(), YtdlpProxyArg::Direct);
        s.proxy_mode = "custom".into();
        s.proxy_url = "socks5h://127.0.0.1:7891".into();
        assert_eq!(
            resolve_media_proxy_arg(&s).unwrap(),
            YtdlpProxyArg::Url("socks5h://127.0.0.1:7891".into())
        );
    }
}
