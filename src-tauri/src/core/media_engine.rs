use crate::core::{
    sanitize_filename, ChunkCellState, DownloadTask, MediaFormatItem, MediaProbeResult,
    MediaToolchainStatus, TaskStatus,
};
use crate::db::Database;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 临时 Netscape Cookie 文件 RAII 守护（退出/取消时自动删除，避免明文 Cookie 残留磁盘）
struct TempCookieFile {
    path: PathBuf,
}

impl TempCookieFile {
    fn create(content: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "turbolane-cookies-{}.txt",
            uuid::Uuid::new_v4()
        ));
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| format!("创建临时 Cookie 文件失败: {e}"))?;
            f.write_all(content.as_bytes())
                .map_err(|e| format!("写入临时 Cookie 文件失败: {e}"))?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&path, content.as_bytes())
                .map_err(|e| format!("写入临时 Cookie 文件失败: {e}"))?;
        }
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempCookieFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// 识别主流在线视频平台与流媒体类型
pub fn detect_media_site(raw_url: &str) -> String {
    let lower = raw_url.trim().to_ascii_lowercase();
    let path_part = lower.split('?').next().unwrap_or(&lower);
    if path_part.ends_with(".m3u8") {
        return "hls".to_string();
    }
    if path_part.ends_with(".mpd") {
        return "dash".to_string();
    }

    let host = url::Url::parse(raw_url.trim())
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_default();

    if host == "youtu.be"
        || host.ends_with(".youtube.com")
        || host == "youtube.com"
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com")
    {
        return "youtube".to_string();
    }
    if host == "x.com"
        || host.ends_with(".x.com")
        || host == "twitter.com"
        || host.ends_with(".twitter.com")
    {
        return "x".to_string();
    }
    if host == "bilibili.com"
        || host.ends_with(".bilibili.com")
        || host == "b23.tv"
        || host.ends_with(".b23.tv")
    {
        return "bilibili".to_string();
    }
    if host == "douyin.com"
        || host.ends_with(".douyin.com")
        || host == "iesdouyin.com"
        || host.ends_with(".iesdouyin.com")
    {
        return "douyin".to_string();
    }
    if host == "tiktok.com" || host.ends_with(".tiktok.com") {
        return "tiktok".to_string();
    }
    if host == "xiaohongshu.com"
        || host.ends_with(".xiaohongshu.com")
        || host == "xhslink.com"
    {
        return "xiaohongshu".to_string();
    }
    if host == "kuaishou.com" || host.ends_with(".kuaishou.com") {
        return "kuaishou".to_string();
    }
    if host == "vimeo.com" || host.ends_with(".vimeo.com") {
        return "vimeo".to_string();
    }
    if host == "twitch.tv" || host.ends_with(".twitch.tv") {
        return "twitch".to_string();
    }
    if host == "weibo.com" || host.ends_with(".weibo.com") {
        return "weibo".to_string();
    }
    if host == "acfun.cn" || host.ends_with(".acfun.cn") {
        return "acfun".to_string();
    }
    if host == "soundcloud.com" || host.ends_with(".soundcloud.com") {
        return "soundcloud".to_string();
    }

    "generic".to_string()
}

/// 针对常见平台返回默认 Referer（如 B站/抖音防盗链要求）
pub fn default_site_referer(site: &str) -> Option<&'static str> {
    match site {
        "bilibili" => Some("https://www.bilibili.com/"),
        "douyin" => Some("https://www.douyin.com/"),
        "x" => Some("https://x.com/"),
        "xiaohongshu" => Some("https://www.xiaohongshu.com/"),
        _ => None,
    }
}

/// 判断是否属于国内直连站点（避免全局海外代理触发 B站 HTTP 412 等风控）
pub fn is_cn_direct_site(site: &str) -> bool {
    matches!(
        site,
        "bilibili" | "douyin" | "xiaohongshu" | "kuaishou" | "weibo" | "acfun"
    )
}

/// 构造安全的 yt-dlp `-o` 输出模板（转义 `%`、裁剪超长标题、清理 Windows 末尾点/空格）
pub fn build_output_template(task_name: &str) -> String {
    let trimmed = task_name.trim();
    if trimmed.is_empty() || trimmed == "在线音视频任务" || trimmed.starts_with("http") {
        return "%(title).100B [%(id)s].%(ext)s".to_string();
    }
    let base = sanitize_filename(trimmed);
    let stripped = strip_known_media_ext(&base).trim_end_matches(['.', ' ']);
    if stripped.is_empty() {
        return "%(title).100B [%(id)s].%(ext)s".to_string();
    }
    let truncated: String = stripped.chars().take(100).collect();
    let safe_base = truncated.trim_end_matches(['.', ' ']).replace('%', "%%");
    if safe_base.is_empty() {
        "%(title).100B [%(id)s].%(ext)s".to_string()
    } else {
        format!("{safe_base}.%(ext)s")
    }
}

/// 将 yt-dlp 原始报错转换为带排查建议的中文诊断信息
pub fn diagnose_ytdlp_error(
    site: &str,
    raw_err: &str,
    has_ffmpeg: bool,
    has_js_runtime: bool,
) -> String {
    let lower = raw_err.to_ascii_lowercase();
    let mut hints: Vec<&str> = Vec::new();

    if lower.contains("sign in to confirm") || lower.contains("not a bot") {
        hints.push("触发人机验证：请通过浏览器扩展推送（自动带登录 Cookie），或在设置中配置「自动读取浏览器 Cookie」/切换代理节点");
    }
    if lower.contains("javascript runtime")
        || lower.contains("n challenge")
        || lower.contains("nsig")
        || lower.contains("sabr")
        || (site == "youtube" && !has_js_runtime && (lower.contains("403") || lower.contains("format")))
    {
        if !has_js_runtime {
            hints.push("缺少外部 JS 运行时：请在右侧「音视频引擎」卡片点击「一键安装 Deno」");
        } else {
            hints.push("YouTube 签名策略已更新：建议点击「更新内置 yt-dlp」并重试");
        }
    }
    if lower.contains("412") || (site == "bilibili" && lower.contains("precondition failed")) {
        hints.push("B站风控拦截 (HTTP 412)：请确保开启「国内站点自动直连」并使用浏览器扩展推送或登录态 Cookie");
    }
    if (lower.contains("requested format is not available") || lower.contains("ffmpeg"))
        && !has_ffmpeg
    {
        hints.push("缺少 FFmpeg 混流器：请在右侧「音视频引擎」卡片点击「一键安装 FFmpeg」以支持 1080P/4K DASH 音视频合并");
    }
    if lower.contains("timed out")
        || lower.contains("unable to download webpage")
        || lower.contains("connection refused")
        || lower.contains("proxyerror")
    {
        hints.push("网络连接失败：请检查系统代理或在「设置 → 在线视频代理」填写正确的本地代理地址");
    }

    if hints.is_empty() {
        raw_err.to_string()
    } else {
        format!("{raw_err} | 建议：{}", hints.join("；"))
    }
}

/// 将原始 Cookie 请求头转换为 Netscape Cookie 文件格式（当未提供完整 Netscape 文本时回退使用）
pub fn raw_cookie_header_to_netscape(url: &str, cookie_header: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?;
    let secure = if parsed.scheme() == "https" {
        "TRUE"
    } else {
        "FALSE"
    };
    let mut lines = vec!["# Netscape HTTP Cookie File".to_string()];
    let mut count = 0usize;
    for pair in cookie_header.split(';') {
        let trimmed = pair.trim();
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        let n = name.trim();
        let v = value.trim();
        if n.is_empty() || n.contains('\t') || n.contains('\n') || v.contains('\n') {
            continue;
        }
        // domain, include_subdomains, path, secure, expires, name, value
        lines.push(format!("{host}\tFALSE\t/\t{secure}\t0\t{n}\t{v}"));
        count += 1;
    }
    if count == 0 {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// 校验用户/前端传入的格式选择器，防止参数注入
pub fn validate_format_selector(selector: &str) -> Result<String, String> {
    let s = selector.trim();
    if s.is_empty() {
        return Ok("best".to_string());
    }
    if s.len() > 128 || s.starts_with('-') {
        return Err("非法的音视频格式选择器".to_string());
    }
    let valid = s.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                '+' | '/' | '[' | ']' | '<' | '>' | '=' | '_' | '-' | '.' | ',' | '*' | ':'
            )
    });
    if !valid {
        return Err("音视频格式选择器包含非法字符".to_string());
    }
    Ok(s.to_string())
}

