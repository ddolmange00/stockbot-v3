//! Golden: approval, subscribe protocol, keepalive, reconnect ladder,
//! target diff and backpressure (S8 E-4a §1·§2).
//!
//! Every case runs against a loopback server started by `tests/common`. The
//! reconnect ladder is measured on `tokio`'s **virtual** clock so the real
//! sequence `1, 2, 4, 8, 16, 30` is asserted without waiting a minute; the
//! socket cases use a real clock with millisecond delays, because auto-advancing
//! virtual time next to real I/O readiness proves nothing about either.

mod common;

use std::time::Duration;

use stock_stream::auth::{ApprovalKey, approval_key};
use stock_stream::config::SecretString;
use stock_stream::session::{
    ApprovalSource, BackoffPolicy, KisApproval, KisWsSession, ReconnectTracker, SessionConfig,
    SessionEvent, SubscribeAction, Subscription, heartbeat_frame, subscribe_payload,
};
use tokio::sync::{mpsc, watch};

use common::{FromClient, MockHttp, MockWs};

const APPROVAL: &str = "test-approval-key";
const APP_KEY: &str = "PSxxxxxxxxxxAPPKEYxxxxxxxxxx";
const APP_SECRET: &str = "SEcRETxxxxxxxxxxxxxxxxxxxxxxxxxxSECRET";

fn approval() -> ApprovalKey {
    ApprovalKey::new(APPROVAL).expect("non-blank approval key")
}

fn fixed_approval() -> ApprovalSource {
    ApprovalSource::Fixed(approval())
}

fn subscription(tr_id: &str, tr_key: &str) -> Subscription {
    Subscription::new(tr_id, tr_key).expect("non-blank subscription")
}

/// A session config with millisecond timings, for socket cases.
fn fast_config(url: &str) -> SessionConfig {
    SessionConfig {
        subscribe_gap: Duration::from_millis(1),
        recv_timeout: Duration::from_millis(50),
        backoff: BackoffPolicy::new(
            vec![
                Duration::from_millis(10),
                Duration::from_millis(20),
                Duration::from_millis(40),
            ],
            Duration::from_secs(10),
        )
        .expect("non-empty ladder"),
        ..SessionConfig::new(url).expect("session config")
    }
}

// --- 1. approval -----------------------------------------------------------

