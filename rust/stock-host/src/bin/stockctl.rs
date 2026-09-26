//! `stockctl` — the one-command operator entry point (`plan/impl/IMP-95-100-RELEASE.md`
//! §12, `plan/OPS.md` OPS-17 "hidden manual step 0 runbook").
//!
//! ```text
//! stockctl start <state-dir> [--config stockctl.toml]   foreground supervisor: cold boot in dependency order
//! stockctl health <state-dir> [--json] [--config ...]   read published health of every supervised child; anything not serving = exit 1
//! stockctl legacy-attest <state-dir> [--config ...]     administrator, once: seal the scheduled-task store
//! stockctl drain <state-dir> --namespace N --runtime-sid S --account KR
//! stockctl stop <state-dir> --namespace N --runtime-sid S --account KR
//! stockctl reconcile <state-dir> --namespace N --runtime-sid S --account KR
//! stockctl verify-platform-100 -- <verify_platform_100 arguments>
//! stockctl packages register <state-dir> <strategy.toml>...
//! stockctl packages activate <state-dir> <strategy_id@version[=ACTIVE|NO_NEW|RETIRED]>... --expected-revision N
//! stockctl packages list <state-dir>
//! stockctl packages rollback <state-dir> --to-revision N --expected-revision M
//! stockctl deploy init <operator.toml> [--at <RFC 3339>]  write + verify the Shadow deployment's files
//! ```
//!
//! `deploy init` (`stock_host::deploy`) takes no state directory: it renders the
//! Shadow deployment's files from one operator file into that file's output
//! directory, loads each back through its own loader, rehearses the runner's
//! boot in a scratch directory and prints the digests and the ordered cutover
//! commands. It starts nothing and reads no env file.
//!
//! `start` is the only long-running verb. `health` is a reader. `drain`, `stop`
//! and `reconcile` are the same audited operator path and nothing else:
//! a `HumanCommand` signed by the Windows principal running `stockctl`, made
//! durable by `stock-human`, dispatched over the authenticated human pipe and
//! ended by an APPLIED/REJECTED receipt (IN-0019, IN-0037, IN-0093). There is no
//! request file, and no verb here speaks IPC itself.
//!
//! `packages` is the strategy registry in `runtime.sqlite`
//! (`stock_host::packages`): `register` compiles and records packages,
//! `activate` swaps in the full desired set of registered packages — each token
//! with its own state, `ACTIVE` when omitted — if `--expected-revision` is still
//! active (`0` = nothing activated yet), `rollback` re-activates an earlier
//! revision's membership, and `list` reads the active revision. The three
//! writers run only while the platform is stopped: they claim the runtime's
//! released writer lease and never take one over. Each prints exactly one JSON
//! line — `{"verb":"packages.<verb>","ok":true,…}` or
//! `{"verb":…,"ok":false,"reason":<code>,"detail":…}` — and exits 1 unless `ok`,
//! including when the clock (`CLOCK`) or, on Windows, the operator's principal
//! (`IDENTITY`) cannot be read.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use stock_domain::sqlite::SystemClock;
use stock_host::packages::{
    self, ActivateReport, ListReport, Member, PackagesError, RegisterReport, RollbackReport,
};
use stock_host::supervisor::{
    self, SupervisorError,
    config::Config,
    health::{self, Child},
    lock::{self, LockRecord},
};
use stock_runtime::lifecycle::{ServiceKind, ServiceState};

type Result<T> = std::result::Result<T, SupervisorError>;

const USAGE: &str = "usage:
  stockctl start <state-dir> [--config <stockctl.toml>]
  stockctl health <state-dir> [--json] [--config <stockctl.toml>]
  stockctl legacy-attest <state-dir> [--config <stockctl.toml>]
  stockctl drain <state-dir> --namespace <n> --runtime-sid <sid> --account <id> [--config <f>] [--timeout-ms <n>]
  stockctl stop <state-dir> --namespace <n> --runtime-sid <sid> --account <id> [--config <f>] [--timeout-ms <n>]
  stockctl reconcile <state-dir> --namespace <n> --runtime-sid <sid> --account <id> [--config <f>]
  stockctl verify-platform-100 -- <verify_platform_100 arguments>
  stockctl packages register <state-dir> <strategy.toml>...
  stockctl packages activate <state-dir> <strategy_id@version[=ACTIVE|NO_NEW|RETIRED]>... --expected-revision <n>
  stockctl packages list <state-dir>
  stockctl packages rollback <state-dir> --to-revision <n> --expected-revision <n>
  stockctl deploy init <operator.toml> [--at <RFC 3339>]";

