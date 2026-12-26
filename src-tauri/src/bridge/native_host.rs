use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 单条 Native Messaging 消息最大字节限制（32MB，防止异常长度导致 OOM）
const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTaskPayload {
    /// "http" | "magnet" | "torrent_base64" | "media"
    pub kind: String,
    pub url: Option<String>,
    pub filename: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    pub torrent_base64: Option<String>,
    pub task_id: Option<String>,
    #[serde(default)]
    pub media_site: Option<String>,
    #[serde(default)]
    pub format_selector: Option<String>,
    #[serde(default)]
    pub audio_only: Option<bool>,
    #[serde(default)]
    pub select_format: Option<bool>,
    #[serde(default)]
    pub cookies_txt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessage {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(rename = "type")]
    pub msg_type: String,
    #[serde(default)]
    pub payload: serde_json::Value,
}

fn default_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeResponse {
    pub ok: bool,
    #[serde(rename = "type")]
    pub resp_type: String,
    pub message: Option<String>,
    pub data: Option<serde_json::Value>,
}

/// 同步读取 4 字节小端长度前缀 + UTF-8 JSON（Chrome/Edge/Firefox Native Messaging 协议）
pub fn read_native_frame<R: Read>(reader: &mut R) -> io::Result<Option<NativeMessage>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }

    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("非法的 Native Messaging 消息长度: {len}"),
        ));
    }

    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;

    let msg: NativeMessage = serde_json::from_slice(&body)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("JSON 解析失败: {e}")))?;
    Ok(Some(msg))
}

/// 同步写入 4 字节小端长度前缀 + UTF-8 JSON
pub fn write_native_frame<W: Write>(writer: &mut W, resp: &NativeResponse) -> io::Result<()> {
    let bytes = serde_json::to_vec(resp)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    let len = bytes.len() as u32;
    writer.write_all(&len.to_le_bytes())?;
    writer.write_all(&bytes)?;
    writer.flush()
}

/// 异步读取 IPC 帧（复用相同 4 字节小端长度前缀协议）
async fn read_ipc_frame<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
) -> io::Result<Option<NativeMessage>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("非法 IPC 帧长度: {len}"),
        ));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;
    let msg: NativeMessage = serde_json::from_slice(&body)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    Ok(Some(msg))
}

async fn write_ipc_frame<W: tokio::io::AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    msg: &T,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(msg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    let len = bytes.len() as u32;
    writer.write_all(&len.to_le_bytes()).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await
}

/// 本地单实例 IPC 端点路径：Unix 使用 Unix Socket，Windows 使用 Named Pipe
#[cfg(unix)]
pub fn ipc_endpoint() -> std::path::PathBuf {
    let base = dirs::runtime_dir()
        .or_else(dirs::cache_dir)
        .unwrap_or_else(std::env::temp_dir);
    base.join("turbolane-ipc.sock")
}

#[cfg(windows)]
pub fn ipc_endpoint() -> String {
    r"\\.\pipe\turbolane_ipc_v1".to_string()
}

/// 向正在运行的 TurboLane 桌面实例发送 IPC 消息
#[cfg(unix)]
pub async fn send_to_running_instance(msg: &NativeMessage) -> Result<NativeResponse, String> {
    let path = ipc_endpoint();
    let mut stream = tokio::net::UnixStream::connect(&path)
        .await
        .map_err(|e| format!("无法连接运行中的 TurboLane 实例: {e}"))?;
    write_ipc_frame(&mut stream, msg)
        .await
        .map_err(|e| format!("发送 IPC 消息失败: {e}"))?;

    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| format!("读取 IPC 响应长度失败: {e}"))?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_MESSAGE_BYTES {
        return Err("IPC 响应长度非法".to_string());
    }
    let mut body = vec![0u8; len];
    stream
        .read_exact(&mut body)
        .await
        .map_err(|e| format!("读取 IPC 响应体失败: {e}"))?;
    serde_json::from_slice(&body).map_err(|e| format!("解析 IPC 响应失败: {e}"))
}

#[cfg(windows)]
pub async fn send_to_running_instance(msg: &NativeMessage) -> Result<NativeResponse, String> {
    use tokio::net::windows::named_pipe::ClientOptions;

    let pipe_name = ipc_endpoint();
    let mut client = None;
    let mut last_err = String::new();
    for _ in 0..10 {
        match ClientOptions::new().open(&pipe_name) {
            Ok(c) => {
                client = Some(c);
                break;
            }
            Err(e) if e.raw_os_error() == Some(231) => {
                // ERROR_PIPE_BUSY: 等待服务端完成下一次管道实例切换
                last_err = e.to_string();
                tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
            }
            Err(e) => {
                return Err(format!("无法连接 Windows Named Pipe: {e}"));
            }
        }
    }
    let mut client = client.ok_or_else(|| format!("Windows Named Pipe 繁忙超时: {last_err}"))?;

    write_ipc_frame(&mut client, msg)
        .await
        .map_err(|e| format!("发送 Named Pipe 消息失败: {e}"))?;

    let mut len_buf = [0u8; 4];
    client
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| format!("读取 Named Pipe 响应长度失败: {e}"))?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_MESSAGE_BYTES {
        return Err("IPC 响应长度非法".to_string());
    }
    let mut body = vec![0u8; len];
    client
        .read_exact(&mut body)
        .await
        .map_err(|e| format!("读取 Named Pipe 响应体失败: {e}"))?;
    serde_json::from_slice(&body).map_err(|e| format!("解析 Named Pipe 响应失败: {e}"))
}

