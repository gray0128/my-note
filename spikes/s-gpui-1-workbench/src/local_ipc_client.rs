use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::protocol::ValidatedTicketUrl;

const IPC_TIMEOUT: Duration = Duration::from_secs(3);

/// Minimal, store-free IPC client aligned with `crates/mynote-cli/src/local_ipc.rs`.
///
/// Only performs `Ping` and `OpenTicket`; NEVER opens SQLite or initializes a database.
#[derive(Debug, Clone)]
pub struct PingReply {
    pub version: Option<String>,
    pub pid: Option<u32>,
    pub port: u16,
}

#[derive(Debug, Clone)]
pub enum IpcError {
    DaemonUnavailable {
        socket_path: PathBuf,
        guidance: String,
    },
    Protocol(String),
    Rejected {
        code: String,
        message: String,
    },
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DaemonUnavailable {
                socket_path,
                guidance,
            } => write!(
                f,
                "本机 Daemon 未运行（{}）。{}",
                socket_path.display(),
                guidance
            ),
            Self::Protocol(msg) => write!(f, "本地 IPC 协议错误：{msg}"),
            Self::Rejected { code, message } => write!(f, "Daemon 拒绝 IPC 请求 [{code}]：{message}"),
        }
    }
}

impl std::error::Error for IpcError {}

#[derive(Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum MinimalIpcRequest {
    Ping,
    OpenTicket,
}

#[derive(Deserialize)]
struct MinimalIpcErrorPayload {
    code: String,
    message: String,
}

#[derive(Deserialize)]
struct MinimalIpcResponse {
    ok: bool,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    error: Option<MinimalIpcErrorPayload>,
}

#[cfg(unix)]
fn current_uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    if let Ok(uid_s) = std::env::var("UID") {
        if let Ok(u) = uid_s.parse::<u32>() {
            return u;
        }
    }
    if let Ok(meta) = std::fs::metadata("/proc/self") {
        return meta.uid();
    }
    if let Some(home) = std::env::var_os("HOME") {
        if let Ok(meta) = std::fs::metadata(home) {
            return meta.uid();
        }
    }
    0
}

/// Resolve the Unix domain socket path identically to `mynote_cli::local_ipc::socket_path_for`.
pub fn socket_path_for(data_dir: &Path) -> PathBuf {
    let s = data_dir.to_string_lossy();
    let is_custom = std::env::var("MYNOTE_DATA_DIR").is_ok()
        || s.starts_with("/tmp/")
        || s.contains("/.tmp")
        || data_dir.starts_with(std::env::temp_dir());
    let candidate = if !is_custom {
        #[cfg(target_os = "linux")]
        {
            if let Ok(xdg_rt) = std::env::var("XDG_RUNTIME_DIR") {
                if !xdg_rt.trim().is_empty() {
                    PathBuf::from(xdg_rt).join("mynote").join("daemon.sock")
                } else {
                    data_dir.join("daemon.sock")
                }
            } else {
                data_dir.join("daemon.sock")
            }
        }
        #[cfg(target_os = "macos")]
        {
            data_dir.join("run").join("daemon.sock")
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            data_dir.join("daemon.sock")
        }
    } else {
        data_dir.join("daemon.sock")
    };

    if candidate.as_os_str().len() >= 96 {
        let mut h = Sha256::new();
        h.update(data_dir.to_string_lossy().as_bytes());
        let digest = h.finalize();
        let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        #[cfg(unix)]
        {
            if let Ok(xdg_rt) = std::env::var("XDG_RUNTIME_DIR") {
                let xdg = xdg_rt.trim();
                if !xdg.is_empty() && xdg.len() < 64 {
                    return PathBuf::from(xdg).join("mn").join(format!("{hex}.sock"));
                }
            }
            return PathBuf::from("/tmp")
                .join(format!("mn-{}", current_uid()))
                .join(format!("{hex}.sock"));
        }
        #[cfg(not(unix))]
        {
            return std::env::temp_dir().join(format!("mn-{hex}.sock"));
        }
    }
    candidate
}

#[cfg(unix)]
fn send_ipc_request(data_dir: &Path, req: &MinimalIpcRequest) -> Result<MinimalIpcResponse, IpcError> {
    use std::os::unix::net::UnixStream;

    let socket_path = socket_path_for(data_dir);
    let mut stream = UnixStream::connect(&socket_path).map_err(|_| IpcError::DaemonUnavailable {
        socket_path: socket_path.clone(),
        guidance: "请先运行 `mynote daemon`（客户端不会自动初始化数据库），然后点击重试。"
            .to_string(),
    })?;
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));

    let mut line = serde_json::to_string(req).map_err(|e| IpcError::Protocol(e.to_string()))?;
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .map_err(|e| IpcError::Protocol(format!("写入 IPC 失败: {e}")))?;
    stream
        .flush()
        .map_err(|e| IpcError::Protocol(format!("刷新 IPC 失败: {e}")))?;

    let mut reader = BufReader::new(stream);
    let mut reply_line = String::new();
    let n = reader
        .read_line(&mut reply_line)
        .map_err(|e| IpcError::Protocol(format!("读取 IPC 响应失败: {e}")))?;
    if n == 0 {
        return Err(IpcError::Protocol("Daemon 关闭了 IPC 连接".to_string()));
    }
    let resp: MinimalIpcResponse = serde_json::from_str(reply_line.trim())
        .map_err(|e| IpcError::Protocol(format!("解析 IPC 响应 JSON 失败: {e}")))?;
    if !resp.ok {
        if let Some(err) = resp.error {
            return Err(IpcError::Rejected {
                code: err.code,
                message: err.message,
            });
        }
        return Err(IpcError::Protocol("Daemon 返回 ok=false 但未携带错误信息".to_string()));
    }
    Ok(resp)
}

#[cfg(not(unix))]
fn send_ipc_request(_data_dir: &Path, _req: &MinimalIpcRequest) -> Result<MinimalIpcResponse, IpcError> {
    Err(IpcError::Protocol(
        "阶段 B 探针当前仅启用 Unix 域套接字客户端（Windows Named Pipe 留待阶段 D 平台验收接入）"
            .to_string(),
    ))
}

/// Probe whether the local Daemon is running and retrieve its HTTP port.
pub fn ping(data_dir: &Path) -> Result<PingReply, IpcError> {
    let resp = send_ipc_request(data_dir, &MinimalIpcRequest::Ping)?;
    let port = resp
        .port
        .ok_or_else(|| IpcError::Protocol("Ping 响应缺少 port 字段".to_string()))?;
    Ok(PingReply {
        version: resp.version,
        pid: resp.pid,
        port,
    })
}

/// Request a one-time SEC-05 login ticket URL and strictly validate its scheme/host/port/path.
pub fn open_ticket(data_dir: &Path) -> Result<ValidatedTicketUrl, IpcError> {
    let resp = send_ipc_request(data_dir, &MinimalIpcRequest::OpenTicket)?;
    let raw_url = resp
        .url
        .ok_or_else(|| IpcError::Protocol("OpenTicket 响应缺少 url 字段".to_string()))?;
    ValidatedTicketUrl::parse(&raw_url).map_err(IpcError::Protocol)
}
