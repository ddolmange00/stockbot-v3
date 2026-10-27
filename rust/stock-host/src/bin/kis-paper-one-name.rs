//! The one-name paper test (`stock_host::execution::paper_one_name`): one
//! marketable limit BUY of one KRX name on the KIS paper account and the SELL
//! of what filled. Built only with feature `kis-paper-order`, never released
//! (`tests/paper_one_name_boundary.rs`):
//!
//! ```text
//! cargo build --release --locked -p stock-host --bin kis-paper-one-name --features kis-paper-order
//! ```
//!
//! The deployment's `shadow_config.v1` names the paper account, its env file
//! (`KIS_PAPER_*` only; read by this process, never printed) and the figures
//! the gate reads. Without `--confirm-paper-one-name-test` the run is a
//! rehearsal and sends nothing. The report (`paper_one_name.v1`, no account
//! number, no key) goes to `--report`, which must not exist yet; stdout gets
//! one summary line. Exit codes: `paper_one_name::EXIT_*` (0 round trip, 2
//! usage, 3 refused before sending, 4 BUY not filled and cancelled, 5 holding
//! left, 6 unknown, 7 rehearsal).
//!
//! `--stop-limit-probe` (2026-10-27) runs the stop-limit probe instead
//! (`paper_one_name` module doc): ONE SELL of one held share as a 스톱지정가 that
//! cannot fire (trigger 하한가 + 2 ticks, limit 하한가), its answer recorded as
//! KIS gave it, cancelled at once. `--pdno` names the code as `--code` does;
//! `--qty` defaults to 1; the default window is 09:05-15:00. Exit codes as
//! above, and 0 = taken and cancelled, 8 = KIS refused the stop-limit.
//!
//! Nothing here writes to `runtime.sqlite`, `execution.sqlite`, the lake or a
//! token cache: the kill switch is read read-only (`RuntimeKillReader`), the
//! token lives in memory.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::NaiveTime;
use serde_json::json;
use stock_broker_kis::config::PaperCredentials;
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_host::execution::RuntimeKillReader;
use stock_host::execution::kis_venue::{HANTOO_MTB_2026, load_contest_universe};
use stock_host::execution::paper_one_name::{
    EXIT_USAGE, KisOneNameBroker, OneNameClock, OneNameFrame, OneNameMode, OneNamePlan, run,
};
use stock_host::shadow_config::ShadowConfig;

const USAGE: &str = "\
usage:
  kis-paper-one-name --shadow-config <shadow_config.json> --shadow-config-sha256 <hex>
                     --runtime-db <runtime.sqlite> --account <KR-PAPER-1> --code <005930>
                     --qty <1> --report <new file.json>
                     [--fill-timeout-s 60] [--pace-ms 2000] [--window 10:05-10:30]
                     [--confirm-paper-one-name-test]
  kis-paper-one-name --stop-limit-probe --shadow-config <shadow_config.json>
                     --shadow-config-sha256 <hex> --runtime-db <runtime.sqlite>
                     --account <KR-PAPER-1> --pdno <005930> --report <new file.json>
                     [--pace-ms 2000] [--window 09:05-15:00] [--confirm-paper-one-name-test]";

const CONFIRM: &str = "--confirm-paper-one-name-test";
const PROBE: &str = "--stop-limit-probe";

type Result<T> = std::result::Result<T, String>;

struct Args {
    shadow_config: PathBuf,
    shadow_sha256: String,
    runtime_db: PathBuf,
    account: String,
    code: String,
    qty: u64,
    report: PathBuf,
    fill_timeout: Duration,
    pace: Duration,
    window: (NaiveTime, NaiveTime),
    confirm: bool,
    mode: OneNameMode,
}

fn once<T>(slot: &mut Option<T>, key: &str, value: T) -> Result<()> {
    if slot.replace(value).is_some() {
        return Err(format!("duplicate argument {key}"));
    }
    Ok(())
}

fn required<T>(slot: Option<T>, key: &str) -> Result<T> {
    slot.ok_or_else(|| format!("missing {key}\n{USAGE}"))
}