/// 校验并构造 yt-dlp 格式参数（根据是否具备 FFmpeg 自动优雅降级）
pub fn build_ytdlp_format_args(
    format_selector: Option<&str>,
    audio_only: bool,
    has_ffmpeg: bool,
) -> Result<Vec<String>, String> {
    let sel = format_selector.unwrap_or("best").trim();
    let lower = sel.to_ascii_lowercase();

    if audio_only || lower == "audio" || lower == "audio_m4a" || lower == "audio_mp3" {
        let target_audio_ext = if lower == "audio_mp3" { "mp3" } else { "m4a" };
        if has_ffmpeg {
            return Ok(vec![
                "-f".to_string(),
                "bestaudio/best".to_string(),
                "-x".to_string(),
                "--audio-format".to_string(),
                target_audio_ext.to_string(),
                "--audio-quality".to_string(),
                "0".to_string(),
            ]);
        } else {
            return Ok(vec![
                "-f".to_string(),
                "bestaudio[ext=m4a]/bestaudio[ext=webm]/bestaudio/best".to_string(),
            ]);
        }
    }

    // 内置快捷分辨率档位
    let preset_height: Option<u32> = match lower.as_str() {
        "best" | "" => None,
        "2160" | "2160p" | "4k" => Some(2160),
        "1440" | "1440p" | "2k" => Some(1440),
        "1080" | "1080p" => Some(1080),
        "720" | "720p" => Some(720),
        "480" | "480p" => Some(480),
        "360" | "360p" => Some(360),
        _ => {
            // 用户显式指定了 format_id 或自定义 yt-dlp 格式表达式
            let validated = validate_format_selector(sel)?;
            let mut args = vec!["-f".to_string(), validated];
            if has_ffmpeg {
                args.push("--merge-output-format".to_string());
                args.push("mp4".to_string());
            }
            return Ok(args);
        }
    };

    if has_ffmpeg {
        let expr = match preset_height {
            Some(h) => format!(
                "bestvideo[height<={h}][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<={h}]+bestaudio/best[height<={h}]/best"
            ),
            None => "bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio/best".to_string(),
        };
        Ok(vec![
            "-f".to_string(),
            expr,
            "--merge-output-format".to_string(),
            "mp4".to_string(),
        ])
    } else {
        // 无 FFmpeg 时优先下载单文件音视频合流，避免需要混流报错
        let expr = match preset_height {
            Some(h) => format!("best[height<={h}][ext=mp4]/best[height<={h}]/best"),
            None => "best[ext=mp4]/best".to_string(),
        };
        Ok(vec!["-f".to_string(), expr])
    }
}

/// 将格式预设标识转化为可读标签
pub fn format_label_for_selector(selector: Option<&str>, audio_only: bool) -> String {
    let s = selector.unwrap_or("best").trim();
    let lower = s.to_ascii_lowercase();
    if audio_only || lower == "audio" || lower == "audio_m4a" {
        return "仅音频 M4A".to_string();
    }
    if lower == "audio_mp3" {
        return "仅音频 MP3".to_string();
    }
    match lower.as_str() {
        "" | "best" => "最高画质".to_string(),
        "2160" | "2160p" | "4k" => "4K 2160P".to_string(),
        "1440" | "1440p" | "2k" => "2K 1440P".to_string(),
        "1080" | "1080p" => "1080P HD".to_string(),
        "720" | "720p" => "720P".to_string(),
        "480" | "480p" => "480P".to_string(),
        "360" | "360p" => "360P".to_string(),
        _ => format!("格式 {s}"),
    }
}

/// 进度解析结果
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub percent: Option<f64>,
}

fn parse_opt_u64(s: &str) -> Option<u64> {
    let t = s.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("na") || t.eq_ignore_ascii_case("none") {
        return None;
    }
    t.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.round() as u64)
}

fn parse_opt_percent(s: &str) -> Option<f64> {
    let t = s.trim().trim_end_matches('%').trim();
    if t.is_empty() || t.eq_ignore_ascii_case("na") {
        return None;
    }
    t.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.clamp(0.0, 100.0))
}

