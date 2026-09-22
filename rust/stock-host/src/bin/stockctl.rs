//! `stockctl` — the one-command operator entry point (`plan/impl/IMP-95-100-RELEASE.md`
//! §12, `plan/OPS.md` OPS-17 "hidden manual step 0 runbook").
//!
//! ```text
//! stockctl start <state-dir> [--config stockctl.toml]   foreground supervisor: cold boot in dependency order
//! stockctl health <state-dir> [--json] [--config ...]   read published health; MISSING/STALE/legacy = exit 1
//! stockctl drain <state-dir> [--timeout-ms N]           ask the supervisor to drain both services
//! stockctl stop <state-dir> [--timeout-ms N]            drain, settle pending work, stop, release the lock
//! stockctl reconcile <state-dir> --namespace N --runtime-sid S --account KR
//! stockctl verify-platform-100 -- <verify_platform_100 arguments>
//! ```
//!
//! `start` is the only long-running verb. The others are thin clients: they read
//! the published health documents and, for `drain`/`stop`, leave a request
//! marker in `<state-dir>/control` for the supervisor to consume. `reconcile`
//! runs the audited `stock-human` path and never speaks IPC itself.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stock_host::supervisor::{
    self, SupervisorError,
    config::Config,
    control::{self, ControlRequest},
    health,
    lock::{self, LockRecord},
};

type Result<T> = std::result::Result<T, SupervisorError>;

const USAGE: &str = "usage:
  stockctl start <state-dir> [--config <stockctl.toml>]
  stockctl health <state-dir> [--json] [--config <stockctl.toml>]
  stockctl drain <state-dir> [--timeout-ms <n>]
  stockctl stop <state-dir> [--timeout-ms <n>]
  stockctl reconcile <state-dir> --namespace <n> --runtime-sid <sid> --account <id> [--config <f>]
  stockctl verify-platform-100 -- <verify_platform_100 arguments>";