/// 启动本地单实例 IPC 服务端监听，接收浏览器扩展或 CLI 唤醒请求
#[cfg(unix)]
pub fn spawn_ipc_server<F, Fut>(handler: F) -> bool
where
    F: Fn(NativeMessage) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = NativeResponse> + Send + 'static,
{
    let rt = tauri::async_runtime::handle();
    let _guard = if tokio::runtime::Handle::try_current().is_ok() {
        None
    } else {
        Some(rt.inner().enter())
    };

    let path = ipc_endpoint();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::remove_file(&path);

    let Ok(listener) = tokio::net::UnixListener::bind(&path) else {
        return false;
    };

    let handler = std::sync::Arc::new(handler);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let h = handler.clone();
            tokio::spawn(async move {
                if let Ok(Some(msg)) = read_ipc_frame(&mut stream).await {
                    let resp = h(msg).await;
                    let _ = write_ipc_frame(&mut stream, &resp).await;
                }
            });
        }
    });
    true
}

#[cfg(windows)]
pub fn spawn_ipc_server<F, Fut>(handler: F) -> bool
where
    F: Fn(NativeMessage) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = NativeResponse> + Send + 'static,
{
    use tokio::net::windows::named_pipe::ServerOptions;

    let rt = tauri::async_runtime::handle();
    let _guard = if tokio::runtime::Handle::try_current().is_ok() {
        None
    } else {
        Some(rt.inner().enter())
    };

    let pipe_name = ipc_endpoint();
    let Ok(mut server) = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&pipe_name)
    else {
        return false;
    };

    let handler = std::sync::Arc::new(handler);
    tokio::spawn(async move {
        loop {
            if server.connect().await.is_err() {
                break;
            }
            let connected = server;
            let Ok(next_server) = ServerOptions::new().create(&pipe_name) else {
                break;
            };
            server = next_server;

            let h = handler.clone();
            tokio::spawn(async move {
                let mut stream = connected;
                if let Ok(Some(msg)) = read_ipc_frame(&mut stream).await {
                    let resp = h(msg).await;
                    let _ = write_ipc_frame(&mut stream, &resp).await;
                }
            });
        }
    });
    true
}

/// `--native-host` 入口：以 stdio 模式与浏览器扩展通信，并将任务转发给桌面端（未启动时自动拉起）
pub fn run_native_host_stdio() -> i32 {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => return 1,
    };

    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();

    while let Ok(Some(msg)) = read_native_frame(&mut stdin) {
        let resp = rt.block_on(async { forward_or_wakeup(&msg).await });
        if write_native_frame(&mut stdout, &resp).is_err() {
            break;
        }
    }

    0
}

async fn forward_or_wakeup(msg: &NativeMessage) -> NativeResponse {
    // 直接尝试投递给已运行的 GUI 实例
    if let Ok(resp) = send_to_running_instance(msg).await {
        return resp;
    }

    // PING 在主程序未运行时也能快速回复（表明 Native Host 正常，但客户端待唤醒）
    if msg.msg_type == "PING" {
        return NativeResponse {
            ok: true,
            resp_type: "PONG".to_string(),
            message: Some("Native Host 就绪（桌面端未运行，推送任务时将自动唤醒）".to_string()),
            data: Some(serde_json::json!({
                "appRunning": false,
                "version": env!("CARGO_PKG_VERSION"),
            })),
        };
    }

    // 尝试自动拉起 TurboLane 桌面端进程并重试投递
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
        for _ in 0..20 {
            tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
            if let Ok(resp) = send_to_running_instance(msg).await {
                return resp;
            }
        }
    }

    NativeResponse {
        ok: false,
        resp_type: "ERROR".to_string(),
        message: Some("无法连接或自动唤醒 TurboLane 桌面端".to_string()),
        data: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_native_messaging_frame_roundtrip() {
        let msg = NativeMessage {
            version: 1,
            msg_type: "ADD_TASK".into(),
            payload: serde_json::json!({
                "kind": "http",
                "url": "https://example.com/archive.zip",
                "filename": "archive.zip"
            }),
        };

        let raw_json = serde_json::to_vec(&msg).unwrap();
        let mut wire = Vec::new();
        wire.extend_from_slice(&(raw_json.len() as u32).to_le_bytes());
        wire.extend_from_slice(&raw_json);

        let mut cursor = Cursor::new(wire);
        let decoded = read_native_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(decoded.version, 1);
        assert_eq!(decoded.msg_type, "ADD_TASK");
        assert_eq!(decoded.payload["filename"], "archive.zip");
    }
}
