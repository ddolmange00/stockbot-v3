//! Local, ACL-restricted byte pipes, physically bound to one channel each.
//! Deployment must explicitly supply distinct runtime and execd Windows SIDs.
//! ACLs authorize Windows identities, not individual processes or protocol roles.
//! CRC checks detect corruption; they do not authenticate a peer.

mod security;

pub use security::PipeIdentities;
pub use security::process_user_sid;
pub use security::{pipe_client_user_sid, pipe_owner_sid};

use std::io;
use std::marker::PhantomData;
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, PipeMode, ServerOptions,
};
use tokio::time::{Instant, timeout_at};

use crate::{Channel, ChannelKind, DecodeEvent, DecoderState, Frame, FrameDecoder, IpcError};

/// An OS failure or a refusal from the unchanged pure protocol.
#[derive(Debug, thiserror::Error)]
pub enum PipeError {
    /// Windows/stream failure. No write failure proves non-delivery.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// Invalid frame/channel/timeout.
    #[error(transparent)]
    Protocol(#[from] IpcError),
}

/// A local physical endpoint. Execution and telemetry have different suffixes
/// and types; a namespace can never substitute an arbitrary local/remote path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint<C: ChannelKind> {
    name: String,
    channel: PhantomData<C>,
}

impl<C: ChannelKind> Endpoint<C> {
    /// Namespace: 1..=64 ASCII letters, digits, hyphens or underscores.
    pub fn new(namespace: &str) -> io::Result<Self> {
        if namespace.is_empty()
            || namespace.len() > 64
            || !namespace
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid pipe namespace",
            ));
        }
        let suffix = match C::CHANNEL {
            Channel::Execution => "execution",
            Channel::Telemetry => "telemetry",
        };
        Ok(Self {
            name: format!(r"\\.\pipe\stock-ipc.{namespace}.{suffix}"),
            channel: PhantomData,
        })
    }

    /// Fully qualified local physical pipe name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Create the sole server instance, failing if the name is already owned.
    /// Requires an active Tokio I/O runtime and validated deployment identities.
    /// Never adds the current user, SYSTEM, or a default descriptor implicitly.
    pub fn bind(
        &self,
        identities: &PipeIdentities,
        half_frame_timeout_ns: i64,
    ) -> Result<Server<C>, PipeError> {
        let decoder = FrameDecoder::new(half_frame_timeout_ns)?;
        let security = security::PipeSecurity::new(identities)?;
        let mut attributes = security.attributes();
        // SAFETY: attributes and its owned descriptor live through this call;
        // CreateNamedPipe copies the descriptor and does not inherit the handle.
        let pipe = unsafe {
            ServerOptions::new()
                .pipe_mode(PipeMode::Byte)
                .reject_remote_clients(true)
                .first_pipe_instance(true)
                .max_instances(1)
                .create_with_security_attributes_raw(
                    &self.name,
                    &mut attributes as *mut _ as *mut std::ffi::c_void,
                )?
        };
        Ok(Pipe::new(pipe, decoder, half_frame_timeout_ns))
    }

    /// Open this local channel as the current user. Busy/not-found fails to the
    /// caller; retry/backoff and logical handshakes belong to the process owner.
    pub fn open(&self, half_frame_timeout_ns: i64) -> Result<Client<C>, PipeError> {
        let decoder = FrameDecoder::new(half_frame_timeout_ns)?;
        let pipe = ClientOptions::new()
            .pipe_mode(PipeMode::Byte)
            .open(&self.name)?;
        Ok(Pipe::new(pipe, decoder, half_frame_timeout_ns))
    }
}

/// Server end of one typed physical connection.
pub type Server<C> = Pipe<C, NamedPipeServer>;
/// Client end of one typed physical connection.
pub type Client<C> = Pipe<C, NamedPipeClient>;

