use crate::direct::{read_framed, write_framed};
use crate::signaling::WsStream;
use crate::udp_punch::{UdpFrameChannel, UdpFrameReader, UdpFrameWriter};
use crate::TransportError;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, Stream, StreamExt};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{
    error::ProtocolError as WsProtocolError, Bytes, Error as WsError, Message,
};

pub(crate) const DATA_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) enum ChannelStream {
    WebSocket(Box<WsStream>),
    DirectTcp(TcpStream),
    DirectUdp(UdpFrameChannel),
}

impl ChannelStream {
    pub(crate) async fn send_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        match self {
            Self::WebSocket(ws) => ws
                .send(Message::Binary(data.into()))
                .await
                .map_err(|e| TransportError::WebSocket(e.to_string())),
            Self::DirectTcp(tcp) => write_framed(tcp, &data).await,
            Self::DirectUdp(udp) => udp.send_binary(data).await,
        }
    }

    pub(crate) async fn send_priority_binary(
        &mut self,
        data: Vec<u8>,
    ) -> Result<(), TransportError> {
        match self {
            Self::DirectUdp(udp) => udp.send_priority_binary(data).await,
            other => other.send_binary(data).await,
        }
    }

    pub(crate) async fn recv_binary(&mut self) -> Result<Vec<u8>, TransportError> {
        match self {
            Self::WebSocket(ws) => Ok(recv_ws_binary(ws.as_mut()).await?.to_vec()),
            Self::DirectTcp(tcp) => read_framed(tcp).await,
            Self::DirectUdp(udp) => udp.recv_binary().await,
        }
    }

    pub(crate) async fn close(self) -> Result<(), TransportError> {
        match self {
            Self::WebSocket(mut ws) => {
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio_tungstenite::WebSocketStream::close(ws.as_mut(), None),
                )
                .await;
                Ok(())
            }
            Self::DirectTcp(mut tcp) => {
                let _ = tcp.shutdown().await;
                Ok(())
            }
            Self::DirectUdp(udp) => udp.close().await,
        }
    }

    pub(crate) fn split(self) -> (ChannelWriter, ChannelReader) {
        match self {
            ChannelStream::WebSocket(ws) => {
                let (sink, stream) = (*ws).split();
                (
                    ChannelWriter::WebSocket(Box::new(sink)),
                    ChannelReader::WebSocket(Box::new(stream)),
                )
            }
            ChannelStream::DirectTcp(tcp) => {
                let (read_half, write_half) = tcp.into_split();
                (
                    ChannelWriter::DirectTcp(write_half),
                    ChannelReader::DirectTcp(read_half),
                )
            }
            ChannelStream::DirectUdp(udp) => {
                let (writer, reader) = udp.split();
                (
                    ChannelWriter::DirectUdp(writer),
                    ChannelReader::DirectUdp(reader),
                )
            }
        }
    }
}

pub(crate) enum ChannelWriter {
    WebSocket(Box<SplitSink<WsStream, Message>>),
    DirectTcp(OwnedWriteHalf),
    DirectUdp(UdpFrameWriter),
}

impl ChannelWriter {
    pub(crate) async fn send_frame(
        &mut self,
        frame: Vec<u8>,
        priority: bool,
    ) -> Result<(), TransportError> {
        match self {
            Self::WebSocket(sink) => {
                tokio::time::timeout(DATA_WRITE_TIMEOUT, sink.send(Message::Binary(frame.into())))
                    .await
                    .map_err(|_| TransportError::Timeout)?
                    .map_err(|e| TransportError::WebSocket(e.to_string()))
            }
            Self::DirectTcp(tcp) => {
                tokio::time::timeout(DATA_WRITE_TIMEOUT, write_framed(tcp, &frame))
                    .await
                    .map_err(|_| TransportError::Timeout)?
            }
            Self::DirectUdp(udp) => {
                if priority {
                    udp.send_priority_binary(frame).await
                } else {
                    udp.send_binary(frame).await
                }
            }
        }
    }

    pub(crate) async fn close(self) -> Result<(), TransportError> {
        match self {
            Self::WebSocket(mut sink) => {
                let _ = tokio::time::timeout(Duration::from_secs(2), sink.close()).await;
                Ok(())
            }
            Self::DirectTcp(mut tcp) => {
                let _ = tcp.shutdown().await;
                Ok(())
            }
            Self::DirectUdp(udp) => udp.close().await,
        }
    }
}

pub(crate) enum ChannelReader {
    WebSocket(Box<SplitStream<WsStream>>),
    DirectTcp(OwnedReadHalf),
    DirectUdp(UdpFrameReader),
}

pub(crate) async fn recv_ws_binary<S>(stream: &mut S) -> Result<Bytes, TransportError>
where
    S: Stream<Item = Result<Message, WsError>> + Unpin,
{
    while let Some(item) = stream.next().await {
        let msg = item.map_err(map_ws_error)?;
        match msg {
            Message::Binary(data) => return Ok(data),
            Message::Close(_) => return Err(TransportError::Closed),
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => continue,
        }
    }
    Err(TransportError::Closed)
}

pub(crate) fn map_ws_error(err: WsError) -> TransportError {
    match err {
        WsError::ConnectionClosed
        | WsError::AlreadyClosed
        | WsError::Protocol(WsProtocolError::ResetWithoutClosingHandshake) => {
            TransportError::Closed
        }
        WsError::Io(ref io_err)
            if matches!(
                io_err.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionAborted
            ) =>
        {
            TransportError::Closed
        }
        other => TransportError::WebSocket(other.to_string()),
    }
}