#[tokio::test]
async fn approval_exchange_returns_the_key_and_posts_the_credentials() {
    let mut server = MockHttp::start(200, r#"{"approval_key":"granted-key"}"#).await;
    let client = reqwest::Client::new();
    let key = approval_key(
        &client,
        server.base(),
        &SecretString::new(APP_KEY).expect("key"),
        &SecretString::new(APP_SECRET).expect("secret"),
    )
    .await
    .expect("approval succeeds");
    assert_eq!(key.expose(), "granted-key");

    let body = server.next_request_body().await.expect("request captured");
    assert!(
        body.contains("\"grant_type\":\"client_credentials\""),
        "{body}"
    );
    assert!(
        body.contains(APP_KEY),
        "the app key is posted, as KIS requires"
    );
    assert!(body.contains(APP_SECRET));
}

#[tokio::test]
async fn approval_without_a_key_in_the_reply_is_an_error() {
    let server = MockHttp::start(200, r#"{"msg1":"no key for you"}"#).await;
    let client = reqwest::Client::new();
    let error = approval_key(
        &client,
        server.base(),
        &SecretString::new(APP_KEY).expect("key"),
        &SecretString::new(APP_SECRET).expect("secret"),
    )
    .await
    .expect_err("a reply without approval_key is not a success");
    assert_eq!(error.code(), "APPROVAL_MISSING_KEY");
}

#[tokio::test]
async fn approval_failure_reports_the_status_without_the_credentials() {
    let server = MockHttp::start(401, r#"{"msg1":"EGW00133","appkey":"echoed-back"}"#).await;
    let client = reqwest::Client::new();
    let error = approval_key(
        &client,
        server.base(),
        &SecretString::new(APP_KEY).expect("key"),
        &SecretString::new(APP_SECRET).expect("secret"),
    )
    .await
    .expect_err("401 is a failure");
    assert_eq!(error.code(), "APPROVAL_STATUS");

    let rendered = format!("{error} / {error:?}");
    assert!(rendered.contains("401"), "{rendered}");
    assert!(!rendered.contains(APP_KEY), "{rendered}");
    assert!(!rendered.contains(APP_SECRET), "{rendered}");
    assert!(
        !rendered.contains("echoed-back"),
        "the provider body must not be re-rendered: {rendered}"
    );
}

#[tokio::test]
async fn no_connection_subscribes_without_an_approval_key() {
    // Structural: `ApprovalKey` cannot be blank and `KisWsSession` takes one by
    // value, so "subscribe without approval" is not expressible.
    assert!(ApprovalKey::new("   ").is_err());

    let mut server = MockWs::start().await;
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, _events_rx) = mpsc::channel(64);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(
        KisWsSession::new(fast_config(server.url()), fixed_approval()).run(
            targets_rx,
            events_tx,
            shutdown_rx,
        ),
    );

    let payload = server.next_text().await.expect("subscribe request");
    assert!(
        payload.contains(&format!("\"approval_key\":\"{APPROVAL}\"")),
        "{payload}"
    );
}

// --- 2. subscribe protocol -------------------------------------------------

#[test]
fn subscribe_payload_matches_the_kis_shape() {
    let payload = subscribe_payload(
        &approval(),
        SubscribeAction::Subscribe,
        &subscription("H0STCNT0", "005930"),
    )
    .expect("payload serializes");
    assert_eq!(
        payload,
        format!(
            "{{\"header\":{{\"approval_key\":\"{APPROVAL}\",\"custtype\":\"P\",\
             \"tr_type\":\"1\",\"content-type\":\"utf-8\"}},\
             \"body\":{{\"input\":{{\"tr_id\":\"H0STCNT0\",\"tr_key\":\"005930\"}}}}}}"
        )
    );

    let unsubscribe = subscribe_payload(
        &approval(),
        SubscribeAction::Unsubscribe,
        &subscription("H0STASP0", "005930"),
    )
    .expect("payload serializes");
    assert!(unsubscribe.contains("\"tr_type\":\"2\""), "{unsubscribe}");
    assert_eq!(SubscribeAction::Subscribe.tr_type(), "1");
    assert_eq!(SubscribeAction::Unsubscribe.tr_type(), "2");
}

#[tokio::test]
async fn subscriptions_are_spaced_by_the_configured_gap() {
    let gap = Duration::from_millis(60);
    let mut server = MockWs::start().await;
    let config = SessionConfig {
        subscribe_gap: gap,
        ..fast_config(server.url())
    };
    let (_targets_tx, targets_rx) = watch::channel(vec![
        subscription("H0STCNT0", "005930"),
        subscription("H0NXCNT0", "005930"),
        subscription("H0STASP0", "005930"),
    ]);
    let (events_tx, _events_rx) = mpsc::channel(64);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(KisWsSession::new(config, fixed_approval()).run(
        targets_rx,
        events_tx,
        shutdown_rx,
    ));

    let first_at = {
        let payload = server.next_text().await.expect("first subscribe");
        assert!(payload.contains("\"tr_type\":\"1\""), "{payload}");
        std::time::Instant::now()
    };
    let mut received = 1;
    while received < 3 {
        server.next_text().await.expect("subscribe");
        received += 1;
    }
    let elapsed = first_at.elapsed();
    assert!(
        elapsed >= gap * 2,
        "three requests need two gaps, observed {elapsed:?}"
    );
}

#[tokio::test]
async fn target_changes_unsubscribe_then_subscribe_the_difference() {
    let mut server = MockWs::start().await;
    let (targets_tx, targets_rx) = watch::channel(vec![
        subscription("H0STCNT0", "005930"),
        subscription("H0STCNT0", "000660"),
    ]);
    let (events_tx, _events_rx) = mpsc::channel(64);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(
        KisWsSession::new(fast_config(server.url()), fixed_approval()).run(
            targets_rx,
            events_tx,
            shutdown_rx,
        ),
    );

    let initial = server.take_text(2).await;
    assert_eq!(initial.len(), 2);
    assert!(
        initial
            .iter()
            .all(|payload| payload.contains("\"tr_type\":\"1\""))
    );

    // 005930 stays, 000660 goes, 035720 arrives.
    targets_tx
        .send(vec![
            subscription("H0STCNT0", "005930"),
            subscription("H0STCNT0", "035720"),
        ])
        .expect("targets updated");

    let diff = server.take_text(2).await;
    assert_eq!(diff.len(), 2);
    assert!(
        diff[0].contains("\"tr_type\":\"2\"") && diff[0].contains("000660"),
        "a released slot is given back first: {}",
        diff[0]
    );
    assert!(
        diff[1].contains("\"tr_type\":\"1\"") && diff[1].contains("035720"),
        "{}",
        diff[1]
    );
    assert!(
        !diff.iter().any(|payload| payload.contains("005930")),
        "an unchanged instrument is not touched: {diff:?}"
    );
}

/// A KIS acknowledgement of a request for `tr_key` on `H0STCNT0`.
fn ack(tr_key: &str, rt_cd: &str, msg_cd: &str) -> String {
    format!(
        r#"{{"header":{{"tr_id":"H0STCNT0","tr_key":"{tr_key}","encrypt":"N"}},"body":{{"rt_cd":"{rt_cd}","msg_cd":"{msg_cd}","msg1":"provider text"}}}}"#
    )
}

/// Waits for the first `Acknowledged` event, passing everything else.
async fn next_ack(events: &mut mpsc::Receiver<SessionEvent>) -> SessionEvent {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Some(event @ SessionEvent::Acknowledged { .. })) => return event,
            Ok(Some(_)) => {}
            Ok(None) => panic!("the session stopped"),
            Err(_) => panic!("no acknowledgement within the timeout"),
        }
    }
}

