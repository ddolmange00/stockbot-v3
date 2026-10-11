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
//!
//! ```text
//! stock-research l2-daily --market KR|US --lake <canonical> --candidates <l2_candidates.parquet>
//!     --package <strategy.toml> --out <fresh-dir> [--months N] [--known-at <RFC 3339>]
//!     [--cap-pct P | --no-cap] [--no-fallback-breakeven] [--adds on|off]
//!     [--no-x-exit] [--cushion-atr A] [--slip-policy v1|v2] [--t4-touch]
//!     [--control-x-fallback N] [--exclude-lanes <file>] [--threads N]
//! ```
//!
//! `l2-daily` (`stock_host::research_l2`): the daily `BAR_ONLY` L2 harness —
//! the candidate file through its triggers and the package's `SWING_PM_V4`
//! lattice on the adjusted `D1` view; `trades.parquet` and `manifest.json`
//! under `--out`, the manifest printed. Exits 0, 2 on usage, 4 when refused.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use stock_domain::market::MarketId;
use stock_host::readiness_probe::{self, ProbeRequest};
use stock_host::research_l2::{self, L2Request};
use stock_host::research_run::{self, ResearchRunError};

const USAGE: &str = "usage: stock-research run <request.json> <out-dir>\n       \
                     stock-research restore <out-dir> <fresh-dir>\n       \
                     stock-research readiness --config <shadow_config.json> \
                     --package <strategy.toml>... --member <id@version>... --at <RFC 3339> \
                     --state <fresh-dir> [--market KR|US] [--lead-seconds N] [--step-ms N] \
                     [--keep-state]\n       \
                     stock-research l2-daily --market KR|US --lake <canonical> \
                     --candidates <file.parquet> --package <strategy.toml> --out <fresh-dir> \
                     [--months N] [--known-at <RFC 3339>] [--cap-pct P | --no-cap] \
                     [--no-fallback-breakeven] [--adds on|off] [--no-x-exit] \
                     [--cushion-atr A] [--slip-policy v1|v2] [--t4-touch] \
                     [--control-x-fallback N] [--exclude-lanes <file>] [--threads N]";

/// `l2-daily`'s arguments; `Err` = usage.
fn l2_request(args: &[String]) -> Result<L2Request, String> {
    let mut market = None;
    let mut lake = None;
    let mut candidates = None;
    let mut package = None;
    let mut out = None;
    let mut months: usize = 240;
    let mut known_at: Option<String> = None;
    let mut cap_pct: Option<String> = None;
    let mut no_cap = false;
    let mut fallback_breakeven = true;
    let mut adds = None;
    let mut no_x_exit = false;
    let mut cushion_atr: Option<String> = None;
    let mut slip_policy = research_l2::SlipPolicy::V2;
    let mut t4_touch = false;
    let mut control_x_fallback = None;
    let mut exclude_lanes = None;
    let mut threads: usize = 4;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--no-cap" => {
                no_cap = true;
                continue;
            }
            "--no-fallback-breakeven" => {
                fallback_breakeven = false;
                continue;
            }
            "--no-x-exit" => {
                no_x_exit = true;
                continue;
            }
            "--t4-touch" => {
                t4_touch = true;
                continue;
            }
            _ => {}
        }
        let value = rest.next().ok_or_else(|| format!("{flag} takes a value"))?;
        match flag.as_str() {
            "--market" => market = Some(value.clone()),
            "--lake" => lake = Some(PathBuf::from(value)),
            "--candidates" => candidates = Some(PathBuf::from(value)),
            "--package" => package = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--months" => months = value.parse().map_err(|_| "--months N")?,
            "--known-at" => known_at = Some(value.clone()),
            "--cap-pct" => cap_pct = Some(value.clone()),
            "--cushion-atr" => cushion_atr = Some(value.clone()),
            "--slip-policy" => {
                slip_policy = match value.as_str() {
                    "v1" => research_l2::SlipPolicy::V1,
                    "v2" => research_l2::SlipPolicy::V2,
                    _ => return Err("--slip-policy v1|v2".to_owned()),
                };
            }
            "--control-x-fallback" => {
                control_x_fallback = Some(value.parse().map_err(|_| "--control-x-fallback N")?);
            }
            "--adds" => {
                adds = Some(match value.as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err("--adds on|off".to_owned()),
                });
            }
            "--exclude-lanes" => exclude_lanes = Some(PathBuf::from(value)),
            "--threads" => threads = value.parse().map_err(|_| "--threads N")?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let market = market.ok_or("--market is required")?;
    MarketId::from_code(&market).map_err(|error| error.to_string())?;
    let known_at_ns = match known_at {
        Some(text) => chrono::DateTime::parse_from_rfc3339(&text)
            .map_err(|error| format!("--known-at {text}: {error}"))?
            .timestamp_nanos_opt()
            .ok_or("--known-at out of range")?,
        None => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_nanos()).ok())
            .ok_or("the wall clock is unreadable")?,
    };
    // `--cap-pct 8` = 80 000 ppm of the anchor; exact to the ppm.
    let stop_width_cap_ppm = match cap_pct {
        Some(text) => {
            let pct: f64 = text.parse().map_err(|_| "--cap-pct P")?;
            if !(pct > 0.0 && pct <= 100.0) {
                return Err("--cap-pct is in (0, 100]".to_owned());
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let ppm = (pct * 10_000.0).round() as u32;
            Some(ppm)
        }
        None => None,
    };
    // `--cushion-atr 1.0` = 1 000 000 ppm of ATR (E2 §3 (e)).
    let cushion_ppm = match cushion_atr {
        Some(text) => {
            let atr: f64 = text.parse().map_err(|_| "--cushion-atr A")?;
            if !(atr > 0.0 && atr <= 10.0) {
                return Err("--cushion-atr is in (0, 10]".to_owned());
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let ppm = (atr * 1_000_000.0).round() as u32;
            Some(ppm)
        }
        None => None,
    };
    Ok(L2Request {
        market,
        lake_root: lake.ok_or("--lake is required")?,
        candidates: candidates.ok_or("--candidates is required")?,
        package: package.ok_or("--package is required")?,
        out: out.ok_or("--out is required")?,
        known_at_ns,
        months,
        stop_width_cap_ppm,
        no_cap,
        fallback_breakeven,
        adds,
        no_x_exit,
        cushion_ppm,
        slip_policy,
        t4_touch,
        control_x_fallback,
        exclude_lanes,
        threads: threads.max(1),
    })
}

fn l2_daily(args: &[String]) -> ExitCode {
    let request = match l2_request(args) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match research_l2::run(&request) {
        Ok(manifest) => {
            print(&manifest);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(4)
        }
    }
}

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
        [command, rest @ ..] if command == "l2-daily" => l2_daily(rest),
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
