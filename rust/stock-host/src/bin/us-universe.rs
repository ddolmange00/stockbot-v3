//! The `STRATEGY.md` §2 US universe file (`stock_host::us_universe`).
//!
//! `build` writes the version the lake gives at `--known-at` (default: now)
//! and prints what it read as one JSON line; `additions` (the daily job, the
//! same arguments) writes the version of the base's members and the new
//! listings the rule now admits, only when there is one to add
//! (`us_universe::build_additions`), and prints the same line with each new
//! listing judged and its code; `latest` prints the path of the
//! version valid on `--date`, or with `--next-session` on the session a
//! deployment made now trades next (the day `stockctl deploy init` reads a
//! versions folder on), else today in New York (the jobs' day) — one line,
//! the path. Exit: 0 = written, unchanged, nothing to add, deferred, or a
//! version named; 2 = refused (stderr says why); 3 = `latest` found no
//! version valid yet.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, NaiveDate};
use serde_json::json;
use stock_data::calendar::{UsRuleCalendar, local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_host::us_universe::{
    BuildRequest, Outcome, build, build_additions, latest_valid, session_traded_next,
};

const USAGE: &str = "\
usage:
  us-universe build --lake-root <data/lake/canonical> --analysis-root <data/lake/analysis>
                    --master <us_universe_master.json> --out-dir <dir>
                    [--as-of YYYY-MM-DD] [--known-at RFC3339]
  us-universe additions <the same arguments as build>
  us-universe latest --dir <dir> [--date YYYY-MM-DD | --next-session]";

type Result<T> = std::result::Result<T, String>;

fn once<T>(slot: &mut Option<T>, key: &str, value: T) -> Result<()> {
    if slot.replace(value).is_some() {
        return Err(format!("duplicate argument {key}"));
    }
    Ok(())
}

fn required<T>(slot: Option<T>, key: &str) -> Result<T> {
    slot.ok_or_else(|| format!("missing {key}\n{USAGE}"))
}

fn day(key: &str, value: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|error| format!("{key} {value}: {error}"))
}

fn wall_ns() -> Result<i64> {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("the wall clock: {error}"))?;
    i64::try_from(since.as_nanos()).map_err(|error| format!("the wall clock: {error}"))
}

/// The `key value` pairs after the subcommand; unknown and repeated keys
/// refused.
fn pairs(mut input: impl Iterator<Item = String>) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    while let Some(key) = input.next() {
        let value = input
            .next()
            .ok_or_else(|| format!("missing value for {key}\n{USAGE}"))?;
        out.push((key, value));
    }
    Ok(out)
}

/// `build`, or with `additions` the daily additions build.
fn run_build(args: Vec<(String, String)>, additions: bool) -> Result<ExitCode> {
    let (mut lake, mut analysis, mut master, mut out) = (None, None, None, None);
    let (mut as_of, mut known_at) = (None, None);
    for (key, value) in args {
        match key.as_str() {
            "--lake-root" => once(&mut lake, &key, PathBuf::from(value))?,
            "--analysis-root" => once(&mut analysis, &key, PathBuf::from(value))?,
            "--master" => once(&mut master, &key, PathBuf::from(value))?,
            "--out-dir" => once(&mut out, &key, PathBuf::from(value))?,
            "--as-of" => once(&mut as_of, &key, day(&key, &value)?)?,
            "--known-at" => {
                let at = DateTime::parse_from_rfc3339(&value)
                    .ok()
                    .and_then(|at| at.timestamp_nanos_opt())
                    .ok_or_else(|| format!("--known-at {value} is not an RFC 3339 instant"))?;
                once(&mut known_at, &key, at)?;
            }
            _ => return Err(format!("unknown argument {key}\n{USAGE}")),
        }
    }
    let request = BuildRequest {
        lake_root: required(lake, "--lake-root")?,
        analysis_root: required(analysis, "--analysis-root")?,
        master: required(master, "--master")?,
        out_dir: required(out, "--out-dir")?,
        known_at_ns: match known_at {
            Some(at) => at,
            None => wall_ns()?,
        },
        as_of,
    };
    let built = if additions {
        build_additions(&request)?
    } else {
        build(&request)?
    };
    let summary = json!({
        "build": if additions { "DAILY_ADDITIONS" } else { "MONTHLY" },
        "outcome": match built.outcome {
            Outcome::Written => "WRITTEN",
            Outcome::Unchanged => "UNCHANGED",
            Outcome::NothingToAdd => "NOTHING_TO_ADD",
            Outcome::Deferred => "DEFERRED",
        },
        "base": built.base,
        "new_listings": built.new_listings,
        "file": built.file,
        "evidence": built.evidence,
        "as_of_requested": built.as_of_requested,
        "as_of": built.as_of,
        "valid_from": built.valid_from,
        "window": [built.window.0, built.window.1],
        "candidates": built.candidates,
        "members": built.members,
        "counts": built.counts,
        "not_ready": built.not_ready,
        "sessions": built.sessions,
        "lake_rows_deferred": built.deferred,
        "lake_rows_refused": built
            .refused
            .iter()
            .map(|row| format!("{} {} ({})", row.instrument, row.session, row.reason))
            .collect::<Vec<_>>(),
        "daily_values": built.side_values,
    });
    println!("{summary}");
    Ok(ExitCode::SUCCESS)
}

fn run_latest(mut input: impl Iterator<Item = String>) -> Result<ExitCode> {
    let (mut dir, mut date, mut next) = (None, None, None);
    while let Some(key) = input.next() {
        if key == "--next-session" {
            once(&mut next, &key, ())?;
            continue;
        }
        let value = input
            .next()
            .ok_or_else(|| format!("missing value for {key}\n{USAGE}"))?;
        match key.as_str() {
            "--dir" => once(&mut dir, &key, PathBuf::from(value))?,
            "--date" => once(&mut date, &key, day(&key, &value)?)?,
            _ => return Err(format!("unknown argument {key}\n{USAGE}")),
        }
    }
    let dir = required(dir, "--dir")?;
    let date = match (date, next) {
        (Some(_), Some(())) => {
            return Err(format!(
                "--date and --next-session both name the day\n{USAGE}"
            ));
        }
        (Some(date), None) => date,
        // The deploy's day: the NYSE rule the boot runs US on.
        (None, Some(())) => {
            let rule = UsRuleCalendar::nyse("us-universe")
                .map_err(|error| format!("the NYSE rule calendar: {error}"))?;
            session_traded_next(&rule, wall_ns()?)?
        }
        (None, None) => local_datetime(wall_ns()?, market_tz(MarketId::Us)).date_naive(),
    };
    match latest_valid(&dir, date)? {
        Some(path) => {
            println!("{}", path.display());
            Ok(ExitCode::SUCCESS)
        }
        None => {
            eprintln!(
                "us-universe: no version in {} is valid on {date}",
                dir.display()
            );
            Ok(ExitCode::from(3))
        }
    }
}

fn main() -> ExitCode {
    let mut input = std::env::args().skip(1);
    let result = match input.next().as_deref() {
        Some("build") => pairs(input).and_then(|args| run_build(args, false)),
        Some("additions") => pairs(input).and_then(|args| run_build(args, true)),
        Some("latest") => run_latest(input),
        Some("--help") | None => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        Some(other) => Err(format!("unknown command {other}\n{USAGE}")),
    };
    result.unwrap_or_else(|error| {
        eprintln!("us-universe: {error}");
        ExitCode::from(2)
    })
}
