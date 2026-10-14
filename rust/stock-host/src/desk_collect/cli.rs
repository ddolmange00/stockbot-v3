//! `stock-surface desk-collect` (module doc of [`super`]):
//!
//! ```text
//! stock-surface desk-collect --observe-dir <data/observe> --state-dir <data/state>
//!     --config-dir <repo config> [--producer-env-file <producer env file>]
//!     [--env-file <quote env file> --token-cache-dir <the running collector's cache dir>]
//!     [--rest-rate 8] [--runtime-state <runner state dir> --shadow-config <file> ...]
//! ```
//!
//! `--runtime-state` / `--shadow-config` are given in pairs, in order (the Python desk job's
//! flags): each Rust runner deployment whose held KR symbols (`runtime.sqlite`, read-only) head
//! the `kr_earnings` symbols ([`super::kr_earnings`]); a count mismatch is a usage error.
//!
//! One run: the due network axes fetched and published to `<observe-dir>/desk_sections.sqlite`,
//! then the due market-data axes ([`super::market_data`]) written below `<state-dir>`; one JSON
//! line on stdout (`revision`, `changed`, `fetched`, `market_data`, `elapsed_ms`). The producer
//! env file is read for its five producer keys only ([`super::producer`]); without it the keyed
//! market-data axes say so. Without `--env-file` the KIS
//! axes say there is no quote client, as the Python ones did without quote credentials; with it,
//! `--token-cache-dir` is required (the app key's one token is shared through that cache —
//! `stock_stream::rest`). The env file is read by the quote-only loader
//! (`StreamCredentials::from_env_file`: no account field, a trading flag refuses); no value of it
//! is ever printed.
//!
//! Exit: 0 = published · 2 = the store could not be read or written · 64 = a usage error.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use stock_stream::config::{EnvFile, StreamCredentials};
use stock_stream::public_http::PublicHttp;
use stock_stream::rest::{KisRest, RestConfig};

use super::store::DeskStore;
use super::{DeskContext, DeskError, yahoo};

/// The arguments of one run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeskCollectArgs {
    /// `--observe-dir`: where `desk_sections.sqlite` is.
    pub observe_dir: PathBuf,
    /// `--state-dir`: the Python job's state directory (files some axes read).
    pub state_dir: PathBuf,
    /// `--env-file`: the quote credentials; `None` = no KIS axes.
    pub env_file: Option<PathBuf>,
    /// `--token-cache-dir`: the shared token cache (required with `--env-file`).
    pub token_cache_dir: Option<PathBuf>,
    /// `--rest-rate`: this process's calls per second of the app key's budget.
    pub rest_rate: Option<u32>,
    /// `--config-dir`: the repository's `config` directory (the market-data registries).
    pub config_dir: PathBuf,
    /// `--producer-env-file`: the producer keys of the market-data axes; `None` = none.
    pub producer_env_file: Option<PathBuf>,
    /// `--runtime-state` (repeatable): the Rust runner's state directories (`runtime.sqlite`,
    /// read-only) whose held KR symbols head `kr_earnings`, paired in order with
    /// [`DeskCollectArgs::shadow_config`].
    pub runtime_state: Vec<PathBuf>,
    /// `--shadow-config` (repeatable): that deployment's `shadow_config.v1` (instrument → code).
    pub shadow_config: Vec<PathBuf>,
}

impl DeskCollectArgs {
    /// Parses the arguments after `desk-collect`.
    ///
    /// # Errors
    ///
    /// An unknown flag, a missing value, a missing required flag.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<DeskCollectArgs, DeskError> {
        let usage = |reason: String| DeskError::Config(reason);
        let mut parsed = DeskCollectArgs::default();
        let (mut observe, mut state, mut config) = (None, None, None);
        let mut iter = args.into_iter();
        while let Some(flag) = iter.next() {
            let mut value = |name: &str| {
                iter.next()
                    .ok_or_else(|| usage(format!("{name} expects a value")))
            };
            match flag.as_str() {
                "--observe-dir" => observe = Some(PathBuf::from(value("--observe-dir")?)),
                "--state-dir" => state = Some(PathBuf::from(value("--state-dir")?)),
                "--config-dir" => config = Some(PathBuf::from(value("--config-dir")?)),
                "--producer-env-file" => {
                    parsed.producer_env_file = Some(PathBuf::from(value("--producer-env-file")?));
                }
                "--runtime-state" => {
                    parsed
                        .runtime_state
                        .push(PathBuf::from(value("--runtime-state")?));
                }
                "--shadow-config" => {
                    parsed
                        .shadow_config
                        .push(PathBuf::from(value("--shadow-config")?));
                }
                "--env-file" => parsed.env_file = Some(PathBuf::from(value("--env-file")?)),
                "--token-cache-dir" => {
                    parsed.token_cache_dir = Some(PathBuf::from(value("--token-cache-dir")?));
                }
                "--rest-rate" => {
                    let raw = value("--rest-rate")?;
                    let rate = raw
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|rate| (1..=20).contains(rate))
                        .ok_or_else(|| {
                            usage(format!("--rest-rate {raw:?} is not a rate in 1..=20"))
                        })?;
                    parsed.rest_rate = Some(rate);
                }
                other => return Err(usage(format!("unknown flag {other:?}"))),
            }
        }
        parsed.observe_dir = observe.ok_or_else(|| usage("--observe-dir is required".into()))?;
        parsed.state_dir = state.ok_or_else(|| usage("--state-dir is required".into()))?;
        parsed.config_dir = config.ok_or_else(|| usage("--config-dir is required".into()))?;
        if parsed.runtime_state.len() != parsed.shadow_config.len() {
            return Err(usage(
                "--runtime-state and --shadow-config must be given in pairs".into(),
            ));
        }
        if parsed.env_file.is_some() && parsed.token_cache_dir.is_none() {
            return Err(usage(
                "--token-cache-dir is required with --env-file: the app key's token is shared \
                 through the collector's cache"
                    .into(),
            ));
        }
        Ok(parsed)
    }
}