/// Owns a pipe and its typed decoder; a fatal rejection drops the OS handle.
/// Logical sessions and durable acknowledgement remain explicit caller work.
pub struct Pipe<C: ChannelKind, P> {
    pipe: Option<P>,
    decoder: FrameDecoder<C>,
    epoch: Instant,
    partial_deadline: Option<Instant>,
    half_frame_timeout: Duration,
    /// A frame was read or written: no raw exchange any more ([`Pipe::exchange_raw`]).
    framed: bool,
}

impl<C: ChannelKind, P> Pipe<C, P> {
    fn new(pipe: P, decoder: FrameDecoder<C>, timeout_ns: i64) -> Self {
        Self {
            pipe: Some(pipe),
            decoder,
            epoch: Instant::now(),
            partial_deadline: None,
            half_frame_timeout: Duration::from_nanos(timeout_ns as u64),
            framed: false,
        }
    }

    /// Whether this adapter still owns an OS connection/listener handle.
    pub fn is_open(&self) -> bool {
        self.pipe.is_some()
    }

    /// Read-only parser state; callers cannot reset a poisoned live pipe.
    pub fn decoder(&self) -> &FrameDecoder<C> {
        &self.decoder
    }
}

impl<C: ChannelKind, P: AsRawHandle> Pipe<C, P> {
    /// Borrowed OS handle for inspection, never ownership transfer.
    pub fn raw_handle(&self) -> Option<RawHandle> {
        self.pipe.as_ref().map(AsRawHandle::as_raw_handle)
    }
}

impl<C: ChannelKind> Server<C> {
    /// Actual connected client's process token owner, independent of payloads.
    pub fn peer_user_sid(&self) -> io::Result<String> {
        process_user_sid(Some(self.peer_process_id()?))
    }

    /// The connected client's process id, as the OS reports it
    /// (`GetNamedPipeClientProcessId`) — OS evidence of which process is on the
    /// other end, never a wire claim (the live link admits one runtime process).
    pub fn peer_process_id(&self) -> io::Result<u32> {
        use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
        let handle = self
            .raw_handle()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
        let mut pid = 0;
        // SAFETY: borrowed live named-pipe handle, writable PID output.
        if unsafe { GetNamedPipeClientProcessId(handle, &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pid)
    }
    /// Wait for a client. Error or cancellation closes this listener.
    pub async fn connect(&mut self) -> Result<(), PipeError> {
        let pipe = self
            .pipe
            .take()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
        pipe.connect().await?;
        self.pipe = Some(pipe);
        Ok(())
    }
}

impl<C: ChannelKind> Client<C> {
    /// Verify the server as well: an attacker cannot squat on a missing pipe
    /// and manufacture successful application receipts for the human writer.
    pub fn peer_user_sid(&self) -> io::Result<String> {
        process_user_sid(Some(self.peer_process_id()?))
    }

    /// The connected server's process id, as the OS reports it — for display
    /// (a process of another account may not be opened by this one).
    pub fn peer_process_id(&self) -> io::Result<u32> {
        use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
        let handle = self
            .raw_handle()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
        let mut pid = 0;
        // SAFETY: borrowed live named-pipe handle, writable PID output.
        if unsafe { GetNamedPipeServerProcessId(handle, &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pid)
    }
}

impl<C: ChannelKind, P: AsyncRead + AsyncWrite + Unpin> Pipe<C, P> {
    /// A pre-protocol exchange on the raw connection, before any frame: writes
    /// `send` whole, then reads exactly `reply.len()` bytes (either may be
    /// empty), all within `deadline`. The frame decoder never sees these bytes —
    /// the live link's peer proof runs here. Refused once a frame was read or
    /// written, or while the decoder holds bytes. Any failure drops the
    /// connection, as a failed frame write does.
    pub async fn exchange_raw(
        &mut self,
        send: &[u8],
        reply: &mut [u8],
        deadline: Duration,
    ) -> Result<(), PipeError> {
        use tokio::io::AsyncWriteExt;
        if self.framed || !self.decoder.buffered().is_empty() {
            self.pipe.take();
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a raw exchange after the first frame",
            )
            .into());
        }
        let mut pipe = self
            .pipe
            .take()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
        let exchanged = tokio::time::timeout(deadline, async {
            if !send.is_empty() {
                pipe.write_all(send).await?;
                pipe.flush().await?;
            }
            if !reply.is_empty() {
                pipe.read_exact(reply).await?;
            }
            Ok::<(), io::Error>(())
        })
        .await;
        match exchanged {
            Ok(Ok(())) => {
                self.pipe = Some(pipe);
                Ok(())
            }
            Ok(Err(error)) => Err(error.into()),
            Err(_) => Err(io::Error::from(io::ErrorKind::TimedOut).into()),
        }
    }
}