/// The operator verbs that carry a `HumanCommand`. Each one names the command
/// the ledger will record and what `stockctl` must observe before it can say
/// the platform did it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Audited {
    /// Drain: the runtime leaves service through its shutdown plan.
    Drain,
    /// Stop: drain, then release the state directory.
    Stop,
    /// Reconcile against broker truth; the platform keeps serving.
    Reconcile,
}

impl Audited {
    /// Verb as typed, which is also the prefix of the command id.
    const fn verb(self) -> &'static str {
        match self {
            Audited::Drain => "drain",
            Audited::Stop => "stop",
            Audited::Reconcile => "reconcile",
        }
    }
}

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
/// invented for a missing value. Further positional operands are accepted only
/// by the verbs that take them ([`Args::with_operands`]).
struct Args {
    state_dir: PathBuf,
    operands: Vec<String>,
    options: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(input: impl Iterator<Item = String>, flags: &[&str]) -> Result<Args> {
        Self::parse_with(input, flags, false)
    }

    /// [`Args::parse`] for a verb that also takes positional operands after the
    /// state directory.
    fn with_operands(input: impl Iterator<Item = String>, flags: &[&str]) -> Result<Args> {
        Self::parse_with(input, flags, true)
    }

    fn parse_with(
        mut input: impl Iterator<Item = String>,
        flags: &[&str],
        operands_allowed: bool,
    ) -> Result<Args> {
        let state_dir = input.next().ok_or_else(|| refused(USAGE))?;
        if state_dir.starts_with("--") {
            return Err(refused(format!(
                "the state directory must come first\n{USAGE}"
            )));
        }
        let mut operands = Vec::new();
        let mut options = Vec::new();
        while let Some(flag) = input.next() {
            if !flag.starts_with("--") {
                if operands_allowed {
                    operands.push(flag);
                    continue;
                }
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
            operands,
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
        "legacy-attest" => {
            let args = Args::parse(input, &[])?;
            args.reject_unknown(&["--config"])?;
            let config = load_config(args.value("--config")?)?;
            legacy_attest(&args.state_dir, &config)
        }
        "drain" | "stop" | "reconcile" => {
            let audited = match verb.as_str() {
                "drain" => Audited::Drain,
                "stop" => Audited::Stop,
                _ => Audited::Reconcile,
            };
            let args = Args::parse(input, &[])?;
            let mut known = vec!["--namespace", "--runtime-sid", "--account", "--config"];
            if audited != Audited::Reconcile {
                known.push("--timeout-ms");
            }
            args.reject_unknown(&known)?;
            let config = load_config(args.value("--config")?)?;
            command(audited, &args, &config)
        }
        "verify-platform-100" => verify_platform_100(input),
        "packages" => packages_command(input),
        "deploy" => deploy_command(input),
        other => Err(refused(format!("unknown command `{other}`\n{USAGE}"))),
    }
}

/// Seals the scheduled-task store, or refuses and writes nothing.
///
/// Task Scheduler puts a per-task DACL on every definition it registers, so on
/// a default installation an ordinary account can enumerate the store and still
/// be refused some definitions — and no grant on the folder changes that,
/// because the scheduler re-applies the DACL. The alternative this project does
/// NOT take is an allow list that stops asking about those definitions. Instead
/// an administrator runs this verb once: it reads **every** definition or fails,
/// and seals what it read. An ordinary scan may then treat a refused definition
/// as observed only while the seal still accounts for exactly it — same path,
/// same size, same last-write time — so a Windows Update that services one of
/// those tasks puts the platform back to `legacy_scan_incomplete` and the
/// answer is to seal again, never to skip more.
fn legacy_attest(state_dir: &Path, config: &Config) -> Result<ExitCode> {
    let store = supervisor::legacy::task_store_path(config).ok_or_else(|| {
        refused("SystemRoot is not set, so the scheduled-task store was not located")
    })?;
    let now = supervisor::now_ns()?;
    let document = supervisor::legacy::seal_task_store(&store, &config.legacy_markers, now)
        .map_err(refused)?;
    let path = supervisor::attestation::write(state_dir, &document)?;
    let carried: Vec<&str> = document
        .files
        .iter()
        .filter_map(|file| file.marker.as_deref())
        .collect();
    println!(
        "sealed {} definition(s) under {} into {}",
        document.files.len(),
        store.display(),
        path.display()
    );
    if carried.is_empty() {
        println!("no definition carries a retired-daemon marker");
        return Ok(ExitCode::SUCCESS);
    }
    // Sealed, because the seal must state what was read; reported as the
    // refusal it is, because these entries would bring a retired daemon back.
    for file in &document.files {
        if let Some(marker) = &file.marker {
            eprintln!("{} matches {marker}", file.path.display());
        }
    }
    eprintln!(
        "{} definition(s) carry a retired-daemon marker; remove the registrations and seal \
         again before starting the platform",
        carried.len()
    );
    Ok(ExitCode::FAILURE)
}

/// One line of the `health` table.
struct Row {
    document: String,
    status: String,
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

/// How the administrator's seal was judged in the scan this document carries.
///
/// A document that does not publish the verdict is read as `unknown`, for the
/// same reason a missing `legacy_scan_incomplete` is read as incomplete: an
/// absent field is not evidence.
fn attestation_detail(body: &Value) -> String {
    let attested = body.pointer("/legacy/attested");
    let files = attested
        .and_then(|a| a.get("files"))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    match attested
        .and_then(|a| a.get("status"))
        .and_then(Value::as_str)
    {
        Some("NOT_NEEDED") => "not_needed".to_string(),
        Some("MATCHED") => format!("matched({files})"),
        Some("ABSENT") => format!("absent({files} unread)"),
        Some("MISMATCH") => "mismatch".to_string(),
        _ => "unknown".to_string(),
    }
}

fn supervisor_row(state_dir: &Path, now_ns: i64, config: &Config) -> (Row, Option<Value>, bool) {
    let record = match lock::read_record(state_dir) {
        Ok(record) => record,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                Row {
                    document: "stockctl.owner.json".to_string(),
                    status: "MISSING".into(),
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
                    status: "UNREADABLE".into(),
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
                    status: "UNREADABLE".into(),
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
                status: "MISSING".into(),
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
    // Absence of a field is not evidence that the scan completed: a document
    // written by something that does not publish `legacy_scan_incomplete` is
    // read as incomplete, never as clean (GPT-AUTO-CHECK-0056 P0-6).
    let legacy_unknown = body.get("legacy_scan_incomplete") != Some(&Value::Bool(false));
    let fault = body
        .get("fault")
        .and_then(Value::as_str)
        .map(|f| format!(" fault={f}"))
        .unwrap_or_default();
    let attestation = attestation_detail(&body);
    let detail = format!(
        "pid {} {} phase={phase} age={}ms legacy_daemon={legacy_daemon} \
         legacy_autostart={legacy_autostart} legacy_scan_incomplete={legacy_unknown} \
         legacy_attestation={attestation}{fault}",
        record.pid,
        if live { "alive" } else { "GONE" },
        age.map_or_else(|| "?".to_string(), |age| age.to_string()),
    );
    let ok = live
        && !stale
        && !legacy_daemon
        && !legacy_autostart
        && !legacy_unknown
        && phase == "SERVING";
    let status = if !live {
        "NOT_RUNNING"
    } else if legacy_daemon || legacy_autostart {
        "LEGACY_DAEMON"
    } else if legacy_unknown {
        "LEGACY_UNKNOWN"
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
            status: status.to_string(),
            detail,
        },
        Some(body),
        ok,
    )
}

/// One supervised child's row.
///
/// Two services are judged on the execution handshake and the others are not
/// ([`health::owns_execution_state`]): the read model and the collector have
/// no transport at all, so `execution_connected=false` there is the absence of
/// machinery rather than a link that broke, and §8 declares no readiness
/// conditions for them, so `STARTING` is their steady state and not a failure
/// (`local.rs::surface`, `IMP-60` §1/§8). What still fails for every child is
/// absence: a missing or unreadable document, an unparseable state, a child
/// that exited and a snapshot older than the staleness budget — and a child
/// that is up but not serving ([`health::child_serving`]): a service that is
/// `DEGRADED`, `DRAINING` or `STOPPED`, a read model in any state but its
/// steady one, a collector whose feed is not delivering (GPT-AUTO-CHECK
/// A-0070/B-0072).
fn child_row(state_dir: &Path, child: Child, now_ns: i64) -> (Row, Option<Value>, bool) {
    let name = child.file_name();
    let linked = child.owns_execution_state();
    let body = match health::read(state_dir, name) {
        Ok(body) => body,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                Row {
                    document: name.to_string(),
                    status: "MISSING".into(),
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
                    status: "UNREADABLE".into(),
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
    // A state this build does not know is not health either; `declared` is the
    // §8 state the child published, parsed rather than echoed.
    let declared = lifecycle.and_then(|code| ServiceState::from_code(code).ok());
    let connected = body.pointer("/snapshot/execution_connected") == Some(&Value::Bool(true));
    let restarts = body
        .pointer("/supervisor/restarts")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    // Two different authors: the supervisor's verdict about the child, and the child's own
    // fault code. A running service that refuses its host sample — an unproven rollback, an
    // incomplete inventory — has only the latter, and it is the one an operator acts on.
    let fault = body
        .pointer("/supervisor/fault")
        .and_then(Value::as_str)
        .or_else(|| body.pointer("/snapshot/fault").and_then(Value::as_str))
        .map(|f| format!(" fault={f}"))
        .unwrap_or_default();
    // The collector's own verdict on its feed, published beside its lifecycle.
    let collector_state = body
        .pointer("/snapshot/collector_state")
        .and_then(Value::as_str);
    let detail = format!(
        "lifecycle={}{} execution_connected={connected} restarts={restarts} age={}ms{fault}",
        lifecycle.unwrap_or("NO_SNAPSHOT"),
        collector_state
            .map(|state| format!(" collector={state}"))
            .unwrap_or_default(),
        age_ms(&body, now_ns).map_or_else(|| "?".to_string(), |age| age.to_string()),
    );
    let serving = body
        .get("snapshot")
        .is_some_and(|snapshot| health::child_serving(child, snapshot));
    let status: String = match declared {
        None if lifecycle.is_none() => "NO_SNAPSHOT".to_string(),
        None => "UNKNOWN_STATE".to_string(),
        Some(_) if !running => "EXITED".to_string(),
        Some(_) if stale => "STALE".to_string(),
        // The collector answers with its feed's state while it is up; once it
        // is leaving, its lifecycle says so.
        Some(ServiceState::Starting) if child == Child::Collector => {
            collector_state.unwrap_or("NO_COLLECTOR_STATE").to_string()
        }
        // The read model answers for itself: its own §8 state is the status.
        // Only its steady state is green ([`health::child_serving`]).
        Some(state) if !linked => state.code().to_string(),
        // A service that is leaving or lost a condition says which.
        Some(state @ (ServiceState::Degraded | ServiceState::Draining | ServiceState::Stopped)) => {
            state.code().to_string()
        }
        Some(_) if connected => "RUNNING".to_string(),
        Some(_) => "DEGRADED".to_string(),
    };
    let ok = running && !stale && declared.is_some() && serving;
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
    // The collector is judged when either side says it is supervised: the
    // configuration this reader was given, or the supervisor's own list of
    // what it manages. A collector the supervisor manages and this reader was
    // not told about is still a row — skipping it would call an unwatched feed
    // green.
    let collector = config.collector.is_some()
        || body
            .as_ref()
            .and_then(|overview| overview.get("services"))
            .and_then(Value::as_array)
            .is_some_and(|services| {
                services
                    .iter()
                    .any(|service| service.as_str() == Some(health::COLLECTOR_CODE))
            });
    documents.insert("stockctl".to_string(), body.unwrap_or(Value::Null));
    rows.push(row);
    // Every child the supervisor starts, in start order.
    let children = ServiceKind::ALL
        .into_iter()
        .map(Child::Service)
        .chain(collector.then_some(Child::Collector));
    for child in children {
        let name = child.file_name();
        let (row, body, child_ok) = child_row(state_dir, child, now);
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
        println!("{:<width$}  {:<14}  DETAIL", "DOCUMENT", "STATUS");
        for row in &rows {
            println!(
                "{:<width$}  {:<14}  {}",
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

/// Runs one audited operator command and, for a lifecycle verb, waits until the
/// platform's own published health shows what the command did.
///
/// There is no raw console path for any of these: the runtime refuses a console
/// `RECONCILE` (`local.rs`: "use stock-human HumanCommand for audited
/// reconciliation") and takes `DRAIN`/`STOP` only as applied `HumanCommand`s, so
/// these verbs exist to spare an operator hand-assembling one.
fn command(audited: Audited, args: &Args, config: &Config) -> Result<ExitCode> {
    let state_dir = args.state_dir.as_path();
    // The whole invocation is judged before anything is touched: a missing
    // namespace, identity or account is a usage error, not a half-issued
    // command.
    let namespace = args.required("--namespace")?;
    let runtime_sid = args.required("--runtime-sid")?;
    let account = args.required("--account")?;
    let timeout_ms = match args.value("--timeout-ms")? {
        Some(value) => value
            .parse::<u64>()
            .map_err(|error| refused(format!("--timeout-ms `{value}`: {error}")))?,
        None => config.stop_timeout_ms,
    };
    // A lifecycle verb names a live supervisor, so "nothing owns this
    // directory" is answered here rather than as a pipe failure further in.
    let owner = match audited {
        Audited::Reconcile => None,
        Audited::Drain | Audited::Stop => Some(live_supervisor(state_dir)?),
    };
    let output = dispatch_human(audited, state_dir, namespace, runtime_sid, account, config)?;
    // The record is stock-human's, printed unchanged: reinterpreting an audit
    // record in a CLI would make two disagreeing accounts of the same command.
    print!("{}", String::from_utf8_lossy(&output.stdout));
    let Some(owner) = owner else {
        return Ok(if output.status.success() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    };
    if !output.status.success() {
        return Err(refused(format!(
            "stock-human did not complete the {} command; it stays recoverable in human.sqlite",
            audited.verb()
        )));
    }
    // Only an APPLIED command may be waited on. A REJECTED or missing record is
    // a command the platform refused, and a CLI that then waited for a shutdown
    // would be waiting for something nobody authorised.
    let state = serde_json::from_slice::<Value>(output.stdout.trim_ascii())
        .ok()
        .and_then(|record| {
            record
                .get("state")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .ok_or_else(|| refused("stock-human printed no command record"))?;
    if state != "APPLIED" {
        return Err(refused(format!(
            "the {} command ended {state}, not APPLIED",
            audited.verb()
        )));
    }
    await_effect(audited, state_dir, &owner, timeout_ms)
}

/// Waits for the supervisor's published document to reflect an APPLIED
/// lifecycle command.
fn await_effect(
    audited: Audited,
    state_dir: &Path,
    owner: &LockRecord,
    timeout_ms: u64,
) -> Result<ExitCode> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let gone = !owner.is_live()?;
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
        // DRAIN is complete as soon as the services have left SERVING. A
        // reconcile never arrives here: it leaves the platform serving, so
        // `command` returns as soon as its record is printed.
        let reached = match audited {
            Audited::Stop => gone,
            Audited::Drain | Audited::Reconcile => {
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
                "the applied {} command was not reflected in stockctl.json within {timeout_ms}ms \
                 (phase = {phase})",
                audited.verb()
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Builds the `HumanCommand`, hands it to `stock-human` and returns what that
/// console said. Nothing about authority is decided here.
#[cfg(windows)]
fn dispatch_human(
    audited: Audited,
    state_dir: &Path,
    namespace: &str,
    runtime_sid: &str,
    account: &str,
    config: &Config,
) -> Result<std::process::Output> {
    use std::io::Write;
    use std::process::Stdio;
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
    let kind = HumanCommandKind::RiskReducing(match audited {
        Audited::Drain => RiskReducing::Drain,
        Audited::Stop => RiskReducing::Stop,
        Audited::Reconcile => RiskReducing::RequestReconcile,
    });
    let command = HumanCommand::new(
        CommandId::new(format!("stockctl-{}-{now}", audited.verb())).map_err(field)?,
        ActorId::new(actor.as_str()).map_err(field)?,
        kind,
        EntityRef::new(EntityKind::System, EntityId::new(account).map_err(field)?)
            .map_err(field)?,
        0,
        now,
        // One minute of authority. A command that outlived its window is
        // refused by the runtime's own TTL check, so a console left open, or a
        // dispatch recovered after a later boot, cannot stop that boot.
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
    Ok(child.wait_with_output()?)
}

#[cfg(not(windows))]
fn dispatch_human(
    _audited: Audited,
    _state_dir: &Path,
    _namespace: &str,
    _runtime_sid: &str,
    _account: &str,
    _config: &Config,
) -> Result<std::process::Output> {
    Err(refused(
        "operator commands go through the authenticated Windows human pipe",
    ))
}

/// `stockctl deploy init <operator.toml>` (`stock_host::deploy`): the summary
/// on stdout and exit 0, or the refusal on stderr and exit 1.
fn deploy_command(input: impl Iterator<Item = String>) -> Result<ExitCode> {
    let words: Vec<String> = input.collect();
    let usage = || {
        refused(format!(
            "usage: stockctl deploy init <operator.toml> [--at <RFC 3339>]\n{USAGE}"
        ))
    };
    let (verb, operator, at) = match words.as_slice() {
        [verb, operator] => (verb, operator, None),
        [verb, operator, flag, at] if flag == "--at" => (verb, operator, Some(at)),
        _ => return Err(usage()),
    };
    if verb != "init" {
        return Err(refused(format!("unknown deploy verb `{verb}`\n{USAGE}")));
    }
    // `--at`: rehearse as of another instant (the cutover's), which also
    // moves the backfill's last day; the files are the same either way but
    // for what the lake held by then.
    let now = match at {
        None => supervisor::now_ns()?,
        Some(at) => chrono::DateTime::parse_from_rfc3339(at)
            .ok()
            .and_then(|at| at.timestamp_nanos_opt())
            .ok_or_else(|| refused(format!("--at `{at}` is not an RFC 3339 instant")))?,
    };
    let generated = stock_host::deploy::init(Path::new(&operator), now)
        .map_err(|error| refused(format!("deploy init refused: {error}")))?;
    print!("{}", generated.render());
    Ok(ExitCode::SUCCESS)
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

/// `stockctl packages <verb>`: exactly one JSON line per outcome — a refused
/// command line, an unreadable clock and an unreadable principal included
/// (`stock_host::packages::render`) — and exit 1 unless `ok`.
fn packages_command(mut input: impl Iterator<Item = String>) -> Result<ExitCode> {
    let verb = input.next().unwrap_or_default();
    match verb.as_str() {
        "register" => emit(
            "packages.register",
            operator().and_then(|actor| packages_register(input, &actor)),
        ),
        "activate" => emit(
            "packages.activate",
            operator().and_then(|actor| packages_activate(input, &actor)),
        ),
        "list" => emit("packages.list", packages_list(input)),
        "rollback" => emit(
            "packages.rollback",
            operator().and_then(|actor| packages_rollback(input, &actor)),
        ),
        other => {
            let error = PackagesError::Usage(format!("unknown packages verb `{other}`\n{USAGE}"));
            println!("{}", packages::render_failure("packages", &error)?);
            Ok(ExitCode::FAILURE)
        }
    }
}

/// Prints the outcome's line and turns it into the exit code.
fn emit<T: Serialize>(
    verb: &str,
    outcome: std::result::Result<T, PackagesError>,
) -> Result<ExitCode> {
    println!("{}", packages::render(verb, &outcome)?);
    Ok(if outcome.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// A command-line refusal as a packages outcome.
fn usage(error: SupervisorError) -> PackagesError {
    PackagesError::Usage(error.to_string())
}

/// `--expected-revision`: a revision number, `0` for "nothing activated yet".
fn expected_revision(args: &Args) -> std::result::Result<u64, PackagesError> {
    let value = args.required("--expected-revision").map_err(usage)?;
    value
        .parse::<u64>()
        .map_err(|error| PackagesError::Usage(format!("--expected-revision `{value}`: {error}")))
}

/// `--to-revision`: a number too large to be any revision names none, which is
/// `UNKNOWN_REVISION` rather than a malformed argument.
fn target_revision(args: &Args) -> std::result::Result<u64, PackagesError> {
    let value = args.required("--to-revision").map_err(usage)?;
    value.parse::<u64>().map_err(|error| match error.kind() {
        std::num::IntErrorKind::PosOverflow => PackagesError::UnknownRevision {
            revision: value.to_owned(),
        },
        _ => PackagesError::Usage(format!("--to-revision `{value}`: {error}")),
    })
}

fn packages_register(
    input: impl Iterator<Item = String>,
    actor: &str,
) -> std::result::Result<RegisterReport, PackagesError> {
    let args = Args::with_operands(input, &[]).map_err(usage)?;
    args.reject_unknown(&[]).map_err(usage)?;
    let sources: Vec<PathBuf> = args.operands.iter().map(PathBuf::from).collect();
    packages::register(&args.state_dir, &sources, &SystemClock, actor)
}

fn packages_activate(
    input: impl Iterator<Item = String>,
    actor: &str,
) -> std::result::Result<ActivateReport, PackagesError> {
    let args = Args::with_operands(input, &[]).map_err(usage)?;
    args.reject_unknown(&["--expected-revision"])
        .map_err(usage)?;
    let members = args
        .operands
        .iter()
        .map(|token| Member::parse(token))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let expected = expected_revision(&args)?;
    packages::activate(&args.state_dir, &members, expected, &SystemClock, actor)
}

fn packages_list(
    input: impl Iterator<Item = String>,
) -> std::result::Result<ListReport, PackagesError> {
    let args = Args::parse(input, &[]).map_err(usage)?;
    args.reject_unknown(&[]).map_err(usage)?;
    packages::list(&args.state_dir)
}

fn packages_rollback(
    input: impl Iterator<Item = String>,
    actor: &str,
) -> std::result::Result<RollbackReport, PackagesError> {
    let args = Args::parse(input, &[]).map_err(usage)?;
    args.reject_unknown(&["--to-revision", "--expected-revision"])
        .map_err(usage)?;
    let target = target_revision(&args)?;
    let expected = expected_revision(&args)?;
    packages::rollback(&args.state_dir, target, expected, &SystemClock, actor)
}

/// Who a registry decision is recorded as made by: the Windows principal
/// running `stockctl`, read from the OS as the audited verbs read it (IN-0019).
#[cfg(windows)]
fn operator() -> std::result::Result<String, PackagesError> {
    stock_ipc::windows::process_user_sid(None)
        .map(|sid| format!("stockctl:{sid}"))
        .map_err(|error| {
            PackagesError::Identity(format!(
                "the principal running stockctl could not be read: {error}"
            ))
        })
}

/// Off Windows no OS principal is read, so the record names the tool alone
/// rather than an unverified user name.
#[cfg(not(windows))]
fn operator() -> std::result::Result<String, PackagesError> {
    Ok("stockctl".to_owned())
}
