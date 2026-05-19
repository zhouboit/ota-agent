pub mod frame;

use frame::{decode_frame, encode_frame, IpcError, IpcFrame};
use std::path::Path;
use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tracing;

#[derive(Debug, Error)]
pub enum IpcServerError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("IPC frame error: {0}")]
    Frame(#[from] IpcError),
    #[error("channel send error")]
    SendError,
}

pub fn ipc_socket_path() -> String {
    #[cfg(target_os = "windows")]
    {
        r"\\.\pipe\ota-agent-ipc".to_string()
    }
    #[cfg(not(target_os = "windows"))]
    {
        "/var/run/ota-agent/ota.sock".to_string()
    }
}

/// Connect to the IPC server as a client
pub async fn connect_ipc_client() -> Result<mpsc::Receiver<IpcFrame>, IpcServerError> {
    let addr = ipc_socket_path();

    #[cfg(unix)]
    {
        let stream = tokio::net::UnixStream::connect(&addr).await?;
        let (reader, _writer) = stream.into_split();
        let (tx, rx) = mpsc::channel::<IpcFrame>(64);
        tokio::spawn(async move {
            let mut reader = reader;
            loop {
                match decode_frame(&mut reader).await {
                    Ok(frame) => {
                        if tx.send(frame).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "IPC read error");
                        break;
                    }
                }
            }
        });
        Ok(rx)
    }
    #[cfg(not(unix))]
    {
        Err(IpcServerError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "IPC not supported on this platform",
        )))
    }
}

/// Spawn the IPC server (Core side) that accepts UI connections
pub async fn spawn_ipc_server(
    frame_tx: mpsc::Sender<IpcFrame>,
) -> Result<(), IpcServerError> {
    let addr = ipc_socket_path();

    #[cfg(unix)]
    {
        let path = Path::new(&addr);
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let listener = tokio::net::UnixListener::bind(&addr)?;
        tracing::info!("IPC server listening on {}", addr);

        loop {
            let (stream, _) = listener.accept().await?;
            let frame_tx = frame_tx.clone();

            tokio::spawn(async move {
                if let Err(e) = handle_ipc_connection(stream, frame_tx).await {
                    tracing::error!(error = %e, "IPC connection error");
                }
            });
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (addr, frame_tx);
        Err(IpcServerError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "IPC not supported on this platform",
        )))
    }
}

async fn handle_ipc_connection(
    stream: tokio::net::UnixStream,
    frame_tx: mpsc::Sender<IpcFrame>,
) -> Result<(), IpcServerError> {
    let (reader, writer) = stream.into_split();
    let mut reader = reader;
    let mut writer = writer;

    loop {
        match decode_frame(&mut reader).await {
            Ok(frame) => {
                // Echo Pong for Ping
                if matches!(frame, IpcFrame::Ping) {
                    let pong_bytes = encode_frame(&IpcFrame::Pong)?;
                    writer.write_all(&pong_bytes).await?;
                }
                // Forward business data
                if frame_tx.send(frame).await.is_err() {
                    break;
                }
            }
            Err(e) => {
                return Err(e.into());
            }
        }
    }

    Ok(())
}

/// Send a frame over an existing Unix stream (used by client to send Ping)
pub async fn send_frame_to_server(frame: &IpcFrame) -> Result<(), IpcServerError> {
    let addr = ipc_socket_path();
    let bytes = encode_frame(frame)?;

    #[cfg(unix)]
    {
        let mut stream = tokio::net::UnixStream::connect(&addr).await?;
        stream.write_all(&bytes).await?;
        stream.shutdown().await?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (addr, bytes);
        Err(IpcServerError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "IPC not supported on this platform",
        )))
    }
}
