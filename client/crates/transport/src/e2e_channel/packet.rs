use crate::TransportError;
use novadesk_domain::{DisplayTopology, RemoteInputEvent, SessionScope};
use serde::{Deserialize, Serialize};

pub(crate) const CHANNEL_VIDEO: u8 = 0x01;
pub(crate) const CHANNEL_INPUT: u8 = 0x02;
pub(crate) const CHANNEL_CONTROL: u8 = 0x03;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ControlPacket {
    ScopeChanged { scope: SessionScope },
    DisplayTopology(DisplayTopology),
    RevokeControl,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputPacket {
    pub seq: u64,
    pub event: RemoteInputEvent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum E2EPacket {
    Video(Vec<u8>),
    Input(InputPacket),
    Control(ControlPacket),
}

impl E2EPacket {
    pub fn encode_payload(&self) -> Result<Vec<u8>, TransportError> {
        let mut out = Vec::with_capacity(self.estimated_encoded_len());
        self.encode_payload_into(&mut out)?;
        Ok(out)
    }

    pub(crate) fn estimated_encoded_len(&self) -> usize {
        match self {
            E2EPacket::Video(data) => 1 + data.len(),
            E2EPacket::Input(_) => 128,
            E2EPacket::Control(_) => 128,
        }
    }

    pub(crate) fn encode_payload_into(&self, dst: &mut Vec<u8>) -> Result<(), TransportError> {
        match self {
            E2EPacket::Video(data) => {
                dst.push(CHANNEL_VIDEO);
                dst.extend_from_slice(data);
                Ok(())
            }
            E2EPacket::Input(pkt) => {
                dst.push(CHANNEL_INPUT);
                serde_json::to_writer(dst, pkt)
                    .map_err(|e| TransportError::AeadError(e.to_string()))
            }
            E2EPacket::Control(ctrl) => {
                dst.push(CHANNEL_CONTROL);
                serde_json::to_writer(dst, ctrl)
                    .map_err(|e| TransportError::AeadError(e.to_string()))
            }
        }
    }

    pub fn decode_payload(raw: &[u8]) -> Result<Self, TransportError> {
        let (&tag, body) = raw
            .split_first()
            .ok_or_else(|| TransportError::AeadError("empty E2E packet".to_string()))?;
        match tag {
            CHANNEL_VIDEO => Ok(E2EPacket::Video(body.to_vec())),
            CHANNEL_INPUT => {
                let pkt: InputPacket = serde_json::from_slice(body)
                    .map_err(|e| TransportError::AeadError(e.to_string()))?;
                Ok(E2EPacket::Input(pkt))
            }
            CHANNEL_CONTROL => {
                let ctrl: ControlPacket = serde_json::from_slice(body)
                    .map_err(|e| TransportError::AeadError(e.to_string()))?;
                Ok(E2EPacket::Control(ctrl))
            }
            other => Err(TransportError::AeadError(format!(
                "unknown E2E channel tag: {other}"
            ))),
        }
    }

    /// Decodes a packet whose plaintext sits at `buf[offset..offset + len]`, reusing `buf`
    /// without allocating for `E2EPacket::Video`.
    pub(crate) fn decode_payload_in_place(
        mut buf: Vec<u8>,
        offset: usize,
        len: usize,
    ) -> Result<Self, TransportError> {
        if len == 0 {
            return Err(TransportError::AeadError("empty E2E packet".to_string()));
        }
        let tag = buf[offset];
        let body_start = offset + 1;
        let body_end = offset + len;
        match tag {
            CHANNEL_VIDEO => {
                buf.copy_within(body_start..body_end, 0);
                buf.truncate(len - 1);
                Ok(E2EPacket::Video(buf))
            }
            CHANNEL_INPUT => {
                let pkt: InputPacket = serde_json::from_slice(&buf[body_start..body_end])
                    .map_err(|e| TransportError::AeadError(e.to_string()))?;
                Ok(E2EPacket::Input(pkt))
            }
            CHANNEL_CONTROL => {
                let ctrl: ControlPacket = serde_json::from_slice(&buf[body_start..body_end])
                    .map_err(|e| TransportError::AeadError(e.to_string()))?;
                Ok(E2EPacket::Control(ctrl))
            }
            other => Err(TransportError::AeadError(format!(
                "unknown E2E channel tag: {other}"
            ))),
        }
    }
}