/// The quote client of `args`, or why there is none (the Python blank reasons name the same).
fn quote_client(args: &DeskCollectArgs) -> Result<KisRest, String> {
    let Some(path) = &args.env_file else {
        return Err("quote credentials not configured (--env-file not given)".to_owned());
    };
    let env = EnvFile::read(path).map_err(|error| error.code().to_owned())?;
    let credentials =
        StreamCredentials::from_env_file(&env).map_err(|error| error.code().to_owned())?;
    let mut rest = RestConfig {
        token_cache_dir: args.token_cache_dir.clone(),
        ..RestConfig::default()
    };
    if let Some(rate) = args.rest_rate {
        rest.rate_per_sec = rate;
    }
    KisRest::new(&credentials, &rest).map_err(|error| error.code().to_owned())
}

/// Entry point of `stock-surface desk-collect <args…>` (the arguments after `desk-collect`).
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let args = match DeskCollectArgs::parse(args) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("stock-surface desk-collect refused: {error}");
            return ExitCode::from(64);
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("stock-surface desk-collect: no runtime: {error}");
            return ExitCode::from(2);
        }
    };
    let result = runtime.block_on(async move {
        let started = std::time::Instant::now();
        let http = PublicHttp::new(yahoo::YAHOO_USER_AGENT)
            .map_err(|error| DeskError::Config(error.to_string()))?;
        let calendar = stock_data::calendar::UsRuleCalendar::nyse("desk-collect").ok();
        let mut ctx = DeskContext::new(
            http,
            quote_client(&args),
            (args.state_dir.clone(), args.observe_dir.clone()),
            calendar,
            Arc::new(chrono::Utc::now),
        );
        ctx.config_dir = args.config_dir.clone();
        if let Some(path) = &args.producer_env_file {
            ctx.producer = super::producer::ProducerKeys::read(path);
        }
        ctx.runtime_deployments = args
            .runtime_state
            .iter()
            .zip(&args.shadow_config)
            .map(|(state, config)| (state.clone(), vec![config.clone()]))
            .collect();
        let store = DeskStore::in_observe_dir(&args.observe_dir);
        let (receipt, fetched) = super::run_desk_collect(&mut ctx, &store).await?;
        let market_data = super::market_data::run_market_data(&mut ctx).await?;
        Ok::<_, DeskError>(serde_json::json!({
            "service": "stock-surface",
            "mode": "desk-collect",
            "store": store.path(),
            "revision": receipt.revision,
            "changed": receipt.changed,
            "fetched": fetched,
            "kis": ctx.kis_missing.as_deref().map_or("ready", |_| "absent"),
            "market_data": market_data,
            "producer_keys": ctx.producer.missing.as_deref().map_or("read", |_| "absent"),
            "elapsed_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }))
    });
    match result {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("stock-surface desk-collect failed: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<DeskCollectArgs, DeskError> {
        DeskCollectArgs::parse(list.iter().map(|arg| (*arg).to_owned()))
    }

    /// The directories are required; an env file needs the shared token cache; the producer env
    /// file is optional.
    #[test]
    fn the_arguments_of_a_run() {
        let base = [
            "--observe-dir",
            "o",
            "--state-dir",
            "s",
            "--config-dir",
            "c",
        ];
        let with = |extra: &[&str]| args(&[&base[..], extra].concat());
        let ok = with(&[]).expect("parsed");
        assert_eq!(
            (
                ok.observe_dir,
                ok.config_dir,
                ok.env_file,
                ok.producer_env_file
            ),
            (PathBuf::from("o"), PathBuf::from("c"), None, None)
        );
        assert!(args(&["--state-dir", "s", "--config-dir", "c"]).is_err());
        assert!(
            args(&["--observe-dir", "o", "--state-dir", "s"]).is_err(),
            "--config-dir"
        );
        assert!(with(&["--env-file", "q"]).is_err());
        let keyed = with(&[
            "--env-file",
            "q",
            "--token-cache-dir",
            "t",
            "--rest-rate",
            "6",
        ])
        .expect("parsed");
        assert_eq!(keyed.rest_rate, Some(6));
        let producer = with(&["--producer-env-file", "p"]).expect("parsed");
        assert_eq!(producer.producer_env_file, Some(PathBuf::from("p")));
        assert!(with(&["--rest-rate", "40"]).is_err());
        let runner = with(&[
            "--runtime-state",
            "s1",
            "--shadow-config",
            "c1",
            "--runtime-state",
            "s2",
            "--shadow-config",
            "c2",
        ])
        .expect("parsed");
        assert_eq!(
            (runner.runtime_state, runner.shadow_config),
            (
                vec![PathBuf::from("s1"), PathBuf::from("s2")],
                vec![PathBuf::from("c1"), PathBuf::from("c2")]
            )
        );
        assert!(
            with(&["--runtime-state", "s1"]).is_err(),
            "pairs must match in count"
        );
    }
}
