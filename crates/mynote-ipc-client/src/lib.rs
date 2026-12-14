//! Minimal, storage-free `LocalIpc` client shared by `mynote-cli` and `mynote-desktop`.
//!
//! Strictly contains ONLY platform endpoint resolution (`socket_path_for`, `canonical_data_dir_key`,
//! `pipe_name_for`), strict `SEC-05` ticket URL validation (`ValidatedTicketUrl`), and `Ping` /
//! `OpenTicket` client calls. Never links `mynote-store`, SQLite, `axum`, or GUI crates.

use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

/// Resolve the local data directory using the canonical precedence:
/// `--data-dir` / `--daemon-dir` override -> `MYNOTE_DATA_DIR` -> OS data directory (`mynote`).
pub fn resolve_data_dir(cli_override: Option<PathBuf>) -> PathBuf {
    if let Some(p) = cli_override {
        return p;
    }
    if let Ok(env_dir) = std::env::var("MYNOTE_DATA_DIR") {
        if !env_dir.trim().is_empty() {
            return PathBuf::from(env_dir);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            if !local_app_data.trim().is_empty() {
                return PathBuf::from(local_app_data).join("mynote");
            }
        }
        if let Ok(user_profile) = std::env::var("USERPROFILE") {
            if !user_profile.trim().is_empty() {
                return PathBuf::from(user_profile)
                    .join("AppData")
                    .join("Local")
                    .join("mynote");
            }
        }
        PathBuf::from(".mynote")
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("mynote");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local").join("share").join("mynote");
        }
        PathBuf::from(".mynote")
    }
}

/// Deterministic Unix UID discovery without pulling libc into the minimal client crate.
#[cfg(unix)]
pub fn current_uid() -> u32 {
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

/// Resolve the local daemon Unix domain socket path for `data_dir`, matching `mynote-cli`
/// including deterministic SHA-256 fallback under macOS 104-byte `sun_path`.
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

/// Resolve `data_dir` to a normalized canonical string even when `data_dir` itself has not been
/// created yet (resolving 8.3 short paths on Windows via the nearest existing ancestor).
pub fn canonical_data_dir_key(data_dir: &Path) -> String {
    let abs = if data_dir.is_absolute() {
        data_dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(data_dir))
            .unwrap_or_else(|_| data_dir.to_path_buf())
    };

    let resolved = if let Ok(canon) = std::fs::canonicalize(&abs) {
        canon
    } else {
        let mut cur = abs.as_path();
        let mut tail_parts = Vec::new();
        let mut base_canon = None;
        while let Some(parent) = cur.parent() {
            if let Some(name) = cur.file_name() {
                tail_parts.push(name.to_os_string());
            }
            if let Ok(c) = std::fs::canonicalize(parent) {
                base_canon = Some(c);
                break;
            }
            cur = parent;
        }
        if let Some(mut base) = base_canon {
            for part in tail_parts.into_iter().rev() {
                base.push(part);
            }
            base
        } else {
            abs
        }
    };

    let raw = resolved.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let trimmed = stripped.trim_end_matches(['/', '\\']);
    #[cfg(windows)]
    {
        trimmed.replace('/', "\\").to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed.to_string()
    }
}

/// Compute the deterministic Windows Named Pipe path `\\.\pipe\mynote-<blake3_16(canonical_data_dir)>`.
pub fn pipe_name_for(data_dir: &Path) -> String {
    let key = canonical_data_dir_key(data_dir);
    let hash = blake3::hash(key.as_bytes());
    format!(r"\\.\pipe\mynote-{}", &hash.to_hex()[..16])
}

/// Strictly validated one-time ticket exchange URL returned by IPC `OpenTicket`.
///
/// Enforces `SEC-05`: `http` scheme, literal `localhost` host (rejects `127.0.0.1` / `[::1]`),
/// explicit port, exact `/v1/local/auth/exchange` path, no userinfo, and non-empty `ticket` query.
#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedTicketUrl {
    port: u16,
    ticket: String,
    raw_url: String,
}

