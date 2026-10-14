//! `stock-broker-view` — the Toss account, read only.
//!
//! ```text
//! stock-broker-view <state-dir> --repo-root <repo> --env-file <toss.env> --salt-file <toss.salt>
//!                   [--account-seq 1] [--timeout 10] [--token-cache-dir <dir>]
//!     supervised (stockctl `[broker_view]`): a cycle at once, then every 90 s
//!     inside a KR/US window and every 300 s outside, or at once on a marker in
//!     data/state/toss_refresh_requests/. stdin {"request":"HEALTH"|"DRAIN"|"STOP"},
//!     stdout one JSON health snapshot per change and per HEALTH; the cycle log
//!     goes to stderr.
//!
//!     The OAuth token is the Toss client id's one shared token (stock-broker-toss):
//!     the cache file and issuance lock in --token-cache-dir, by default
//!     <repo>/data/state/toss_token — the directory the live execd uses too.
//!
//! stock-broker-view --once --repo-root <repo> --env-file … --salt-file … [--account-seq 1]
//!     one cycle, its report on stdout (exit 0 = SUCCEEDED).
//!
//! stock-broker-view --contract-check --repo-root <repo> --env-file … --salt-file …
//!     loads the credentials and opens the store; no network call.
//!
//! stock-broker-view migrate --repo-root <repo> [--db <new store>]
//!     the legacy JSON files → a new store, read back and compared (report on
//!     stdout; exit 0 only when every table is equal).
//!
//! stock-broker-view recompute-capital --repo-root <repo> [--db <store>] [--apply]
//!     the stored capital_snapshot.v1 samples restated as v2 from their kept
//!     snapshots (`recompute`): a dry run by default (read-only, nothing
//!     written), `--apply` writes. Report on stdout (days, statuses, fields —
//!     no amount); exit 0 when every v1 sample with a kept snapshot was (or
//!     would be) restated, 1 when one was kept for its figures, 2 on failure.
//! ```
//!
//! No value of the env file, the salt, a token or the raw account number is
//! ever printed: the loader's errors name files and keys only.

#![forbid(unsafe_code)]

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use stock_broker_view::client::{BASE_URL, ReqwestTransport, TossClient};
use stock_broker_view::service::{
    self, CycleReport, Paths, SERVICE_CODE, Service, drain_refresh_requests, now_us,
};
use stock_broker_view::store::{DB_REL, Store};
use stock_broker_view::{env, migrate, recompute};

struct Options {
    state_dir: Option<PathBuf>,
    repo_root: PathBuf,
    env_file: Option<PathBuf>,
    salt_file: Option<PathBuf>,
    account_seq: i64,
    timeout: Duration,
    once: bool,
    contract_check: bool,
    migrate: bool,
    recompute_capital: bool,
    apply: bool,
    db: Option<PathBuf>,
    token_cache_dir: Option<PathBuf>,
}

fn parse(argv: &[String]) -> Result<Options, String> {
    let mut options = Options {
        state_dir: None,
        repo_root: PathBuf::from("."),
        env_file: None,
        salt_file: None,
        account_seq: 1,
        timeout: Duration::from_secs(10),
        once: false,
        contract_check: false,
        migrate: false,
        recompute_capital: false,
        apply: false,
        db: None,
        token_cache_dir: None,
    };
    let mut args = argv.iter().skip(1).peekable();
    if let Some(first) = args.peek() {
        if first.as_str() == "migrate" {
            options.migrate = true;
            args.next();
        } else if first.as_str() == "recompute-capital" {
            options.recompute_capital = true;
            args.next();
        } else if !first.starts_with('-') {
            options.state_dir = Some(PathBuf::from(first.as_str()));
            args.next();
        }
    }
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--repo-root" => options.repo_root = PathBuf::from(value()?),
            "--env-file" => options.env_file = Some(PathBuf::from(value()?)),
            "--salt-file" => options.salt_file = Some(PathBuf::from(value()?)),
            "--account-seq" => {
                options.account_seq = value()?
                    .parse()
                    .ok()
                    .filter(|seq: &i64| *seq > 0)
                    .ok_or("--account-seq must be a positive integer")?;
            }
            "--timeout" => {
                let seconds: f64 = value()?.parse().map_err(|_| "--timeout must be seconds")?;
                if !(seconds.is_finite() && seconds > 0.0 && seconds <= 120.0) {
                    return Err("--timeout must be in (0, 120] seconds".into());
                }
                options.timeout = Duration::from_secs_f64(seconds);
            }
            "--db" => options.db = Some(PathBuf::from(value()?)),
            "--token-cache-dir" => options.token_cache_dir = Some(PathBuf::from(value()?)),
            "--once" => options.once = true,
            "--contract-check" => options.contract_check = true,
            "--apply" => options.apply = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if options.apply && !options.recompute_capital {
        return Err("--apply belongs to recompute-capital".into());
    }
    Ok(options)
}