fn refused(message: impl Into<String>) -> SupervisorError {
    SupervisorError::Refused(message.into())
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Positional state directory plus `--flag value` options, with no defaults
/// invented for a missing value.
struct Args {
    state_dir: PathBuf,
    options: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(mut input: impl Iterator<Item = String>, flags: &[&str]) -> Result<Args> {
        let state_dir = input.next().ok_or_else(|| refused(USAGE))?;
        if state_dir.starts_with("--") {
            return Err(refused(format!(
                "the state directory must come first\n{USAGE}"
            )));
        }
        let mut options = Vec::new();
        while let Some(flag) = input.next() {
            if !flag.starts_with("--") {
                return Err(refused(format!("unexpected argument `{flag}`\n{USAGE}")));
            }
            if flags.contains(&flag.as_str()) {
                options.push((flag, None));
                continue;
            }
            let value = input
                .next()
                .ok_or_else(|| refused(format!("`{flag}` requires a value")))?;
            options.push((flag, Some(value)));
        }
        Ok(Args {
            state_dir: PathBuf::from(state_dir),
            options,
        })
    }

    fn flag(&self, name: &str) -> bool {
        self.options.iter().any(|(flag, _)| flag == name)
    }

    fn value(&self, name: &str) -> Result<Option<&str>> {
        let mut found = None;
        for (flag, value) in &self.options {
            if flag != name {
                continue;
            }
            if found.is_some() {
                return Err(refused(format!("`{name}` was given twice")));
            }
            found = Some(
                value
                    .as_deref()
                    .ok_or_else(|| refused(format!("`{name}` requires a value")))?,
            );
        }
        Ok(found)
    }

    fn required(&self, name: &str) -> Result<&str> {
        self.value(name)?
            .ok_or_else(|| refused(format!("`{name}` is required\n{USAGE}")))
    }

    /// Refuses an option this verb does not understand, rather than ignoring it.
    fn reject_unknown(&self, known: &[&str]) -> Result<()> {
        for (flag, _) in &self.options {
            if !known.contains(&flag.as_str()) {
                return Err(refused(format!("unknown option `{flag}`\n{USAGE}")));
            }
        }
        Ok(())
    }
}

fn load_config(path: Option<&str>) -> Result<Config> {
    let Some(path) = path else {
        return Ok(Config::default());
    };
    let text =
        std::fs::read_to_string(path).map_err(|error| refused(format!("read {path}: {error}")))?;
    Config::parse(&text).map_err(|error| refused(format!("{path}: {error}")))
}

fn run() -> Result<ExitCode> {
    let mut input = std::env::args().skip(1);
    let verb = input.next().ok_or_else(|| refused(USAGE))?;
    match verb.as_str() {
        "start" => {
            let args = Args::parse(input, &[])?;
            args.reject_unknown(&["--config"])?;
            let config = load_config(args.value("--config")?)?;
            supervisor::run(&args.state_dir, config)?;
            Ok(ExitCode::SUCCESS)
        }
        "health" => {
            let args = Args::parse(input, &["--json"])?;
            args.reject_unknown(&["--json", "--config"])?;
            let config = load_config(args.value("--config")?)?;
            report_health(&args.state_dir, args.flag("--json"), &config)
        }
        "drain" => {
            let args = Args::parse(input, &[])?;
            args.reject_unknown(&["--timeout-ms"])?;
            submit(&args, ControlRequest::Drain)
        }
        "stop" => {
            let args = Args::parse(input, &[])?;
            args.reject_unknown(&["--timeout-ms"])?;
            submit(&args, ControlRequest::Stop)
        }
        "reconcile" => {
            let args = Args::parse(input, &[])?;
            args.reject_unknown(&["--namespace", "--runtime-sid", "--account", "--config"])?;
            let config = load_config(args.value("--config")?)?;
            reconcile(
                &args.state_dir,
                args.required("--namespace")?,
                args.required("--runtime-sid")?,
                args.required("--account")?,
                &config,
            )
        }
        "verify-platform-100" => verify_platform_100(input),
        other => Err(refused(format!("unknown command `{other}`\n{USAGE}"))),
    }
}

/// One line of the `health` table.
struct Row {
    document: String,
    status: &'static str,
    detail: String,
}

/// Age of a published document, in seconds, from its `observed_at_ns`.
fn age_ms(document: &Value, now_ns: i64) -> Option<i64> {
    let observed = document
        .get("observed_at_ns")
        .or_else(|| document.pointer("/supervisor/observed_at_ns"))
        .and_then(Value::as_i64)?;
    Some(now_ns.saturating_sub(observed) / 1_000_000)
}

fn supervisor_row(state_dir: &Path, now_ns: i64, config: &Config) -> (Row, Option<Value>, bool) {
    let record = match lock::read_record(state_dir) {
        Ok(record) => record,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                Row {
                    document: "stockctl.owner.json".to_string(),
                    status: "MISSING",
                    detail: format!(
                        "{} does not exist: no supervisor has ever owned this directory",
                        lock::record_path(state_dir).display()
                    ),
                },
                None,
                false,
            );
        }
        Err(error) => {
            return (
                Row {
                    document: "stockctl.owner.json".to_string(),
                    status: "UNREADABLE",
                    detail: format!("{}: {error}", lock::record_path(state_dir).display()),
                },
                None,
                false,
            );
        }
    };
    let live = match record.is_live() {
        Ok(live) => live,
        Err(error) => {
            return (
                Row {
                    document: "stockctl.owner.json".to_string(),
                    status: "UNREADABLE",
                    detail: format!("pid {} liveness: {error}", record.pid),
                },
                None,
                false,
            );
        }
    };
    let document = health::read(state_dir, "stockctl.json").ok();
    let Some(body) = document else {
        return (
            Row {
                document: "stockctl.json".to_string(),
                status: "MISSING",
                detail: format!(
                    "pid {} {}; no health document was ever published",
                    record.pid,
                    if live { "is alive" } else { "is gone" }
                ),
            },
            None,
            false,
        );
    };
    let phase = body
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN")
        .to_string();
    let stale_after = body
        .get("health_stale_after_ms")
        .and_then(Value::as_u64)
        .unwrap_or(config.health_stale_after_ms);
    let age = age_ms(&body, now_ns);
    let stale = age.is_none_or(|age| age > i64::try_from(stale_after).unwrap_or(i64::MAX));
    let legacy_daemon = body.get("legacy_daemon_detected") == Some(&Value::Bool(true));
    let legacy_autostart = body.get("legacy_autostart_detected") == Some(&Value::Bool(true));
    let fault = body
        .get("fault")
        .and_then(Value::as_str)
        .map(|f| format!(" fault={f}"))
        .unwrap_or_default();
    let detail = format!(
        "pid {} {} phase={phase} age={}ms legacy_daemon={legacy_daemon} \
         legacy_autostart={legacy_autostart}{fault}",
        record.pid,
        if live { "alive" } else { "GONE" },
        age.map_or_else(|| "?".to_string(), |age| age.to_string()),
    );
    let ok = live && !stale && !legacy_daemon && !legacy_autostart && phase == "SERVING";
    let status = if !live {
        "NOT_RUNNING"
    } else if legacy_daemon || legacy_autostart {
        "LEGACY_DAEMON"
    } else if stale {
        "STALE"
    } else if ok {
        "SERVING"
    } else {
        "DEGRADED"
    };
    (
        Row {
            document: "stockctl.json".to_string(),
            status,
            detail,
        },
        Some(body),
        ok,
    )
}