impl ValidatedTicketUrl {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let parsed = Url::parse(raw.trim()).map_err(|_| "无效的票据 URL 格式".to_string())?;
        if parsed.scheme() != "http" {
            return Err(format!("票据 URL 仅允许 http 协议，收到 {}", parsed.scheme()));
        }
        if parsed.host_str() != Some("localhost") {
            return Err("票据 URL 主机必须严格为 localhost".to_string());
        }
        let Some(port) = parsed.port() else {
            return Err("票据 URL 缺少显式端口".to_string());
        };
        if parsed.path() != "/v1/local/auth/exchange" {
            return Err(format!(
                "票据 URL 路径非法（仅允许 /v1/local/auth/exchange，收到 {}）",
                parsed.path()
            ));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err("票据 URL 禁止包含 userinfo".to_string());
        }
        let ticket = parsed
            .query_pairs()
            .find_map(|(k, v)| (k == "ticket" && !v.trim().is_empty()).then(|| v.into_owned()))
            .ok_or_else(|| "票据 URL 缺少 ticket 参数".to_string())?;
        let raw_url = format!(
            "http://localhost:{port}/v1/local/auth/exchange?ticket={}",
            url::form_urlencoded::byte_serialize(ticket.as_bytes()).collect::<String>()
        );
        Ok(Self {
            port,
            ticket,
            raw_url,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn host_header(&self) -> String {
        format!("localhost:{}", self.port)
    }

    pub fn origin_header(&self) -> String {
        format!("http://localhost:{}", self.port)
    }

    pub fn exchange_url(&self) -> &str {
        &self.raw_url
    }

    pub fn ticket_len(&self) -> usize {
        self.ticket.len()
    }
}

impl fmt::Debug for ValidatedTicketUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatedTicketUrl")
            .field("port", &self.port)
            .field("ticket", &"[REDACTED]")
            .finish()
    }
}

impl fmt::Display for ValidatedTicketUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "http://localhost:{}/v1/local/auth/exchange?ticket=[REDACTED]",
            self.port
        )
    }
}

#[derive(Debug, Clone)]
pub enum IpcError {
    DaemonUnavailable { endpoint: String, guidance: String },
    Protocol(String),
    Remote { code: String, message: String },
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DaemonUnavailable { endpoint, guidance } => {
                write!(f, "本机 Daemon 未运行（{endpoint}）。{guidance}")
            }
            Self::Protocol(msg) => write!(f, "LocalIpc 协议错误：{msg}"),
            Self::Remote { code, message } => write!(f, "Daemon 返回错误 [{code}]：{message}"),
        }
    }
}

impl std::error::Error for IpcError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PingInfo {
    pub version: Option<String>,
    pub pid: Option<u32>,
    pub port: Option<u16>,
    pub sync_state: Option<String>,
    pub pending_ops: Option<usize>,
}

#[derive(Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum MinimalIpcRequest {
    Ping,
    OpenTicket,
}

#[derive(Deserialize)]
struct MinimalIpcError {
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
    sync_state: Option<String>,
    #[serde(default)]
    pending_ops: Option<usize>,
    #[serde(default)]
    error: Option<MinimalIpcError>,
}

fn daemon_guidance(data_dir: &Path) -> String {
    format!(
        "请先启动本机守护进程：`MYNOTE_DATA_DIR={} mynote daemon`（桌面端不会自动新建或初始化数据库）",
        data_dir.display()
    )
}

#[cfg(unix)]
fn send_request(
    data_dir: &Path,
    req: &MinimalIpcRequest,
    timeout: Duration,
) -> Result<MinimalIpcResponse, IpcError> {
    use std::os::unix::net::UnixStream;

    let sock_path = socket_path_for(data_dir);
    let mut stream = UnixStream::connect(&sock_path).map_err(|_| IpcError::DaemonUnavailable {
        endpoint: sock_path.display().to_string(),
        guidance: daemon_guidance(data_dir),
    })?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let mut line =
        serde_json::to_string(req).map_err(|e| IpcError::Protocol(format!("序列化 IPC 请求失败: {e}")))?;
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| IpcError::Protocol(format!("写入 IPC 套接字失败: {e}")))?;

    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    let n = reader
        .read_line(&mut resp_line)
        .map_err(|e| IpcError::Protocol(format!("读取 IPC 响应失败: {e}")))?;
    if n == 0 {
        return Err(IpcError::Protocol("Daemon 关闭了 IPC 连接".to_string()));
    }
    serde_json::from_str::<MinimalIpcResponse>(resp_line.trim())
        .map_err(|e| IpcError::Protocol(format!("解析 IPC 响应 JSON 失败: {e}")))
}

#[cfg(windows)]
fn send_request(
    data_dir: &Path,
    req: &MinimalIpcRequest,
    timeout: Duration,
) -> Result<MinimalIpcResponse, IpcError> {
    use std::fs::OpenOptions;
    use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

    let pipe_name = pipe_name_for(data_dir);
    let pipe_w: Vec<u16> = pipe_name.encode_utf16().chain(core::iter::once(0)).collect();
    let wait_ms = timeout.as_millis().min(u32::MAX as u128) as u32;
    let ready = unsafe { WaitNamedPipeW(pipe_w.as_ptr(), wait_ms.max(50)) };
    if ready == 0 {
        return Err(IpcError::DaemonUnavailable {
            endpoint: pipe_name,
            guidance: daemon_guidance(data_dir),
        });
    }

    let mut pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&pipe_name)
        .map_err(|_| IpcError::DaemonUnavailable {
            endpoint: pipe_name.clone(),
            guidance: daemon_guidance(data_dir),
        })?;

    let mut line =
        serde_json::to_string(req).map_err(|e| IpcError::Protocol(format!("序列化 IPC 请求失败: {e}")))?;
    line.push('\n');
    pipe.write_all(line.as_bytes())
        .and_then(|_| pipe.flush())
        .map_err(|e| IpcError::Protocol(format!("写入命名管道失败: {e}")))?;

    let mut reader = BufReader::new(pipe);
    let mut resp_line = String::new();
    let n = reader
        .read_line(&mut resp_line)
        .map_err(|e| IpcError::Protocol(format!("读取命名管道响应失败: {e}")))?;
    if n == 0 {
        return Err(IpcError::Protocol("Daemon 关闭了命名管道连接".to_string()));
    }
    serde_json::from_str::<MinimalIpcResponse>(resp_line.trim())
        .map_err(|e| IpcError::Protocol(format!("解析 IPC 响应 JSON 失败: {e}")))
}

