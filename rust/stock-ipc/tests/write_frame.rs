#![cfg(feature = "named-pipe")]

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use stock_ipc::write::write_frame;
use stock_ipc::{Channel, Execution, Frame, Handshake, PROTOCOL_VERSION, Session, encode};
use tokio::io::AsyncWrite;

struct CappedWriter {
    bytes: Vec<u8>,
    calls: usize,
    cap: usize,
    fail_after: Option<usize>,
    interrupt: bool,
}

impl AsyncWrite for CappedWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.calls += 1;
        if std::mem::take(&mut self.interrupt) {
            return Poll::Ready(Err(io::ErrorKind::Interrupted.into()));
        }
        if self
            .fail_after
            .is_some_and(|limit| self.bytes.len() >= limit)
        {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        let count = self.cap.min(bytes.len());
        self.bytes.extend_from_slice(&bytes[..count]);
        Poll::Ready(Ok(count))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        panic!("flushing is not receipt evidence")
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        panic!("writing a frame must not shutdown the stream")
    }
}

fn writer(cap: usize) -> CappedWriter {
    CappedWriter {
        bytes: Vec::new(),
        calls: 0,
        cap,
        fail_after: None,
        interrupt: false,
    }
}

#[tokio::test]
async fn capped_short_writes_are_exact_and_never_advance_acks() {
    let mut session = Session::<Execution>::new("write-test").unwrap();
    session
        .connect(&Handshake::new("write-test", 0, PROTOCOL_VERSION).unwrap())
        .unwrap();
    let frame = session.send(b"opaque control message").unwrap();
    let expected = encode(&frame);
    for cap in [1, 2, 7, expected.len() - 1] {
        let mut output = writer(cap);
        write_frame(&mut output, &frame).await.unwrap();
        assert_eq!(output.bytes, expected);
        assert_eq!(output.calls, expected.len().div_ceil(cap));
        assert!(output.calls > 1);
    }
    assert_eq!(session.peer_last_acked(), 0);
    assert_eq!(session.last_acked_seq(), 0);
}

#[tokio::test]
async fn interrupted_write_retries_the_same_remaining_bytes() {
    let frame = Frame::new(Channel::Telemetry, 1, b"snapshot").unwrap();
    let mut output = writer(3);
    output.interrupt = true;
    write_frame(&mut output, &frame).await.unwrap();
    assert_eq!(output.bytes, encode(&frame));
    assert_eq!(output.calls, output.bytes.len().div_ceil(3) + 1);
}

#[tokio::test]
async fn zero_write_fails_without_spinning() {
    let mut output = writer(0);
    let frame = Frame::new(Channel::Execution, 1, b"payload").unwrap();
    assert_eq!(
        write_frame(&mut output, &frame).await.unwrap_err().kind(),
        io::ErrorKind::WriteZero
    );
    assert_eq!(output.calls, 1);
    assert!(output.bytes.is_empty());
}

#[tokio::test]
async fn error_after_a_prefix_is_not_success_or_a_full_frame_retry() {
    let mut output = writer(3);
    output.fail_after = Some(6);
    let frame = Frame::new(Channel::Execution, 1, b"payload").unwrap();
    assert_eq!(
        write_frame(&mut output, &frame).await.unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(output.bytes, encode(&frame)[..6]);
    assert_eq!(output.calls, 3);
}
