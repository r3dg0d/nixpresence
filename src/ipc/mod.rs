//! Unix socket IPC for status set/clear and control.
use crate::config::IpcConfig;
use anyhow::{Context, Result};
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, Semaphore};
use tokio::time::timeout;
use tracing::{debug, warn};

const MAX_COMMAND_BYTES: usize = 4096;
const MAX_REPLY_BYTES: usize = 16;
const MAX_CLIENTS: usize = 32;
const IO_TIMEOUT: Duration = Duration::from_secs(5);

pub fn socket_path(config: &IpcConfig) -> PathBuf {
    config
        .socket
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(crate::util::ipc_socket_path)
}

#[derive(Debug, Clone)]
pub enum IpcCommand {
    SetStatus(String),
    ClearStatus,
    SetProfile(String),
    Ping,
    Shutdown,
}

pub struct IpcServer {
    listener: UnixListener,
    _owned_path: OwnedSocketPath,
    tx: mpsc::Sender<IpcCommand>,
}

struct OwnedSocketPath {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Drop for OwnedSocketPath {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.path).is_ok_and(|metadata| {
            metadata.file_type().is_socket()
                && metadata.dev() == self.dev
                && metadata.ino() == self.ino
        }) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl IpcServer {
    pub fn bind(path: PathBuf, tx: mpsc::Sender<IpcCommand>) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|part| !part.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create IPC directory {}", parent.display()))?;
        }
        // Bind without unlinking. A live server, a stale socket, and a regular
        // file all belong to someone else until an operator verifies otherwise.
        let listener = UnixListener::bind(&path).map_err(|error| {
            if error.kind() == io::ErrorKind::AddrInUse {
                anyhow::anyhow!("control socket already exists: {}", path.display())
            } else {
                anyhow::Error::new(error).context(format!("bind IPC {}", path.display()))
            }
        })?;
        let metadata = std::fs::symlink_metadata(&path)
            .with_context(|| format!("inspect bound IPC path {}", path.display()))?;
        anyhow::ensure!(
            metadata.file_type().is_socket(),
            "bound IPC path was replaced"
        );
        let owned_path = OwnedSocketPath {
            path,
            dev: metadata.dev(),
            ino: metadata.ino(),
        };
        std::fs::set_permissions(&owned_path.path, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("restrict IPC permissions {}", owned_path.path.display()))?;
        Ok(Self {
            listener,
            _owned_path: owned_path,
            tx,
        })
    }

    pub async fn serve(self) -> Result<()> {
        let clients = Arc::new(Semaphore::new(MAX_CLIENTS));
        loop {
            let (stream, _) = self.listener.accept().await?;
            let Ok(permit) = clients.clone().try_acquire_owned() else {
                continue;
            };
            let tx = self.tx.clone();
            tokio::spawn(async move {
                let _permit = permit;
                if let Err(e) = handle_client(stream, tx).await {
                    debug!("IPC client: {e}");
                }
            });
        }
    }
}

async fn read_frame<'a>(
    reader: &mut (impl AsyncBufRead + Unpin),
    buffer: &'a mut Vec<u8>,
    limit: usize,
) -> io::Result<Option<&'a str>> {
    buffer.clear();
    // Reserve room for CRLF while keeping an unterminated frame bounded.
    let size = reader
        .take((limit + 2) as u64)
        .read_until(b'\n', buffer)
        .await?;
    if size == 0 {
        return Ok(None);
    }
    let frame = buffer
        .strip_suffix(b"\n")
        .map_or(buffer.as_slice(), |line| {
            line.strip_suffix(b"\r").unwrap_or(line)
        });
    if frame.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "IPC frame is too long",
        ));
    }
    std::str::from_utf8(frame)
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "IPC frame is not UTF-8"))
}