fn number(key: &str, value: &str) -> Result<u64> {
    value
        .parse::<u64>()
        .map_err(|_| format!("{key} {value} is not a whole number"))
}

fn window(value: &str) -> Result<(NaiveTime, NaiveTime)> {
    let parse = |text: &str| NaiveTime::parse_from_str(text, "%H:%M").ok();
    match value.split_once('-') {
        Some((from, until)) => match (parse(from), parse(until)) {
            (Some(from), Some(until)) if from < until => Ok((from, until)),
            _ => Err(format!(
                "--window {value} is not HH:MM-HH:MM, earlier first"
            )),
        },
        None => Err(format!("--window {value} is not HH:MM-HH:MM")),
    }
}

fn parse(mut input: impl Iterator<Item = String>) -> Result<Args> {
    let (mut config, mut sha, mut db, mut account, mut code, mut qty, mut report) =
        (None, None, None, None, None, None, None);
    let (mut timeout, mut pace, mut span) = (None, None, None);
    let (mut confirm, mut probe) = (false, false);
    while let Some(key) = input.next() {
        if key == CONFIRM || key == PROBE {
            let flag = if key == CONFIRM {
                &mut confirm
            } else {
                &mut probe
            };
            if *flag {
                return Err(format!("duplicate argument {key}"));
            }
            *flag = true;
            continue;
        }
        let value = input
            .next()
            .ok_or_else(|| format!("missing value for {key}\n{USAGE}"))?;
        match key.as_str() {
            "--shadow-config" => once(&mut config, &key, PathBuf::from(value))?,
            "--shadow-config-sha256" => once(&mut sha, &key, value)?,
            "--runtime-db" => once(&mut db, &key, PathBuf::from(value))?,
            "--account" => once(&mut account, &key, value)?,
            "--code" | "--pdno" => once(&mut code, &key, value)?,
            "--qty" => once(&mut qty, &key, number(&key, &value)?)?,
            "--report" => once(&mut report, &key, PathBuf::from(value))?,
            "--fill-timeout-s" => once(&mut timeout, &key, number(&key, &value)?)?,
            "--pace-ms" => once(&mut pace, &key, number(&key, &value)?)?,
            "--window" => once(&mut span, &key, window(&value)?)?,
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    let pace = pace.unwrap_or(2_000);
    if pace < 1_000 {
        return Err("--pace-ms below 1000: paper REST takes one call a second".to_string());
    }
    let mode = if probe {
        OneNameMode::StopLimitProbe
    } else {
        OneNameMode::RoundTrip
    };
    let timeout = timeout.unwrap_or(60);
    if !(10..=300).contains(&timeout) {
        return Err("--fill-timeout-s must lie in 10..=300".to_string());
    }
    Ok(Args {
        shadow_config: required(config, "--shadow-config")?,
        shadow_sha256: required(sha, "--shadow-config-sha256")?,
        runtime_db: required(db, "--runtime-db")?,
        account: required(account, "--account")?,
        code: required(code, "--code")?,
        qty: match (mode, qty) {
            (OneNameMode::StopLimitProbe, None) => 1,
            (_, qty) => required(qty, "--qty")?,
        },
        report: required(report, "--report")?,
        fill_timeout: Duration::from_secs(timeout),
        pace: Duration::from_millis(pace),
        window: match (span, mode) {
            (Some(span), _) => span,
            (None, OneNameMode::RoundTrip) => window("10:05-10:30")?,
            (None, OneNameMode::StopLimitProbe) => window("09:05-15:00")?,
        },
        confirm,
        mode,
    })
}

struct WallClock;

impl OneNameClock for WallClock {
    fn now_ns(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_nanos()).ok())
            .unwrap_or(0)
    }

    fn sleep(&mut self, pause: Duration) {
        std::thread::sleep(pause);
    }
}

