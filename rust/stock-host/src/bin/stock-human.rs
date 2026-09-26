//! One-shot, non-UI break-glass console. Restart first recovers the outbox,
//! then accepts newline-delimited HumanSubmission JSON from inherited stdin.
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
#[cfg(windows)]
fn run() -> stock_host::service::Result<()> {
    use std::io::{BufRead, Read};
    use stock_domain::sqlite::LeasePolicy;
    use stock_host::{
        human::{HumanStore, HumanSubmission},
        human_ipc::{HumanMessage, HumanResponse, windows::HumanClient},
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
    let mut store = HumanStore::open(std::path::Path::new(&args[0]), now()?, LeasePolicy::DEFAULT)?;
    // Blocking stdin runs outside the async runtime. No runtime/execd writer,
    // credentials, broker client or live-enable capability exists in this bin.
    loop {
        let pending = store.pending()?;
        if pending.is_empty() {
            break;
        }
        for id in pending {
            runtime.block_on(recover(&mut store, &id, &args[1], &args[2], &principal))?;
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
                request.intake_revision = runtime.block_on(async {
                    let mut client = HumanClient::connect(&args[1], &args[2]).await?;
                    match client
                        .exchange(&HumanMessage::Inspect {
                            request: request.clone(),
                        })
                        .await?
                    {
                        HumanResponse::Revision { revision } => Ok(revision),
                        _ => Err(HostError::Contract("runtime revision read refused")),
                    }
                })?;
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
            runtime.block_on(recover(&mut store, &id, &args[1], &args[2], &principal))?;
            println!("{}", serde_json::to_string(&store.record(&id)?)?);
            Ok(())
        })();
        let released = store.release();
        submitted?;
        released?;
    }
    Ok(())
}
#[cfg(windows)]
async fn recover(
    store: &mut stock_host::human::HumanStore,
    id: &stock_surface::CommandId,
    namespace: &str,
    runtime_sid: &str,
    principal: &str,
) -> stock_host::service::Result<()> {
    use stock_host::{
        human_ipc::{HumanMessage, HumanResponse, windows::HumanClient},
        service::HostError,
    };
    let request = store
        .request(id)?
        .ok_or(HostError::Contract("missing durable command"))?;
    if request
        .evidence
        .actor_auth()
        .is_none_or(|auth| auth.principal() != principal)
    {
        return Err(HostError::Contract(
            "recovery requires the original authenticated principal",
        ));
    }
    let record = store
        .record(id)?
        .ok_or(HostError::Contract("missing record"))?;
    if matches!(
        record.state(),
        stock_domain::human::HumanCommandState::Applied
            | stock_domain::human::HumanCommandState::Rejected
    ) {
        return Ok(());
    }
    store.renew(now()?)?;
    let mut client = HumanClient::connect(namespace, runtime_sid).await?;
    let revision = if record.state() == stock_domain::human::HumanCommandState::Dispatched {
        0
    } else {
        match client.exchange(&HumanMessage::Inspect { request }).await? {
            HumanResponse::Revision { revision } => revision,
            _ => return Err(HostError::Contract("runtime revision read refused")),
        }
    };
    if let Some(request) = store.prepare(id, now()?, revision)? {
        match client.exchange(&HumanMessage::Apply { request }).await? {
            HumanResponse::Receipt { receipt } => store.finish(&receipt)?,
            _ => {
                return Err(HostError::Contract(
                    "runtime dispatch refused; durable command retained",
                ));
            }
        }
    }
    Ok(())
}