fn strip_ansi_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for nc in chars.by_ref() {
                    if nc.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// 解析自定义 `--progress-template` 输出行：
/// `TL_PROG|<downloaded>|<total>|<total_est>|<speed>|<eta>|<pct>`
pub fn parse_progress_line(line: &str) -> Option<ParsedProgress> {
    let clean = strip_ansi_escapes(line);
    // 兼容部分环境下行内残留的 `\r` 回车刷新
    let segment = clean
        .rsplit('\r')
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("");
    let idx = segment.find("TL_PROG|")?;
    let rest = &segment[idx + "TL_PROG|".len()..];
    let parts: Vec<&str> = rest.split('|').collect();
    if parts.len() < 6 {
        return None;
    }
    let downloaded_bytes = parse_opt_u64(parts[0]).unwrap_or(0);
    let total_exact = parse_opt_u64(parts[1]).unwrap_or(0);
    let total_est = parse_opt_u64(parts[2]).unwrap_or(0);
    let speed_bps = parse_opt_u64(parts[3]).unwrap_or(0);
    let eta_seconds = parse_opt_u64(parts[4]);
    let percent = parse_opt_percent(parts[5]);

    let mut total_bytes = if total_exact > 0 {
        total_exact
    } else {
        total_est
    };
    // 若 HLS/DASH 仅返回百分比与已下载字节，按比例反推总大小，确保前端进度条实时推进而非停在 0%
    if total_bytes == 0 {
        if let Some(pct) = percent {
            if pct > 0.1 && downloaded_bytes > 0 {
                total_bytes = ((downloaded_bytes as f64) / (pct / 100.0)).round() as u64;
            }
        }
    }

    Some(ParsedProgress {
        downloaded_bytes,
        total_bytes,
        speed_bps,
        eta_seconds,
        percent,
    })
}

/// 解析 `yt-dlp --dump-single-json` 输出为结构化媒体探测结果（过滤 storyboard 与 DRM 流）
pub fn parse_ytdlp_probe_json(
    original_url: &str,
    raw_json: &str,
) -> Result<MediaProbeResult, String> {
    let v: serde_json::Value =
        serde_json::from_str(raw_json).map_err(|e| format!("解析 yt-dlp 元数据 JSON 失败: {e}"))?;

    // 如果是播放列表且包含 entries，取第一条视频信息
    let entry = if v.get("entries").and_then(|e| e.as_array()).is_some()
        && v.get("formats").is_none()
    {
        v.get("entries")
            .and_then(|e| e.as_array())
            .and_then(|arr| arr.first())
            .unwrap_or(&v)
    } else {
        &v
    };

    let webpage_url = entry
        .get("webpage_url")
        .and_then(|x| x.as_str())
        .unwrap_or(original_url)
        .to_string();
    let title = entry
        .get("title")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("未命名在线视频")
        .to_string();
    let uploader = entry
        .get("uploader")
        .or_else(|| entry.get("channel"))
        .or_else(|| entry.get("creator"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let duration_seconds = entry
        .get("duration")
        .and_then(|x| x.as_f64())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| d.round() as u64);
    let thumbnail = entry
        .get("thumbnail")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let extractor = entry
        .get("extractor_key")
        .or_else(|| entry.get("extractor"))
        .and_then(|x| x.as_str())
        .unwrap_or("generic")
        .to_string();

    let detected_site = {
        let by_url = detect_media_site(&webpage_url);
        if by_url != "generic" {
            by_url
        } else {
            let ext_low = extractor.to_ascii_lowercase();
            if ext_low.contains("youtube") {
                "youtube".to_string()
            } else if ext_low.contains("twitter") {
                "x".to_string()
            } else if ext_low.contains("bilibili") || ext_low.contains("bilibil") {
                "bilibili".to_string()
            } else if ext_low.contains("douyin") {
                "douyin".to_string()
            } else {
                by_url
            }
        }
    };

    let mut formats = Vec::new();
    let mut skipped_drm_count = 0usize;

    if let Some(arr) = entry.get("formats").and_then(|x| x.as_array()) {
        for f in arr {
            let is_drm = f
                .get("has_drm")
                .map(|v| {
                    v.as_bool().unwrap_or(false)
                        || v.as_str()
                            .map(|s| !s.is_empty() && !s.eq_ignore_ascii_case("false"))
                            .unwrap_or(false)
                })
                .unwrap_or(false);
            if is_drm {
                skipped_drm_count += 1;
                continue;
            }

            let format_id = match f.get("format_id").and_then(|x| x.as_str()) {
                Some(id) if !id.is_empty() => id.to_string(),
                _ => continue,
            };
            let ext = f
                .get("ext")
                .and_then(|x| x.as_str())
                .unwrap_or("mp4")
                .to_string();
            if ext.eq_ignore_ascii_case("mhtml") {
                continue;
            }

            let vcodec = f
                .get("vcodec")
                .and_then(|x| x.as_str())
                .unwrap_or("none")
                .to_string();
            let acodec = f
                .get("acodec")
                .and_then(|x| x.as_str())
                .unwrap_or("none")
                .to_string();

            let has_video = vcodec != "none" && !vcodec.is_empty();
            let has_audio = acodec != "none" && !acodec.is_empty();
            if !has_video && !has_audio {
                // 跳过纯缩略图/字幕轨
                continue;
            }

            let width = f.get("width").and_then(|x| x.as_u64()).map(|n| n as u32);
            let height = f.get("height").and_then(|x| x.as_u64()).map(|n| n as u32);
            let fps = f.get("fps").and_then(|x| x.as_f64());
            let abr = f.get("abr").and_then(|x| x.as_f64());
            let tbr = f.get("tbr").and_then(|x| x.as_f64());
            let filesize = f
                .get("filesize")
                .and_then(|x| x.as_u64())
                .or_else(|| f.get("filesize_approx").and_then(|x| x.as_u64()));

            let format_note = f
                .get("format_note")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();

            let resolution = if has_video {
                if let Some(h) = height {
                    if let Some(fps_val) = fps.filter(|v| *v >= 48.0) {
                        format!("{}p{}", h, fps_val.round() as u32)
                    } else {
                        format!("{h}p")
                    }
                } else {
                    f.get("resolution")
                        .and_then(|x| x.as_str())
                        .unwrap_or("video")
                        .to_string()
                }
            } else {
                match abr {
                    Some(k) if k > 0.0 => format!("音频 {}kbps", k.round() as u32),
                    _ => "仅音频".to_string(),
                }
            };

            formats.push(MediaFormatItem {
                format_id,
                ext,
                resolution,
                width,
                height,
                fps,
                vcodec,
                acodec,
                abr,
                tbr,
                filesize,
                format_note,
                has_video,
                has_audio,
            });
        }
    }

    if formats.is_empty() && skipped_drm_count > 0 {
        return Err("该媒体受 DRM 加密保护，TurboLane 与 yt-dlp 不支持下载 DRM 加密流".to_string());
    }

    // 排序：先视频流（按高度降序、帧率降序、码率降序），再音频流（按音频码率降序）
    formats.sort_by(|a, b| {
        b.has_video
            .cmp(&a.has_video)
            .then_with(|| b.height.unwrap_or(0).cmp(&a.height.unwrap_or(0)))
            .then_with(|| {
                let fa = a.fps.unwrap_or(0.0);
                let fb = b.fps.unwrap_or(0.0);
                fb.partial_cmp(&fa).unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| {
                let ta = a.tbr.or(a.abr).unwrap_or(0.0);
                let tb = b.tbr.or(b.abr).unwrap_or(0.0);
                tb.partial_cmp(&ta).unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    // 限制前端展示条数（最多保留 48 个高价值格式，避免 YouTube 上百个重复编码轨道撑爆 UI）
    if formats.len() > 48 {
        let mut videos: Vec<MediaFormatItem> = formats
            .iter()
            .filter(|f| f.has_video)
            .take(36)
            .cloned()
            .collect();
        let audios: Vec<MediaFormatItem> = formats
            .iter()
            .filter(|f| !f.has_video && f.has_audio)
            .take(12)
            .cloned()
            .collect();
        videos.extend(audios);
        formats = videos;
    }

    Ok(MediaProbeResult {
        url: original_url.to_string(),
        webpage_url,
        site: detected_site,
        title,
        uploader,
        duration_seconds,
        thumbnail,
        extractor,
        formats,
    })
}

/// 在线音视频网络与工具链运行时配置
#[derive(Debug, Clone, Default)]
pub struct MediaNetworkOptions {
    pub custom_ytdlp: String,
    pub custom_ffmpeg: String,
    pub proxy_url: String,
    pub direct_cn_sites: bool,
    pub cookies_browser: String,
}

/// 在线音视频下载引擎（基于 yt-dlp + FFmpeg + JS 运行时，支持断点续传、智能回退重试、限速与实时进度）
pub struct MediaEngine {
    data_dir: PathBuf,
    resource_dir: Mutex<Option<PathBuf>>,
    db: Database,
}

impl MediaEngine {
    pub fn new(data_dir: PathBuf, db: Database) -> Self {
        Self {
            data_dir,
            resource_dir: Mutex::new(None),
            db,
        }
    }

    /// 注入 Tauri 打包资源目录，以便直接定位安装包内置的 yt-dlp / FFmpeg 二进制文件
    pub fn set_resource_dir(&self, dir: Option<PathBuf>) {
        *self.resource_dir.lock().unwrap() = dir;
    }

    pub fn managed_bin_dir(&self) -> PathBuf {
        self.data_dir.join("bin")
    }

    fn bundled_bin_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(res_dir) = self.resource_dir.lock().unwrap().clone() {
            dirs.push(res_dir.join("resources").join("bin"));
            dirs.push(res_dir.join("bin"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                dirs.push(dir.join("resources").join("bin"));
                dirs.push(dir.join("bin"));
                dirs.push(dir.join("../Resources/resources/bin"));
                dirs.push(dir.join("../Resources/bin"));
                dirs.push(dir.join("../lib/TurboLane/resources/bin"));
                dirs.push(dir.join("../lib/turbolane/resources/bin"));
            }
        }
        dirs.push(PathBuf::from("src-tauri/resources/bin"));
        dirs
    }

    /// 查找可执行文件（优先级：用户配置路径 -> AppData/bin(用户更新版) -> 安装包内置 resources/bin -> PATH -> 常见目录）
    pub fn find_binary(&self, name: &str, custom_path: &str) -> Option<PathBuf> {
        let custom = custom_path.trim();
        if !custom.is_empty() {
            let p = PathBuf::from(custom);
            if p.is_file() {
                return Some(p);
            }
        }

        let exe_name = if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_string()
        };

        let managed = self.managed_bin_dir().join(&exe_name);
        if managed.is_file() {
            return Some(managed);
        }

        // 安装包内置二进制文件（无需手动下载，开箱即用）
        for dir in self.bundled_bin_dirs() {
            let cand = dir.join(&exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }

        if let Some(paths) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&paths) {
                let cand = dir.join(&exe_name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }

        let mut extra_dirs: Vec<PathBuf> = Vec::new();
        #[cfg(unix)]
        {
            extra_dirs.push(PathBuf::from("/opt/homebrew/bin"));
            extra_dirs.push(PathBuf::from("/usr/local/bin"));
            extra_dirs.push(PathBuf::from("/usr/bin"));
            if let Some(home) = dirs::home_dir() {
                extra_dirs.push(home.join(".local/bin"));
                extra_dirs.push(home.join(".deno/bin"));
                extra_dirs.push(home.join(".nvm/current/bin"));
            }
        }
        #[cfg(windows)]
        {
            if let Some(home) = dirs::home_dir() {
                extra_dirs.push(home.join(".deno").join("bin"));
                extra_dirs.push(home.join("scoop").join("shims"));
            }
            if let Ok(pf) = std::env::var("ProgramFiles") {
                extra_dirs.push(PathBuf::from(pf).join("nodejs"));
            }
            if let Ok(la) = std::env::var("LOCALAPPDATA") {
                extra_dirs.push(PathBuf::from(la).join("Microsoft").join("WinGet").join("Links"));
            }
        }

        for dir in extra_dirs {
            let cand = dir.join(&exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }

        None
    }

    /// 自动探测可用于 yt-dlp YouTube EJS 求解的外部 JS 运行时（优先级：deno -> node -> quickjs）
    pub fn find_js_runtime(&self) -> Option<(&'static str, PathBuf)> {
        if let Some(p) = self.find_binary("deno", "") {
            return Some(("deno", p));
        }
        if let Some(p) = self.find_binary("node", "") {
            return Some(("node", p));
        }
        if let Some(p) = self.find_binary("qjs", "") {
            return Some(("quickjs", p));
        }
        None
    }

    /// 检测 yt-dlp / FFmpeg / JS 运行时工具链状态与版本
    pub async fn detect_toolchain(
        &self,
        custom_ytdlp: &str,
        custom_ffmpeg: &str,
    ) -> MediaToolchainStatus {
        let ytdlp_bin = self.find_binary("yt-dlp", custom_ytdlp);
        let ffmpeg_bin = self.find_binary("ffmpeg", custom_ffmpeg);
        let js_rt = self.find_js_runtime();

        let ytdlp_version = match &ytdlp_bin {
            Some(p) => Self::query_version(p, &["--version"]).await,
            None => None,
        };
        let ffmpeg_version = match &ffmpeg_bin {
            Some(p) => Self::query_version(p, &["-version"])
                .await
                .map(|line| line.split_whitespace().take(3).collect::<Vec<_>>().join(" ")),
            None => None,
        };
        let (js_runtime_found, js_runtime_kind, js_runtime_path, js_runtime_version) = match js_rt {
            Some((kind, path)) => {
                let ver_flag = if kind == "quickjs" { "--version" } else { "--version" };
                let ver = Self::query_version(&path, &[ver_flag])
                    .await
                    .map(|line| line.split_whitespace().take(2).collect::<Vec<_>>().join(" "));
                (
                    true,
                    Some(kind.to_string()),
                    Some(path.to_string_lossy().to_string()),
                    ver,
                )
            }
            None => (false, None, None, None),
        };

        MediaToolchainStatus {
            ytdlp_found: ytdlp_bin.is_some(),
            ytdlp_path: ytdlp_bin.map(|p| p.to_string_lossy().to_string()),
            ytdlp_version,
            ffmpeg_found: ffmpeg_bin.is_some(),
            ffmpeg_path: ffmpeg_bin.map(|p| p.to_string_lossy().to_string()),
            ffmpeg_version,
            js_runtime_found,
            js_runtime_kind,
            js_runtime_path,
            js_runtime_version,
        }
    }

    async fn query_version(bin: &Path, args: &[&str]) -> Option<String> {
        let mut cmd = Command::new(bin);
        cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let out = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output())
            .await
            .ok()?
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn build_installer_client(proxy_url: &str) -> Result<reqwest::Client, String> {
        let mut builder = reqwest::Client::builder()
            .user_agent(format!("TurboLane/{}", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(300));
        let clean_proxy = proxy_url.trim();
        if !clean_proxy.is_empty() {
            let proxy = reqwest::Proxy::all(clean_proxy)
                .map_err(|e| format!("在线视频代理地址格式无效 ({clean_proxy}): {e}"))?;
            builder = builder.proxy(proxy);
        }
        builder
            .build()
            .map_err(|e| format!("初始化下载客户端失败: {e}"))
    }

    /// 从 yt-dlp 官方 GitHub Releases 一键下载并安装独立可执行文件到 AppData/bin
    pub async fn install_ytdlp(&self, proxy_url: &str) -> Result<MediaToolchainStatus, String> {
        let asset_name = if cfg!(target_os = "windows") {
            "yt-dlp.exe"
        } else if cfg!(target_os = "macos") {
            "yt-dlp_macos"
        } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
            "yt-dlp_linux_aarch64"
        } else {
            "yt-dlp_linux"
        };

        let download_url =
            format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{asset_name}");

        let bin_dir = self.managed_bin_dir();
        tokio::fs::create_dir_all(&bin_dir)
            .await
            .map_err(|e| format!("创建工具目录失败: {e}"))?;

        let target_name = if cfg!(windows) {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        };
        let target_path = bin_dir.join(target_name);
        let tmp_path = bin_dir.join(format!("{target_name}.downloading"));

        let client = Self::build_installer_client(proxy_url)?;
        let resp = client
            .get(&download_url)
            .send()
            .await
            .map_err(|e| format!("下载 yt-dlp 失败（请检查网络或代理设置）: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("下载 yt-dlp 失败: HTTP {}", resp.status()));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("读取 yt-dlp 安装包失败: {e}"))?;
        if bytes.len() < 100_000 {
            return Err("下载的 yt-dlp 二进制文件异常偏小，请稍后重试".to_string());
        }

        tokio::fs::write(&tmp_path, &bytes)
            .await
            .map_err(|e| format!("写入 yt-dlp 临时文件失败: {e}"))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o755);
            tokio::fs::set_permissions(&tmp_path, perms)
                .await
                .map_err(|e| format!("设置 yt-dlp 可执行权限失败: {e}"))?;
        }

        tokio::fs::rename(&tmp_path, &target_path)
            .await
            .map_err(|e| format!("替换 yt-dlp 可执行文件失败: {e}"))?;

        let status = self.detect_toolchain("", "").await;
        if !status.ytdlp_found {
            return Err("yt-dlp 已写入但无法运行，请检查系统执行权限".to_string());
        }
        Ok(status)
    }

    /// 从 Deno 官方 GitHub Releases 一键下载并解压 Deno（供 yt-dlp 求解 YouTube EJS 挑战）
    pub async fn install_deno(&self, proxy_url: &str) -> Result<MediaToolchainStatus, String> {
        let asset_name = if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
            "deno-aarch64-pc-windows-msvc.zip"
        } else if cfg!(target_os = "windows") {
            "deno-x86_64-pc-windows-msvc.zip"
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "deno-aarch64-apple-darwin.zip"
        } else if cfg!(target_os = "macos") {
            "deno-x86_64-apple-darwin.zip"
        } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
            "deno-aarch64-unknown-linux-gnu.zip"
        } else {
            "deno-x86_64-unknown-linux-gnu.zip"
        };

        let download_url =
            format!("https://github.com/denoland/deno/releases/latest/download/{asset_name}");
        let bin_dir = self.managed_bin_dir();
        tokio::fs::create_dir_all(&bin_dir)
            .await
            .map_err(|e| format!("创建工具目录失败: {e}"))?;

        let client = Self::build_installer_client(proxy_url)?;
        let resp = client
            .get(&download_url)
            .send()
            .await
            .map_err(|e| format!("下载 Deno 失败（请检查网络或代理设置）: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("下载 Deno 失败: HTTP {}", resp.status()));
        }
        let zip_bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("读取 Deno 压缩包失败: {e}"))?;
        if zip_bytes.len() < 1_000_000 {
            return Err("下载的 Deno 压缩包异常偏小，请稍后重试".to_string());
        }

        let target_name = if cfg!(windows) { "deno.exe" } else { "deno" };
        let dest_dir = bin_dir.clone();
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            extract_binaries_from_zip(&zip_bytes, &dest_dir, &[target_name])
        })
        .await
        .map_err(|e| format!("解压 Deno 任务异常: {e}"))??;

        let status = self.detect_toolchain("", "").await;
        if !status.js_runtime_found {
            return Err("Deno 已解压但未能正常运行，请检查系统执行权限".to_string());
        }
        Ok(status)
    }

    /// 一键下载并安装静态版 FFmpeg（用于 YouTube / B站 1080P/4K DASH 音视频混流）
    pub async fn install_ffmpeg(&self, proxy_url: &str) -> Result<MediaToolchainStatus, String> {
        let bin_dir = self.managed_bin_dir();
        tokio::fs::create_dir_all(&bin_dir)
            .await
            .map_err(|e| format!("创建工具目录失败: {e}"))?;

        let client = Self::build_installer_client(proxy_url)?;

        if cfg!(target_os = "windows") {
            let url = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";
            let resp = client
                .get(url)
                .send()
                .await
                .map_err(|e| format!("下载 FFmpeg 失败（请检查网络或代理设置）: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("下载 FFmpeg 失败: HTTP {}", resp.status()));
            }
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| format!("读取 FFmpeg 压缩包失败: {e}"))?;
            let dest_dir = bin_dir.clone();
            tokio::task::spawn_blocking(move || -> Result<(), String> {
                extract_binaries_from_zip(&bytes, &dest_dir, &["ffmpeg.exe", "ffprobe.exe"])
            })
            .await
            .map_err(|e| format!("解压 FFmpeg 失败: {e}"))??;
        } else if cfg!(target_os = "macos") {
            let asset = if cfg!(target_arch = "aarch64") {
                "ffmpeg-darwin-arm64"
            } else {
                "ffmpeg-darwin-x64"
            };
            let url = format!(
                "https://github.com/eugeneware/ffmpeg-static/releases/latest/download/{asset}"
            );
            let resp = client
                .get(&url)
                .send()
                .await
                .map_err(|e| format!("下载 macOS FFmpeg 失败: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("下载 macOS FFmpeg 失败: HTTP {}", resp.status()));
            }
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| format!("读取 FFmpeg 数据失败: {e}"))?;
            if bytes.len() < 1_000_000 {
                return Err("下载的 FFmpeg 二进制异常偏小，请稍后重试".to_string());
            }
            let tmp_path = bin_dir.join("ffmpeg.downloading");
            let target_path = bin_dir.join("ffmpeg");
            tokio::fs::write(&tmp_path, &bytes)
                .await
                .map_err(|e| format!("写入 FFmpeg 失败: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                tokio::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o755))
                    .await
                    .map_err(|e| format!("设置 FFmpeg 执行权限失败: {e}"))?;
            }
            tokio::fs::rename(&tmp_path, &target_path)
                .await
                .map_err(|e| format!("替换 FFmpeg 失败: {e}"))?;
        } else {
            let asset = if cfg!(target_arch = "aarch64") {
                "ffmpeg-master-latest-linuxarm64-gpl.tar.xz"
            } else {
                "ffmpeg-master-latest-linux64-gpl.tar.xz"
            };
            let url =
                format!("https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/{asset}");
            let resp = client
                .get(&url)
                .send()
                .await
                .map_err(|e| format!("下载 Linux FFmpeg 失败: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("下载 Linux FFmpeg 失败: HTTP {}", resp.status()));
            }
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| format!("读取 FFmpeg 压缩包失败: {e}"))?;
            let archive_path = bin_dir.join("ffmpeg.tar.xz");
            tokio::fs::write(&archive_path, &bytes)
                .await
                .map_err(|e| format!("写入 FFmpeg 压缩包失败: {e}"))?;

            let out = Command::new("tar")
                .args([
                    "-xJf",
                    &archive_path.to_string_lossy(),
                    "-C",
                    &bin_dir.to_string_lossy(),
                    "--wildcards",
                    "--strip-components=2",
                    "*/bin/ffmpeg",
                    "*/bin/ffprobe",
                ])
                .output()
                .await
                .map_err(|e| format!("调用 tar 解压 FFmpeg 失败: {e}"))?;
            let _ = tokio::fs::remove_file(&archive_path).await;
            if !out.status.success() {
                return Err(format!(
                    "解压 FFmpeg 失败: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
        }

        let status = self.detect_toolchain("", "").await;
        if !status.ffmpeg_found {
            return Err("FFmpeg 已安装但未能正常检测，请检查系统执行权限".to_string());
        }
        Ok(status)
    }

    /// 探测在线视频/音频元数据与可用清晰度列表（参考 yt-dlp -J）
    pub async fn probe_media(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        cookies_txt: Option<&str>,
        net_opts: &MediaNetworkOptions,
    ) -> Result<MediaProbeResult, String> {
        let parsed = url::Url::parse(url.trim()).map_err(|e| format!("URL 格式非法: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("仅支持 http:// 或 https:// 在线音视频链接".to_string());
        }

        let Some(ytdlp_bin) = self.find_binary("yt-dlp", &net_opts.custom_ytdlp) else {
            return Err(
                "未检测到 yt-dlp，请在右侧「音视频引擎」卡片中点击「一键安装 yt-dlp」"
                    .to_string(),
            );
        };

        let site = detect_media_site(url);
        let has_ffmpeg = self.find_binary("ffmpeg", &net_opts.custom_ffmpeg).is_some();
        let js_runtime = self.find_js_runtime();
        let cookie_content = Self::resolve_cookie_content(url, headers, cookies_txt);
        let cookie_guard = match cookie_content {
            Some(ref c) => Some(TempCookieFile::create(c)?),
            None => None,
        };

        let run_probe = |extra_args: &[&str], force_direct: bool| {
            let mut cmd = Command::new(&ytdlp_bin);
            cmd.args([
                "--dump-single-json",
                "--no-playlist",
                "--skip-download",
                "--encoding",
                "utf-8",
            ]);
            self.apply_common_network_args(
                &mut cmd,
                &site,
                headers,
                cookie_guard.as_ref(),
                net_opts,
                js_runtime.as_ref(),
                force_direct,
            );
            cmd.args(extra_args);
            cmd.arg("--").arg(url.trim());
            cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd
        };

        let mut output = tokio::time::timeout(
            std::time::Duration::from_secs(45),
            run_probe(&[], false).output(),
        )
        .await
        .map_err(|_| "解析视频元数据超时（45 秒），请检查网络或在线视频代理设置".to_string())?
        .map_err(|e| format!("启动 yt-dlp 失败: {e}"))?;

        if !output.status.success() {
            let first_err = extract_ytdlp_error_from_stderr(&String::from_utf8_lossy(&output.stderr));
            // 针对 YouTube / B站 自动做一次智能客户端/直连回退探测
            let retry_plan: Option<(Vec<&str>, bool)> = if site == "youtube"
                && should_retry_youtube_fallback(&first_err)
            {
                Some((
                    vec![
                        "--no-cache-dir",
                        "--extractor-args",
                        "youtube:player_client=tv,android_vr,web_safari,web",
                    ],
                    false,
                ))
            } else if site == "bilibili" && should_retry_bilibili_direct(&first_err) {
                Some((vec!["--sleep-requests", "1"], true))
            } else {
                None
            };

            if let Some((extra, force_direct)) = retry_plan {
                if let Ok(Ok(retry_out)) = tokio::time::timeout(
                    std::time::Duration::from_secs(45),
                    run_probe(&extra, force_direct).output(),
                )
                .await
                {
                    if retry_out.status.success() {
                        output = retry_out;
                    }
                }
            }
        }

        if !output.status.success() {
            let concise = extract_ytdlp_error_from_stderr(&String::from_utf8_lossy(&output.stderr));
            let diagnosed = diagnose_ytdlp_error(&site, &concise, has_ffmpeg, js_runtime.is_some());
            return Err(format!("音视频解析失败: {diagnosed}"));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_ytdlp_probe_json(url.trim(), &stdout)
    }

    /// 执行在线音视频下载任务（支持进度解析、限速、取消/暂停、自动回退重试与 `.part` 续传）
    #[allow(clippy::too_many_arguments)]
    pub async fn run_task(
        &self,
        task_id: String,
        tasks: Arc<Mutex<HashMap<String, DownloadTask>>>,
        cookies_txt: Option<String>,
        net_opts: MediaNetworkOptions,
        max_download_speed_kbps: u64,
        cancel: CancellationToken,
    ) {
        let task_snapshot = {
            let guard = tasks.lock().unwrap();
            match guard.get(&task_id).cloned() {
                Some(t) => t,
                None => return,
            }
        };

        let Some(ytdlp_bin) = self.find_binary("yt-dlp", &net_opts.custom_ytdlp) else {
            self.mark_error(
                &task_id,
                &tasks,
                "未找到 yt-dlp，请先在右侧「音视频引擎」卡片点击「一键安装 yt-dlp」".to_string(),
            );
            return;
        };
        let ffmpeg_bin = self.find_binary("ffmpeg", &net_opts.custom_ffmpeg);
        let has_ffmpeg = ffmpeg_bin.is_some();
        let js_runtime = self.find_js_runtime();

        let format_args = match build_ytdlp_format_args(
            task_snapshot.media_format.as_deref(),
            task_snapshot.media_audio_only,
            has_ffmpeg,
        ) {
            Ok(a) => a,
            Err(e) => {
                self.mark_error(&task_id, &tasks, e);
                return;
            }
        };

        let save_dir = PathBuf::from(&task_snapshot.save_dir);
        if let Err(e) = tokio::fs::create_dir_all(&save_dir).await {
            self.mark_error(&task_id, &tasks, format!("创建保存目录失败: {e}"));
            return;
        }

        let site = task_snapshot
            .media_site
            .clone()
            .unwrap_or_else(|| detect_media_site(&task_snapshot.url));
        let cookie_content = Self::resolve_cookie_content(
            &task_snapshot.url,
            &task_snapshot.headers,
            cookies_txt.as_deref(),
        );
        let cookie_guard = match cookie_content {
            Some(ref c) => match TempCookieFile::create(c) {
                Ok(g) => Some(g),
                Err(e) => {
                    self.mark_error(&task_id, &tasks, e);
                    return;
                }
            },
            None => None,
        };

        // 标记为 Downloading
        {
            let mut guard = tasks.lock().unwrap();
            if let Some(t) = guard.get_mut(&task_id) {
                t.status = TaskStatus::Downloading;
                t.error_message = None;
                t.active_threads = t.threads.clamp(1, 8);
                t.updated_at = chrono::Utc::now().timestamp();
                let _ = self.db.upsert_task(t);
            }
        }

        let output_template = build_output_template(&task_snapshot.name);

        // 首次执行（标准最优参数）
        let first_attempt = self
            .execute_ytdlp_attempt(
                &ytdlp_bin,
                ffmpeg_bin.as_deref(),
                &task_id,
                &task_snapshot,
                &site,
                &output_template,
                &format_args,
                cookie_guard.as_ref(),
                &net_opts,
                js_runtime.as_ref(),
                max_download_speed_kbps,
                &[],
                false,
                &tasks,
                &cancel,
            )
            .await;

        let final_outcome = match first_attempt {
            AttemptOutcome::Cancelled | AttemptOutcome::Completed => first_attempt,
            AttemptOutcome::Failed(ref err_msg) => {
                // 针对 YouTube（客户端切换/清缓存）与 B站（强制直连防 412）自动进行一次回退重试
                let fallback: Option<(Vec<&str>, bool)> =
                    if site == "youtube" && should_retry_youtube_fallback(err_msg) {
                        Some((
                            vec![
                                "--no-cache-dir",
                                "--extractor-args",
                                "youtube:player_client=tv,android_vr,web_safari,web",
                            ],
                            false,
                        ))
                    } else if site == "bilibili" && should_retry_bilibili_direct(err_msg) {
                        Some((vec!["--sleep-requests", "1"], true))
                    } else {
                        None
                    };

                if let Some((extra_args, force_direct)) = fallback {
                    if cancel.is_cancelled() {
                        AttemptOutcome::Cancelled
                    } else {
                        self.execute_ytdlp_attempt(
                            &ytdlp_bin,
                            ffmpeg_bin.as_deref(),
                            &task_id,
                            &task_snapshot,
                            &site,
                            &output_template,
                            &format_args,
                            cookie_guard.as_ref(),
                            &net_opts,
                            js_runtime.as_ref(),
                            max_download_speed_kbps,
                            &extra_args,
                            force_direct,
                            &tasks,
                            &cancel,
                        )
                        .await
                    }
                } else {
                    first_attempt
                }
            }
        };

        // 显式保持 cookie_guard 存活到所有尝试结束
        drop(cookie_guard);

        match final_outcome {
            AttemptOutcome::Cancelled => {
                let mut guard = tasks.lock().unwrap();
                if let Some(t) = guard.get_mut(&task_id) {
                    t.download_speed = 0;
                    t.disk_write_speed = 0;
                    t.active_threads = 0;
                    t.eta_seconds = None;
                }
            }
            AttemptOutcome::Completed => {}
            AttemptOutcome::Failed(raw_err) => {
                let diagnosed =
                    diagnose_ytdlp_error(&site, &raw_err, has_ffmpeg, js_runtime.is_some());
                self.mark_error(&task_id, &tasks, diagnosed);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_ytdlp_attempt(
        &self,
        ytdlp_bin: &Path,
        ffmpeg_bin: Option<&Path>,
        task_id: &str,
        task_snapshot: &DownloadTask,
        site: &str,
        output_template: &str,
        format_args: &[String],
        cookie_guard: Option<&TempCookieFile>,
        net_opts: &MediaNetworkOptions,
        js_runtime: Option<&(&'static str, PathBuf)>,
        max_download_speed_kbps: u64,
        extra_args: &[&str],
        force_direct: bool,
        tasks: &Arc<Mutex<HashMap<String, DownloadTask>>>,
        cancel: &CancellationToken,
    ) -> AttemptOutcome {
        let mut cmd = Command::new(ytdlp_bin);
        cmd.env("PYTHONUNBUFFERED", "1");
        cmd.args([
            "--progress",
            "--newline",
            "--color",
            "never",
            "--progress-delta",
            "0.25",
            "--continue",
            "--no-playlist",
            "--encoding",
            "utf-8",
            "--progress-template",
            "download:TL_PROG|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(progress._percent_str)s",
            "--progress-template",
            "postprocess:TL_POST|%(progress.status)s",
            "--print",
            "after_move:TL_FINAL|%(filepath)s",
            "-P",
            &task_snapshot.save_dir,
            "-o",
            output_template,
            "--concurrent-fragments",
            &task_snapshot.threads.clamp(1, 8).to_string(),
        ]);

        cmd.args(format_args);

        if let Some(ff) = ffmpeg_bin {
            if let Some(parent) = ff.parent() {
                cmd.arg("--ffmpeg-location").arg(parent);
            }
        }

        if max_download_speed_kbps > 0 {
            cmd.arg("--limit-rate")
                .arg(format!("{max_download_speed_kbps}K"));
        }

        self.apply_common_network_args(
            &mut cmd,
            site,
            &task_snapshot.headers,
            cookie_guard,
            net_opts,
            js_runtime,
            force_direct,
        );
        cmd.args(extra_args);
        cmd.arg("--").arg(task_snapshot.url.trim());

        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return AttemptOutcome::Failed(format!("启动 yt-dlp 下载进程失败: {e}")),
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let stderr_lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let final_path_holder = Arc::new(Mutex::new(None::<String>));

        // 启用 --print 时 yt-dlp 会将 --progress 进度行写入 stderr，因此 stdout 与 stderr 均解析进度/最终路径
        let stderr_buf = stderr_lines.clone();
        let tasks_for_err = tasks.clone();
        let db_for_err = self.db.clone();
        let tid_for_err = task_id.to_string();
        let final_holder_err = final_path_holder.clone();
        let stderr_handle = tokio::spawn(async move {
            let mut last_persist = std::time::Instant::now();
            if let Some(err) = stderr {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if handle_ytdlp_progress_or_final_line(
                        &line,
                        &tid_for_err,
                        &tasks_for_err,
                        &db_for_err,
                        &final_holder_err,
                        &mut last_persist,
                    ) {
                        continue;
                    }
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        let mut list = stderr_buf.lock().unwrap();
                        if list.len() >= 60 {
                            list.remove(0);
                        }
                        list.push(trimmed.to_string());
                    }
                }
            }
        });

        let tasks_for_out = tasks.clone();
        let db_for_out = self.db.clone();
        let tid_for_out = task_id.to_string();
        let final_holder_out = final_path_holder.clone();
        let stdout_handle = tokio::spawn(async move {
            let mut last_persist = std::time::Instant::now();
            if let Some(out) = stdout {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let _ = handle_ytdlp_progress_or_final_line(
                        &line,
                        &tid_for_out,
                        &tasks_for_out,
                        &db_for_out,
                        &final_holder_out,
                        &mut last_persist,
                    );
                }
            }
        });

        let wait_result = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                Err("cancelled".to_string())
            }
            status = child.wait() => {
                match status {
                    Ok(s) => Ok(s),
                    Err(e) => Err(format!("等待 yt-dlp 进程失败: {e}")),
                }
            }
        };

        let _ = stdout_handle.await;
        let _ = stderr_handle.await;

        match wait_result {
            Err(reason) if reason == "cancelled" => AttemptOutcome::Cancelled,
            Err(e) => AttemptOutcome::Failed(e),
            Ok(exit_status) if exit_status.success() => {
                let final_path = final_path_holder.lock().unwrap().clone();
                let mut guard = tasks.lock().unwrap();
                if let Some(t) = guard.get_mut(task_id) {
                    if let Some(fp) = final_path {
                        let p = PathBuf::from(&fp);
                        if let Ok(meta) = std::fs::metadata(&p) {
                            t.total_size = meta.len();
                            t.downloaded_size = meta.len();
                        }
                        if let Some(fname) = p.file_name() {
                            t.name = fname.to_string_lossy().to_string();
                        }
                        t.save_path = fp;
                    } else if t.total_size > 0 {
                        t.downloaded_size = t.total_size;
                    }
                    t.status = TaskStatus::Completed;
                    t.download_speed = 0;
                    t.disk_write_speed = 0;
                    t.active_threads = 0;
                    t.eta_seconds = Some(0);
                    t.chunk_map = vec![ChunkCellState::Flushed; 100];
                    t.error_message = None;
                    t.updated_at = chrono::Utc::now().timestamp();
                    let _ = self.db.upsert_task(t);
                }
                AttemptOutcome::Completed
            }
            Ok(exit_status) => {
                let joined = stderr_lines.lock().unwrap().join("\n");
                let concise = extract_ytdlp_error_from_stderr(&joined);
                let msg = if concise.is_empty() {
                    format!("yt-dlp 退出异常 (code: {:?})", exit_status.code())
                } else {
                    concise
                };
                AttemptOutcome::Failed(msg)
            }
        }
    }

    fn resolve_cookie_content(
        url: &str,
        headers: &HashMap<String, String>,
        cookies_txt: Option<&str>,
    ) -> Option<String> {
        if let Some(txt) = cookies_txt {
            if !txt.trim().is_empty() {
                return Some(txt.to_string());
            }
        }
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
            .and_then(|(_, v)| raw_cookie_header_to_netscape(url, v))
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_common_network_args(
        &self,
        cmd: &mut Command,
        site: &str,
        headers: &HashMap<String, String>,
        cookie_file: Option<&TempCookieFile>,
        net_opts: &MediaNetworkOptions,
        js_runtime: Option<&(&'static str, PathBuf)>,
        force_direct: bool,
    ) {
        cmd.args(["--retries", "5", "--fragment-retries", "10", "--socket-timeout", "20"]);

        // 外部 JS 运行时（解决 YouTube 2025.11+ EJS/n-challenge 必须依赖 deno/node 的问题）
        if let Some((kind, path)) = js_runtime {
            cmd.arg("--js-runtimes")
                .arg(format!("{kind}:{}", path.to_string_lossy()));
            if site == "youtube" {
                cmd.args(["--remote-components", "ejs:github"]);
            }
        }

        // Cookie 优先级：任务自带（扩展实时推送）> 用户配置的浏览器自动读取
        if let Some(cf) = cookie_file {
            cmd.arg("--cookies").arg(cf.path());
        } else {
            let browser = net_opts.cookies_browser.trim().to_ascii_lowercase();
            if matches!(
                browser.as_str(),
                "chrome" | "edge" | "brave" | "firefox" | "chromium" | "safari"
            ) {
                cmd.arg("--cookies-from-browser").arg(browser);
            }
        }

        // 按站点智能代理分流：国内站点开启直连时显式清空代理避免 B站 412 风控
        if force_direct || (net_opts.direct_cn_sites && is_cn_direct_site(site)) {
            cmd.arg("--proxy").arg("");
        } else if !net_opts.proxy_url.trim().is_empty() {
            cmd.arg("--proxy").arg(net_opts.proxy_url.trim());
        }

        // YouTube 不覆盖 User-Agent / Referer，避免破坏 yt-dlp 多客户端 (tv/android/web) 自动切换
        if site != "youtube" {
            let ua = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
                .map(|(_, v)| v.as_str())
                .filter(|s| !s.trim().is_empty());
            if let Some(ua_val) = ua {
                cmd.arg("--user-agent").arg(ua_val);
            }

            let referer = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
                .map(|(_, v)| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .or_else(|| default_site_referer(site));
            if let Some(ref_val) = referer {
                cmd.arg("--referer").arg(ref_val);
            }
        }
    }

    fn mark_error(
        &self,
        task_id: &str,
        tasks: &Arc<Mutex<HashMap<String, DownloadTask>>>,
        msg: String,
    ) {
        let mut guard = tasks.lock().unwrap();
        if let Some(t) = guard.get_mut(task_id) {
            t.status = TaskStatus::Error;
            t.error_message = Some(msg);
            t.download_speed = 0;
            t.disk_write_speed = 0;
            t.active_threads = 0;
            t.eta_seconds = None;
            t.updated_at = chrono::Utc::now().timestamp();
            let _ = self.db.upsert_task(t);
        }
    }
}

enum AttemptOutcome {
    Completed,
    Cancelled,
    Failed(String),
}

/// 统一处理 yt-dlp 的 stdout/stderr 中的进度、后处理与最终路径行；返回 true 表示已消费，不计入报错日志
fn handle_ytdlp_progress_or_final_line(
    line: &str,
    task_id: &str,
    tasks: &Arc<Mutex<HashMap<String, DownloadTask>>>,
    db: &Database,
    final_path_holder: &Arc<Mutex<Option<String>>>,
    last_persist: &mut std::time::Instant,
) -> bool {
    let trimmed = line.trim();
    if let Some(final_path) = trimmed.strip_prefix("TL_FINAL|") {
        if !final_path.trim().is_empty() {
            *final_path_holder.lock().unwrap() = Some(final_path.trim().to_string());
        }
        return true;
    }

    if let Some(post_status) = trimmed.strip_prefix("TL_POST|") {
        // FFmpeg 混流/转码后处理阶段：将进度保持在 99%，避免混流期间进度归零或卡住
        if post_status.trim().eq_ignore_ascii_case("started") {
            let mut guard = tasks.lock().unwrap();
            if let Some(t) = guard.get_mut(task_id) {
                if t.total_size > 0 && t.downloaded_size < t.total_size {
                    t.downloaded_size = t.total_size.saturating_sub(1);
                }
                t.download_speed = 0;
                t.disk_write_speed = 0;
                t.eta_seconds = Some(0);
                t.chunk_map = (0..100)
                    .map(|i| {
                        if i < 99 {
                            ChunkCellState::Flushed
                        } else {
                            ChunkCellState::Buffered
                        }
                    })
                    .collect();
                t.updated_at = chrono::Utc::now().timestamp();
            }
        }
        return true;
    }

    if let Some(prog) = parse_progress_line(line) {
        let mut guard = tasks.lock().unwrap();
        if let Some(t) = guard.get_mut(task_id) {
            t.downloaded_size = prog.downloaded_bytes;
            if prog.total_bytes > 0 {
                t.total_size = prog.total_bytes;
            }
            t.download_speed = prog.speed_bps;
            t.disk_write_speed = prog.speed_bps;
            t.eta_seconds = prog.eta_seconds;
            t.speed_history.push(prog.speed_bps);
            if t.speed_history.len() > 40 {
                t.speed_history.remove(0);
            }

            let pct = prog.percent.unwrap_or_else(|| {
                if t.total_size > 0 {
                    (t.downloaded_size as f64 / t.total_size as f64) * 100.0
                } else {
                    0.0
                }
            });
            let filled = ((pct / 100.0) * 100.0).floor().clamp(0.0, 100.0) as usize;
            t.chunk_map = (0..100)
                .map(|i| {
                    if i < filled {
                        ChunkCellState::Flushed
                    } else if i == filled && filled < 100 {
                        ChunkCellState::Downloading
                    } else {
                        ChunkCellState::Pending
                    }
                })
                .collect();
            t.updated_at = chrono::Utc::now().timestamp();

            if last_persist.elapsed() >= std::time::Duration::from_secs(1) {
                let _ = db.upsert_task(t);
                *last_persist = std::time::Instant::now();
            }
        }
        return true;
    }

    false
}

fn extract_ytdlp_error_from_stderr(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(err_line) = lines.iter().rev().find(|l| l.starts_with("ERROR:")) {
        return (*err_line).to_string();
    }
    if let Some(warn_line) = lines.iter().rev().find(|l| {
        let low = l.to_ascii_lowercase();
        low.contains("javascript runtime")
            || low.contains("403")
            || low.contains("412")
            || low.contains("not a bot")
    }) {
        return (*warn_line).to_string();
    }
    lines.last().copied().unwrap_or_default().to_string()
}

fn should_retry_youtube_fallback(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    low.contains("403")
        || low.contains("sabr")
        || low.contains("requested format is not available")
        || low.contains("n challenge")
        || low.contains("nsig")
        || low.contains("player response")
        || low.contains("signature")
}

fn should_retry_bilibili_direct(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    low.contains("412") || low.contains("403") || low.contains("precondition failed")
}

fn extract_binaries_from_zip(
    zip_bytes: &[u8],
    dest_dir: &Path,
    target_filenames: &[&str],
) -> Result<(), String> {
    use std::io::Cursor;
    let cursor = Cursor::new(zip_bytes);
    let mut archive =
        zip::ZipArchive::new(cursor).map_err(|e| format!("打开 ZIP 压缩包失败: {e}"))?;
    let mut extracted = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("读取 ZIP 条目失败: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let entry_name = entry.name().replace('\\', "/");
        let base_name = entry_name.rsplit('/').next().unwrap_or("");
        if let Some(matched) = target_filenames
            .iter()
            .find(|t| t.eq_ignore_ascii_case(base_name))
        {
            let tmp_path = dest_dir.join(format!("{matched}.downloading"));
            let final_path = dest_dir.join(matched);
            {
                let mut out_file = std::fs::File::create(&tmp_path)
                    .map_err(|e| format!("创建目标文件 {matched} 失败: {e}"))?;
                std::io::copy(&mut entry, &mut out_file)
                    .map_err(|e| format!("解压 {matched} 失败: {e}"))?;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &tmp_path,
                    std::fs::Permissions::from_mode(0o755),
                );
            }
            std::fs::rename(&tmp_path, &final_path)
                .map_err(|e| format!("替换 {matched} 失败: {e}"))?;
            extracted += 1;
        }
    }

    if extracted == 0 {
        return Err(format!(
            "压缩包中未找到目标可执行文件: {}",
            target_filenames.join(", ")
        ));
    }
    Ok(())
}

fn strip_known_media_ext(name: &str) -> &str {
    const EXTS: &[&str] = &[
        ".mp4", ".mkv", ".webm", ".mov", ".flv", ".m4a", ".mp3", ".opus", ".aac", ".ogg", ".flac",
        ".wav", ".m3u8", ".mpd",
    ];
    let lower = name.to_ascii_lowercase();
    for ext in EXTS {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_media_site() {
        assert_eq!(
            detect_media_site("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            "youtube"
        );
        assert_eq!(detect_media_site("https://youtu.be/dQw4w9WgXcQ"), "youtube");
        assert_eq!(
            detect_media_site("https://x.com/user/status/1800000000000000000"),
            "x"
        );
        assert_eq!(
            detect_media_site("https://www.bilibili.com/video/BV1xx411c7mD/"),
            "bilibili"
        );
        assert_eq!(detect_media_site("https://b23.tv/abc123"), "bilibili");
        assert_eq!(
            detect_media_site("https://www.douyin.com/video/7345678901234567890"),
            "douyin"
        );
        assert_eq!(
            detect_media_site("https://cdn.example.com/live/index.m3u8?token=1"),
            "hls"
        );
        assert_eq!(
            detect_media_site("https://cdn.example.com/vod/manifest.mpd"),
            "dash"
        );
    }

    #[test]
    fn test_parse_progress_line() {
        let p = parse_progress_line("TL_PROG|5242880|10485760|NA|1048576.5|5| 50.0%").unwrap();
        assert_eq!(p.downloaded_bytes, 5242880);
        assert_eq!(p.total_bytes, 10485760);
        assert_eq!(p.speed_bps, 1048577);
        assert_eq!(p.eta_seconds, Some(5));
        assert_eq!(p.percent, Some(50.0));

        // 仅有 total_bytes_estimate 的 HLS/DASH 场景
        let p2 = parse_progress_line("TL_PROG|2048|NA|8192|512|12|25.0%").unwrap();
        assert_eq!(p2.total_bytes, 8192);
        assert_eq!(p2.percent, Some(25.0));

        // 含 ANSI 颜色转义、\r 回车以及 total 为 NA 但百分比有效的场景
        let p3 = parse_progress_line(
            "\r\x1b[0;94mTL_PROG|5000000|NA|NA|2500000|2|\x1b[0;92m 50.0%\x1b[0m",
        )
        .unwrap();
        assert_eq!(p3.downloaded_bytes, 5_000_000);
        assert_eq!(p3.total_bytes, 10_000_000);
        assert_eq!(p3.speed_bps, 2_500_000);
        assert_eq!(p3.percent, Some(50.0));
    }

    #[test]
    fn test_parse_ytdlp_probe_json_and_drm_filter() {
        let sample = r#"{
            "webpage_url": "https://www.bilibili.com/video/BV1xx411c7mD",
            "title": "测试视频 4K HDR",
            "uploader": "UP主A",
            "duration": 185.4,
            "thumbnail": "https://i0.hdslb.com/cover.jpg",
            "extractor_key": "BiliBili",
            "formats": [
                {"format_id": "sb0", "ext": "mhtml", "vcodec": "none", "acodec": "none"},
                {"format_id": "drm1", "ext": "mp4", "height": 2160, "vcodec": "avc1", "acodec": "none", "has_drm": true},
                {"format_id": "30080", "ext": "mp4", "width": 1920, "height": 1080, "fps": 60.0, "vcodec": "avc1", "acodec": "none", "tbr": 4200.0, "filesize": 52428800, "format_note": "1080P 高码率"},
                {"format_id": "30280", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 192.0, "filesize": 4194304}
            ]
        }"#;

        let res = parse_ytdlp_probe_json("https://www.bilibili.com/video/BV1xx411c7mD", sample)
            .unwrap();
        assert_eq!(res.site, "bilibili");
        assert_eq!(res.title, "测试视频 4K HDR");
        assert_eq!(res.duration_seconds, Some(185));
        // storyboard 与 drm1 均被过滤
        assert_eq!(res.formats.len(), 2);
        assert_eq!(res.formats[0].format_id, "30080");
        assert_eq!(res.formats[0].resolution, "1080p60");
        assert!(res.formats[0].has_video && !res.formats[0].has_audio);
        assert_eq!(res.formats[1].format_id, "30280");
        assert!(!res.formats[1].has_video && res.formats[1].has_audio);
    }

    #[test]
    fn test_build_format_args_and_validation() {
        let with_ff = build_ytdlp_format_args(Some("1080"), false, true).unwrap();
        assert!(with_ff.contains(&"--merge-output-format".to_string()));
        assert!(with_ff[1].contains("height<=1080"));

        let no_ff = build_ytdlp_format_args(Some("1080"), false, false).unwrap();
        assert!(!no_ff.contains(&"--merge-output-format".to_string()));
        assert!(no_ff[1].contains("best[height<=1080]"));

        let audio = build_ytdlp_format_args(Some("audio_mp3"), true, true).unwrap();
        assert!(audio.contains(&"-x".to_string()));
        assert!(audio.contains(&"mp3".to_string()));

        assert!(validate_format_selector("--exec=evil").is_err());
        assert!(validate_format_selector("137+140").is_ok());
    }

    #[test]
    fn test_raw_cookie_header_to_netscape() {
        let txt = raw_cookie_header_to_netscape(
            "https://www.bilibili.com/video/BV1xx",
            "SESSDATA=abc123; bili_jct=xyz",
        )
        .unwrap();
        assert!(txt.contains("# Netscape HTTP Cookie File"));
        assert!(txt.contains("www.bilibili.com\tFALSE\t/\tTRUE\t0\tSESSDATA\tabc123"));
        assert!(txt.contains("bili_jct\txyz"));
    }

    #[test]
    fn test_output_template_escaping_and_error_diagnosis() {
        let tpl = build_output_template("100% 教程：Rust 视频解析.mp4 ");
        assert_eq!(tpl, "100%% 教程：Rust 视频解析.%(ext)s");
        assert!(is_cn_direct_site("bilibili"));
        assert!(!is_cn_direct_site("youtube"));

        let yt_diag = diagnose_ytdlp_error(
            "youtube",
            "ERROR: [youtube] abc: Requested format is not available",
            false,
            false,
        );
        assert!(yt_diag.contains("一键安装 Deno"));
        assert!(yt_diag.contains("一键安装 FFmpeg"));

        let bili_diag = diagnose_ytdlp_error(
            "bilibili",
            "ERROR: [BiliBili] BV1xx: HTTP Error 412: Precondition Failed",
            true,
            true,
        );
        assert!(bili_diag.contains("412"));
        assert!(bili_diag.contains("国内站点自动直连"));

        let extracted = extract_ytdlp_error_from_stderr(
            "WARNING: something\nERROR: [youtube] xyz: Sign in to confirm you're not a bot\n",
        );
        assert!(extracted.starts_with("ERROR:"));
    }

    #[test]
    fn test_find_binary_bundled_and_managed_priority() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let res_dir = dir.path().join("res");
        let bundled_dir = res_dir.join("resources").join("bin");
        std::fs::create_dir_all(&bundled_dir).unwrap();
        let db = Database::open(&dir.path().join("test.db")).unwrap();

        let engine = MediaEngine::new(data_dir.clone(), db);
        engine.set_resource_dir(Some(res_dir));

        let exe_name = if cfg!(windows) {
            "turbolane-fake-tool.exe"
        } else {
            "turbolane-fake-tool"
        };
        let bundled_tool = bundled_dir.join(exe_name);
        std::fs::write(&bundled_tool, b"bundled").unwrap();

        // 优先从安装包 resources/bin 找到内置工具
        assert_eq!(engine.find_binary("turbolane-fake-tool", ""), Some(bundled_tool));

        // 用户手动更新到 AppData/bin 后，更新版本优先于安装包内置版本
        let managed_dir = data_dir.join("bin");
        std::fs::create_dir_all(&managed_dir).unwrap();
        let managed_tool = managed_dir.join(exe_name);
        std::fs::write(&managed_tool, b"managed").unwrap();
        assert_eq!(engine.find_binary("turbolane-fake-tool", ""), Some(managed_tool));
    }
}