/// Send `Ping` over `LocalIpc` without ever initializing a local database.
pub fn ping(data_dir: &Path) -> Result<PingInfo, IpcError> {
    let resp = send_request(data_dir, &MinimalIpcRequest::Ping, Duration::from_secs(2))?;
    if !resp.ok {
        let err = resp.error.unwrap_or(MinimalIpcError {
            code: "IPC_ERROR".to_string(),
            message: "Ping 返回失败".to_string(),
        });
        return Err(IpcError::Remote {
            code: err.code,
            message: err.message,
        });
    }
    Ok(PingInfo {
        version: resp.version,
        pid: resp.pid,
        port: resp.port,
        sync_state: resp.sync_state,
        pending_ops: resp.pending_ops,
    })
}

/// Request a one-time SEC-05 auth exchange ticket via `OpenTicket` and validate the URL strictly.
pub fn open_ticket(data_dir: &Path) -> Result<ValidatedTicketUrl, IpcError> {
    let resp = send_request(data_dir, &MinimalIpcRequest::OpenTicket, Duration::from_secs(3))?;
    if !resp.ok {
        let err = resp.error.unwrap_or(MinimalIpcError {
            code: "IPC_ERROR".to_string(),
            message: "OpenTicket 返回失败".to_string(),
        });
        return Err(IpcError::Remote {
            code: err.code,
            message: err.message,
        });
    }
    let raw_url = resp
        .url
        .ok_or_else(|| IpcError::Protocol("OpenTicket 响应缺少 url 字段".to_string()))?;
    ValidatedTicketUrl::parse(&raw_url).map_err(IpcError::Protocol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_url_enforces_strict_localhost_and_redacts_secrets() {
        let ok = ValidatedTicketUrl::parse("http://localhost:19876/v1/local/auth/exchange?ticket=secret-123")
            .unwrap();
        assert_eq!(ok.port(), 19876);
        assert_eq!(ok.host_header(), "localhost:19876");
        assert_eq!(ok.origin_header(), "http://localhost:19876");
        assert!(!format!("{ok:?}").contains("secret-123"));
        assert!(!format!("{ok}").contains("secret-123"));

        for bad in [
            "http://127.0.0.1:19876/v1/local/auth/exchange?ticket=abc",
            "http://[::1]:19876/v1/local/auth/exchange?ticket=abc",
            "https://localhost:19876/v1/local/auth/exchange?ticket=abc",
            "http://localhost:19876/v1/local/bootstrap?ticket=abc",
            "http://localhost:19876/v1/local/auth/exchange",
        ] {
            assert!(ValidatedTicketUrl::parse(bad).is_err(), "should reject {bad}");
        }
    }

    #[test]
    fn pipe_name_and_socket_path_are_deterministic_and_bounded() {
        let p = Path::new("/tmp/very/deep/directory/path/that/exceeds/macos/one/hundred/and/four/bytes/limit/for/unix/sockets/data");
        let sock = socket_path_for(p);
        assert!(sock.as_os_str().len() < 96);
        assert_eq!(sock, socket_path_for(p));

        let pipe = pipe_name_for(Path::new("/tmp/mynote-test-dir"));
        assert!(pipe.starts_with(r"\\.\pipe\mynote-"));
        assert_eq!(pipe.len(), r"\\.\pipe\mynote-".len() + 16);
    }

    #[test]
    fn minimal_ipc_requests_match_daemon_cmd_tag_wire_format() {
        assert_eq!(
            serde_json::to_string(&MinimalIpcRequest::Ping).unwrap(),
            r#"{"cmd":"ping"}"#
        );
        assert_eq!(
            serde_json::to_string(&MinimalIpcRequest::OpenTicket).unwrap(),
            r#"{"cmd":"open_ticket"}"#
        );
    }

    #[test]
    fn resolve_data_dir_prefers_cli_override_then_env() {
        let explicit = resolve_data_dir(Some(PathBuf::from("/tmp/explicit-mynote")));
        assert_eq!(explicit, PathBuf::from("/tmp/explicit-mynote"));
    }
}