fn child_row(state_dir: &Path, name: &str, now_ns: i64) -> (Row, Option<Value>, bool) {
    let body = match health::read(state_dir, name) {
        Ok(body) => body,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                Row {
                    document: name.to_string(),
                    status: "MISSING",
                    detail: format!(
                        "{} does not exist",
                        health::directory(state_dir).join(name).display()
                    ),
                },
                None,
                false,
            );
        }
        Err(error) => {
            return (
                Row {
                    document: name.to_string(),
                    status: "UNREADABLE",
                    detail: error.to_string(),
                },
                None,
                false,
            );
        }
    };
    let running = body.pointer("/supervisor/running") == Some(&Value::Bool(true));
    let stale = body.pointer("/supervisor/health_stale") == Some(&Value::Bool(true));
    let lifecycle = body
        .pointer("/snapshot/lifecycle_state")
        .and_then(Value::as_str);
    let connected = body.pointer("/snapshot/execution_connected") == Some(&Value::Bool(true));
    let restarts = body
        .pointer("/supervisor/restarts")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let fault = body
        .pointer("/supervisor/fault")
        .and_then(Value::as_str)
        .map(|f| format!(" fault={f}"))
        .unwrap_or_default();
    let detail = format!(
        "lifecycle={} execution_connected={connected} restarts={restarts} age={}ms{fault}",
        lifecycle.unwrap_or("NO_SNAPSHOT"),
        age_ms(&body, now_ns).map_or_else(|| "?".to_string(), |age| age.to_string()),
    );
    let status = if lifecycle.is_none() {
        "NO_SNAPSHOT"
    } else if !running {
        "EXITED"
    } else if stale {
        "STALE"
    } else if connected {
        "RUNNING"
    } else {
        "DEGRADED"
    };
    let ok = running && !stale && lifecycle.is_some() && connected;
    (
        Row {
            document: name.to_string(),
            status,
            detail,
        },
        Some(body),
        ok,
    )
}

