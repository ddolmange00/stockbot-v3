//! Dedicated local human control pipe, separate from execution and telemetry.
//! Frames provide bounds/CRC; OS peer SID verification provides authentication.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use stock_runtime::human::{HumanReceipt, HumanRequest, bind_peer};
use stock_surface::{AccountId, ActorAuth, ActorId, AuthMethod};

use crate::service::{HostError, HostService, Result, Time};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", deny_unknown_fields)]
pub enum HumanMessage {
    Inspect { request: HumanRequest },
    Apply { request: HumanRequest },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "response", deny_unknown_fields)]
pub enum HumanResponse {
    Revision {
        revision: u64,
    },
    Receipt {
        receipt: Box<HumanReceipt>,
    },
    /// The runtime did not take the command. `terminal` says the runtime read
    /// its own state and holds no receipt for this command, so the console may
    /// end the command REJECTED with `reason`; otherwise the runtime could not
    /// evaluate it now (fenced, stopped, storage fault) and the command stays
    /// recoverable. An answer without the fields is the non-terminal one.
    Refused {
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        terminal: bool,
    },
}

impl HumanResponse {
    fn refused(reason: &str, terminal: bool) -> Self {
        Self::Refused {
            reason: Some(reason.to_owned()),
            terminal,
        }
    }
}

/// The refusals after which the runtime is known to hold no receipt for the
/// command and will not take it: the peer is not the command's actor, the
/// durable ledger does not show it dispatched, a protective target belongs to
/// another account, or a draining runtime (which returns any receipt it
/// already has first). Every other failure — fenced or stopped writer, storage
/// or clock fault — leaves the command recoverable.
fn terminal(error: &HostError) -> Option<&'static str> {
    match error {
        HostError::Contract(
            reason @ ("runtime is draining"
            | "unauthenticated human runtime dispatch"
            | "human command was not durably received"
            | "human command lacks matching durable DISPATCHED evidence"
            | "position belongs to another account"),
        ) => Some(reason),
        _ => None,
    }
}

fn refused_by(error: &HostError) -> HumanResponse {
    match terminal(error) {
        Some(reason) => HumanResponse::refused(reason, true),
        None => HumanResponse::refused(
            match error {
                HostError::Contract(reason) => reason,
                HostError::Fenced => "HOST_WRITER_FENCED",
                HostError::Domain(_) => "DURABLE_STATE_FAILED",
                _ => "RUNTIME_UNAVAILABLE",
            },
            false,
        ),
    }
}

/// The runtime's answer to one human message from the verified OS principal
/// `principal`, over a pipe that serves `accounts`. The pipe server calls
/// exactly this; it has no Windows dependency so its decisions are tested
/// in-process.
pub fn answer(
    host: &mut HostService,
    accounts: &BTreeSet<AccountId>,
    message: &HumanMessage,
    principal: &str,
    now: Time,
) -> Result<HumanResponse> {
    let auth = ActorAuth::new(
        ActorId::new(principal)?,
        AuthMethod::WindowsSid,
        principal,
        now.unix_ns,
    )?;
    let (HumanMessage::Inspect { request } | HumanMessage::Apply { request }) = message;
    if !bind_peer(request, &auth) {
        return Ok(HumanResponse::refused(
            "verified IPC peer does not own the command's actor provenance",
            true,
        ));
    }
    // Account-scoped commands act on the account they name; DRAIN and STOP act
    // on this whole process whichever served account they are recorded under
    // (`stock_runtime::human::HumanEffect`).
    let served = accounts.contains(&request.account);
    Ok(match message {
        HumanMessage::Inspect { .. } if !served => {
            HumanResponse::refused("account is not served by this runtime's human pipe", true)
        }
        HumanMessage::Inspect { request } => match host.human_revision(request, now) {
            Ok(revision) => HumanResponse::Revision { revision },
            Err(error) => refused_by(&error),
        },
        // A receipt the runtime already wrote is a fact and is returned even
        // when the account is no longer served; only a command it never took
        // is refused.
        HumanMessage::Apply { request } if !served => match host.human_receipt(request, now) {
            Ok(Some(receipt)) => HumanResponse::Receipt {
                receipt: Box::new(receipt),
            },
            Ok(None) => {
                HumanResponse::refused("account is not served by this runtime's human pipe", true)
            }
            Err(error) => refused_by(&error),
        },
        HumanMessage::Apply { request } => match host.apply_human(request, &auth, now) {
            Ok(receipt) => HumanResponse::Receipt {
                receipt: Box::new(receipt),
            },
            Err(error) => refused_by(&error),
        },
    })
}

