use bytes::{BufMut, BytesMut};
use serde::{Deserialize, Serialize};
use std::io;
use thiserror::Error;
use tokio::io::AsyncReadExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameType {
    Ping = 0,
    Pong = 1,
    BusinessData = 2,
}

impl TryFrom<u8> for FrameType {
    type Error = IpcError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(FrameType::Ping),
            1 => Ok(FrameType::Pong),
            2 => Ok(FrameType::BusinessData),
            _ => Err(IpcError::UnknownFrameType(value)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BusinessPayload {
    #[serde(rename = "type")]
    pub msg_type: String,
    pub data: serde_json::Value,
}

#[derive(Debug, Clone)]
pub enum IpcFrame {
    Ping,
    Pong,
    BusinessData(BusinessPayload),
}

impl IpcFrame {
    pub fn frame_type(&self) -> FrameType {
        match self {
            IpcFrame::Ping => FrameType::Ping,
            IpcFrame::Pong => FrameType::Pong,
            IpcFrame::BusinessData(_) => FrameType::BusinessData,
        }
    }

    pub fn entering_maintenance() -> Self {
        IpcFrame::BusinessData(BusinessPayload {
            msg_type: "EnteringMaintenance".to_string(),
            data: serde_json::Value::Null,
        })
    }

    pub fn status_update(status: serde_json::Value) -> Self {
        IpcFrame::BusinessData(BusinessPayload {
            msg_type: "StatusUpdate".to_string(),
            data: status,
        })
    }
}

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("IO error: {0}")]
    Io(#[from] io::Error),
    #[error("unknown frame type: {0}")]
    UnknownFrameType(u8),
    #[error("invalid frame: {0}")]
    InvalidFrame(String),
    #[error("JSON error: {0}")]
    Serde(#[from] serde_json::Error),
}

const MAX_FRAME_SIZE: usize = 64 * 1024; // 64KB

/// Encode an IpcFrame into bytes: [4 bytes len (big-endian)][1 byte type][payload]
pub fn encode_frame(frame: &IpcFrame) -> Result<Vec<u8>, IpcError> {
    let mut buf = BytesMut::with_capacity(5);
    buf.put_u32(0); // placeholder for length
    buf.put_u8(frame.frame_type() as u8);

    match frame {
        IpcFrame::Ping | IpcFrame::Pong => {}
        IpcFrame::BusinessData(payload) => {
            let json = serde_json::to_vec(payload)?;
            if buf.len() + json.len() > MAX_FRAME_SIZE {
                return Err(IpcError::InvalidFrame("frame too large".into()));
            }
            buf.extend_from_slice(&json);
        }
    }

    let len = (buf.len() - 5) as u32;
    buf[0..4].copy_from_slice(&len.to_be_bytes());

    Ok(buf.freeze().to_vec())
}

/// Decode an IpcFrame from a reader
pub async fn decode_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<IpcFrame, IpcError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let payload_len = u32::from_be_bytes(len_buf) as usize;

    if payload_len > MAX_FRAME_SIZE - 1 {
        return Err(IpcError::InvalidFrame(format!(
            "payload too large: {} bytes",
            payload_len
        )));
    }

    let mut type_buf = [0u8; 1];
    reader.read_exact(&mut type_buf).await?;
    let frame_type = FrameType::try_from(type_buf[0])?;

    match frame_type {
        FrameType::Ping => Ok(IpcFrame::Ping),
        FrameType::Pong => Ok(IpcFrame::Pong),
        FrameType::BusinessData => {
            let mut payload_buf = vec![0u8; payload_len];
            reader.read_exact(&mut payload_buf).await?;
            let payload: BusinessPayload = serde_json::from_slice(&payload_buf)?;
            Ok(IpcFrame::BusinessData(payload))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_decode_ping() {
        let frame = IpcFrame::Ping;
        let bytes = encode_frame(&frame).unwrap();
        assert_eq!(bytes.len(), 5);
        assert_eq!(bytes[4], 0); // Ping type
    }

    #[test]
    fn test_encode_decode_business_data() {
        let frame = IpcFrame::status_update(serde_json::json!({"status": "ok"}));
        let bytes = encode_frame(&frame).unwrap();
        assert!(bytes.len() > 5);
        assert_eq!(bytes[4], 2); // BusinessData type

        // Decode payload
        let payload_len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        let payload: BusinessPayload =
            serde_json::from_slice(&bytes[5..5 + payload_len]).unwrap();
        assert_eq!(payload.msg_type, "StatusUpdate");
    }

    #[test]
    fn test_unknown_frame_type() {
        let result = FrameType::try_from(99);
        assert!(result.is_err());
    }
}
