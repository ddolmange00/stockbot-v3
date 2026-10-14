//! `stock-standalone`: one non-core child of `stockctl.toml` kept up without the stack — the
//! collector or the Toss account reader while the runner is down
//! ([`stock_host::supervisor::standalone`], which replaced the resident Python supervisor
//! `scripts/ops/collector_standalone.py`, lead 6e 2026-10-14).
//!
//! ```text
//! stock-standalone <state-dir> --config <stockctl.toml> --child collector|broker_view
//!     --log-dir <dir>
//! ```
//!
//! Its own image name, not a `stockctl` verb: the watchdog, the ops buttons and the staging
//! scripts read a running `stockctl.exe` as "the stack is up", which a resident supervisor of one
//! child is not.
//!
//! Exit: 0 = stopped by its stop file · 1 = an argument, `stockctl.toml` or the log refused.

use std::path::PathBuf;
use std::process::ExitCode;

use stock_host::supervisor::config::Config;
use stock_host::supervisor::standalone::{self, StandaloneChild};

const USAGE: &str = "usage: stock-standalone <state-dir> --config <stockctl.toml> \
                     --child collector|broker_view --log-dir <dir>";

/// The parsed arguments: state directory, config path, child, log directory.
fn parse(
    mut input: impl Iterator<Item = String>,
) -> Result<(PathBuf, PathBuf, StandaloneChild, PathBuf), String> {
    let state_dir = input
        .next()
        .filter(|first| !first.starts_with("--"))
        .ok_or_else(|| USAGE.to_owned())?;
    let (mut config, mut child, mut log_dir) = (None, None, None);
    while let Some(flag) = input.next() {
        let value = input
            .next()
            .ok_or_else(|| format!("`{flag}` requires a value\n{USAGE}"))?;
        let slot = match flag.as_str() {
            "--config" => &mut config,
            "--child" => &mut child,
            "--log-dir" => &mut log_dir,
            other => return Err(format!("unknown option `{other}`\n{USAGE}")),
        };
        if slot.replace(value).is_some() {
            return Err(format!("`{flag}` was given twice\n{USAGE}"));
        }
    }
    let required = |value: Option<String>, name: &str| {
        value.ok_or_else(|| format!("`{name}` is required\n{USAGE}"))
    };
    let named = required(child, "--child")?;
    let child = StandaloneChild::parse(&named)
        .ok_or_else(|| format!("`--child {named}`: collector or broker_view\n{USAGE}"))?;
    Ok((
        PathBuf::from(state_dir),
        PathBuf::from(required(config, "--config")?),
        child,
        PathBuf::from(required(log_dir, "--log-dir")?),
    ))
}

fn main() -> ExitCode {
    let (state_dir, config_path, child, log_dir) = match parse(std::env::args().skip(1)) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    let config = match std::fs::read_to_string(&config_path)
        .map_err(|error| error.to_string())
        .and_then(|text| Config::parse(&text))
    {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{}: {error}", config_path.display());
            return ExitCode::FAILURE;
        }
    };
    match standalone::run(&state_dir, &config, child, &log_dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