#[cfg(windows)]
pub mod windows {
    use super::{HumanMessage, HumanResponse};
    use crate::service::{HostError, HostService, Result, Time};
    use std::collections::BTreeSet;
    use std::time::Duration;
    use stock_ipc::windows::{Client, Endpoint, PipeIdentities, Server};
    use stock_ipc::{Channel, DecodeEvent, Execution, Frame};
    use stock_surface::AccountId;
    use tokio::sync::{mpsc, oneshot};
    use tokio::time::timeout;

    /// One frame's I/O on the human pipe — a reply written, the next request
    /// read, a client's connect waiting out the re-bind after the previous
    /// client — and the half-frame bound the pipe is opened with
    /// (`TIMEOUT_NS`).
    pub const IO_DEADLINE: Duration = Duration::from_secs(2);
    const TIMEOUT_NS: i64 = 2_000_000_000;
    /// How long the listener waits for the service loop's answer to one
    /// message. The loop takes at most one human message per tick, after the
    /// tick's host step, so a message waits up to one whole tick: a runner
    /// tick (1.7~2.4 s measured on the Shadow runner) plus the host sample and
    /// telemetry. 2 s for the whole exchange was below that: STOP timed out
    /// five times in a row against a loop spending ~5 s per host sample
    /// (2026-10-04, the 09-29 build). Seven seconds holds a several-second
    /// tick with room; a loop away longer than that is close to what the
    /// execution pipe's keepalive still covers (`local.rs` `KEEPALIVE_COVER`,
    /// 10 s), and the command stays recoverable in `human.sqlite` for the
    /// console's next run.
    ///
    /// 20 s since RUNNER-LOOP-1020 (2026-10-20): a pass of the loop reached 17 s with ~200
    /// candidates waiting (offline replay of that morning, the fixed build) and STOP went
    /// unanswered at 7 s against 30 s passes the same morning — the command stayed recoverable
    /// and applied minutes later. It is a wait for the loop, not a safety bound.
    pub const LOOP_REPLY_WAIT: Duration = Duration::from_secs(20);
    /// The console's bound on one exchange: its request written, the loop's
    /// answer ([`LOOP_REPLY_WAIT`]) and the reply written back
    /// ([`IO_DEADLINE`]), with a second to spare for its own write, so the
    /// listener gives up first. A new command is two exchanges (Inspect,
    /// Apply), so a command over the slowest answered tick, with nothing else
    /// pending to recover first, stays inside the desk's 55 s `stock-human`
    /// run (`surface_http::command` `DOOR_TIMEOUT`), which kills a console
    /// that overruns it and leaves its ledger lease held.
    pub const EXCHANGE_DEADLINE: Duration = Duration::from_secs(24);
    const _: () = assert!(
        EXCHANGE_DEADLINE.as_millis() > LOOP_REPLY_WAIT.as_millis() + IO_DEADLINE.as_millis()
    );
    const _: () = assert!(2 * EXCHANGE_DEADLINE.as_secs() < 55);
    /// 20 ms apart: the whole IO_DEADLINE, then the endpoint is declared dead.
    const REBIND_ATTEMPTS: u32 = 100;
    #[derive(Clone)]
    pub struct HumanPipeOptions {
        pub namespace: String,
        pub runtime_sid: String,
        pub operator_sid: String,
        /// Every account this deployment opened (one per market). Each command
        /// is addressed to exactly one of them; nothing else is served.
        pub accounts: BTreeSet<AccountId>,
    }
    pub struct Incoming {
        message: HumanMessage,
        principal: String,
        reply: oneshot::Sender<HumanResponse>,
    }
    pub struct HumanServer {
        pub incoming: mpsc::Receiver<Incoming>,
        accounts: BTreeSet<AccountId>,
    }
    impl HumanServer {
        /// Bind before opening databases. The configured accounts are an
        /// OS-host permission, not a scope a request may choose for itself: a
        /// request names one of them or is refused.
        ///
        /// The listener runs on its own OS thread and Tokio runtime, like the
        /// execution pipe's worker (`local.rs` `pipe_worker`). As a task on the
        /// service loop's single-threaded runtime it read a request and wrote
        /// a reply only while that loop awaited, so a loop busy for seconds
        /// left the console's exchange unanswered whatever the deadline. Here
        /// it accepts, reads, waits for the loop's answer and writes it
        /// whatever the loop is doing; every decision is still the loop's
        /// ([`HumanServer::handle`], at most one message per tick). The thread
        /// ends once this server is dropped.
        pub fn start(options: HumanPipeOptions) -> Result<Self> {
            if options.accounts.is_empty() {
                return Err(HostError::Contract(
                    "human pipe requires at least one account",
                ));
            }
            let endpoint = Endpoint::<Execution>::new(&format!("{}-human", options.namespace))?;
            let identities =
                PipeIdentities::for_human_control(&options.runtime_sid, &options.operator_sid)?;
            if stock_ipc::windows::process_user_sid(None)? != options.runtime_sid {
                return Err(HostError::Contract(
                    "runtime process SID does not match human endpoint configuration",
                ));
            }
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            // Bound here, on the listener's own runtime, so a refused bind
            // still refuses the start.
            let listener = {
                let _context = runtime.enter();
                endpoint
                    .bind(&identities, TIMEOUT_NS)
                    .map_err(|_| HostError::Contract("human pipe bind failed"))?
            };
            let (send, incoming) = mpsc::channel::<Incoming>(16);
            let operator_sid = options.operator_sid;
            std::thread::Builder::new()
                .name("human-pipe".into())
                .spawn(move || {
                    // Tiny and mostly parked in I/O; above the process's other
                    // threads, as the execution pipe worker is, so a process
                    // started at below-normal priority still answers. A refusal
                    // leaves it at the default, which is only slower.
                    // SAFETY: the pseudo-handle of the calling thread, no ownership.
                    unsafe {
                        use windows_sys::Win32::System::Threading::{
                            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
                        };
                        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
                    }
                    runtime.block_on(listen(listener, endpoint, identities, operator_sid, send));
                })?;
            Ok(Self {
                incoming,
                accounts: options.accounts,
            })
        }
        pub fn handle(&self, incoming: Incoming, host: &mut HostService, now: Time) -> Result<()> {
            let response = super::answer(
                host,
                &self.accounts,
                &incoming.message,
                &incoming.principal,
                now,
            )?;
            // A dropped response leaves a durable DISPATCHED command to retry.
            let _ = incoming.reply.send(response);
            Ok(())
        }
    }