fn credentials(options: &Options) -> Result<env::Credentials, String> {
    let env_file = options
        .env_file
        .as_deref()
        .ok_or("--env-file is required")?;
    let salt_file = options
        .salt_file
        .as_deref()
        .ok_or("--salt-file is required")?;
    env::load(env_file, salt_file)
}

type LiveService = Service<ReqwestTransport, ReqwestTransport>;

fn build(options: &Options) -> Result<LiveService, String> {
    let credentials = credentials(options)?;
    let paths = Paths {
        repo_root: options.repo_root.clone(),
    };
    let store = Store::open(&paths.store()).map_err(|e| e.to_string())?;
    let toss = ReqwestTransport::new(options.timeout, None)?;
    let yahoo = ReqwestTransport::new(Duration::from_millis(2_500), Some("Mozilla/5.0"))?;
    // The one shared token of the client id (lead decision 2026-10-14).
    let token_cache_dir = options.token_cache_dir.clone().unwrap_or_else(|| {
        options
            .repo_root
            .join(stock_broker_toss::auth::TOKEN_CACHE_REL)
    });
    let client = TossClient::new(
        toss,
        BASE_URL,
        credentials.client_id.clone(),
        credentials.client_secret.clone(),
    )
    .with_token_cache_dir(&token_cache_dir);
    Ok(Service::new(
        store,
        client,
        yahoo,
        &credentials,
        options.account_seq,
        paths,
    ))
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

// ── supervised mode ─────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Health,
    Stop,
}

fn parse_control(line: &str) -> Option<Control> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    match value.get("request")?.as_str()? {
        "HEALTH" => Some(Control::Health),
        "DRAIN" | "STOP" => Some(Control::Stop),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct LastAttempt {
    attempt_id: String,
    at: String,
    status: String,
    failure_kind: Option<String>,
    http_status: Option<u16>,
    error_code: Option<String>,
    elapsed_ms: u64,
}

/// One health snapshot. No clock of its own (the supervisor's
/// `last_snapshot_ns` is when it was seen), so "on change" means a change.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Health {
    service: &'static str,
    lifecycle_state: &'static str,
    readiness_declared: bool,
    execution_connected: bool,
    /// Nothing here can order: four GETs and the token POST.
    broker_write_capable: bool,
    /// `PENDING` (no cycle yet) · `SYNCED` · `SYNC_FAILED` · `CREDENTIALS_REFUSED` · `STORE_UNAVAILABLE`.
    broker_state: &'static str,
    store: String,
    last_attempt: Option<LastAttempt>,
    last_success_at: Option<String>,
    snapshot_id: Option<String>,
    position_count: Option<usize>,
    follow_up: Option<Value>,
    cycles_succeeded: u64,
    cycles_failed: u64,
    next_interval_s: u64,
    fault: Option<String>,
}

fn print_health(health: &Health, printed: &mut Option<String>, asked: bool) {
    let Ok(document) = serde_json::to_string(health) else {
        return;
    };
    if asked || printed.as_deref() != Some(document.as_str()) {
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "{document}").and_then(|()| stdout.flush());
        *printed = Some(document);
    }
}

