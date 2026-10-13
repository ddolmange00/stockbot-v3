//! `stock-filings` — public-source producers of the company report (`plan/impl/COMPANY-REPORT.md` §4).
//!
//! ```text
//! stock-filings treasury-yields --data-root <data> [--years 2026,2025] [--dry-run]
//!     (U.S. Treasury daily par yield 10 Yr -> features.v1 MKT:US us_rate_ust_10y; default the
//!      current UTC year; one keyless call per year)
//! ```
//!
//! One JSON line on stdout per run: the dates read, the rows added, re-observed and in conflict
//! per partition. Exit 0 = done · 2 = the source refused or did not read · 3 = the lake refused ·
//! 1 = usage.

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str =
    "stock-filings treasury-yields --data-root <data> [--years 2026,2025] [--dry-run]";

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        eprintln!("{USAGE}");
        return ExitCode::from(1);
    };
    if command != "treasury-yields" {
        eprintln!("unknown command {command}; {USAGE}");
        return ExitCode::from(1);
    }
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
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("tokio runtime: {e}");
            return ExitCode::from(1);
        }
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