/// GPT-AUTO-CHECK B-0016: a feed is held when KIS accepts it, not when the
/// request leaves the socket.
#[tokio::test]
async fn a_feed_is_held_only_once_acknowledged() {
    let mut server = MockWs::start().await;
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let session = KisWsSession::new(fast_config(server.url()), fixed_approval());
    let metrics = session.metrics();
    tokio::spawn(session.run(targets_rx, events_tx, shutdown_rx));

    let sent = server.next_text().await.expect("subscribe");
    assert!(sent.contains("\"tr_type\":\"1\""), "{sent}");
    assert!(
        common::wait_until(|| metrics.pending() == 1, Duration::from_secs(5)).await,
        "the request is pending"
    );
    assert_eq!(metrics.held(), 0, "sent is not held");

    server.push(ack("005930", "0", "OPSP0000"));
    assert_eq!(
        next_ack(&mut events_rx).await,
        SessionEvent::Acknowledged {
            action: SubscribeAction::Subscribe,
            subscription: subscription("H0STCNT0", "005930"),
            accepted: true,
            msg_cd: Some("OPSP0000".to_string()),
        }
    );
    assert_eq!((metrics.held(), metrics.pending()), (1, 0));
}

/// GPT-AUTO-CHECK B-0016, the cap=1 case: the one slot is held by `005930`;
/// the targets move to `000660`, so `005930` is released and `000660`
/// claimed. KIS refuses the **unsubscribe**. That is not a refused subscribe
/// of anything, the slot is not free, and the connection's view of its
/// capacity cannot be trusted any more: the session reports the refused
/// unsubscribe as exactly that, reconnects, and the new connection holds the
/// targets only — never the feed it failed to release.
#[tokio::test]
async fn a_refused_unsubscribe_keeps_the_slot_and_reconnects_to_the_targets() {
    let mut server = MockWs::start().await;
    let (targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, mut events_rx) = mpsc::channel(256);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let session = KisWsSession::new(fast_config(server.url()), fixed_approval());
    let metrics = session.metrics();
    tokio::spawn(session.run(targets_rx, events_tx, shutdown_rx));

    server.next_text().await.expect("subscribe 005930");
    server.push(ack("005930", "0", "OPSP0000"));
    next_ack(&mut events_rx).await;
    assert_eq!(metrics.held(), 1);

    targets_tx
        .send(vec![subscription("H0STCNT0", "000660")])
        .expect("targets updated");
    let diff = server.take_text(2).await;
    assert!(
        diff[0].contains("\"tr_type\":\"2\"") && diff[0].contains("005930"),
        "{diff:?}"
    );
    assert!(
        diff[1].contains("\"tr_type\":\"1\"") && diff[1].contains("000660"),
        "{diff:?}"
    );
    // Still held: the unsubscribe has not been answered.
    assert_eq!(metrics.held(), 1);

    server.push(ack("005930", "1", "OPSP0003"));
    assert_eq!(
        next_ack(&mut events_rx).await,
        SessionEvent::Acknowledged {
            action: SubscribeAction::Unsubscribe,
            subscription: subscription("H0STCNT0", "005930"),
            accepted: false,
            msg_cd: Some("OPSP0003".to_string()),
        },
        "a refused unsubscribe is reported as one, not as a refused subscribe"
    );

    // The connection is replaced, and the new one asks for the targets only.
    let mut disconnected = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !disconnected && tokio::time::Instant::now() < deadline {
        if let Ok(Some(SessionEvent::Disconnected { category })) =
            tokio::time::timeout(Duration::from_secs(1), events_rx.recv()).await
        {
            assert_eq!(category, "unsubscribe refused");
            disconnected = true;
        }
    }
    assert!(disconnected, "the connection is closed after the refusal");
    let resubscribed = server.next_text().await.expect("subscribe after reconnect");
    assert!(
        resubscribed.contains("\"tr_type\":\"1\"") && resubscribed.contains("000660"),
        "{resubscribed}"
    );
    assert!(server.connections() >= 2);
    assert_eq!(metrics.refused(), 1);
    // Nothing else was asked for on the new connection: no request for the
    // feed the old one failed to release.
    assert!(
        tokio::time::timeout(Duration::from_millis(300), server.next_text())
            .await
            .is_err(),
        "only the target is subscribed on the new connection"
    );
}

