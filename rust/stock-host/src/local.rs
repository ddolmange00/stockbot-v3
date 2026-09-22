//! Thin process boundary: clock, stdin/Ctrl-C, and local named pipes only.
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use stock_domain::sqlite::LeasePolicy;
use stock_runtime::lifecycle::{ConditionStatement, ServiceKind, ServiceState};
use tokio::sync::mpsc;

use crate::service::{
    Clock, HostError, HostService, ReadinessSource, Request, Result, StopSource, Time,
};

const TICK: Duration = Duration::from_millis(50);
const IPC_TIMEOUT_NS: i64 = 2_000_000_000;

struct OsClock(Instant);
impl Clock for OsClock {
    fn sample(&mut self) -> Result<Time> {
        Ok(Time {
            monotonic_ns: i64::try_from(self.0.elapsed().as_nanos())
                .map_err(|_| HostError::Contract("monotonic clock overflow"))?,
            unix_ns: i64::try_from(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| HostError::Contract("system clock before epoch"))?
                    .as_nanos(),
            )
            .map_err(|_| HostError::Contract("system clock overflow"))?,
        })
    }
}

struct NoEvidence;
impl ReadinessSource for NoEvidence {
    fn observe(&mut self, _: ServiceKind, _: Time) -> Result<Vec<ConditionStatement>> {
        Ok(Vec::new())
    }
}
struct Stop(bool);
impl StopSource for Stop {
    fn stop_requested(&mut self) -> bool {
        self.0
    }
}

struct Options {
    directory: PathBuf,
    session: String,
    pipe: Option<PipeOptions>,
    #[cfg(windows)]
    human: Option<crate::human_ipc::windows::HumanPipeOptions>,
}
struct PipeOptions {
    namespace: String,
    runtime_sid: String,
    execd_sid: String,
}

fn options() -> Result<Options> {
    let mut args = std::env::args().skip(1);
    let directory = args.next().ok_or(HostError::Contract("usage: <service> <state-directory> [--session ID] [--pipe NAMESPACE --runtime-sid SID --execd-sid SID]"))?;
    let mut session = "stock-host.execution.v1".to_string();
    let mut namespace = None;
    let mut runtime_sid = None;
    let mut execd_sid = None;
    let mut human_namespace = None;
    let mut human_sid = None;
    let mut human_account = None;
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or(HostError::Contract("option requires value"))?;
        let slot = match flag.as_str() {
            "--session" => {
                session = value;
                continue;
            }
            "--pipe" => &mut namespace,
            "--runtime-sid" => &mut runtime_sid,
            "--execd-sid" => &mut execd_sid,
            "--human-pipe" => &mut human_namespace,
            "--human-sid" => &mut human_sid,
            "--human-account" => &mut human_account,
            _ => return Err(HostError::Contract("unknown service option")),
        };
        if slot.replace(value).is_some() {
            return Err(HostError::Contract("duplicate service option"));
        }
    }
    #[cfg(windows)]
    let human = match (
        human_namespace,
        human_sid,
        human_account,
        runtime_sid.clone(),
    ) {
        (None, None, None, _) => None,
        (Some(namespace), Some(operator_sid), Some(account), Some(runtime_sid)) => {
            Some(crate::human_ipc::windows::HumanPipeOptions {
                namespace,
                operator_sid,
                runtime_sid,
                account: stock_surface::AccountId::new(account)?,
            })
        }
        _ => {
            return Err(HostError::Contract(
                "human pipe requires runtime/operator SIDs and one explicit account",
            ));
        }
    };
    #[cfg(not(windows))]
    if human_namespace.is_some() || human_sid.is_some() || human_account.is_some() {
        return Err(HostError::Contract(
            "authenticated human pipe requires Windows",
        ));
    }
    let pipe = match (namespace, runtime_sid, execd_sid) {
        (None, None, None) => None,
        #[cfg(windows)]
        (None, Some(_), None) if human.is_some() => None,
        (Some(namespace), Some(runtime_sid), Some(execd_sid)) => Some(PipeOptions {
            namespace,
            runtime_sid,
            execd_sid,
        }),
        _ => {
            return Err(HostError::Contract(
                "pipe requires both explicit Windows identities",
            ));
        }
    };
    Ok(Options {
        directory: directory.into(),
        session,
        pipe,
        #[cfg(windows)]
        human,
    })
}

