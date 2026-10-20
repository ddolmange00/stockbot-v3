//! The authenticated human pipe against a service loop that is busy
//! (`human_ipc::windows`). 2026-10-04: `stockctl stop` timed out five times in
//! a row ("human IPC timeout; command remains recoverable") because the
//! listener was a task on the loop's own thread — it read a request and wrote
//! a reply only when the loop yielded — and 2 s bounded the whole exchange
//! while one tick took ~5 s. The listener now has its own thread, and the
//! loop still answers at most one message per tick.
#![cfg(windows)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use stock_domain::sqlite::LeasePolicy;
use stock_host::human_ipc::windows::{
    EXCHANGE_DEADLINE, HumanClient, HumanPipeOptions, HumanServer, IO_DEADLINE, LOOP_REPLY_WAIT,
};
use stock_host::human_ipc::{HumanMessage, HumanResponse};
use stock_host::service::{HostService, Time};
use stock_runtime::human::HumanRequest;
use stock_runtime::lifecycle::ServiceKind;
use stock_surface::*;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "human-pipe-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn now(n: i64) -> Time {
    Time {
        monotonic_ns: n,
        unix_ns: 1_000_000_000 + n,
    }
}

/// A STOP for `account` from the OS principal `sid`, as `stockctl stop`
/// builds it.
fn stop(sid: &str, account: &str) -> HumanRequest {
    let auth = ActorAuth::new(
        ActorId::new(sid).unwrap(),
        AuthMethod::WindowsSid,
        sid,
        now(1).unix_ns,
    )
    .unwrap();
    HumanRequest {
        account: AccountId::new(account).unwrap(),
        command: HumanCommand::new(
            CommandId::new("pipe-stop").unwrap(),
            auth.actor().clone(),
            HumanCommandKind::RiskReducing(RiskReducing::Stop),
            EntityRef::new(EntityKind::System, EntityId::new(account).unwrap()).unwrap(),
            0,
            now(1).unix_ns,
            now(60_000_000_000).unix_ns,
            HumanPayload::empty(),
        )
        .unwrap(),
        evidence: RiskApproval::none().with_actor_auth(auth),
        received_at_ns: now(2).unix_ns,
        intake_revision: 0,
    }
}

/// The ordering the deadlines are designed around: the console waits longer
/// than the listener waits for the loop plus the reply's write, and a new
/// command (Inspect + Apply) fits the desk's 55 s console run.
#[test]
fn the_console_outwaits_the_listener_and_a_command_fits_the_desk_run() {
    assert!(EXCHANGE_DEADLINE > LOOP_REPLY_WAIT + IO_DEADLINE);
    assert!(EXCHANGE_DEADLINE * 2 < Duration::from_secs(55));
    // Longer than a tick spending ~5 s in one stage, the measured case.
    assert!(LOOP_REPLY_WAIT > Duration::from_secs(5));
}

/// A loop that spends 3 s in every step — longer than the whole exchange used
/// to be allowed — still answers the console: the listener reads the request
/// and holds the connection while the loop is busy, and the loop's answer at
/// its next turn reaches the console. Before, the listener only ran at the
/// loop's yield and the exchange timed out.
#[test]
fn a_console_is_answered_while_the_loop_is_in_a_slow_step() {
    let temp = Temp::new();
    let sid = stock_ipc::windows::process_user_sid(None).unwrap();
    let namespace = format!("stockbot-human-pipe-test-{}", std::process::id());
    let mut host = HostService::open(
        &temp.0,
        ServiceKind::Runtime,
        "human-pipe-test",
        now(1),
        LeasePolicy::DEFAULT,
        2_000_000_000,
    )
    .unwrap();
    let slow_step = Duration::from_secs(3);
    assert!(slow_step > IO_DEADLINE);
    // The service loop: its own current-thread runtime, a step that holds the
    // thread (no await), then at most one human message.
    let loop_runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (answered, waited) = loop_runtime.block_on(async {
        let mut server = HumanServer::start(HumanPipeOptions {
            namespace: namespace.clone(),
            runtime_sid: sid.clone(),
            operator_sid: sid.clone(),
            accounts: BTreeSet::from([AccountId::new("KR").unwrap()]),
        })
        .unwrap();
        // The console, on its own thread and runtime, as `stock-human` is.
        let request = stop(&sid, "KR");
        let console_sid = sid.clone();
        let console_namespace = namespace.clone();
        let console = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let started = Instant::now();
                let mut client = HumanClient::connect(&console_namespace, &console_sid).await?;
                let response = client.exchange(&HumanMessage::Inspect { request }).await;
                response.map(|response| (response, started.elapsed()))
            })
        });
        let mut tick = 1_i64;
        while !console.is_finished() {
            // The slow stage: the thread is held, nothing on it runs.
            std::thread::sleep(slow_step);
            tokio::task::yield_now().await;
            tick += 1;
            if let Ok(incoming) = server.incoming.try_recv() {
                server
                    .handle(incoming, &mut host, now(tick * 1_000_000))
                    .unwrap();
            }
            assert!(tick < 10, "the console was never answered");
        }
        console.join().unwrap().unwrap()
    });
    assert!(
        matches!(answered, HumanResponse::Revision { .. }),
        "{answered:?}"
    );
    // It was the slow loop that answered, not a fast path.
    assert!(
        waited >= slow_step - Duration::from_millis(100),
        "{waited:?}"
    );
}