// --- 3. keepalive ----------------------------------------------------------

#[test]
fn only_a_pingpong_header_is_a_keepalive() {
    let ping = r#"{"header":{"tr_id":"PINGPONG","datetime":"20260921093000"}}"#;
    assert_eq!(heartbeat_frame(ping), Some(ping));
    assert_eq!(
        heartbeat_frame(r#"{"header":{"tr_id":"H0STCNT0"},"body":{"rt_cd":"0"}}"#),
        None
    );
    assert_eq!(heartbeat_frame("0|H0STCNT0|1|005930^093000^70000"), None);
}

#[tokio::test]
async fn a_pingpong_is_answered_with_a_pong_of_the_same_payload() {
    let mut server = MockWs::start().await;
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let session = KisWsSession::new(fast_config(server.url()), fixed_approval());
    let metrics = session.metrics();
    tokio::spawn(session.run(targets_rx, events_tx, shutdown_rx));

    server.next_text().await.expect("subscribe request");
    let ping = r#"{"header":{"tr_id":"PINGPONG","datetime":"20260921093000"}}"#;
    server.push(ping);

    let pong = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match server.next_from_client().await {
                Some(FromClient::Pong(payload)) => return payload,
                Some(FromClient::Text(_)) => {}
                None => panic!("the server stopped"),
            }
        }
    })
    .await
    .expect("a pong arrives");
    assert_eq!(String::from_utf8_lossy(&pong), ping);
    assert_eq!(metrics.heartbeats(), 1);

    // A keepalive is transport, not market data: it is never forwarded. The
    // drain is bounded by a deadline, not by an empty channel — the session
    // emits an `Idle` event every `recv_timeout`, so "wait for silence" would
    // never return.
    let mut forwarded_frames = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(50), events_rx.recv()).await {
            Ok(Some(SessionEvent::Frame(_))) => forwarded_frames += 1,
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => {}
        }
    }
    assert_eq!(forwarded_frames, 0);
    assert_eq!(metrics.frames_forwarded(), 0);
}