fn supervised(options: &Options) -> ExitCode {
    let (send, controls) = mpsc::channel::<Control>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin().lock();
        for line in stdin.lines() {
            let Ok(line) = line else { break };
            if let Some(control) = parse_control(&line)
                && send.send(control).is_err()
            {
                return;
            }
        }
        // End of input: the supervisor is gone.
        let _ = send.send(Control::Stop);
    });
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("broker-view: runtime: {error}");
            return ExitCode::from(2);
        }
    };
    let paths = Paths {
        repo_root: options.repo_root.clone(),
    };
    let mut health = Health {
        service: SERVICE_CODE,
        lifecycle_state: "STARTING",
        readiness_declared: false,
        execution_connected: false,
        broker_write_capable: false,
        broker_state: "PENDING",
        store: DB_REL.to_string(),
        last_attempt: None,
        last_success_at: None,
        snapshot_id: None,
        position_count: None,
        follow_up: None,
        cycles_succeeded: 0,
        cycles_failed: 0,
        next_interval_s: 0,
        fault: None,
    };
    let mut printed = None;
    print_health(&health, &mut printed, true);
    let mut service: Option<LiveService> = None;
    let mut due = std::time::Instant::now();
    loop {
        while let Ok(control) = controls.try_recv() {
            match control {
                Control::Health => print_health(&health, &mut printed, true),
                Control::Stop => {
                    health.lifecycle_state = "STOPPED";
                    print_health(&health, &mut printed, true);
                    return ExitCode::SUCCESS;
                }
            }
        }
        let hits = drain_refresh_requests(&paths.refresh_requests());
        let now = std::time::Instant::now();
        if hits > 0 || now >= due {
            let started_us = now_us();
            if service.is_none() {
                match build(options) {
                    Ok(built) => {
                        service = Some(built);
                        health.fault = None;
                    }
                    Err(error) => {
                        health.broker_state = if error.contains("store") || error.contains(DB_REL) {
                            "STORE_UNAVAILABLE"
                        } else {
                            "CREDENTIALS_REFUSED"
                        };
                        eprintln!("broker-view: not started: {error}");
                        health.fault = Some(error);
                    }
                }
            }
            if let Some(live) = service.as_mut() {
                let report = runtime.block_on(live.cycle());
                log_cycle(&report);
                apply(&mut health, &report);
            }
            let wait = service::interval(started_us);
            health.next_interval_s = wait.as_secs();
            due = now + wait;
            print_health(&health, &mut printed, false);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn apply(health: &mut Health, report: &CycleReport) {
    health.last_attempt = Some(LastAttempt {
        attempt_id: report.attempt_id.clone(),
        at: report.at.clone(),
        status: report.status.clone(),
        failure_kind: report.failure_kind.clone(),
        http_status: report.http_status,
        error_code: report.error_code.clone(),
        elapsed_ms: report.elapsed_ms,
    });
    if report.status == "SUCCEEDED" {
        health.broker_state = "SYNCED";
        health.cycles_succeeded += 1;
        health.last_success_at = Some(report.at.clone());
        health.snapshot_id.clone_from(&report.snapshot_id);
        health.position_count = report.position_count;
        health.follow_up = report
            .follow_up
            .as_ref()
            .and_then(|f| serde_json::to_value(f).ok());
        health.fault = None;
    } else {
        health.broker_state = "SYNC_FAILED";
        health.cycles_failed += 1;
        health.fault = report
            .failure_kind
            .clone()
            .map(|kind| format!("last sync failed: {kind}"));
    }
}

fn log_cycle(report: &CycleReport) {
    if let Ok(line) = serde_json::to_string(report) {
        eprintln!("{line}");
    }
}

// ── one-shot modes ──────────────────────────────────────────────────────────

fn once(options: &Options) -> ExitCode {
    let mut live = match build(options) {
        Ok(live) => live,
        Err(error) => {
            println!(
                "{}",
                serde_json::json!({"status": "FAILED", "failure": error})
            );
            return ExitCode::from(1);
        }
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("broker-view: runtime: {error}");
            return ExitCode::from(2);
        }
    };
    let report = runtime.block_on(live.cycle());
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    if report.status == "SUCCEEDED" {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn contract_check(options: &Options) -> ExitCode {
    let checked = credentials(options).and_then(|_| {
        Store::open(&options.repo_root.join(DB_REL))
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    match checked {
        Ok(()) => {
            println!(
                "{}",
                serde_json::json!({
                    "status": "CONTRACT_READY",
                    "store": DB_REL,
                    "network_calls": 0,
                    "order_endpoint_calls": 0,
                })
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!(
                "{}",
                serde_json::json!({"status": "FAILED", "failure": error})
            );
            ExitCode::from(1)
        }
    }
}

fn run_migrate(options: &Options) -> ExitCode {
    let target = options
        .db
        .clone()
        .unwrap_or_else(|| options.repo_root.join(DB_REL));
    match migrate::migrate(&options.repo_root, &target) {
        Ok(report) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            if report.equal {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => {
            eprintln!("broker-view migrate: {error}");
            ExitCode::from(2)
        }
    }
}

fn run_recompute_capital(options: &Options) -> ExitCode {
    let db = options
        .db
        .clone()
        .unwrap_or_else(|| options.repo_root.join(DB_REL));
    let at_utc = stock_broker_view::py::isoformat_utc(now_us()).unwrap_or_default();
    let ran = if options.apply {
        recompute::apply(&db, &at_utc, now_us())
    } else {
        recompute::dry_run(&db, &at_utc)
    };
    match ran {
        Ok(report) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            if report.complete() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => {
            eprintln!("broker-view recompute-capital: {error}");
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().collect();
    let options = match parse(&argv) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("stock-broker-view: {error}");
            return ExitCode::from(2);
        }
    };
    if options.migrate {
        return run_migrate(&options);
    }
    if options.recompute_capital {
        return run_recompute_capital(&options);
    }
    if options.contract_check {
        return contract_check(&options);
    }
    if options.once {
        return once(&options);
    }
    if options.state_dir.is_some() {
        return supervised(&options);
    }
    eprintln!(
        "stock-broker-view: give a state directory (supervised), --once, --contract-check or migrate"
    );
    ExitCode::from(2)
}
