//! One-shot, non-UI break-glass console. Restart first recovers the outbox,
//! then accepts newline-delimited HumanSubmission JSON from inherited stdin.
//!
//! Recovery settles every pending command on its own (`human::settle`): an
//! expired RECEIVED command expires here, a runtime refusal ends its command
//! REJECTED with the runtime's reason, and a command the runtime cannot answer
//! now stays recoverable — none of them holds back another command or the
//! submission on stdin. Only a failure of `human.sqlite` itself stops the run,
//! naming the command. A console killed mid-run (TerminateProcess) cannot hand
//! its writer lease back; a console started within
//! `stock_domain::sqlite::LEASE_TTL_NS` (30 s) of the killed one's last
//! heartbeat is refused (`LeaseHeld`), and one started after it claims it.
#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("stock-human requires authenticated Windows local IPC");
    std::process::ExitCode::FAILURE
}

#[cfg(windows)]
fn now() -> stock_host::service::Result<i64> {
    use stock_host::service::HostError;
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| HostError::Contract("clock before epoch"))?
            .as_nanos(),
    )
    .map_err(|_| HostError::Contract("clock overflow"))
}

/// The runtime's human pipe, one connection per exchange.
#[cfg(windows)]
struct Pipe<'a> {
    runtime: &'a tokio::runtime::Runtime,
    namespace: &'a str,
    runtime_sid: &'a str,
}
#[cfg(windows)]
impl stock_host::human::HumanTransport for Pipe<'_> {
    fn exchange(
        &mut self,
        message: &stock_host::human_ipc::HumanMessage,
    ) -> stock_host::service::Result<stock_host::human_ipc::HumanResponse> {
        use stock_host::human_ipc::windows::HumanClient;
        self.runtime.block_on(async {
            let mut client = HumanClient::connect(self.namespace, self.runtime_sid).await?;
            client.exchange(message).await
        })
    }
}

#[cfg(windows)]
fn report(id: &stock_surface::CommandId, settled: &stock_host::human::Settled) {
    use stock_host::human::Settled;
    match settled {
        Settled::Terminal => {}
        Settled::Retry(why) => {
            eprintln!("command {id} stays recoverable (next stock-human run): {why}");
        }
        Settled::Foreign => {
            eprintln!("command {id} was taken in by another principal; left for it");
        }
    }
}

#[cfg(windows)]
fn run() -> stock_host::service::Result<()> {
    use std::io::{BufRead, Read};
    use stock_domain::sqlite::LeasePolicy;
    use stock_host::{
        human::{self, HumanStore, HumanSubmission, HumanTransport},
        human_ipc::{HumanMessage, HumanResponse},
        service::HostError,
    };
    use stock_runtime::human::HumanRequest;
    use stock_surface::{ActorAuth, ActorId, AuthMethod};
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err(HostError::Contract(
            "usage: stock-human <human-state-directory> <namespace> <runtime-sid>",
        ));
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let principal = stock_ipc::windows::process_user_sid(None)?;
    let mut pipe = Pipe {
        runtime: &runtime,
        namespace: &args[1],
        runtime_sid: &args[2],
    };
    let mut clock = now;
    let mut store = HumanStore::open(std::path::Path::new(&args[0]), now()?, LeasePolicy::DEFAULT)?;
    // Blocking stdin runs outside the async runtime. No runtime/execd writer,
    // credentials or broker client exists in this bin; a LIVE_ENABLE /
    // LIVE_DISABLE is only ever the approval row the runtime's receipt names
    // (`HumanStore::finish`), never a decision of this bin.
    match human::recover_pending(&mut store, &principal, &mut pipe, &mut clock) {
        Ok(outcomes) => {
            for (id, settled) in &outcomes {
                report(id, settled);
            }
        }
        Err((id, error)) => {
            let _ = store.release();
            match id {
                Some(id) => eprintln!("human ledger failed while recovering command {id}"),
                None => eprintln!("human ledger failed while listing pending commands"),
            }
            return Err(error);
        }
    }
    store.release()?;
    drop(store);
    let mut stdin = std::io::stdin().lock();
    loop {
        let mut line = Vec::new();
        if stdin.by_ref().take(65_537).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.len() > 65_536 {
            return Err(HostError::Contract("human command exceeds 64 KiB"));
        }
        let submission: HumanSubmission = serde_json::from_slice(&line)?;
        if submission.approval.actor_auth().is_some() {
            return Err(HostError::Contract(
                "actor_auth must come from the OS, not JSON",
            ));
        }
        let id = submission.command.command_id().clone();
        let at = now()?;
        let mut store = HumanStore::open(std::path::Path::new(&args[0]), at, LeasePolicy::DEFAULT)?;
        // A refused submission (an account the runtime does not serve, a
        // runtime that is down) still hands the lease back, so the next
        // console is not held off for a lease TTL by one that already exited.
        let submitted = (|| -> stock_host::service::Result<()> {
            let peer = ActorAuth::new(
                ActorId::new(&principal)?,
                AuthMethod::WindowsSid,
                &principal,
                at,
            )?;
            let request = if let Some(old) = store.request(&id)? {
                if old.command != submission.command || old.account != submission.account {
                    return Err(HostError::Contract("command id conflict"));
                }
                old
            } else {
                let mut request = HumanRequest {
                    account: submission.account,
                    command: submission.command,
                    evidence: submission.approval.with_actor_auth(peer.clone()),
                    received_at_ns: at,
                    intake_revision: 0,
                };
                request.intake_revision = match pipe.exchange(&HumanMessage::Inspect {
                    request: request.clone(),
                })? {
                    HumanResponse::Revision { revision } => revision,
                    HumanResponse::Refused { reason, .. } => {
                        // Nothing was taken in: the refusal is the answer.
                        eprintln!(
                            "runtime refused command {id} before intake: {}",
                            reason.as_deref().unwrap_or("no reason given")
                        );
                        return Err(HostError::Contract("runtime revision read refused"));
                    }
                    HumanResponse::Receipt { .. } => {
                        return Err(HostError::Contract("runtime revision read refused"));
                    }
                };
                request.received_at_ns = now()?;
                request
            };
            store.receive(
                request.clone(),
                &peer,
                if store.request(&id)?.is_some() {
                    at
                } else {
                    request.received_at_ns
                },
            )?;
            let settled = human::settle(&mut store, &id, &principal, &mut pipe, &mut clock)
                .inspect_err(|_| eprintln!("human ledger failed while settling command {id}"))?;
            report(&id, &settled);
            println!("{}", serde_json::to_string(&store.record(&id)?)?);
            // A submission the runtime has not answered is not done: the exit
            // status says so, as it did before recovery was per command.
            match settled {
                human::Settled::Terminal => Ok(()),
                _ => Err(HostError::Contract(
                    "runtime did not answer; the durable command stays recoverable",
                )),
            }
        })();
        let released = store.release();
        submitted?;
        released?;
    }
    Ok(())
}