// --- 4·5. reconnect ladder -------------------------------------------------

#[tokio::test(start_paused = true)]
async fn the_ladder_is_1_2_4_8_16_30_and_then_30() {
    let mut tracker = ReconnectTracker::new(BackoffPolicy::kis_default());
    let mut observed = Vec::new();
    for _ in 0..8 {
        let delay = tracker.next_delay(Duration::ZERO);
        // Measured on the virtual clock: the sleep is what the session does.
        let started = tokio::time::Instant::now();
        tokio::time::sleep(delay).await;
        observed.push(started.elapsed().as_secs());
    }
    assert_eq!(observed, vec![1, 2, 4, 8, 16, 30, 30, 30]);
}

#[test]
fn a_stable_session_resets_the_ladder() {
    let policy = BackoffPolicy::kis_default();
    let stable = policy.stable_after();
    let mut tracker = ReconnectTracker::new(policy);

    assert_eq!(tracker.next_delay(Duration::ZERO), Duration::from_secs(1));
    assert_eq!(tracker.next_delay(Duration::ZERO), Duration::from_secs(2));
    assert_eq!(tracker.next_delay(Duration::ZERO), Duration::from_secs(4));
    assert_eq!(tracker.attempt(), 3);

    // A connection that lived past the stability window starts over.
    assert_eq!(tracker.next_delay(stable), Duration::from_secs(1));
    assert_eq!(tracker.attempt(), 1);
    // One second short of it does not.
    assert_eq!(
        tracker.next_delay(stable - Duration::from_secs(1)),
        Duration::from_secs(2)
    );
}

#[tokio::test]
async fn a_dropping_server_walks_the_ladder_and_then_connects() {
    let mut server = MockWs::with_drops(3).await;
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let session = KisWsSession::new(fast_config(server.url()), fixed_approval());
    let metrics = session.metrics();
    tokio::spawn(session.run(targets_rx, events_tx, shutdown_rx));

    let mut delays = Vec::new();
    let mut connected = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !connected && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(5), events_rx.recv()).await {
            Ok(Some(SessionEvent::Reconnecting { attempt, delay })) => {
                delays.push(delay);
                assert_eq!(
                    attempt,
                    delays.len(),
                    "the reported attempt is the ordinal of the reconnect this delay precedes"
                );
            }
            Ok(Some(SessionEvent::Connected)) => connected = true,
            Ok(Some(_)) => {}
            Ok(None) => panic!("the session stopped"),
            Err(_) => panic!("no event within the timeout; delays so far {delays:?}"),
        }
    }

    assert!(connected, "the fourth connection is served");
    assert_eq!(
        delays,
        vec![
            Duration::from_millis(10),
            Duration::from_millis(20),
            Duration::from_millis(40),
        ],
        "one delay per refused connection, in ladder order"
    );
    assert_eq!(metrics.reconnects(), 3);
    assert!(server.connections() >= 4);

    // The served connection subscribes, so the reconnect did not lose the set.
    let payload = server.next_text().await.expect("subscribe after reconnect");
    assert!(payload.contains("005930"), "{payload}");
}

// --- 6. shutdown -----------------------------------------------------------

