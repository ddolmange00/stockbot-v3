//! Complete byte handoff without any claim of durable receipt.

use std::io;

use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::{Frame, encode};

/// Hand every encoded byte to the writer, including after short writes.
/// Success is NOT an ACK. The caller retains replay data until a durable peer
/// ACK. On error or cancellation, discard the connection: a prefix may already
/// have been written, so retrying a whole frame on that stream is unsafe.
pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, frame: &Frame) -> io::Result<()> {
    let bytes = encode(frame);
    let mut offset = 0;
    while offset < bytes.len() {
        match writer.write(&bytes[offset..]).await {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => offset += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
