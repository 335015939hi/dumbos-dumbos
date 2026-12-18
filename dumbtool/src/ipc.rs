use crate::events::Event;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

pub const IPC_VERSION: u16 = 3;
const MAX_FRAME_SIZE: usize = 256 * 1024 * 1024;
static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeTarget {
    pub code: String,
    pub user: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum PayloadCommand {
    Ok,
    InstallThis { apk_data: Vec<u8> },
    FileExport,
    FileImport,
    SingBoxAdd { name: String, config_data: Vec<u8> },
    SingBoxDel { name: String },
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Command {
    OpenTcp { user: String },
    CloseTcp { user: String },
    ListTcp,
    ListConnections,
    New { targets: Vec<CodeTarget> },
    GetCommand { targets: Vec<CodeTarget> },
    SetCommandRaw { targets: Vec<CodeTarget>, command: String },
    GetData { targets: Vec<CodeTarget> },
    SetData { targets: Vec<CodeTarget>, data: Vec<u8> },
    GetExpiryRaw { targets: Vec<CodeTarget> },
    SetExpiryRaw { targets: Vec<CodeTarget>, expiry: String },
    GetExpiry { targets: Vec<CodeTarget> },
    Sign { targets: Vec<CodeTarget>, key: String },
    Verify { targets: Vec<CodeTarget>, key: String },
    CommandSet { targets: Vec<CodeTarget>, command: PayloadCommand },
    CreateUsers { users: Vec<String> },
    Events { clear: bool },
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ResponseData {
    Ok,
    Lines(Vec<String>),
    Bytes(Vec<u8>),
    Events(Vec<Event>),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub version: u16,
    pub request_id: u64,
    pub command: Command,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub version: u16,
    pub request_id: u64,
    pub result: std::result::Result<ResponseData, String>,
}

pub fn default_socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("dumbserver.sock");
    }
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("dumbos").join("dumbserver.sock");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home)
            .join(".local")
            .join("state")
            .join("dumbos")
            .join("dumbserver.sock");
    }
    PathBuf::from(format!(
        "/tmp/dumbserver-{}.sock",
        unsafe { libc::geteuid() }
    ))
}

pub async fn read_frame<T: DeserializeOwned>(stream: &mut UnixStream) -> Result<T> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await?;
    let len = u32::from_be_bytes(header) as usize;
    ensure!(len <= MAX_FRAME_SIZE, "IPC frame is too large ({len} bytes)");
    let mut data = vec![0u8; len];
    stream.read_exact(&mut data).await?;
    postcard::from_bytes(&data).context("failed to deserialize IPC frame")
}

pub async fn write_frame<T: Serialize>(stream: &mut UnixStream, value: &T) -> Result<()> {
    let data = postcard::to_stdvec(value).context("failed to serialize IPC frame")?;
    ensure!(
        data.len() <= MAX_FRAME_SIZE && data.len() <= u32::MAX as usize,
        "IPC frame is too large ({} bytes)",
        data.len()
    );
    stream.write_all(&(data.len() as u32).to_be_bytes()).await?;
    stream.write_all(&data).await?;
    stream.flush().await?;
    Ok(())
}

pub async fn call(socket_path: &Path, command: Command) -> Result<ResponseData> {
    let mut stream = UnixStream::connect(socket_path)
        .await
        .with_context(|| format!("cannot connect to dumbserver socket {}", socket_path.display()))?;
    let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let request = Request {
        version: IPC_VERSION,
        request_id,
        command,
    };
    write_frame(&mut stream, &request).await?;
    let response: Response = read_frame(&mut stream).await?;
    ensure!(
        response.version == IPC_VERSION,
        "server returned unsupported IPC version {}",
        response.version
    );
    ensure!(response.request_id == request_id, "IPC response ID mismatch");
    response.result.map_err(anyhow::Error::msg)
}