#[tokio::test]
async fn shutdown_ends_the_run_without_an_error() {
    let mut server = MockWs::start().await;
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, _events_rx) = mpsc::channel(64);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = tokio::spawn(
        KisWsSession::new(fast_config(server.url()), fixed_approval()).run(
            targets_rx,
            events_tx,
            shutdown_rx,
        ),
    );

    server.next_text().await.expect("subscribe request");
    shutdown_tx.send(true).expect("shutdown flag set");

    let result = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("the session stops promptly")
        .expect("the task did not panic");
    result.expect("a requested shutdown is not an error");
}

// --- 7. backpressure -------------------------------------------------------

#[tokio::test]
async fn a_full_channel_blocks_the_session_and_drops_nothing() {
    let mut server = MockWs::start().await;
    // Capacity 1: the session fills it with `Connected` and then has to wait.
    let (events_tx, mut events_rx) = mpsc::channel(1);
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let session = KisWsSession::new(fast_config(server.url()), fixed_approval());
    let metrics = session.metrics();
    tokio::spawn(session.run(targets_rx, events_tx, shutdown_rx));

    server.next_text().await.expect("subscribe request");
    let lines = [
        "0|H0STCNT0|1|frame-one",
        "0|H0STCNT0|1|frame-two",
        "0|H0STCNT0|1|frame-three",
    ];
    for line in lines {
        server.push(line);
    }

    // Drain slowly: every frame must still arrive, in order.
    let mut frames: Vec<String> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while frames.len() < lines.len() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(5), events_rx.recv()).await {
            Ok(Some(SessionEvent::Frame(frame))) => frames.push(frame.as_str().to_string()),
            Ok(Some(_)) => {}
            Ok(None) => panic!("the session stopped"),
            Err(_) => break,
        }
    }

    assert_eq!(frames, lines, "backpressure delays, it never drops");
    assert!(
        metrics.backpressure_waits() > 0,
        "a one-slot channel must have made the session wait"
    );
    assert_eq!(metrics.frames_forwarded(), 3);
}

// --- 8. a silent socket is a dead socket ----------------------------------

/// TCP does not notice a peer that stopped talking; the session must
/// (adversarial review S2).
#[tokio::test]
async fn a_silent_connection_is_dropped_and_reconnected() {
    let mut server = MockWs::start().await;
    let config = SessionConfig {
        recv_timeout: Duration::from_millis(10),
        liveness_timeout: Duration::from_millis(80),
        ..fast_config(server.url())
    };
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, mut events_rx) = mpsc::channel(256);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let session = KisWsSession::new(config, fixed_approval());
    let metrics = session.metrics();
    tokio::spawn(session.run(targets_rx, events_tx, shutdown_rx));

    // The server accepts and then says nothing at all, ever.
    server.next_text().await.expect("subscribe request");

    let mut category = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while category.is_none() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), events_rx.recv()).await {
            Ok(Some(SessionEvent::Disconnected { category: reason })) => category = Some(reason),
            Ok(Some(_)) => {}
            Ok(None) => panic!("the session stopped"),
            Err(_) => break,
        }
    }
    assert_eq!(
        category.as_deref(),
        Some("liveness timeout"),
        "a connection that delivers nothing is closed, not held open"
    );
    assert!(metrics.reconnects() >= 1);

    // And it comes back: the second connection subscribes again.
    let payload = server.next_text().await.expect("subscribe after reconnect");
    assert!(payload.contains("005930"), "{payload}");
    assert!(server.connections() >= 2);
}

// --- 9. one approval per connection ---------------------------------------

