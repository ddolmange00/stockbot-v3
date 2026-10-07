//! `stock-research`: one research run of preregistered trials, and its
//! restore (`stock_host::research_run`, `plan/MEA.md` MEA-15 §1·§7 stage 1).
//!
//! ```text
//! stock-research run <request.json> <out-dir>       the out-dir must not exist
//! stock-research restore <out-dir> <fresh-dir>      the fresh-dir must not exist
//! stock-research readiness --config <shadow_config.json> --package <strategy.toml>...
//!     --member <id@version>... --at <RFC 3339> --state <fresh-dir>
//!     [--market KR|US] [--lead-seconds 600] [--step-ms 1000] [--keep-state]
//! ```
//!
//! `readiness` (`stock_host::readiness_probe`, `plan/DAT.md` DAT-14): boots the
//! runner of the configuration `--lead-seconds` before `--at` (not after the
//! wall clock), ticks it to `--at` and prints `package_readiness.v1` — every
//! instrument's declared capabilities as the scan judges them there. The
//! state directory is removed afterwards unless `--keep-state`.
//!
//! Offline: no broker, no pipe, no supervisor; the lake and the request's
//! files are read only, and everything written is below the two directories.
//! The manifest (`run`) or the restore report is printed as JSON.
//!
//! | exit | meaning |
//! |---|---|
//! | 0 | every trial `SUCCEEDED` (`run`) / every capsule reproduced (`restore`) |
//! | 2 | usage |
//! | 3 | the run was carried out and a trial did not succeed (the manifest says why) |
//! | 4 | the request was refused or the run could not be carried out |
//! | 5 | `INPUTS_MOVED`: an unpinned input moved since the run (`restore`) |
//! | 6 | `NOT_REPRODUCED` (`restore`) |
//!
//! `readiness` exits 0 with the report printed, 2 on usage, 4 when refused or
//! failed.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use stock_domain::market::MarketId;
use stock_host::readiness_probe::{self, ProbeRequest};
use stock_host::research_run::{self, ResearchRunError};

const USAGE: &str = "usage: stock-research run <request.json> <out-dir>\n       \
                     stock-research restore <out-dir> <fresh-dir>\n       \
                     stock-research readiness --config <shadow_config.json> \
                     --package <strategy.toml>... --member <id@version>... --at <RFC 3339> \
                     --state <fresh-dir> [--market KR|US] [--lead-seconds N] [--step-ms N] \
                     [--keep-state]";

/// `readiness`'s arguments; `Err` = usage.
fn readiness_request(args: &[String]) -> Result<(ProbeRequest, bool), String> {
    let mut config = None;
    let mut packages = Vec::new();
    let mut members = Vec::new();
    let mut at = None;
    let mut state = None;
    let mut market = None;
    let mut lead_s: i64 = 600;
    let mut step_ms: i64 = 1_000;
    let mut keep = false;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        if flag == "--keep-state" {
            keep = true;
            continue;
        }
        let value = rest.next().ok_or_else(|| format!("{flag} takes a value"))?;
        match flag.as_str() {
            "--config" => config = Some(PathBuf::from(value)),
            "--package" => packages.push(PathBuf::from(value)),
            "--member" => members.push(value.clone()),
            "--at" => at = Some(value.clone()),
            "--state" => state = Some(PathBuf::from(value)),
            "--market" => {
                market = Some(MarketId::from_code(value).map_err(|error| error.to_string())?);
            }
            "--lead-seconds" => lead_s = value.parse().map_err(|_| "--lead-seconds N")?,
            "--step-ms" => step_ms = value.parse().map_err(|_| "--step-ms N")?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let at = at.ok_or("--at is required")?;
    let at_ns = chrono::DateTime::parse_from_rfc3339(&at)
        .map_err(|error| format!("--at {at}: {error}"))?
        .timestamp_nanos_opt()
        .ok_or("--at out of range")?;
    let wall_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_nanos()).ok())
        .ok_or("the wall clock is unreadable")?;
    let request = ProbeRequest {
        shadow_config: config.ok_or("--config is required")?,
        packages,
        members,
        market,
        at_ns,
        lead_ns: lead_s.saturating_mul(1_000_000_000),
        step_ns: step_ms.saturating_mul(1_000_000),
        state: state.ok_or("--state is required")?,
        wall_ns,
    };
    Ok((request, keep))
}

fn readiness(args: &[String]) -> ExitCode {
    let (request, keep) = match readiness_request(args) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let outcome = readiness_probe::probe(&request);
    if !keep && let Err(error) = readiness_probe::remove_state(&request.state) {
        eprintln!("{}: not removed: {error}", request.state.display());
    }
    match outcome {
        Ok(report) => match serde_json::to_string(&report) {
            Ok(text) => {
                println!("{text}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("the report does not serialize: {error}");
                ExitCode::from(4)
            }
        },
        Err(error) => failed(&error),
    }
}

fn failed(error: &ResearchRunError) -> ExitCode {
    eprintln!("{error}");
    ExitCode::from(match error {
        ResearchRunError::InputsMoved(_) => 5,
        ResearchRunError::NotReproduced(_) => 6,
        _ => 4,
    })
}

fn print(value: &impl serde::Serialize) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(error) => eprintln!("the report does not serialize: {error}"),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command, request, out] if command == "run" => {
            match research_run::run(Path::new(request), Path::new(out)) {
                Ok(manifest) => {
                    print(&manifest);
                    if manifest
                        .trials
                        .iter()
                        .all(|trial| trial.status == "SUCCEEDED")
                    {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(3)
                    }
                }
                Err(error) => failed(&error),
            }
        }
        [command, rest @ ..] if command == "readiness" => readiness(rest),
        [command, out, fresh] if command == "restore" => {
            match research_run::restore(Path::new(out), Path::new(fresh)) {
                Ok(report) => {
                    print(&report);
                    ExitCode::SUCCESS
                }
                Err(error) => failed(&error),
            }
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