async fn handle_client(stream: UnixStream, tx: mpsc::Sender<IpcCommand>) -> Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut buffer = Vec::new();
    loop {
        let line = match timeout(
            IO_TIMEOUT,
            read_frame(&mut reader, &mut buffer, MAX_COMMAND_BYTES),
        )
        .await
        {
            Ok(Ok(Some(line))) => line.trim(),
            Ok(Ok(None)) | Err(_) => break,
            Ok(Err(error)) if error.kind() == io::ErrorKind::InvalidData => {
                timeout(IO_TIMEOUT, writer.write_all(b"error\n")).await??;
                break;
            }
            Ok(Err(error)) => return Err(error.into()),
        };
        if line.is_empty() {
            continue;
        }
        match parse_command(line) {
            Ok(cmd) => {
                let Ok(Ok(permit)) = timeout(IO_TIMEOUT, tx.reserve()).await else {
                    timeout(IO_TIMEOUT, writer.write_all(b"error\n")).await??;
                    break;
                };
                // Reserve queue space first, but deliver the receipt before a
                // shutdown command can tear down this task and its stream.
                timeout(IO_TIMEOUT, writer.write_all(b"ok\n")).await??;
                permit.send(cmd);
            }
            Err(_) => {
                warn!("IPC rejected an invalid command");
                timeout(IO_TIMEOUT, writer.write_all(b"error\n")).await??;
            }
        }
    }
    Ok(())
}

pub fn parse_command(line: &str) -> Result<IpcCommand> {
    let mut parts = line.splitn(2, ' ');
    let cmd = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").to_string();
    Ok(match cmd {
        "ping" => IpcCommand::Ping,
        "shutdown" | "quit" => IpcCommand::Shutdown,
        "clear" | "status-clear" => IpcCommand::ClearStatus,
        "status" | "set" => {
            if rest.is_empty() {
                anyhow::bail!("status requires message");
            }
            IpcCommand::SetStatus(rest)
        }
        "profile" => {
            if rest.is_empty() {
                anyhow::bail!("profile requires name");
            }
            IpcCommand::SetProfile(rest)
        }
        other => anyhow::bail!("unknown command: {other}"),
    })
}

pub async fn send_ipc(path: &Path, line: &str) -> Result<String> {
    anyhow::ensure!(
        line.len() <= MAX_COMMAND_BYTES,
        "IPC command exceeds {MAX_COMMAND_BYTES} bytes"
    );
    anyhow::ensure!(!line.contains(['\r', '\n']), "IPC command must be one line");
    timeout(IO_TIMEOUT, async {
        let stream = UnixStream::connect(path)
            .await
            .with_context(|| format!("connect {}", path.display()))?;
        let (reader, mut writer) = stream.into_split();
        writer.write_all(format!("{line}\n").as_bytes()).await?;
        writer.shutdown().await?;
        let mut reader = BufReader::new(reader);
        match read_frame(&mut reader, &mut Vec::new(), MAX_REPLY_BYTES).await? {
            Some("ok") => Ok("ok".to_string()),
            Some("error") => anyhow::bail!("daemon rejected IPC request"),
            _ => anyhow::bail!("daemon returned no valid IPC reply"),
        }
    })
    .await
    .context("IPC request timed out")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_preserve_boundaries_and_bound_unterminated_input() {
        let mut bytes = &b"ping\r\nclear\nstatus done"[..];
        let mut reader = BufReader::with_capacity(3, &mut bytes);
        let mut buffer = Vec::new();
        for expected in ["ping", "clear", "status done"] {
            assert_eq!(
                read_frame(&mut reader, &mut buffer, 11).await.unwrap(),
                Some(expected)
            );
        }
        assert!(read_frame(&mut reader, &mut buffer, 11)
            .await
            .unwrap()
            .is_none());

        let mut long = BufReader::new(&b"abcdefghijklmnopqrstuvw"[..]);
        assert_eq!(
            read_frame(&mut long, &mut buffer, 11)
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(buffer.len(), 13);
    }

    #[test]
    fn parse_ok() {
        match parse_command("status hello world").unwrap() {
            IpcCommand::SetStatus(s) => assert_eq!(s, "hello world"),
            _ => panic!(),
        }
        assert!(matches!(
            parse_command("clear").unwrap(),
            IpcCommand::ClearStatus
        ));
    }
}