/// KIS issues an approval key with a lifetime; a reconnect after an outage must
/// present a fresh one, exactly as the Python reference implementation does.
#[tokio::test]
async fn every_connection_issues_a_fresh_approval() {
    let mut http = MockHttp::start(200, r#"{"approval_key":"granted-key"}"#).await;
    // The first connection is dropped before the handshake, so the session
    // reconnects and must ask again.
    let mut server = MockWs::with_drops(1).await;
    let source = ApprovalSource::Kis(KisApproval::new(
        reqwest::Client::new(),
        http.base(),
        SecretString::new(APP_KEY).expect("key"),
        SecretString::new(APP_SECRET).expect("secret"),
    ));
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, _events_rx) = mpsc::channel(256);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(KisWsSession::new(fast_config(server.url()), source).run(
        targets_rx,
        events_tx,
        shutdown_rx,
    ));

    let payload = server.next_text().await.expect("subscribe after reconnect");
    assert!(
        payload.contains("\"approval_key\":\"granted-key\""),
        "{payload}"
    );
    // One request per connect attempt, including the one the server dropped.
    for _ in 0..2 {
        tokio::time::timeout(Duration::from_secs(5), http.next_request_body())
            .await
            .expect("an approval request per connection")
            .expect("body captured");
    }
}

/// A refused credential is not a transport blip: the run stops instead of
/// hammering the auth endpoint on a ladder.
#[tokio::test]
async fn a_refused_approval_stops_the_run() {
    let http = MockHttp::start(401, r#"{"msg1":"EGW00133"}"#).await;
    let server = MockWs::start().await;
    let source = ApprovalSource::Kis(KisApproval::new(
        reqwest::Client::new(),
        http.base(),
        SecretString::new(APP_KEY).expect("key"),
        SecretString::new(APP_SECRET).expect("secret"),
    ));
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, _events_rx) = mpsc::channel(256);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = tokio::spawn(KisWsSession::new(fast_config(server.url()), source).run(
        targets_rx,
        events_tx,
        shutdown_rx,
    ));

    let error = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("the session gives up promptly")
        .expect("the task did not panic")
        .expect_err("a 401 is fatal");
    assert_eq!(error.code(), "APPROVAL_STATUS");
    assert_eq!(server.connections(), 0, "no socket is opened without a key");
}

// --- 10. a frame is carried, never printed --------------------------------

/// A KIS control acknowledgement can carry `body.output.key`/`iv` — the AES
/// material of the account notice channel. A derived `Debug` on the event enum
/// would put it into the first `{:?}` anyone writes (codex S2, session.rs:284).
#[tokio::test]
async fn a_frame_event_never_prints_its_payload() {
    const AES_KEY: &str = "0123456789abcdef0123456789abcdef";
    const AES_IV: &str = "abcdef0123456789";
    let ack = format!(
        r#"{{"header":{{"tr_id":"H0STCNI0","tr_key":"005930"}},"body":{{"rt_cd":"0","output":{{"key":"{AES_KEY}","iv":"{AES_IV}"}}}}}}"#
    );

    let mut server = MockWs::start().await;
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(
        KisWsSession::new(fast_config(server.url()), fixed_approval()).run(
            targets_rx,
            events_tx,
            shutdown_rx,
        ),
    );

    server.next_text().await.expect("subscribe request");
    server.push(ack.clone());

    let frame = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events_rx.recv().await {
                Some(SessionEvent::Frame(frame)) => return frame,
                Some(_) => {}
                None => panic!("the session stopped"),
            }
        }
    })
    .await
    .expect("the frame arrives");

    let rendered = format!(
        "{frame:?} / {frame} / {:?}",
        SessionEvent::Frame(frame.clone())
    );
    assert!(!rendered.contains(AES_KEY), "{rendered}");
    assert!(!rendered.contains(AES_IV), "{rendered}");
    assert!(!rendered.contains("output"), "{rendered}");
    assert!(rendered.contains("tr=<json>"), "{rendered}");
    assert!(
        rendered.contains(&format!("len={}", ack.len())),
        "{rendered}"
    );

    // The payload itself is still intact for the pipeline.
    assert_eq!(frame.as_str(), ack);
}