fn report_health(state_dir: &Path, as_json: bool, config: &Config) -> Result<ExitCode> {
    let now = supervisor::now_ns()?;
    let mut rows = Vec::new();
    let mut documents = serde_json::Map::new();
    let (row, body, mut ok) = supervisor_row(state_dir, now, config);
    documents.insert("stockctl".to_string(), body.unwrap_or(Value::Null));
    rows.push(row);
    for name in ["stock-runtime.json", "stock-execd.json"] {
        let (row, body, child_ok) = child_row(state_dir, name, now);
        documents.insert(
            name.trim_end_matches(".json").to_string(),
            body.unwrap_or(Value::Null),
        );
        rows.push(row);
        ok = ok && child_ok;
    }
    if as_json {
        let report = json!({
            "ok": ok,
            "observed_at_ns": now,
            "state_dir": state_dir,
            "rows": rows.iter().map(|row| json!({
                "document": row.document,
                "status": row.status,
                "detail": row.detail,
            })).collect::<Vec<_>>(),
            "documents": Value::Object(documents),
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let width = rows.iter().map(|r| r.document.len()).max().unwrap_or(0);
        println!("{:<width$}  {:<13}  DETAIL", "DOCUMENT", "STATUS");
        for row in &rows {
            println!(
                "{:<width$}  {:<13}  {}",
                row.document, row.status, row.detail
            );
        }
        println!("ok = {ok}");
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Requires a live supervisor before asking it to do anything.
fn live_supervisor(state_dir: &Path) -> Result<LockRecord> {
    let record = lock::read_record(state_dir).map_err(|error| {
        refused(format!(
            "no supervisor owns {}: {error}",
            state_dir.display()
        ))
    })?;
    if !record.is_live()? {
        return Err(refused(format!(
            "the supervisor recorded in {} (pid {}) is not running",
            lock::record_path(state_dir).display(),
            record.pid
        )));
    }
    Ok(record)
}

fn submit(args: &Args, request: ControlRequest) -> Result<ExitCode> {
    let state_dir = args.state_dir.as_path();
    let record = live_supervisor(state_dir)?;
    let timeout_ms = match args.value("--timeout-ms")? {
        Some(value) => value
            .parse::<u64>()
            .map_err(|error| refused(format!("--timeout-ms `{value}`: {error}")))?,
        None => Config::default().stop_timeout_ms,
    };
    let marker = control::submit(state_dir, request, supervisor::now_ns()?)?;
    println!("{} requested: {}", request.code(), marker.display());
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let gone = !record.is_live()?;
        let document = health::read(state_dir, "stockctl.json").ok();
        let phase = document
            .as_ref()
            .and_then(|d| d.get("phase"))
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_string();
        let fault = document
            .as_ref()
            .and_then(|d| d.get("fault"))
            .and_then(Value::as_str)
            .map(str::to_string);
        // STOP is only complete when the supervisor has released the directory;
        // DRAIN is complete as soon as the services have left SERVING.
        let reached = match request {
            ControlRequest::Stop => gone,
            ControlRequest::Drain | ControlRequest::Health => {
                gone || matches!(
                    phase.as_str(),
                    "DRAINING" | "STOPPING" | "STOPPED" | "FAILED"
                )
            }
        };
        if reached {
            println!("phase = {phase}");
            if let Some(fault) = &fault {
                eprintln!("supervisor fault: {fault}");
            }
            return Ok(if phase == "FAILED" || fault.is_some() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            });
        }
        if Instant::now() >= deadline {
            return Err(refused(format!(
                "{} was not reflected in stockctl.json within {timeout_ms}ms (phase = {phase})",
                request.code()
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Runs the audited `stock-human` reconcile. There is no raw `RECONCILE` path
/// here: the runtime refuses a console `RECONCILE` request
/// (`local.rs`: "use stock-human HumanCommand for audited reconciliation"), and
/// this verb exists so an operator never needs to hand-assemble one.
#[cfg(windows)]
fn reconcile(
    state_dir: &Path,
    namespace: &str,
    runtime_sid: &str,
    account: &str,
    config: &Config,
) -> Result<ExitCode> {
    use std::io::Write;
    use stock_surface::{
        ActorId, CommandId, EntityId, EntityKind, EntityRef, HumanCommand, HumanCommandKind,
        HumanPayload, RiskApproval, RiskReducing,
    };
    let now = supervisor::now_ns()?;
    // The actor is the Windows principal running stockctl, read from the OS.
    // `issued_by` text from a file would not be authorisation (IN-0019).
    let actor = stock_ipc::windows::process_user_sid(None)
        .map_err(|error| refused(format!("actor SID: {error}")))?;
    let field = |error: stock_surface::SurfaceError| refused(error.to_string());
    let command = HumanCommand::new(
        CommandId::new(format!("stockctl-reconcile-{now}")).map_err(field)?,
        ActorId::new(actor.as_str()).map_err(field)?,
        HumanCommandKind::RiskReducing(RiskReducing::RequestReconcile),
        EntityRef::new(EntityKind::System, EntityId::new(account).map_err(field)?)
            .map_err(field)?,
        0,
        now,
        now + 60_000_000_000,
        HumanPayload::empty(),
    )
    .map_err(field)?;
    let submission = json!({
        "account": account,
        "command": command,
        "approval": RiskApproval::none(),
    });
    let human = match &config.human_exe {
        Some(path) => path.clone(),
        None => supervisor::sibling_exe("stock-human.exe")?,
    };
    let mut child = Command::new(&human)
        .arg(state_dir)
        .arg(namespace)
        .arg(runtime_sid)
        .current_dir(state_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| refused(format!("start {}: {error}", human.display())))?;
    {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| refused("stock-human stdin was not piped"))?;
        writeln!(stdin, "{submission}")?;
    }
    let output = child.wait_with_output()?;
    // The record is stock-human's, printed unchanged: reinterpreting an audit
    // record in a CLI would make two disagreeing accounts of the same command.
    print!("{}", String::from_utf8_lossy(&output.stdout));
    Ok(if output.status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(not(windows))]
fn reconcile(
    _state_dir: &Path,
    _namespace: &str,
    _runtime_sid: &str,
    _account: &str,
    _config: &Config,
) -> Result<ExitCode> {
    Err(refused(
        "reconcile goes through the authenticated Windows human pipe",
    ))
}

/// Hands every argument through to `verify_platform_100` and returns its code.
fn verify_platform_100(input: impl Iterator<Item = String>) -> Result<ExitCode> {
    let arguments: Vec<String> = input.skip_while(|a| a == "--").collect();
    let binary = supervisor::sibling_exe("verify_platform_100.exe")?;
    let status = Command::new(&binary)
        .args(&arguments)
        .status()
        .map_err(|error| refused(format!("start {}: {error}", binary.display())))?;
    let code = status
        .code()
        .ok_or_else(|| refused("verify_platform_100 did not return an exit code"))?;
    Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
}