pub fn main_for(kind: ServiceKind) -> ExitCode {
    let result = options().and_then(|options| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(run(kind, options))
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

// Detached stdin thread cannot hold up Ctrl-C shutdown waiting on Tokio's
// blocking stdin pool. Input and delivery are bounded; EOF is not a stop signal.
fn commands() -> mpsc::Receiver<Request> {
    let (send, receive) = mpsc::channel(16);
    std::thread::spawn(move || {
        use std::io::{BufRead, Read};
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
            let result = stdin.by_ref().take(1025).read_until(b'\n', &mut line);
            match result {
                Ok(0) | Err(_) => break,
                Ok(_) if line.len() > 1024 => {
                    eprintln!("control request exceeds 1024 bytes");
                    break;
                }
                Ok(_) => match serde_json::from_slice::<Request>(&line) {
                    Ok(request) => {
                        if send.blocking_send(request).is_err() {
                            break;
                        }
                    }
                    Err(_) => eprintln!("invalid control request"),
                },
            }
        }
    });
    receive
}

async fn run(kind: ServiceKind, options: Options) -> Result<()> {
    #[cfg(windows)]
    let mut human = match options.human {
        Some(config) if kind == ServiceKind::Runtime => {
            Some(crate::human_ipc::windows::HumanServer::start(config)?)
        }
        Some(_) => return Err(HostError::Contract("human commands belong to runtime")),
        None => None,
    };
    // Validate ACL/endpoints before creating state or claiming ownership.
    let transport = match options.pipe {
        Some(pipe) => Some(pipe_worker(kind, pipe)?),
        None => None,
    };
    let mut clock = OsClock(Instant::now());
    let now = clock.sample()?;
    let mut host = HostService::open(
        &options.directory,
        kind,
        &options.session,
        now,
        LeasePolicy::DEFAULT,
        IPC_TIMEOUT_NS,
    )?;
    let mut input = commands();
    let mut evidence = NoEvidence;
    let mut stop = Stop(false);
    let mut interval = tokio::time::interval(TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let signal = tokio::signal::ctrl_c();
    tokio::pin!(signal);
    let mut transport = transport;
    let mut generation = None;
    let mut sent_through = 0;
    let mut last_ping = now.monotonic_ns;
    let mut previous = String::new();
    let output = health_output();
    loop {
        tokio::select! {
            result = &mut signal, if !stop.0 => { result?; stop.0 = true; },
            _ = interval.tick() => {},
        }
        let snapshot = match host.step(&mut clock, &mut stop, &mut evidence) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                output.publish(serde_json::to_string(&host.snapshot())?);
                return Err(error);
            }
        };
        if snapshot.lifecycle_state == ServiceState::Stopped {
            output.publish(serde_json::to_string(&snapshot)?);
            return Ok(());
        }
        let now = clock.sample()?;
        #[cfg(windows)]
        if let Some(server) = human.as_mut() {
            // At most one command per tick: console load cannot starve leases.
            if let Ok(incoming) = server.incoming.try_recv() {
                server.handle(incoming, &mut host, now)?;
            }
        }
        // At most one local command per tick; a control flood cannot starve lease/IPC.
        if let Ok(request) = input.try_recv() {
            if matches!(request, Request::Reconcile { .. }) {
                eprintln!("use stock-human HumanCommand for audited reconciliation");
                continue;
            }
            match host.request(request, now) {
                Ok(snapshot) => output.publish(serde_json::to_string(&snapshot)?),
                Err(_) => eprintln!("control request refused"),
            }
        }
        if let Some(transport) = transport.as_mut() {
            // Bounded work per tick; no telemetry shares this channel or task.
            for _ in 0..16 {
                let Ok(event) = transport.events.try_recv() else {
                    break;
                };
                match event {
                    PipeEvent::Connected(epoch) => {
                        generation = Some(epoch);
                        sent_through = 0;
                        let hello = host.begin_connection(now)?;
                        transport.send(epoch, hello)?;
                    }
                    PipeEvent::Frame(epoch, frame) if generation == Some(epoch) => {
                        match host.receive_frame(frame, now) {
                            Ok(Some(reply)) => transport.send(epoch, reply)?,
                            Ok(None) => {}
                            Err(_) => {
                                transport.close(epoch)?;
                                host.disconnect(now, "EXECUTION_PROTOCOL_REJECTED")?;
                                generation = None;
                            }
                        }
                    }
                    PipeEvent::Disconnected(epoch) if generation == Some(epoch) => {
                        host.disconnect(now, "EXECUTION_PEER_UNAVAILABLE")?;
                        generation = None;
                    }
                    _ => {}
                }
            }
            if let Some(epoch) = generation {
                if host.snapshot().execution_connected {
                    for frame in host
                        .replay(now)?
                        .into_iter()
                        .filter(|f| f.header().seq > sent_through)
                        .take(8)
                        .collect::<Vec<_>>()
                    {
                        let seq = frame.header().seq;
                        transport.send(epoch, frame)?;
                        sent_through = seq;
                    }
                    if now.monotonic_ns - last_ping >= IPC_TIMEOUT_NS / 4 {
                        transport.send(epoch, host.ping()?)?;
                        last_ping = now.monotonic_ns;
                    }
                } else if host.snapshot().fault == Some("EXECUTION_PEER_TIMEOUT") {
                    transport.close(epoch)?;
                    generation = None;
                }
            }
        }
        let encoded = serde_json::to_string(&host.snapshot())?;
        if encoded != previous {
            output.publish(encoded.clone());
            previous = encoded;
        }
    }
}