/// Writes `text` to `path`, which must not exist (a temporary beside it,
/// renamed without replacing).
fn write_new(path: &Path, text: &str) -> Result<()> {
    if path.exists() {
        return Err(format!(
            "{} exists; the report is never overwritten",
            path.display()
        ));
    }
    let temporary = path.with_extension("json.partial");
    std::fs::write(&temporary, text)
        .map_err(|error| format!("{}: {error}", temporary.display()))?;
    if path.exists() {
        return Err(format!("{} appeared while writing", path.display()));
    }
    std::fs::rename(&temporary, path).map_err(|error| format!("{}: {error}", path.display()))
}

fn main_inner() -> Result<i32> {
    let args = parse(std::env::args().skip(1))?;
    if args.report.exists() {
        return Err(format!(
            "{} exists; the report is never overwritten",
            args.report.display()
        ));
    }
    let config = ShadowConfig::load(&args.shadow_config, &args.shadow_sha256)
        .map_err(|error| format!("shadow config: {error}"))?;
    let frame = config
        .paper_frame(&args.account)
        .map_err(|error| format!("shadow config: {error}"))?;
    let lake_root = match (&frame.declared.contest, &frame.declared.contest_lake_root) {
        (Some(contest), Some(root))
            if frame.declared.market == MarketId::Kr && *contest == HANTOO_MTB_2026.contest_id =>
        {
            root.clone()
        }
        _ => return Err("the account is not a KR paper account of the 2026 contest".to_string()),
    };
    let contest = load_contest_universe(&lake_root, &HANTOO_MTB_2026)
        .map(|universe| universe.contains(&args.code));
    let credentials = PaperCredentials::load(&frame.declared.env_file)
        .map_err(|error| format!("paper credentials: {error}"))?;
    let credentials = if args.confirm {
        credentials.with_cli_submit()
    } else {
        credentials
    };
    let cash_max_age_ns = i64::try_from(frame.declared.cash_max_age_ms)
        .ok()
        .and_then(|ms| ms.checked_mul(1_000_000))
        .ok_or("cash_max_age_ms out of range")?;
    let one = OneNameFrame {
        approved_by: frame.declared.approved_by.clone(),
        lot_size: frame.lot_size,
        money_scale: frame.money_scale,
        stale: frame.stale,
        cash_max_age_ns,
        calendar: frame.calendar.clone(),
        contest_tradable: contest,
    };
    let mut clock = WallClock;
    let stamp = local_datetime(clock.now_ns(), market_tz(MarketId::Kr)).format("%Y%m%dT%H%M%S");
    let plan = OneNamePlan {
        account_id: args.account.clone(),
        code: args.code.clone(),
        qty: args.qty,
        fill_timeout: args.fill_timeout,
        pace: args.pace,
        window: args.window,
        send: args.confirm,
        run_id: format!(
            "{}-{stamp}",
            match args.mode {
                OneNameMode::RoundTrip => "paper-one-name",
                OneNameMode::StopLimitProbe => "paper-stop-limit-probe",
            }
        ),
        mode: args.mode,
    };
    let mut broker = KisOneNameBroker::open(&credentials, args.pace)?;
    let kills = RuntimeKillReader::new(&args.runtime_db);
    let report = run(&plan, &one, &mut broker, &kills, &mut clock);
    // Orders may have gone out: the outcome is stated before anything else
    // can fail, and a report that cannot be written goes to stdout whole.
    println!(
        "{}",
        json!({ "mode": report.mode, "outcome": report.outcome, "exit": report.exit, "reason": report.reason,
                "operator": report.operator, "report": args.report.display().to_string() })
    );
    let text = serde_json::to_string_pretty(&report)
        .unwrap_or_else(|error| format!("{report:?} ({error})"));
    if let Err(error) = write_new(&args.report, &text) {
        eprintln!("kis-paper-one-name: the report was not written ({error}); it follows on stdout");
        println!("{text}");
    }
    Ok(report.exit)
}

fn main() -> ExitCode {
    match main_inner() {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(error) => {
            eprintln!("kis-paper-one-name: {error}");
            ExitCode::from(u8::try_from(EXIT_USAGE).unwrap_or(2))
        }
    }
}
