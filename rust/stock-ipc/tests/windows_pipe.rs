#![cfg(all(windows, feature = "named-pipe"))]

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use stock_ipc::windows::{Client, Endpoint, PipeIdentities, Server};
use stock_ipc::{
    Channel, ChannelKind, DecodeEvent, DecoderState, Execution, Frame, IpcError, Telemetry, encode,
};
use tokio::io::AsyncWriteExt;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, PipeMode};
use tokio::time::timeout;

#[path = "support/windows.rs"]
mod support;

fn identities() -> PipeIdentities {
    PipeIdentities::from_sids(
        &support::current_user_sid().unwrap(),
        support::DEDICATED_SERVICE_SID,
    )
    .unwrap()
}

const FRAME_TIMEOUT: i64 = 1_000_000_000;
const TEST_TIMEOUT: Duration = Duration::from_secs(5);
static NEXT: AtomicU64 = AtomicU64::new(0);

fn namespace() -> String {
    format!(
        "test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

async fn connected<C: ChannelKind>(endpoint: &Endpoint<C>) -> (Server<C>, Client<C>) {
    let mut server = endpoint.bind(&identities(), FRAME_TIMEOUT).unwrap();
    let client = endpoint.open(FRAME_TIMEOUT).unwrap();
    timeout(TEST_TIMEOUT, server.connect())
        .await
        .unwrap()
        .unwrap();
    (server, client)
}

async fn raw_peer<C: ChannelKind>(timeout_ns: i64) -> (Server<C>, NamedPipeClient) {
    let endpoint = Endpoint::<C>::new(&namespace()).unwrap();
    let mut server = endpoint.bind(&identities(), timeout_ns).unwrap();
    let client = ClientOptions::new()
        .pipe_mode(PipeMode::Byte)
        .open(endpoint.name())
        .unwrap();
    timeout(TEST_TIMEOUT, server.connect())
        .await
        .unwrap()
        .unwrap();
    (server, client)
}

async fn receive<C: ChannelKind, P: tokio::io::AsyncRead + Unpin>(
    pipe: &mut stock_ipc::windows::Pipe<C, P>,
) -> Vec<DecodeEvent> {
    timeout(TEST_TIMEOUT, async {
        loop {
            let events = pipe.read().await.unwrap();
            if !events.is_empty() {
                return events;
            }
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn current_user_roundtrip_has_distinct_physical_channels_and_byte_mode() {
    let ns = namespace();
    let execution = Endpoint::<Execution>::new(&ns).unwrap();
    let telemetry = Endpoint::<Telemetry>::new(&ns).unwrap();
    assert_ne!(execution.name(), telemetry.name());
    let (mut exec_server, mut exec_client) = connected(&execution).await;
    let (mut tele_server, mut tele_client) = connected(&telemetry).await;
    let handles = [
        exec_server.raw_handle(),
        exec_client.raw_handle(),
        tele_server.raw_handle(),
        tele_client.raw_handle(),
    ];
    for (i, handle) in handles.iter().enumerate() {
        assert!(handle.is_some());
        assert!(!handles[..i].contains(handle));
    }
    // The wire uses one-byte protobuf field/value fixtures; framing stays opaque.
    let request = Frame::new(Channel::Execution, 1, &[0x08, 0x01]).unwrap();
    exec_client.write_frame(&request).await.unwrap();
    assert_eq!(
        receive(&mut exec_server).await,
        vec![DecodeEvent::Frame(request.clone())]
    );
    exec_server.write_frame(&request).await.unwrap();
    assert_eq!(
        receive(&mut exec_client).await,
        vec![DecodeEvent::Frame(request)]
    );
    let snapshot = Frame::new(Channel::Telemetry, 1, b"snapshot").unwrap();
    tele_client.write_frame(&snapshot).await.unwrap();
    assert_eq!(
        receive(&mut tele_server).await,
        vec![DecodeEvent::Frame(snapshot.clone())]
    );
    tele_server.write_frame(&snapshot).await.unwrap();
    assert_eq!(
        receive(&mut tele_client).await,
        vec![DecodeEvent::Frame(snapshot)]
    );
}

/// F25 LIVE-5: the live link's proof rides a raw exchange before any frame —
/// both ways, empty halves allowed, never seen by the decoder — the server
/// reads its client's pid (this very process), and once a frame was read the
/// raw exchange is refused and the connection dropped.
#[tokio::test]
async fn a_raw_exchange_runs_before_the_first_frame_and_never_after() {
    let endpoint = Endpoint::<Execution>::new(&namespace()).unwrap();
    let (server, client) = connected(&endpoint).await;
    assert_eq!(server.peer_process_id().unwrap(), std::process::id());
    let deadline = Duration::from_secs(2);
    let serve = async move {
        let mut server = server;
        let mut answer = [0_u8; 4];
        server
            .exchange_raw(b"ping", &mut answer, deadline)
            .await
            .unwrap();
        assert_eq!(&answer, b"pong");
        server
    };
    let ask = async move {
        let mut client = client;
        let mut asked = [0_u8; 4];
        client
            .exchange_raw(&[], &mut asked, deadline)
            .await
            .unwrap();
        assert_eq!(&asked, b"ping");
        client
            .exchange_raw(b"pong", &mut [], deadline)
            .await
            .unwrap();
        client
    };
    let (mut server, mut client) = timeout(TEST_TIMEOUT, async { tokio::join!(serve, ask) })
        .await
        .unwrap();
    let frame = Frame::new(Channel::Execution, 1, &[0x08, 0x01]).unwrap();
    client.write_frame(&frame).await.unwrap();
    assert_eq!(receive(&mut server).await, vec![DecodeEvent::Frame(frame)]);
    assert!(server.exchange_raw(b"x", &mut [], deadline).await.is_err());
    assert!(!server.is_open());
    // A client that never answers: the deadline ends the exchange and the connection.
    let endpoint = Endpoint::<Execution>::new(&namespace()).unwrap();
    let (mut server, _silent) = connected(&endpoint).await;
    let mut answer = [0_u8; 4];
    assert!(
        server
            .exchange_raw(b"ping", &mut answer, Duration::from_millis(200))
            .await
            .is_err()
    );
    assert!(!server.is_open());
}

/// The identities of the other end of another account, as the live pipe
/// checks them (safety audit HIGH-1): the server reads the client's by
/// impersonation once it has read from it, the client the pipe object's owner.
#[tokio::test]
async fn the_other_ends_identity_without_opening_its_process() {
    let execution = Endpoint::<Execution>::new(&namespace()).unwrap();
    let (mut server, mut client) = connected(&execution).await;
    let own = support::current_user_sid().unwrap();
    // The server created the pipe: its owner is this process's token owner —
    // the user, or Administrators for an elevated administrator.
    let owner = stock_ipc::windows::pipe_owner_sid(client.raw_handle().unwrap()).unwrap();
    assert!(owner == own || owner == "S-1-5-32-544", "{owner}");
    // Before anything was read Windows may refuse the impersonation; a build that answers
    // (Windows 11 26200 does) must still name the client — never another principal. The live
    // pipe reads first (local.rs), so nothing relies on the refusal.
    if let Ok(early) = stock_ipc::windows::pipe_client_user_sid(server.raw_handle().unwrap()) {
        assert_eq!(early, own);
    }
    let frame = Frame::new(Channel::Execution, 1, &[0x08, 0x01]).unwrap();
    client.write_frame(&frame).await.unwrap();
    assert_eq!(receive(&mut server).await, vec![DecodeEvent::Frame(frame)]);
    assert_eq!(
        stock_ipc::windows::pipe_client_user_sid(server.raw_handle().unwrap()).unwrap(),
        own
    );
}

/// A same-principal pipe (the live execd's under 정민님's release) names its user the owner,
/// elevated or not: the runtime admits the live pipe only when its owner is that user, and an
/// elevated administrator's default owner is `BUILTIN\Administrators` (2026-10-26 install:
/// `EXECUTION_PEER_REFUSED`, the live link never up).
#[tokio::test]
async fn a_same_principal_pipe_is_owned_by_its_user() {
    let own = support::current_user_sid().unwrap();
    let execution = Endpoint::<Execution>::new(&namespace()).unwrap();
    let identities = PipeIdentities::for_same_principal(&own).unwrap();
    let mut server = execution.bind(&identities, FRAME_TIMEOUT).unwrap();
    let client = execution.open(FRAME_TIMEOUT).unwrap();
    timeout(TEST_TIMEOUT, server.connect())
        .await
        .unwrap()
        .unwrap();
    let owner = stock_ipc::windows::pipe_owner_sid(client.raw_handle().unwrap()).unwrap();
    assert_eq!(owner, own);
}

#[tokio::test]
async fn second_first_instance_is_refused() {
    let endpoint = Endpoint::<Execution>::new(&namespace()).unwrap();
    let identities = identities();
    let server = endpoint.bind(&identities, FRAME_TIMEOUT).unwrap();
    assert!(endpoint.bind(&identities, FRAME_TIMEOUT).is_err());
    assert!(server.is_open());
}

#[tokio::test]
async fn execution_bytes_on_telemetry_are_rejected_by_decoder_and_close_only_that_pipe() {
    let execution = Endpoint::<Execution>::new(&namespace()).unwrap();
    let (mut exec_server, mut exec_client) = connected(&execution).await;
    let (mut telemetry, mut hostile) = raw_peer::<Telemetry>(FRAME_TIMEOUT).await;
    let frame = Frame::new(Channel::Execution, 1, b"intent").unwrap();
    hostile.write_all(&encode(&frame)).await.unwrap();
    assert_eq!(
        receive(&mut telemetry).await,
        vec![DecodeEvent::Reject(IpcError::ChannelMismatch {
            expected: 2,
            got: 1
        })]
    );
    assert_eq!(telemetry.decoder().state(), DecoderState::Poisoned);
    assert!(!telemetry.is_open());
    assert_eq!(
        telemetry.read().await.unwrap(),
        vec![DecodeEvent::Reject(IpcError::ConnectionIsolated)]
    );
    exec_client.write_frame(&frame).await.unwrap();
    assert_eq!(
        receive(&mut exec_server).await,
        vec![DecodeEvent::Frame(frame)]
    );
}

#[tokio::test]
async fn bad_length_version_crc_and_channel_are_connection_isolating() {
    let valid = encode(&Frame::new(Channel::Execution, 1, b"payload").unwrap());
    let mut oversized = valid.clone();
    oversized[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut version = valid.clone();
    version[5] = 2;
    let mut crc = valid.clone();
    crc[15] ^= 1;
    let mut unknown = valid;
    unknown[6] = 255;
    for (wire, reason) in [
        (
            oversized,
            IpcError::Oversized {
                len: u64::from(u32::MAX),
                max: 64 * 1024,
            },
        ),
        (
            version,
            IpcError::VersionMismatch {
                expected: 1,
                got: 2,
            },
        ),
        (crc, IpcError::Corrupt),
        (unknown, IpcError::UnknownChannel { code: 255 }),
    ] {
        let (mut server, mut client) = raw_peer::<Execution>(FRAME_TIMEOUT).await;
        client.write_all(&wire).await.unwrap();
        assert_eq!(
            receive(&mut server).await,
            vec![DecodeEvent::Reject(reason)]
        );
        assert_eq!(server.decoder().state(), DecoderState::Poisoned);
        assert!(!server.is_open());
        assert_eq!(
            server.read().await.unwrap(),
            vec![DecodeEvent::Reject(IpcError::ConnectionIsolated)]
        );
    }
}

#[tokio::test]
async fn silent_half_frame_times_out_and_closes_handle() {
    let (mut server, mut client) = raw_peer::<Execution>(20_000_000).await;
    client.write_all(&[0]).await.unwrap();
    assert!(server.read().await.unwrap().is_empty());
    assert_eq!(
        receive(&mut server).await,
        vec![DecodeEvent::Reject(IpcError::HalfFrameTimeout)]
    );
    assert!(!server.is_open());
    assert!(server.decoder().buffered().is_empty());
}

#[tokio::test]
async fn byte_stream_fragments_reassemble_and_eof_closes_connection() {
    let (mut server, mut client) = raw_peer::<Execution>(FRAME_TIMEOUT).await;
    let frame = Frame::new(Channel::Execution, 1, b"fragmented").unwrap();
    let wire = encode(&frame);
    for byte in &wire[..wire.len() - 1] {
        client.write_all(&[*byte]).await.unwrap();
        assert!(
            timeout(TEST_TIMEOUT, server.read())
                .await
                .unwrap()
                .unwrap()
                .is_empty()
        );
    }
    client.write_all(&wire[wire.len() - 1..]).await.unwrap();
    assert_eq!(receive(&mut server).await, vec![DecodeEvent::Frame(frame)]);
    drop(client);
    assert!(timeout(TEST_TIMEOUT, server.read()).await.unwrap().is_err());
    assert!(!server.is_open());
}

#[test]
fn endpoint_rejects_remote_paths_separators_and_empty_names() {
    for bad in [
        "",
        "a/b",
        "a\\b",
        r"\\host\pipe\x",
        "a.b",
        "a\0b",
        &"x".repeat(65),
    ] {
        assert!(Endpoint::<Execution>::new(bad).is_err(), "{bad:?}");
    }
}