// An absent/slow/broken health consumer cannot backpressure the execution loop.
// Only observational snapshots may be dropped; IPC/outbox never uses this sink.
struct HealthOutput(std::sync::mpsc::SyncSender<String>);
impl HealthOutput {
    fn publish(&self, value: String) {
        let _ = self.0.try_send(value);
    }
}
fn health_output() -> HealthOutput {
    let (send, receive) = std::sync::mpsc::sync_channel::<String>(1);
    std::thread::spawn(move || {
        use std::io::Write;
        // Write through a duplicated OS handle, not Rust's global stdout lock:
        // even process-exit flushing must not wait for a blocked surface sink.
        #[cfg(windows)]
        let handle = {
            use std::os::windows::io::AsHandle;
            std::io::stdout().as_handle().try_clone_to_owned()
        };
        #[cfg(unix)]
        let handle = {
            use std::os::fd::AsFd;
            std::io::stdout().as_fd().try_clone_to_owned()
        };
        let Ok(handle) = handle else {
            return;
        };
        let mut stdout = std::fs::File::from(handle);
        for value in receive {
            if writeln!(stdout, "{value}")
                .and_then(|_| stdout.flush())
                .is_err()
            {
                break;
            }
        }
    });
    HealthOutput(send)
}

enum PipeEvent {
    Connected(u64),
    Frame(u64, stock_ipc::Frame),
    Disconnected(u64),
}
enum PipeCommand {
    Send(u64, stock_ipc::Frame),
    Close(u64),
}
struct PipeWorker {
    commands: mpsc::Sender<PipeCommand>,
    events: mpsc::Receiver<PipeEvent>,
}
impl PipeWorker {
    fn send(&self, epoch: u64, frame: stock_ipc::Frame) -> Result<()> {
        self.commands
            .try_send(PipeCommand::Send(epoch, frame))
            .map_err(|_| HostError::Contract("execution pipe backpressure"))
    }
    fn close(&self, epoch: u64) -> Result<()> {
        self.commands
            .try_send(PipeCommand::Close(epoch))
            .map_err(|_| HostError::Contract("execution pipe backpressure"))
    }
}