impl<C: ChannelKind, P: AsyncRead + Unpin> Pipe<C, P> {
    /// Read one bounded chunk through the existing channel decoder. Partial
    /// frames return no events; even a silent peer hits the half-frame deadline.
    /// Malformed input yields Reject and closes this connection, never the peer
    /// channel. No protobuf/domain decoding or consumer acknowledgement occurs.
    pub async fn read(&mut self) -> Result<Vec<DecodeEvent>, PipeError> {
        if self.decoder.state() == DecoderState::Poisoned {
            return Ok(vec![DecodeEvent::Reject(IpcError::ConnectionIsolated)]);
        }
        let pipe = self
            .pipe
            .as_mut()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
        self.framed = true;
        let mut bytes = [0; 8192];
        let read = pipe.read(&mut bytes);
        let result = match self.partial_deadline {
            Some(deadline) => timeout_at(deadline, read).await.ok(),
            None => Some(read.await),
        };
        let count = match result {
            Some(Ok(0)) => {
                self.pipe.take();
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
            Some(Ok(count)) => count,
            Some(Err(error)) => {
                self.pipe.take();
                return Err(error.into());
            }
            None => 0,
        };
        let now = Instant::now();
        let now_ns = now
            .duration_since(self.epoch)
            .as_nanos()
            .min(i64::MAX as u128) as i64;
        let events = self.decoder.push(&bytes[..count], now_ns);
        if self.decoder.state() == DecoderState::Poisoned {
            self.pipe.take();
        }
        if self.decoder.buffered().is_empty() {
            self.partial_deadline = None;
        } else if self.partial_deadline.is_none()
            || events
                .iter()
                .any(|event| matches!(event, DecodeEvent::Frame(_)))
        {
            self.partial_deadline = Some(now + self.half_frame_timeout);
        }
        Ok(events)
    }
}

impl<C: ChannelKind, P: AsyncWrite + Unpin> Pipe<C, P> {
    /// Hand off a complete channel-correct frame. Success never advances ACKs.
    /// Error/cancellation drops the pipe, preventing reuse of a partial stream.
    pub async fn write_frame(&mut self, frame: &Frame) -> Result<(), PipeError> {
        if frame.header().channel != C::CHANNEL {
            return Err(IpcError::ChannelMismatch {
                expected: C::CHANNEL.code(),
                got: frame.header().channel.code(),
            }
            .into());
        }
        let mut pipe = self
            .pipe
            .take()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
        self.framed = true;
        crate::write::write_frame(&mut pipe, frame).await?;
        self.pipe = Some(pipe);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Execution;
    use tokio::time::timeout;

    #[tokio::test]
    async fn cancelled_partial_write_drops_stream_instead_of_reusing_prefix() {
        let (writer, mut reader) = tokio::io::duplex(3);
        let mut pipe = Pipe::<Execution, _>::new(writer, FrameDecoder::new(100).unwrap(), 100);
        let frame = Frame::new(Channel::Execution, 1, b"payload").unwrap();
        assert!(
            timeout(Duration::from_millis(10), pipe.write_frame(&frame))
                .await
                .is_err()
        );
        assert!(!pipe.is_open());
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes, crate::encode(&frame)[..3]);
        assert!(pipe.write_frame(&frame).await.is_err());
    }
}