/// A realtime line reports its TR id, which is ours, and nothing else.
#[tokio::test]
async fn a_market_data_frame_reports_its_tr_and_digest_only() {
    let line = "0|H0STCNT0|1|005930^093000^70000^2^500";
    let mut server = MockWs::start().await;
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(
        KisWsSession::new(fast_config(server.url()), fixed_approval()).run(
            targets_rx,
            events_tx,
            shutdown_rx,
        ),
    );

    server.next_text().await.expect("subscribe request");
    server.push(line);

    let frame = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events_rx.recv().await {
                Some(SessionEvent::Frame(frame)) => return frame,
                Some(_) => {}
                None => panic!("the session stopped"),
            }
        }
    })
    .await
    .expect("the frame arrives");

    let rendered = format!("{frame:?}");
    assert!(rendered.contains("tr=H0STCNT0"), "{rendered}");
    assert!(!rendered.contains("005930"), "{rendered}");
    assert!(!rendered.contains("70000"), "{rendered}");
    assert_eq!(frame.as_str(), line);
}

/// End to end: a feed that answers the keepalive while publishing nothing keeps
/// the session alive and the market data stale.
#[tokio::test]
async fn a_keepalive_only_feed_stays_connected_but_goes_stale() {
    use stock_stream::config::SessionSpec;
    use stock_stream::pipeline::{Pipeline, PipelineConfig};

    let mut server = MockWs::start().await;
    let config = SessionConfig {
        recv_timeout: Duration::from_millis(20),
        liveness_timeout: Duration::from_secs(30),
        ..fast_config(server.url())
    };
    let (_targets_tx, targets_rx) = watch::channel(vec![subscription("H0STCNT0", "005930")]);
    let (events_tx, mut events_rx) = mpsc::channel(256);
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let session = KisWsSession::new(config, fixed_approval());
    let metrics = session.metrics();
    tokio::spawn(session.run(targets_rx, events_tx, shutdown_rx));

    server.next_text().await.expect("subscribe request");

    let spec = SessionSpec::resolve(
        stock_domain::market::MarketId::Kr,
        "2026-09-21",
        true,
        false,
    )
    .expect("session resolves");
    let base = spec.midnight_ns() + (9 * 3_600 + 30 * 60) * 1_000_000_000;
    let mut pipeline = Pipeline::new(PipelineConfig::for_session(spec)).expect("pipeline builds");

    // One print, then keepalives only.
    pipeline
        .on_frame(
            "0|H0STCNT0|1|005930^093000^70000^2^500^0.72^69880^69500^70200^69400^70010^70000^12^\
             150012^10482000000^210^250^40^119.05^10100^12100^1^54.35^87.20^090000^2^500^093000^2^\
             700^090005^5^-100^20260921^0^N^1200^980^15200^14900^0.42^121000^104.15^0^0^69900",
            base + 50_000_000,
        )
        .expect("print accepted");

    let mut virtual_ns = base + 50_000_000;
    let mut keepalives = 0_u64;
    let mut disconnects = 0_u64;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while keepalives < 30 && tokio::time::Instant::now() < deadline {
        server.push(r#"{"header":{"tr_id":"PINGPONG","datetime":"20260921093000"}}"#);
        match tokio::time::timeout(Duration::from_secs(2), events_rx.recv()).await {
            Ok(Some(SessionEvent::Heartbeat)) => {
                keepalives += 1;
                virtual_ns += 1_000_000_000;
                pipeline
                    .on_transport_keepalive(virtual_ns)
                    .expect("keepalive");
            }
            Ok(Some(SessionEvent::Idle)) => {}
            Ok(Some(SessionEvent::Disconnected { .. })) => disconnects += 1,
            Ok(Some(_)) => {}
            Ok(None) => panic!("the session stopped"),
            Err(_) => break,
        }
    }

    assert!(
        keepalives >= 30,
        "the server answered {keepalives} keepalives"
    );
    assert_eq!(disconnects, 0, "the socket is healthy the whole time");
    assert!(metrics.heartbeats() >= 30);
    assert_eq!(metrics.frames_forwarded(), 0, "a keepalive is not a frame");
    assert!(
        matches!(
            pipeline.sequence_state(),
            stock_feed::sequence::SeqState::Stale { .. }
        ),
        "the feed published nothing for 30s: {:?}",
        pipeline.sequence_state()
    );
}