#[cfg(not(windows))]
fn pipe_worker(_: ServiceKind, _: PipeOptions) -> Result<PipeWorker> {
    Err(HostError::Contract("named pipes require Windows"))
}

#[cfg(windows)]
fn pipe_worker(kind: ServiceKind, options: PipeOptions) -> Result<PipeWorker> {
    use stock_ipc::{
        Execution,
        windows::{Endpoint, PipeIdentities},
    };
    let endpoint = Endpoint::<Execution>::new(&options.namespace)?;
    let identities = PipeIdentities::from_sids(&options.runtime_sid, &options.execd_sid)?;
    let (send, commands) = mpsc::channel(32);
    let (events, receive) = mpsc::channel(32);
    tokio::spawn(async move {
        let mut commands = commands;
        let mut epoch = 0_u64;
        while !events.is_closed() {
            epoch += 1;
            if kind == ServiceKind::Execd {
                match endpoint.bind(&identities, IPC_TIMEOUT_NS) {
                    Ok(mut pipe) => {
                        // Dedicated task, so an absent client never stalls core heartbeat.
                        if pipe.connect().await.is_ok() {
                            serve_pipe(&mut pipe, epoch, &events, &mut commands).await;
                        }
                    }
                    Err(_) => {
                        let _ = events.send(PipeEvent::Disconnected(epoch)).await;
                    }
                }
            } else if let Ok(mut pipe) = endpoint.open(IPC_TIMEOUT_NS) {
                serve_pipe(&mut pipe, epoch, &events, &mut commands).await;
            }
            tokio::time::sleep(TICK).await;
        }
    });
    Ok(PipeWorker {
        commands: send,
        events: receive,
    })
}

#[cfg(windows)]
async fn serve_pipe<P: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    pipe: &mut stock_ipc::windows::Pipe<stock_ipc::Execution, P>,
    epoch: u64,
    events: &mpsc::Sender<PipeEvent>,
    commands: &mut mpsc::Receiver<PipeCommand>,
) {
    use stock_ipc::DecodeEvent;
    use tokio::time::timeout;
    if events.send(PipeEvent::Connected(epoch)).await.is_err() {
        return;
    }
    loop {
        // Never cancel a partial write to service a tick/read. Deadline failure
        // drops the whole connection; durable outbox drives the next replay.
        if let Ok(command) = commands.try_recv() {
            match command {
                PipeCommand::Close(id) if id == epoch => break,
                PipeCommand::Send(id, frame)
                    if id == epoch
                        && !matches!(
                            timeout(
                                Duration::from_nanos(IPC_TIMEOUT_NS as u64),
                                pipe.write_frame(&frame)
                            )
                            .await,
                            Ok(Ok(()))
                        ) =>
                {
                    break;
                }
                _ => {}
            }
        }
        // Pipe::read retains decoder/partial deadlines across cancellation.
        match timeout(TICK, pipe.read()).await {
            Ok(Ok(decoded)) => {
                let mut rejected = false;
                for event in decoded {
                    match event {
                        DecodeEvent::Frame(frame) => {
                            if events.send(PipeEvent::Frame(epoch, frame)).await.is_err() {
                                return;
                            }
                        }
                        DecodeEvent::Reject(_) => {
                            rejected = true;
                            break;
                        }
                    }
                }
                if rejected {
                    break;
                }
            }
            Ok(Err(_)) => break,
            Err(_) => {}
        }
        if events.is_closed() {
            return;
        }
    }
    let _ = events.send(PipeEvent::Disconnected(epoch)).await;
}