    /// The human pipe's listener, on its own thread ([`HumanServer::start`]):
    /// one operator connection at a time, each message handed to the service
    /// loop and its answer written back. A message the loop does not answer
    /// within [`LOOP_REPLY_WAIT`] drops the connection; the command stays
    /// recoverable in `human.sqlite` and the console re-sends it.
    async fn listen(
        mut listener: Server<Execution>,
        endpoint: Endpoint<Execution>,
        identities: PipeIdentities,
        operator_sid: String,
        send: mpsc::Sender<Incoming>,
    ) {
        loop {
            tokio::select! {
                connected = listener.connect() => if let Err(error) = connected {
                    eprintln!("human pipe listener stopped: {error}");
                    break;
                },
                // The service loop dropped its server: nothing will answer.
                () = send.closed() => break,
            }
            let peer = listener.peer_user_sid();
            if peer
                .as_ref()
                .is_ok_and(|principal| *principal == operator_sid)
            {
                let principal = peer.expect("checked above");
                loop {
                    let decoded = match timeout(IO_DEADLINE, listener.read()).await {
                        Ok(Ok(events)) => events,
                        _ => break,
                    };
                    let mut failed = false;
                    for event in decoded {
                        let DecodeEvent::Frame(frame) = event else {
                            failed = true;
                            break;
                        };
                        let message = match serde_json::from_slice(frame.payload()) {
                            Ok(message) => message,
                            Err(_) => {
                                failed = true;
                                break;
                            }
                        };
                        let (reply, result) = oneshot::channel();
                        if send
                            .try_send(Incoming {
                                message,
                                principal: principal.clone(),
                                reply,
                            })
                            .is_err()
                        {
                            failed = true;
                            break;
                        }
                        let response = match timeout(LOOP_REPLY_WAIT, result).await {
                            Ok(Ok(response)) => response,
                            _ => {
                                failed = true;
                                break;
                            }
                        };
                        let reply = serde_json::to_vec(&response).ok().and_then(|bytes| {
                            Frame::new(Channel::Execution, frame.header().seq, &bytes).ok()
                        });
                        let Some(reply) = reply else {
                            failed = true;
                            break;
                        };
                        if !matches!(
                            timeout(IO_DEADLINE, listener.write_frame(&reply)).await,
                            Ok(Ok(()))
                        ) {
                            failed = true;
                            break;
                        }
                    }
                    if failed {
                        break;
                    }
                }
            } else {
                eprintln!("human pipe peer refused: principal is not the operator SID");
            }
            drop(listener);
            if send.is_closed() {
                break;
            }
            // mio closes the previous instance asynchronously; with max_instances(1)
            // the OS answers ERROR_PIPE_BUSY until it is gone. Retry per tick like the
            // execution pipe worker instead of letting the human endpoint die.
            // Bounded: a name that stays taken or an ACL that keeps failing is not
            // transient, and a silently dead control endpoint is worse than a loud one.
            let mut attempts = 0_u32;
            listener = loop {
                match endpoint.bind(&identities, TIMEOUT_NS) {
                    Ok(pipe) => break pipe,
                    Err(error) => {
                        attempts += 1;
                        if send.is_closed() || attempts >= REBIND_ATTEMPTS {
                            eprintln!(
                                "human pipe rebind failed after {attempts} attempts; \
                                 endpoint closed: {error}"
                            );
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                }
            };
        }
    }

    pub struct HumanClient {
        pipe: Client<Execution>,
        sequence: u64,
    }
    impl HumanClient {
        pub async fn connect(namespace: &str, runtime_sid: &str) -> Result<Self> {
            let endpoint = Endpoint::<Execution>::new(&format!("{namespace}-human"))?;
            // The server owns one instance and re-binds after each client. Between a
            // client hang-up and that re-bind the OS answers ERROR_PIPE_BUSY (231) or
            // ERROR_FILE_NOT_FOUND (2); both are transient and are waited out, as the
            // Win32 WaitNamedPipe contract requires. Anything else, or the deadline, fails.
            // A busy pipe is another console's exchange in progress and is waited out
            // for as long as one exchange may take; an absent one is a re-bind of a
            // few milliseconds or a runtime that is not running, and is not waited on
            // longer than one frame's I/O.
            let started = tokio::time::Instant::now();
            let pipe = loop {
                match endpoint.open(TIMEOUT_NS) {
                    Ok(pipe) => break pipe,
                    Err(stock_ipc::windows::PipeError::Io(error))
                        if match error.raw_os_error() {
                            Some(231) => started.elapsed() < EXCHANGE_DEADLINE,
                            Some(2) => started.elapsed() < IO_DEADLINE,
                            _ => false,
                        } =>
                    {
                        tokio::time::sleep(Duration::from_millis(20)).await
                    }
                    Err(error) => {
                        eprintln!(
                            "human runtime pipe {} unavailable: {error}",
                            endpoint.name()
                        );
                        return Err(HostError::Contract("human runtime pipe unavailable"));
                    }
                }
            };
            if pipe.peer_user_sid()? != runtime_sid {
                return Err(HostError::Contract("human pipe server SID mismatch"));
            }
            Ok(Self { pipe, sequence: 0 })
        }
        pub async fn exchange(&mut self, message: &HumanMessage) -> Result<HumanResponse> {
            self.sequence = self
                .sequence
                .checked_add(1)
                .ok_or(HostError::Contract("human IPC sequence overflow"))?;
            let frame = Frame::new(
                Channel::Execution,
                self.sequence,
                &serde_json::to_vec(message)?,
            )?;
            let result = timeout(EXCHANGE_DEADLINE, async {
                self.pipe.write_frame(&frame).await.map_err(|_| {
                    HostError::Contract("human dispatch failed; retry durable command")
                })?;
                loop {
                    // Exactly one reply frame is expected; the first decoded event
                    // decides, and an empty read keeps waiting until the deadline.
                    let events = self.pipe.read().await.map_err(|_| {
                        HostError::Contract("human reply lost; retry durable command")
                    })?;
                    if let Some(event) = events.into_iter().next() {
                        return match event {
                            DecodeEvent::Frame(reply) if reply.header().seq == self.sequence => {
                                Ok(serde_json::from_slice(reply.payload())?)
                            }
                            _ => Err(HostError::Contract("invalid human IPC response")),
                        };
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await;
            result.map_err(|_| {
                HostError::Contract("human IPC timeout; command remains recoverable")
            })?
        }
    }
}
