//! `stock-filings` — public-source producers of the company report (`plan/impl/COMPANY-REPORT.md` §4).
//!
//! ```text
//! stock-filings treasury-yields --data-root <data> [--years 2026,2025] [--dry-run]
//!     (U.S. Treasury daily par yield 10 Yr -> features.v1 MKT:US us_rate_ust_10y; default the
//!      current UTC year; one keyless call per year)
//! stock-filings ir-notices --data-root <data> --env-file <env> [--days 7] [--max-calls 200]
//!     [--dry-run]
//!     (the DART poll's 기업설명회(IR)개최 filings of the last days not yet read -> their
//!      OpenDART document.xml -> events.v1 market=KR/source=dart_ir IR_SCHEDULED; DART_API_KEY
//!      alone from the env file, never printed; --dry-run counts the filings to read, no call)
//! ```
//!
//! One JSON line on stdout per run: the dates read, the rows added, re-observed and in conflict
//! per partition. Exit 0 = done · 2 = the source refused or did not read (a part of it, for the
//! IR notices: what was read is committed) · 3 = the lake refused · 1 = usage.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "stock-filings treasury-yields --data-root <data> [--years 2026,2025] \
                     [--dry-run] | stock-filings ir-notices --data-root <data> --env-file <env> \
                     [--days 7] [--max-calls 200] [--dry-run]";

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("treasury-yields") => treasury_yields(args),
        Some("ir-notices") => ir_notices(args),
        Some(other) => {
            eprintln!("unknown command {other}; {USAGE}");
            ExitCode::from(1)
        }
        None => {
            eprintln!("{USAGE}");
            ExitCode::from(1)
        }
    }
}

/// A one-thread runtime, or the usage exit with why.
fn runtime() -> Result<tokio::runtime::Runtime, ExitCode> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| {
            eprintln!("tokio runtime: {e}");
            ExitCode::from(1)
        })
}

/// `treasury-yields` (module doc).
fn treasury_yields(mut args: impl Iterator<Item = String>) -> ExitCode {
    let (mut data_root, mut years, mut dry_run) = (None::<PathBuf>, Vec::<i32>::new(), false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--years" => {
                let Some(list) = args.next() else {
                    eprintln!("--years needs a value; {USAGE}");
                    return ExitCode::from(1);
                };
                for year in list.split(',') {
                    match year.trim().parse() {
                        Ok(year) => years.push(year),
                        Err(_) => {
                            eprintln!("--years {list}: not a year list; {USAGE}");
                            return ExitCode::from(1);
                        }
                    }
                }
            }
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    if years.is_empty() {
        let year = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now_ns())
            .format("%Y")
            .to_string()
            .parse()
            .unwrap_or(2026);
        years.push(year);
    }
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let values = match runtime.block_on(stock_filings::treasury::fetch(&years)) {
        Ok(values) => values,
        Err(why) => {
            println!(
                "{}",
                serde_json::json!({"producer": "treasury-yields", "error": why})
            );
            return ExitCode::from(2);
        }
    };
    let received = now_ns();
    let features_root = data_root.join("lake").join("features");
    match stock_filings::treasury::commit(&features_root, &values, received, dry_run) {
        Ok(writes) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "treasury-yields", "years": years, "dates": values.len(),
                    "first": values.first().map(|(d, _)| d.to_string()),
                    "last": values.last().map(|(d, v)| format!("{d} {v}")),
                    "dry_run": dry_run,
                    "partitions": writes.iter().map(|w| serde_json::json!({
                        "partition": w.partition, "added": w.added, "reobserved": w.reobserved,
                        "conflicts": w.conflicts, "generation": w.generation,
                    })).collect::<Vec<_>>(),
                })
            );
            ExitCode::SUCCESS
        }
        Err(why) => {
            println!(
                "{}",
                serde_json::json!({"producer": "treasury-yields", "lake_error": why})
            );
            ExitCode::from(3)
        }
    }
}

/// `ir-notices` (module doc, `stock_filings::ir_notices`).
fn ir_notices(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::ir_notices::{
        commit, document_sha256, event, fetch_document, held, notice_of, polled, read_archive,
    };

    const DAY_NS: i64 = 86_400_000_000_000;
    let (mut data_root, mut env_file, mut days, mut max_calls, mut dry_run) =
        (None::<PathBuf>, None::<PathBuf>, 7_i64, 200_usize, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--days" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if value > 0 => days = value,
                _ => {
                    eprintln!("--days needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let root = data_root.join("lake").join("canonical");
    let now = now_ns();
    let from = now.saturating_sub(days.saturating_mul(DAY_NS));
    let kst_year = |at: i64| {
        use chrono::Datelike;
        chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(at)
            .with_timezone(&chrono_tz::Asia::Seoul)
            .year()
    };
    let years: Vec<i32> = (kst_year(from)..=kst_year(now)).collect();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "ir-notices", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let polled = match polled(&root, &years) {
        Ok(polled) => polled,
        Err(why) => return lake_error(why),
    };
    let held = match held(&root, &years) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    let todo: Vec<_> = polled
        .iter()
        .filter(|notice| notice.seen_ns >= from && !held.contains(&notice.rcept_no))
        .collect();
    if dry_run || todo.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "ir-notices", "days": days, "polled": polled.len(),
                "held": held.len(), "to_read": todo.len(), "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "ir-notices", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
    else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    let mut events = Vec::new();
    let mut failed: BTreeMap<String, usize> = BTreeMap::new();
    let mut calls = 0_usize;
    runtime.block_on(async {
        for notice in &todo {
            if calls >= max_calls {
                break;
            }
            if calls > 0 {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            calls += 1;
            let read = match fetch_document(&client, key, &notice.rcept_no).await {
                Ok(bytes) => {
                    read_archive(&bytes).map(|files| (files, document_sha256(&bytes), now_ns()))
                }
                Err(why) => Err(why),
            };
            match read {
                Ok((files, digest, received)) => {
                    events.push(event(notice, &notice_of(&files), &digest, received))
                }
                Err(why) => *failed.entry(why).or_default() += 1,
            }
        }
    });
    let unread = events
        .iter()
        .filter(|event| event.quality != "HEALTHY")
        .count();
    match commit(&root, &events, false) {
        Ok(writes) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "ir-notices", "days": days, "polled": polled.len(),
                    "held": held.len(), "to_read": todo.len(), "calls": calls,
                    "read": events.len() - unread, "unread": unread, "failed": failed,
                    "left": todo.len() - calls,
                    "partitions": writes.iter().map(|w| serde_json::json!({
                        "partition": w.partition, "offered": w.offered, "added": w.added,
                        "held": w.held, "generation": w.generation,
                    })).collect::<Vec<_>>(),
                })
            );
            if failed.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}
