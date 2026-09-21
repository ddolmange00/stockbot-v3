use std::path::PathBuf;
use std::process::ExitCode;

use stock_domain::sqlite::{
    Durability, EXECUTION_DDL, EXECUTION_SCHEMA_VERSION, RUNTIME_DDL, RUNTIME_SCHEMA_VERSION,
    durability_for, open_with_wal,
};
pub use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::lifecycle::{ReadyEvidence, ServiceFsm, ServiceState};

pub fn main_for(service: ServiceKind) -> ExitCode {
    match boot(service) {
        Ok(summary) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn state_dir() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or("usage: <service> <state-directory>")?;
    if args.next().is_some() {
        return Err("usage: <service> <state-directory>".into());
    }
    Ok(path.into())
}

fn boot(service: ServiceKind) -> Result<String, Box<dyn std::error::Error>> {
    let state_dir = state_dir()?;
    let (filename, ddl, version, service_name, writer_name) = match service {
        ServiceKind::Runtime => (
            "runtime.sqlite",
            RUNTIME_DDL,
            RUNTIME_SCHEMA_VERSION,
            "stock-runtime",
            "StockRuntime",
        ),
        ServiceKind::Execd => (
            "execution.sqlite",
            EXECUTION_DDL,
            EXECUTION_SCHEMA_VERSION,
            "stock-execd",
            "StockExecd",
        ),
        ServiceKind::Surface => {
            return Err("Boot-1A only supports stock-runtime and stock-execd".into());
        }
    };
    let writer = service.writer_id();
    let durability = durability_for(writer);
    std::fs::create_dir_all(&state_dir)?;
    let mut connection =
        open_with_wal(&state_dir.join(filename), writer, ddl, version, durability)?;
    let synchronous: i64 = connection
        .read(|conn| Ok(conn.query_row("PRAGMA synchronous", [], |row| row.get(0))))??;
    let (durability_name, expected_synchronous) = match durability {
        Durability::Normal => ("Normal", 1),
        Durability::Full => ("Full", 2),
    };
    if synchronous != expected_synchronous {
        return Err(format!(
            "synchronous mismatch: expected {expected_synchronous}, got {synchronous}"
        )
        .into());
    }
    let mut fsm = ServiceFsm::new(service);
    let evidence = ReadyEvidence::new(service);
    let step = fsm.observe(&evidence, 0)?;
    if step.state != ServiceState::Starting {
        return Err("empty readiness evidence must leave the service STARTING".into());
    }
    // This STARTING-only probe has started no workers and accepted no work.
    // Its schema writes have committed; release explicitly before reporting
    // success, without claiming that a running service was drained/reconciled.
    connection.release_lease()?;
    Ok(format!(
        "{{\"service\":\"{service_name}\",\"writer\":\"{writer_name}\",\"durability\":\"{durability_name}\",\"schema_version\":{version},\"synchronous\":{synchronous},\"lifecycle_state\":\"STARTING\"}}"
    ))
}
