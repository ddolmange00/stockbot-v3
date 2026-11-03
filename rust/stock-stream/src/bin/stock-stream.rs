//! `stock-stream` — HOT websocket collector.
//!
//! Reads credentials from an explicit env file, opens the KIS realtime socket
//! for the HOT symbols it is given, aggregates 1-second bars and commits them to
//! the canonical lake. With `--quotes` it also holds the book (KRX, or US level 1) and commits
//! each instrument's end-of-second book to the `quotes` dataset, on the bars'
//! commit cadence.
//!
//! ```text
//! stock-stream --env-file env/trade.env --market KR \
//!              --symbols 005930,000660 --lake-root data/lake/canonical [--quotes] [--dry-run]
//! ```
//!
//! The process is **order-incapable by construction**: the credential type has
//! no account field, `KIS_QUOTE_*` (the account-less quote-split namespace) is
//! preferred, and a main-namespace env file carrying an account variable or a
//! truthy trading flag refuses the boot.
//!
//! `Ctrl-C` stops the run cleanly: the socket closes, the open second is closed
//! and the pending bars (and books) are committed before the process exits.
//!
//! `--dry-run` connects, subscribes, parses and aggregates, and commits nothing.
//!
//! # Supervised mode
//!
//! ```text
//! stock-stream <state-dir> --env-file env/trade.env --market KR,US \
//!              --lake-root <lake> --calendar <boot.json> [--quotes] \
//!              [--symbols KRX:005930,NAS:AAPL] [--us-venues <file>] [--dry-run]
//! ```
//!
//! A state directory as the first argument is how `stockctl` starts every
//! child. The process then runs for as long as it is supervised: it serves
//! each market's session windows in turn from the runtime's own calendar,
//! follows the HOT demand the runtime publishes in that directory, and speaks
//! the platform's stdin/stdout control contract (`stock_stream::collector`).
//! `--rest-tape` adds the REST minute tape and book of every demanded
//! instrument (`stock_stream::tape`); with it, `--ranks VOLUME,FLUCT,US_UP,US_AMOUNT` polls
//! those ranking lists, each in its market's window (`stock_stream::ranks`, off by default).
//!
//! # REST probe
//!
//! ```text
//! stock-stream --rest-probe --env-file env/trade.env --market KR \
//!              --symbols 005930,000660 [--ws 005930] [--cycles 2] \
//!              [--token-cache-dir data/state] [--lake-root <isolated lake>]
//! ```
//!
//! The tape alone — no websocket, so a supervised collector's socket is never
//! doubled — for `--cycles` minute cycles (the first at once), printing each
//! cycle's health as one JSON line on stdout. `--ws` names symbols to treat
//! as socket-held (no REST book). Without `--lake-root` nothing is written;
//! with one, only below it.
//!
//! # Live probe
//!
//! ```text
//! stock-stream --live-probe --env-file env/trade.env --state-dir <isolated dir> \
//!              --watch KR:005930,US:AAPL [--days 2] [--seconds 60] [--live-rate 3] \
//!              [--token-cache-dir data/state] [--us-venues <file>] [--calendar <boot.json>]
//! ```
//!
//! The desk's live view alone (`stock_stream::live`) — no websocket, no lake:
//! it writes a `ui_demand.v1` naming `--watch` into `--state-dir` (which must
//! not be a running collector's), runs the watch for `--seconds`, and prints
//! one JSON line a second: calls so far, and per instrument its state, the
//! milliseconds from the demand to its first price, and the cached minutes by
//! session. The cache it fills is `<state-dir>/live_view.v2.sqlite`.
//!
//! # Daily credit balances
//!
//! ```text
//! stock-stream --credit-daily --env-file <quote env file> --shadow-config <shadow_config.json> \
//!              --lake-root <lake> --token-cache-dir <the running collector's cache dir> \
//!              [--request-date YYYY-MM-DD] [--symbols 005930,000660] [--rest-rate 8] [--dry-run]
//! ```
//!
//! SB-64 (`stock_stream::credit_balance`): once a day after the KR close, KIS
//! `FHPST04760000` for every KR instrument of the deployed shadow config (or
//! `--symbols`), asked at `--request-date` (default: today in Seoul), into
//! `credit_balance.v1` — rows equal to their latest revision write nothing. One
//! call per name at the client's pace (`--rest-rate`, the app key's budget); a
//! failed call is counted and the sweep goes on. Prints one JSON line: the
//! sweep, the partitions committed, the client's counters and the elapsed time.
//! `--dry-run` calls and parses, and commits nothing. `--token-cache-dir` is required: the app
//! key's one token is shared through that cache (`stock_stream::rest`), and a process holding its
//! own would issue another (`EGW00133`) or supersede the collector's. The rate is this process's
//! share of the key's 20/s — run it clear of the Python data jobs (≈ 14/s each) or lower it.
//!
//! # Lake gc sweep
//!
//! ```text
//! stock-stream --lake-gc --lake-root <lake> [--dataset <name|all>] [--older-than-days <n>]
//!              [--runtime-db <runtime.sqlite>] [--dry-run | --apply]
//! ```
//!
//! The superseded generations of the collector's own partitions
//! (`stock_stream::lake_gc`) — what a serving collector collects for its
//! session, for every session in the lake: the history from before the
//! collector collected anything, and sessions whose collector stopped before
//! its last pass. No KIS credential is read. **A dry run is the default**: it
//! takes no lock and opens `runtime.sqlite` read only, and prints, per dataset,
//! market and date and then per dataset and market, the partitions, the
//! generations and bytes that would go, what is kept and why, what an
//! absent pin entry holds back, and the tombstones (data already deleted, a
//! day old) that would be purged. `--apply` deletes exactly that selection
//! (re-made under the locks at the time of the apply).
//!
//! ```text
//! stock-stream --lake-gc --tombstones-only --lake-root <lake> [--dataset <name|all>]
//!              [--older-than-days <n>] [--tombstone-age-hours <h>] [--dry-run | --apply]
//! ```
//!
//! The tombstones only (`stock_stream::lake_gc::tombstone_pass`): those whose
//! generation's data is gone and that are at least `<h>` hours old (default
//! 24, the passes' own rule; `0` = every one whose data is gone). No manifest
//! is read and no generation collected; a dry run lists two directories per
//! partition and opens no file — what a one-time cleanup of the tombstones
//! written before 2026-10-30 would remove.
//!
//! ```text
//! stock-stream --lake-gc --retired --lake-root <lake> --dataset <name>
//!              --runtime-db <runtime.sqlite> [--dry-run | --apply]
//! ```
//!
//! The retired partitions of one dataset (`stock_stream::retired_gc`): every
//! generation of a partition carrying a `RETIRED` marker, `CURRENT` included,
//! an hour after the retirement, minus what the runtime's authority pins; a
//! partition the authority has no entry for counts as unpinned here and only
//! here. One JSON line per partition and a total; refuses — collecting nothing,
//! exit 1 — when any marker's generation is no longer its partition's
//! `CURRENT`, and collects nothing without `--runtime-db`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use stock_data::calendar::session::{local_datetime, market_tz};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, KIS_WS_SUBSCRIPTION_CAP_DEFAULT};
use stock_stream::collector::{
    self, APPROVAL_TIMEOUT, CollectorOptions, EVENT_CHANNEL_CAPACITY, HOT_COOLDOWN_NS,
    REFUSAL_HOLD_NS, SweepOptions, commit_bars as commit, commit_flow, commit_quotes,
};
use stock_stream::config::{EnvFile, SessionSpec, StreamCredentials};
use stock_stream::error::StreamError;
use stock_stream::hot::{BookFeed, HotConfig, HotSet, UsVenue};
use stock_stream::lake_gc;
use stock_stream::live::sweep::{DEFAULT_QUIET, DEFAULT_SWEEP_RATE_PER_SEC, parse_quiet};
use stock_stream::live::watch::{DEFAULT_LIVE_RATE_PER_SEC, LiveCalendars, LiveConfig, LiveWatch};
use stock_stream::live::{LiveReader, UiDemandDocument, UiDemandEntry};
use stock_stream::pipeline::{LakeWriter, Pipeline, PipelineConfig};
use stock_stream::quotes::QuoteWriter;
use stock_stream::ranks::RankList;
use stock_stream::rest::{KisRest, RestConfig};
use stock_stream::retired_gc;
use stock_stream::session::{
    ApprovalSource, KisApproval, KisWsSession, SessionConfig, SessionEvent, SubscribeAction,
    Subscription,
};
use stock_stream::tape::{Tape, TapeTarget};
use stock_stream::wall_clock_ns;
use tokio::sync::{mpsc, watch};

/// How often the run reports its counters.
const REPORT_INTERVAL: Duration = Duration::from_secs(10);

const USAGE: &str = "\
stock-stream — KIS HOT websocket collector (S8 E-4a)

one session, started by hand:
  --env-file <path>      env file; KIS_QUOTE_* is preferred, KIS_* is the fallback (required)
  --market <KR|US>       market of the HOT symbols (required)
  --symbols <a,b,c>      initial HOT symbols; US entries are <VENUE>:<TICKER>, e.g. NAS:AAPL
  --lake-root <path>     canonical lake root, e.g. data/lake/canonical (required unless --dry-run)
  --session-date <date>  YYYY-MM-DD; defaults to today in the venue's zone
  --quotes               also hold the book (KRX H0STASP0 / US HDFSASP0 level 1; one wire slot per instrument)
                         and commit each instrument's end-of-second book to the quotes dataset
  --dry-run              connect, subscribe and aggregate; commit nothing
  --help                 this text

supervised (stockctl), every session of every market until stopped:
  stock-stream <state-dir> --env-file <path> --market KR[,US] --calendar <boot.json>
               --lake-root <path> [--quotes] [--symbols KRX:005930,NAS:AAPL]
               [--us-venues <ticker-to-venue.json>] [--dry-run]
  <state-dir>            the directory stockctl starts every child in; the runtime's
                         hot_demand.v1.json is read from it
  --calendar <path>      the runtime's boot document; its `calendar` section decides the sessions
  --us-venues <path>     JSON {\"AAPL\": \"NAS\"} for US demands named by bare ticker
  --rest-tape            also run the REST tape: every demanded instrument's M1 bars
                         (bars_rest dataset) and, at each M15 boundary, the REST book of the
                         ones the socket does not carry (with --quotes)
  --rest-rate <n>        REST calls per second at most (default 8; the app key allows 20 in all)
  --tape-keys <1|2>      the app keys the REST tape runs on (default 1; 2 = one tape per key,
                         the targets split by a stable hash, each key's head its own; needs
                         --rest-tape and two keys in the env file, else 1)
  --token-cache-dir <p>  directory of the shared KIS token cache (the Python quote client's)
  --live-rate <n>        the desk live view's REST calls per second at most (default 3)
  --no-live              no desk live view (ui_demand.v1 is not read, no live_view.v2 cache)
  --sweep-rate <n>       the desk map sweep's REST calls per second at most (default 3)
  --sweep-quiet <list>   KST windows HH:MM-HH:MM[,...] where the sweep's stock tier thins out
                         (default: the data jobs' windows, live::sweep::DEFAULT_QUIET)
  --no-sweep             no desk map sweep (sweep_demand.v1 is not read, no live_sweep.v1)
  --runtime-db <path>    the runtime's runtime.sqlite, the lake pin authority: lake gc of the
                         session's bars (S1) and bars_rest partitions; without it only quotes,
                         bars_rest_ext and vi_state are collected

REST probe (no websocket):
  stock-stream --rest-probe --env-file <path> --market <KR|US> --symbols <a,b,c>
               [--ws <a,b>] [--cycles <n>] [--rest-rate <n>] [--token-cache-dir <p>]
               [--lake-root <isolated lake>] [--session-date <date>]

lake gc sweep (no KIS; dry run unless --apply):
  stock-stream --lake-gc --lake-root <lake> [--dataset <quotes|bars|bars_rest|bars_rest_ext|bars_nxt|bars_rest_coverage|vi_state|stream_coverage|all>]
               [--older-than-days <n>] [--runtime-db <runtime.sqlite>] [--dry-run | --apply]
               [--tombstones-only [--tombstone-age-hours <h>]]
  --older-than-days <n>  only sessions dated n or more days before today (market-local; default 0)
  --runtime-db <path>    the runtime's runtime.sqlite: trial pins of bars (S1) and bars_rest;
                         without it those two datasets are skipped
  --tombstones-only      only the tombstones whose data is gone (no manifest read, nothing
                         collected; the dry run opens no file)
  --tombstone-age-hours <h>  with --tombstones-only: at least this old (default 24; 0 = any age)
  stock-stream --lake-gc --retired --lake-root <lake> --dataset <name> --runtime-db <runtime.sqlite>
               [--dry-run | --apply]
  --retired              the dataset's RETIRED partitions only (CURRENT included, an hour after
                         the retirement); an unknown pin entry is no pin here and only here

live probe (no websocket, no lake; the desk live view alone):
  stock-stream --live-probe --env-file <path> --state-dir <isolated dir>
               --watch <KR:005930,US:AAPL> [--days <1..5>] [--seconds <n>] [--live-rate <n>]
               [--token-cache-dir <p>] [--us-venues <file>] [--calendar <boot.json>]
";

#[derive(Debug)]
struct Args {
    env_file: PathBuf,
    market: MarketId,
    symbols: Vec<String>,
    lake_root: Option<PathBuf>,
    session_date: Option<String>,
    quotes: bool,
    dry_run: bool,
}

impl Args {
    fn parse(argv: Vec<String>) -> Result<Option<Args>, StreamError> {
        let mut env_file: Option<PathBuf> = None;
        let mut market: Option<MarketId> = None;
        let mut symbols: Vec<String> = Vec::new();
        let mut lake_root: Option<PathBuf> = None;
        let mut session_date: Option<String> = None;
        let mut quotes = false;
        let mut dry_run = false;

        let mut iter = argv.into_iter().skip(1);
        while let Some(flag) = iter.next() {
            match flag.as_str() {
                "--help" | "-h" => return Ok(None),
                "--dry-run" => dry_run = true,
                "--quotes" => quotes = true,
                "--env-file" => env_file = Some(PathBuf::from(value(&mut iter, "--env-file")?)),
                "--lake-root" => lake_root = Some(PathBuf::from(value(&mut iter, "--lake-root")?)),
                "--session-date" => session_date = Some(value(&mut iter, "--session-date")?),
                "--market" => {
                    let raw = value(&mut iter, "--market")?;
                    market = Some(MarketId::from_code(&raw.to_ascii_uppercase())?);
                }
                "--symbols" => {
                    symbols = value(&mut iter, "--symbols")?
                        .split(',')
                        .map(str::trim)
                        .filter(|part| !part.is_empty())
                        .map(str::to_string)
                        .collect();
                }
                other => {
                    return Err(StreamError::Config {
                        field: "argument",
                        reason: format!("unknown flag {other:?}"),
                    });
                }
            }
        }

        let env_file = env_file.ok_or(StreamError::Config {
            field: "--env-file",
            reason: "is required".to_string(),
        })?;
        let market = market.ok_or(StreamError::Config {
            field: "--market",
            reason: "is required".to_string(),
        })?;
        if lake_root.is_none() && !dry_run {
            return Err(StreamError::Config {
                field: "--lake-root",
                reason: "is required unless --dry-run is given".to_string(),
            });
        }
        Ok(Some(Args {
            env_file,
            market,
            symbols,
            lake_root,
            session_date,
            quotes,
            dry_run,
        }))
    }
}

fn value(
    iter: &mut impl Iterator<Item = String>,
    flag: &'static str,
) -> Result<String, StreamError> {
    iter.next().ok_or(StreamError::Config {
        field: flag,
        reason: "expects a value".to_string(),
    })
}

/// Splits `--symbols` into instrument ids and, for US, the venue of each.
///
/// A US ticker without a venue is refused rather than guessed: the venue letter
/// selects the listing, and the wrong one subscribes to another company.
fn resolve_symbols(
    market: MarketId,
    raw: &[String],
) -> Result<(Vec<String>, BTreeMap<String, UsVenue>), StreamError> {
    let mut ids = Vec::with_capacity(raw.len());
    let mut venues = BTreeMap::new();
    for entry in raw {
        match market {
            MarketId::Kr => ids.push(entry.to_ascii_uppercase()),
            MarketId::Us => {
                let Some((venue, ticker)) = entry.split_once(':') else {
                    return Err(StreamError::UnsupportedTarget {
                        reason: format!(
                            "US symbol {entry:?} must be <VENUE>:<TICKER>, e.g. NAS:AAPL"
                        ),
                    });
                };
                let ticker = ticker.trim().to_ascii_uppercase();
                venues.insert(ticker.clone(), UsVenue::parse(venue)?);
                ids.push(ticker);
            }
        }
    }
    Ok((ids, venues))
}

/// Parses `stock-stream <state-dir> …`.
fn supervised_options(argv: Vec<String>) -> Result<CollectorOptions, StreamError> {
    let mut iter = argv.into_iter().skip(1);
    let state_dir = PathBuf::from(iter.next().ok_or(StreamError::Config {
        field: "state directory",
        reason: "is required".to_string(),
    })?);
    let mut env_file: Option<PathBuf> = None;
    let mut markets: Vec<MarketId> = Vec::new();
    let mut lake_root: Option<PathBuf> = None;
    let mut calendar: Option<PathBuf> = None;
    let mut symbols: Vec<String> = Vec::new();
    let mut us_venues = BTreeMap::new();
    let mut quotes = false;
    let mut dry_run = false;
    let mut rest_tape = false;
    let mut rest = RestConfig::default();
    let mut live = Some(RestConfig {
        rate_per_sec: DEFAULT_LIVE_RATE_PER_SEC,
        token_cache_dir: None,
    });
    let mut live_rate = DEFAULT_LIVE_RATE_PER_SEC;
    let mut sweep = true;
    let mut sweep_rate = DEFAULT_SWEEP_RATE_PER_SEC;
    let mut sweep_quiet = DEFAULT_QUIET.to_vec();
    let mut runtime_db: Option<PathBuf> = None;
    let mut ranks: Vec<RankList> = Vec::new();
    let mut tape_keys = 1_usize;
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--dry-run" => dry_run = true,
            "--quotes" => quotes = true,
            "--rest-tape" => rest_tape = true,
            "--ranks" => {
                for raw in value(&mut iter, "--ranks")?.split(',') {
                    let list = RankList::from_code(&raw.trim().to_ascii_uppercase())?;
                    if ranks.contains(&list) {
                        return Err(StreamError::Config {
                            field: "--ranks",
                            reason: format!("{} is named twice", list.code()),
                        });
                    }
                    ranks.push(list);
                }
            }
            "--runtime-db" => runtime_db = Some(PathBuf::from(value(&mut iter, "--runtime-db")?)),
            "--no-live" => live = None,
            "--rest-rate" => rest.rate_per_sec = rest_rate(&value(&mut iter, "--rest-rate")?)?,
            "--tape-keys" => {
                let raw = value(&mut iter, "--tape-keys")?;
                tape_keys = match raw.as_str() {
                    "1" => 1,
                    "2" => 2,
                    _ => {
                        return Err(StreamError::Config {
                            field: "--tape-keys",
                            reason: format!("{raw:?} is not 1 or 2"),
                        });
                    }
                };
            }
            "--live-rate" => live_rate = rest_rate(&value(&mut iter, "--live-rate")?)?,
            "--no-sweep" => sweep = false,
            "--sweep-rate" => sweep_rate = rest_rate(&value(&mut iter, "--sweep-rate")?)?,
            "--sweep-quiet" => sweep_quiet = parse_quiet(&value(&mut iter, "--sweep-quiet")?)?,
            "--token-cache-dir" => {
                rest.token_cache_dir = Some(PathBuf::from(value(&mut iter, "--token-cache-dir")?));
            }
            "--env-file" => env_file = Some(PathBuf::from(value(&mut iter, "--env-file")?)),
            "--lake-root" => lake_root = Some(PathBuf::from(value(&mut iter, "--lake-root")?)),
            "--calendar" => calendar = Some(PathBuf::from(value(&mut iter, "--calendar")?)),
            "--us-venues" => {
                us_venues =
                    collector::load_us_venues(&PathBuf::from(value(&mut iter, "--us-venues")?))?;
            }
            "--market" => {
                for raw in value(&mut iter, "--market")?.split(',') {
                    let market = MarketId::from_code(&raw.trim().to_ascii_uppercase())?;
                    if markets.contains(&market) {
                        return Err(StreamError::Config {
                            field: "--market",
                            reason: format!("{} is named twice", market.code()),
                        });
                    }
                    markets.push(market);
                }
            }
            "--symbols" => {
                symbols = value(&mut iter, "--symbols")?
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            other => {
                return Err(StreamError::Config {
                    field: "argument",
                    reason: format!("unknown flag {other:?}"),
                });
            }
        }
    }
    let required = |field: &'static str| StreamError::Config {
        field,
        reason: "is required".to_string(),
    };
    if lake_root.is_none() && !dry_run {
        return Err(StreamError::Config {
            field: "--lake-root",
            reason: "is required unless --dry-run is given".to_string(),
        });
    }
    if tape_keys > 1 && !rest_tape {
        return Err(StreamError::Config {
            field: "--tape-keys",
            reason: "splits the REST tape: give --rest-tape".to_string(),
        });
    }
    if !ranks.is_empty() && !rest_tape {
        return Err(StreamError::Config {
            field: "--ranks",
            reason: "polls on the REST tape's client: give --rest-tape".to_string(),
        });
    }
    // The live view spends the same app key under its own pacer and shares
    // the token cache (one issued token per key).
    let live = live.map(|_| RestConfig {
        rate_per_sec: live_rate,
        token_cache_dir: rest.token_cache_dir.clone(),
    });
    // The map sweep likewise: its own pacer, the same token cache.
    let sweep = sweep.then(|| SweepOptions {
        rest: RestConfig {
            rate_per_sec: sweep_rate,
            token_cache_dir: rest.token_cache_dir.clone(),
        },
        quiet: sweep_quiet,
    });
    Ok(CollectorOptions {
        state_dir,
        env_file: env_file.ok_or_else(|| required("--env-file"))?,
        markets,
        lake_root,
        calendar: calendar.ok_or_else(|| required("--calendar"))?,
        quotes,
        symbols,
        us_venues,
        dry_run,
        rest_tape: rest_tape.then_some(rest),
        live,
        sweep,
        runtime_db,
        ranks,
        tape_keys,
    })
}

/// `stock-stream --lake-gc …` (module doc, "Lake gc sweep").
fn lake_gc_sweep(argv: Vec<String>) -> Result<(), StreamError> {
    let mut lake_root: Option<PathBuf> = None;
    let mut runtime_db: Option<PathBuf> = None;
    let mut dataset = "all".to_string();
    let mut older_than_days = 0_u32;
    let mut dry_run = false;
    let mut apply = false;
    let mut retired = false;
    let mut tombstones_only = false;
    let mut tombstone_age_hours: Option<u32> = None;
    let mut iter = argv.into_iter().skip(1);
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--lake-gc" => {}
            "--retired" => retired = true,
            "--tombstones-only" => tombstones_only = true,
            "--tombstone-age-hours" => {
                tombstone_age_hours = Some(
                    value(&mut iter, "--tombstone-age-hours")?
                        .trim()
                        .parse()
                        .map_err(|_| StreamError::Config {
                            field: "--tombstone-age-hours",
                            reason: "is not an hour count".to_string(),
                        })?,
                );
            }
            "--dry-run" => dry_run = true,
            "--apply" => apply = true,
            "--lake-root" => lake_root = Some(PathBuf::from(value(&mut iter, "--lake-root")?)),
            "--runtime-db" => runtime_db = Some(PathBuf::from(value(&mut iter, "--runtime-db")?)),
            "--dataset" => dataset = value(&mut iter, "--dataset")?,
            "--older-than-days" => {
                older_than_days = value(&mut iter, "--older-than-days")?
                    .trim()
                    .parse()
                    .map_err(|_| StreamError::Config {
                        field: "--older-than-days",
                        reason: "is not a day count".to_string(),
                    })?;
            }
            other => {
                return Err(StreamError::Config {
                    field: "argument",
                    reason: format!("unknown flag {other:?}"),
                });
            }
        }
    }
    if dry_run && apply {
        return Err(StreamError::Config {
            field: "--apply",
            reason: "and --dry-run name opposite modes".to_string(),
        });
    }
    let root = lake_root.ok_or(StreamError::Config {
        field: "--lake-root",
        reason: "is required".to_string(),
    })?;
    if !root.is_dir() {
        return Err(StreamError::Config {
            field: "--lake-root",
            reason: format!("{} is not a directory", root.display()),
        });
    }
    if tombstone_age_hours.is_some() && !tombstones_only {
        return Err(StreamError::Config {
            field: "--tombstone-age-hours",
            reason: "applies to --tombstones-only".to_string(),
        });
    }
    if retired && tombstones_only {
        return Err(StreamError::Config {
            field: "--tombstones-only",
            reason: "and --retired name different sweeps".to_string(),
        });
    }
    if retired {
        return retired_sweep(&root, &dataset, runtime_db, apply);
    }
    let datasets: Vec<lake_gc::StreamDataset> = if dataset == "all" {
        lake_gc::STREAM_DATASETS.to_vec()
    } else {
        vec![
            lake_gc::stream_dataset(&dataset).ok_or_else(|| StreamError::Config {
                field: "--dataset",
                reason: format!(
                    "{dataset:?} is not a collector dataset ({}) or all",
                    lake_gc::STREAM_DATASETS
                        .iter()
                        .map(|d| d.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            })?,
        ]
    };
    let mode = if apply {
        lake_gc::GcMode::Apply
    } else {
        lake_gc::GcMode::Plan
    };
    let authority = runtime_db.map_or(
        lake_gc::PinAuthority::Absent,
        lake_gc::PinAuthority::Runtime,
    );
    let now_ns = wall_clock_ns()?;
    let partitions = lake_gc::lake_partitions(&root, &datasets, older_than_days, now_ns)?;
    tracing::info!(
        mode = ?mode,
        partitions = partitions.len(),
        older_than_days,
        tombstones_only,
        "lake gc sweep"
    );
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let results = if tombstones_only {
        let min_age_ns = tombstone_age_hours.map_or(lake_gc::TOMBSTONE_PURGE_AGE_NS, |hours| {
            i64::from(hours) * 3_600 * 1_000_000_000
        });
        lake_gc::tombstone_pass(&root, &partitions, now_ns, min_age_ns, mode, &cancel)
    } else {
        lake_gc::run_pass(&root, &partitions, now_ns, &authority, mode, &cancel)
    };
    let mode_code = if apply { "APPLY" } else { "DRY_RUN" };
    let mut by_date: BTreeMap<(&'static str, String, String), lake_gc::GcTotals> = BTreeMap::new();
    for (part, outcome) in &results {
        by_date
            .entry((part.dataset.name, part.market.clone(), part.date.clone()))
            .or_default()
            .add(outcome);
    }
    for ((dataset, market, date), total) in &by_date {
        print_totals(
            mode_code,
            "date",
            serde_json::json!({"dataset": dataset, "market": market, "date": date}),
            total,
        );
    }
    let mut grand = lake_gc::GcTotals::default();
    for ((dataset, market), total) in lake_gc::totals_by_dataset_market(&results) {
        print_totals(
            mode_code,
            "dataset_market",
            serde_json::json!({"dataset": dataset, "market": market}),
            &total,
        );
        grand.merge(&total);
    }
    print_totals(mode_code, "total", serde_json::json!({}), &grand);
    Ok(())
}

/// `stock-stream --lake-gc --retired …` (module doc, "Lake gc sweep").
fn retired_sweep(
    root: &std::path::Path,
    dataset: &str,
    runtime_db: Option<PathBuf>,
    apply: bool,
) -> Result<(), StreamError> {
    if dataset == "all" {
        return Err(StreamError::Config {
            field: "--dataset",
            reason: "--retired takes one dataset by name".to_string(),
        });
    }
    let authority = runtime_db.map_or(
        lake_gc::PinAuthority::Absent,
        lake_gc::PinAuthority::Runtime,
    );
    let mode = if apply {
        lake_gc::GcMode::Apply
    } else {
        lake_gc::GcMode::Plan
    };
    let mode_code = if apply { "APPLY" } else { "DRY_RUN" };
    let now_ns = wall_clock_ns()?;
    let parts = retired_gc::retired_partitions(root, dataset)?;
    tracing::info!(mode = ?mode, partitions = parts.len(), dataset, "retired gc");
    let results = retired_gc::run_retired(root, &parts, now_ns, &authority, mode)?;
    let (mut generations, mut bytes, mut skipped) = (0_usize, 0_u64, 0_usize);
    for (part, out) in &results {
        generations += out.collected.len();
        bytes += out.bytes;
        skipped += usize::from(out.skipped.is_some());
        println!(
            "{}",
            serde_json::json!({
                "mode": mode_code,
                "scope": "retired_partition",
                "dataset": part.dataset,
                "partition": part.partition,
                "retired_generation": part.marker.retired_generation,
                "retired_at_ns": part.marker.retired_at_ns,
                "successors": part.marker.successors,
                "pins": out.pins.map(retired_gc::PinVerdict::code),
                "collected": out.collected,
                "bytes": out.bytes,
                "retained_in_grace": out.retained_in_grace,
                "retained_pinned": out.retained_pinned,
                "retained_other": out.retained_other,
                "current_removed": out.current_removed,
                "skipped": out.skipped,
            })
        );
    }
    println!(
        "{}",
        serde_json::json!({
            "mode": mode_code,
            "scope": "retired_total",
            "dataset": dataset,
            "partitions": results.len(),
            "generations": generations,
            "bytes": bytes,
            "skipped_partitions": skipped,
            "grace_ns": retired_gc::RETIRED_GC_GRACE_NS,
        })
    );
    Ok(())
}

/// One JSON line of sweep totals on stdout, `key`'s fields first.
fn print_totals(mode: &str, scope: &str, key: serde_json::Value, total: &lake_gc::GcTotals) {
    let mut row = key;
    if let Some(row) = row.as_object_mut() {
        for (name, value) in [
            ("mode", serde_json::json!(mode)),
            ("scope", serde_json::json!(scope)),
            ("partitions", serde_json::json!(total.partitions)),
            ("generations", serde_json::json!(total.generations)),
            ("bytes", serde_json::json!(total.bytes)),
            (
                "retained_in_grace",
                serde_json::json!(total.retained_in_grace),
            ),
            ("retained_pinned", serde_json::json!(total.retained_pinned)),
            ("retained_other", serde_json::json!(total.retained_other)),
            (
                "blocked_by_absent_pin_entry_generations",
                serde_json::json!(total.blocked_generations),
            ),
            (
                "blocked_by_absent_pin_entry_bytes",
                serde_json::json!(total.blocked_bytes),
            ),
            ("tombstones", serde_json::json!(total.tombstones)),
            ("tombstone_bytes", serde_json::json!(total.tombstone_bytes)),
            ("skipped", serde_json::json!(total.skipped)),
            ("skip_details", serde_json::json!(total.skip_details)),
        ] {
            row.insert(name.to_string(), value);
        }
    }
    println!("{row}");
}

fn rest_rate(raw: &str) -> Result<u32, StreamError> {
    match raw.trim().parse::<u32>() {
        Ok(rate) if (1..=20).contains(&rate) => Ok(rate),
        _ => Err(StreamError::Config {
            field: "--rest-rate",
            reason: format!("{raw:?} is not a rate in 1..=20 calls per second"),
        }),
    }
}

/// `stock-stream --rest-probe …` (module doc, "REST probe").
async fn rest_probe(argv: Vec<String>) -> Result<(), StreamError> {
    let mut env_file: Option<PathBuf> = None;
    let mut market: Option<MarketId> = None;
    let mut symbols: Vec<String> = Vec::new();
    let mut ws: Vec<String> = Vec::new();
    let mut lake_root: Option<PathBuf> = None;
    let mut session_date: Option<String> = None;
    let mut cycles = 1_u32;
    let mut rest = RestConfig::default();
    let mut us_venues: BTreeMap<String, UsVenue> = BTreeMap::new();
    let list = |raw: String| -> Vec<String> {
        raw.split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()
    };
    let mut iter = argv.into_iter().skip(1);
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--rest-probe" => {}
            "--env-file" => env_file = Some(PathBuf::from(value(&mut iter, "--env-file")?)),
            "--lake-root" => lake_root = Some(PathBuf::from(value(&mut iter, "--lake-root")?)),
            "--session-date" => session_date = Some(value(&mut iter, "--session-date")?),
            "--market" => {
                market = Some(MarketId::from_code(
                    &value(&mut iter, "--market")?.to_ascii_uppercase(),
                )?);
            }
            "--symbols" => symbols = list(value(&mut iter, "--symbols")?),
            "--ws" => ws = list(value(&mut iter, "--ws")?),
            "--cycles" => {
                cycles =
                    value(&mut iter, "--cycles")?
                        .parse()
                        .map_err(|_| StreamError::Config {
                            field: "--cycles",
                            reason: "is not a count".to_string(),
                        })?;
            }
            "--rest-rate" => rest.rate_per_sec = rest_rate(&value(&mut iter, "--rest-rate")?)?,
            "--token-cache-dir" => {
                rest.token_cache_dir = Some(PathBuf::from(value(&mut iter, "--token-cache-dir")?));
            }
            "--us-venues" => {
                us_venues =
                    collector::load_us_venues(&PathBuf::from(value(&mut iter, "--us-venues")?))?;
            }
            other => {
                return Err(StreamError::Config {
                    field: "argument",
                    reason: format!("unknown flag {other:?}"),
                });
            }
        }
    }
    let market = market.ok_or(StreamError::Config {
        field: "--market",
        reason: "is required".to_string(),
    })?;
    let env_file = EnvFile::read(&env_file.ok_or(StreamError::Config {
        field: "--env-file",
        reason: "is required".to_string(),
    })?)?;
    let credentials = StreamCredentials::from_env_file(&env_file)?;
    let (ids, venues) = resolve_symbols(market, &symbols)?;
    us_venues.extend(venues);
    let now = wall_clock_ns()?;
    let date = match session_date {
        Some(date) => date,
        None => local_datetime(now, market_tz(market))
            .date_naive()
            .format("%Y-%m-%d")
            .to_string(),
    };
    let spec = SessionSpec::resolve(market, &date, true, false)?;
    let targets: Vec<TapeTarget> = ids
        .iter()
        .map(|id| TapeTarget {
            instrument_id: id.clone(),
            us_venue: us_venues.get(id).copied(),
            ws_held: ws.iter().any(|held| held.eq_ignore_ascii_case(id)),
            book_due: true,
            // The manual tape writes no NXT minutes (the collector's lots and orders claim them).
            held_due: false,
            exit_due: false,
            pre_open_due: false,
        })
        .collect();
    tracing::info!(
        namespace = credentials.namespace().code(),
        env = credentials.env().code(),
        market = market.code(),
        date = %date,
        targets = targets.len(),
        cycles,
        writes = lake_root.is_some(),
        "stock-stream REST probe (no websocket)"
    );
    let mut api = KisRest::new(&credentials, &rest)?;
    let mut tape = Tape::new(spec, stock_domain::lake::INTRADAY_DEFAULT_BUCKETS, true);
    let mut writer = lake_root.as_ref().map(|root| {
        LakeWriter::for_dataset(
            root.clone(),
            format!("stock-stream-probe-{}", std::process::id()),
            stock_stream::tape::TAPE_DATASET,
            stock_domain::arrow_schema::Timeframe::M1,
        )
    });
    let mut ext_writer = lake_root.as_ref().map(|root| {
        LakeWriter::for_dataset(
            root.clone(),
            format!("stock-stream-probe-ext-{}", std::process::id()),
            stock_stream::tape::TAPE_EXT_DATASET,
            stock_domain::arrow_schema::Timeframe::M1,
        )
    });
    let mut coverage_writer = lake_root.as_ref().map(|root| {
        stock_stream::rest_coverage::RestCoverageWriter::new(
            root.clone(),
            format!("stock-stream-probe-coverage-{}", std::process::id()),
        )
    });
    let mut quote_writer = lake_root.as_ref().map(|root| {
        QuoteWriter::new(
            root.clone(),
            format!("stock-stream-probe-{}", std::process::id()),
        )
    });
    for cycle in 0..cycles {
        if cycle > 0 {
            let now = wall_clock_ns()?;
            let wake = now - now.rem_euclid(60_000_000_000) + 60_000_000_000 + 2_000_000_000;
            tokio::time::sleep(Duration::from_nanos(u64::try_from(wake - now).unwrap_or(0))).await;
        }
        let now = wall_clock_ns()?;
        let boundary = (now - now.rem_euclid(60_000_000_000)).rem_euclid(900_000_000_000) == 0;
        let (sink, mut rows) = mpsc::channel(1024);
        let deadline = tokio::time::Instant::now() + stock_stream::tape::CYCLE_BUDGET;
        // A probe always takes the books of the tier-REST symbols it names.
        tape.cycle(&mut api, &targets, boundary || cycle == 0, deadline, &sink)
            .await?;
        drop(sink);
        let mut bars = 0_usize;
        let mut ext_bars = 0_usize;
        let mut books = 0_usize;
        while let Some(batch) = rows.recv().await {
            bars += batch.bars.iter().map(|unit| unit.rows()).sum::<usize>();
            ext_bars += batch.ext_bars.iter().map(|unit| unit.rows()).sum::<usize>();
            books += batch.quotes.iter().map(|unit| unit.rows()).sum::<usize>();
            collector::commit_tape_batch(
                collector::TapeWriters {
                    bars: writer.as_mut(),
                    ext_bars: ext_writer.as_mut(),
                    // The manual tape writes no NXT minutes (`held_due` false above).
                    nxt_bars: None,
                    coverage: coverage_writer.as_mut(),
                    quotes: quote_writer.as_mut(),
                },
                false,
                &batch,
            )?;
        }
        let line = serde_json::json!({
            "cycle": cycle,
            "boundary": boundary,
            "bars": bars,
            "ext_bars": ext_bars,
            "books": books,
            "view": tape.view(),
        });
        println!("{line}");
    }
    Ok(())
}

/// The KR tickers of a shadow config's `instruments` (`venue_symbol.market` = `KR`).
fn shadow_config_kr_tickers(path: &std::path::Path) -> Result<Vec<String>, StreamError> {
    let refuse = |reason: String| StreamError::Config {
        field: "--shadow-config",
        reason,
    };
    let bytes =
        std::fs::read(path).map_err(|error| refuse(format!("{}: {error}", path.display())))?;
    let document: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| refuse(format!("{}: {error}", path.display())))?;
    let instruments = document["instruments"]
        .as_array()
        .ok_or_else(|| refuse(format!("{} has no instruments list", path.display())))?;
    let mut tickers: Vec<String> = instruments
        .iter()
        .filter(|instrument| instrument["venue_symbol"]["market"] == "KR")
        .filter_map(|instrument| instrument["venue_symbol"]["symbol"].as_str())
        .map(str::to_owned)
        .collect();
    tickers.sort();
    tickers.dedup();
    Ok(tickers)
}

/// `stock-stream --credit-daily …` (module doc, "Daily credit balances").
async fn credit_daily(argv: Vec<String>) -> Result<(), StreamError> {
    use stock_stream::credit_balance::{self, CreditBalanceWriter};
    let mut env_file: Option<PathBuf> = None;
    let mut shadow_config: Option<PathBuf> = None;
    let mut lake_root: Option<PathBuf> = None;
    let mut request_date: Option<String> = None;
    let mut symbols: Vec<String> = Vec::new();
    let mut dry_run = false;
    let mut rest = RestConfig::default();
    let mut iter = argv.into_iter().skip(1);
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--credit-daily" => {}
            "--dry-run" => dry_run = true,
            "--env-file" => env_file = Some(PathBuf::from(value(&mut iter, "--env-file")?)),
            "--shadow-config" => {
                shadow_config = Some(PathBuf::from(value(&mut iter, "--shadow-config")?));
            }
            "--lake-root" => lake_root = Some(PathBuf::from(value(&mut iter, "--lake-root")?)),
            "--request-date" => request_date = Some(value(&mut iter, "--request-date")?),
            "--symbols" => {
                symbols = value(&mut iter, "--symbols")?
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            "--rest-rate" => rest.rate_per_sec = rest_rate(&value(&mut iter, "--rest-rate")?)?,
            "--token-cache-dir" => {
                rest.token_cache_dir = Some(PathBuf::from(value(&mut iter, "--token-cache-dir")?));
            }
            other => {
                return Err(StreamError::Config {
                    field: "argument",
                    reason: format!("unknown flag {other:?}"),
                });
            }
        }
    }
    let tickers = match (symbols.is_empty(), &shadow_config) {
        (false, None) => symbols,
        (true, Some(path)) => shadow_config_kr_tickers(path)?,
        _ => {
            return Err(StreamError::Config {
                field: "--shadow-config",
                reason: "or --symbols, exactly one, names the tickers".to_string(),
            });
        }
    };
    if tickers.is_empty() {
        return Err(StreamError::Config {
            field: "--shadow-config",
            reason: "names no KR instrument".to_string(),
        });
    }
    let root = match (lake_root, dry_run) {
        (Some(root), false) => Some(root),
        (_, true) => None,
        (None, false) => {
            return Err(StreamError::Config {
                field: "--lake-root",
                reason: "is required unless --dry-run".to_string(),
            });
        }
    };
    if rest.token_cache_dir.is_none() {
        return Err(StreamError::Config {
            field: "--token-cache-dir",
            reason: "is required: the app key's token is shared through the collector's cache"
                .to_string(),
        });
    }
    let env_file = EnvFile::read(&env_file.ok_or(StreamError::Config {
        field: "--env-file",
        reason: "is required".to_string(),
    })?)?;
    let credentials = StreamCredentials::from_env_file(&env_file)?;
    let started = wall_clock_ns()?;
    let request_date = match request_date {
        Some(raw) => chrono::NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").map_err(|_| {
            StreamError::Config {
                field: "--request-date",
                reason: format!("{raw:?} is not YYYY-MM-DD"),
            }
        })?,
        None => local_datetime(started, market_tz(MarketId::Kr)).date_naive(),
    };
    tracing::info!(
        namespace = credentials.namespace().code(),
        env = credentials.env().code(),
        tickers = tickers.len(),
        request_date = %request_date,
        rate_per_sec = rest.rate_per_sec,
        writes = root.is_some(),
        "stock-stream daily credit balances"
    );
    let mut api = KisRest::new(&credentials, &rest)?;
    let (rows, sweep) = credit_balance::sweep(&mut api, &tickers, request_date).await?;
    let commits = match &root {
        Some(root) => {
            let mut writer = CreditBalanceWriter::new(
                root.clone(),
                format!("stock-stream-credit-{}", std::process::id()),
            );
            Some(credit_balance::commit_sweep(
                &mut writer,
                &rows,
                request_date,
            )?)
        }
        None => None,
    };
    // Each committed month's superseded generations, past their day of grace.
    let mut collected = BTreeMap::new();
    if let (Some(root), Some(commits)) = (&root, &commits) {
        let now = wall_clock_ns()?;
        for partition in commits.keys() {
            collected.insert(
                partition.clone(),
                credit_balance::collect_superseded(root, partition, now)?,
            );
        }
    }
    let elapsed_ms = (wall_clock_ns()? - started) / 1_000_000;
    let stats = api.stats();
    let line = serde_json::json!({
        "sweep": sweep,
        "commits": commits,
        "gc": collected,
        "dry_run": root.is_none(),
        "rate_per_sec": rest.rate_per_sec,
        "client": stats,
        "elapsed_ms": elapsed_ms,
    });
    println!("{line}");
    Ok(())
}

/// `stock-stream --live-probe …` (module doc, "Live probe").
async fn live_probe(argv: Vec<String>) -> Result<(), StreamError> {
    let mut env_file: Option<PathBuf> = None;
    let mut state_dir: Option<PathBuf> = None;
    let mut watch_list: Vec<String> = Vec::new();
    let mut days = 2_u8;
    let mut seconds = 60_u64;
    let mut rest = RestConfig {
        rate_per_sec: DEFAULT_LIVE_RATE_PER_SEC,
        token_cache_dir: None,
    };
    let mut us_venues: BTreeMap<String, UsVenue> = BTreeMap::new();
    let mut calendars = LiveCalendars::default();
    let mut iter = argv.into_iter().skip(1);
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--live-probe" => {}
            "--calendar" => {
                let path = PathBuf::from(value(&mut iter, "--calendar")?);
                let boot = std::fs::read(&path).map_err(|error| StreamError::Config {
                    field: "--calendar",
                    reason: format!("{}: {error}", path.display()),
                })?;
                let (kr, us) = stock_stream::schedule::calendars_from_boot(&boot)?;
                calendars = LiveCalendars {
                    kr: Some(kr),
                    us: Some(us),
                };
            }
            "--env-file" => env_file = Some(PathBuf::from(value(&mut iter, "--env-file")?)),
            "--state-dir" => state_dir = Some(PathBuf::from(value(&mut iter, "--state-dir")?)),
            "--watch" => {
                watch_list = value(&mut iter, "--watch")?
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            "--days" => {
                days = value(&mut iter, "--days")?
                    .parse()
                    .ok()
                    .filter(|d| (1..=5).contains(d))
                    .ok_or(StreamError::Config {
                        field: "--days",
                        reason: "is not 1..=5".to_string(),
                    })?;
            }
            "--seconds" => {
                seconds =
                    value(&mut iter, "--seconds")?
                        .parse()
                        .map_err(|_| StreamError::Config {
                            field: "--seconds",
                            reason: "is not a count".to_string(),
                        })?;
            }
            "--live-rate" => rest.rate_per_sec = rest_rate(&value(&mut iter, "--live-rate")?)?,
            "--token-cache-dir" => {
                rest.token_cache_dir = Some(PathBuf::from(value(&mut iter, "--token-cache-dir")?));
            }
            "--us-venues" => {
                us_venues =
                    collector::load_us_venues(&PathBuf::from(value(&mut iter, "--us-venues")?))?;
            }
            other => {
                return Err(StreamError::Config {
                    field: "argument",
                    reason: format!("unknown flag {other:?}"),
                });
            }
        }
    }
    let state_dir = state_dir.ok_or(StreamError::Config {
        field: "--state-dir",
        reason: "is required (an isolated directory)".to_string(),
    })?;
    if state_dir.join("stockctl.collector.json").exists()
        || state_dir.join("hot_demand.v1.json").exists()
    {
        return Err(StreamError::Config {
            field: "--state-dir",
            reason: "is a supervised state directory; the probe needs an isolated one".to_string(),
        });
    }
    std::fs::create_dir_all(&state_dir).map_err(|error| StreamError::Config {
        field: "--state-dir",
        reason: error.to_string(),
    })?;
    let env_file = EnvFile::read(&env_file.ok_or(StreamError::Config {
        field: "--env-file",
        reason: "is required".to_string(),
    })?)?;
    let credentials = StreamCredentials::from_env_file(&env_file)?;
    let started = wall_clock_ns()?;
    let mut entries = Vec::new();
    let mut markets: Vec<MarketId> = Vec::new();
    for item in &watch_list {
        let (market, rest_of) = item.split_once(':').ok_or(StreamError::Config {
            field: "--watch",
            reason: format!("{item:?} is not <KR|US>:<symbol>[:<NAS|NYS|AMS>]"),
        })?;
        let market = MarketId::from_code(&market.to_ascii_uppercase())?;
        let (symbol, venue) = match rest_of.split_once(':') {
            Some((symbol, venue)) => (symbol, Some(venue.to_ascii_uppercase())),
            None => (rest_of, None),
        };
        if !markets.contains(&market) {
            markets.push(market);
        }
        entries.push(UiDemandEntry {
            market,
            symbol: symbol.to_ascii_uppercase(),
            venue,
            requested_at_ns: started,
            expires_at_ns: started + i64::try_from(seconds + 60).unwrap_or(0) * 1_000_000_000,
            viewers: 1,
            days,
        });
    }
    UiDemandDocument::new(started, "stock-stream --live-probe", entries)
        .write(&state_dir)
        .map_err(|error| StreamError::Config {
            field: "--state-dir",
            reason: error.to_string(),
        })?;
    tracing::info!(
        namespace = credentials.namespace().code(),
        env = credentials.env().code(),
        watch = watch_list.len(),
        seconds,
        rate = rest.rate_per_sec,
        "stock-stream live probe (no websocket, no lake)"
    );
    let mut api = KisRest::new(&credentials, &rest)?;
    let config = LiveConfig {
        state_dir: state_dir.clone(),
        markets,
        us_venues,
        calendars,
    };
    let mut live = LiveWatch::open(config, started)?;
    let reader = LiveReader::open(&state_dir)?.ok_or(StreamError::Config {
        field: "--state-dir",
        reason: "the cache was not created".to_string(),
    })?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut tick = tokio::time::interval(stock_stream::live::watch::LIVE_TICK);
    let mut last_print = tokio::time::Instant::now();
    while tokio::time::Instant::now() < deadline {
        tick.tick().await;
        let now = wall_clock_ns()?;
        live.read_demand(now);
        live.tick(&mut api, now).await?;
        if last_print.elapsed() >= Duration::from_secs(1) {
            last_print = tokio::time::Instant::now();
            let mut instruments = Vec::new();
            for line in live.view(now).watching {
                let row = reader.watch(line.market, &line.symbol)?;
                let bars = reader.bars(line.market, &line.symbol, 0, i64::MAX, 0)?;
                let mut by_session: BTreeMap<&'static str, usize> = BTreeMap::new();
                for bar in &bars {
                    *by_session.entry(bar.bar.session.code()).or_default() += 1;
                }
                let quote = reader.quote(line.market, &line.symbol)?;
                instruments.push(serde_json::json!({
                    "market": line.market.code(),
                    "symbol": line.symbol,
                    "state": line.state,
                    "tier": line.tier,
                    "first_quote_ms": row.as_ref().and_then(|r| r.first_quote_ns).map(|at| (at - started) / 1_000_000),
                    "venue": row.as_ref().and_then(|r| r.venue.clone()),
                    "session": row.as_ref().and_then(|r| r.session.map(|s| s.code())),
                    "cached_dates": row.as_ref().map(|r| r.cached_dates.clone()),
                    "detail": row.as_ref().and_then(|r| r.detail.clone()),
                    "bars": by_session,
                    "forming": bars.iter().filter(|b| !b.bar.complete).count(),
                    "price": quote.as_ref().and_then(|q| q.quote.facts.price),
                    "prev_close": quote.as_ref().and_then(|q| q.quote.facts.prev_close),
                    "bid": quote.as_ref().and_then(|q| q.quote.facts.bid),
                    "ask": quote.as_ref().and_then(|q| q.quote.facts.ask),
                }));
            }
            let stats = api.stats();
            println!(
                "{}",
                serde_json::json!({
                    "t_ms": (now - started) / 1_000_000,
                    "calls": stats.calls,
                    "failed": stats.failed,
                    "rate_limited": stats.rate_limited,
                    "latency_ms_avg": stats.latency_ms_total.checked_div(stats.calls).unwrap_or(0),
                    "latency_ms_max": stats.latency_ms_max,
                    "seq": reader.seq()?,
                    "instruments": instruments,
                })
            );
        }
    }
    live.close(wall_clock_ns()?);
    Ok(())
}

/// The lake lock breaker's liveness probe (`stock_lake::recover::acquire_or_break`):
/// this process can read a pid's identity, the lake crate cannot. A pid that cannot
/// be read — access denied, or a platform without the read — is opaque, which
/// leaves the lock's heartbeat as the only signal.
fn holder_liveness(pid: u32) -> stock_lake::HolderLiveness {
    match stock_process::identity(pid) {
        Ok(stock_process::Identity::Gone) => stock_lake::HolderLiveness::Gone,
        Ok(stock_process::Identity::Alive { start_time_ns }) => {
            stock_lake::HolderLiveness::Alive { start_time_ns }
        }
        Ok(stock_process::Identity::Opaque) | Err(_) => stock_lake::HolderLiveness::Opaque,
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    // stderr, not stdout: under a supervisor stdout is the health channel,
    // and a log line there would be read as a snapshot that failed to parse.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    // Every commit and gc lock of this process may break a dead writer's `_lock`
    // (2026-10-23: a reboot mid-commit left one that refused every restart).
    stock_lake::install_liveness_probe(holder_liveness);

    let argv: Vec<String> = std::env::args().collect();
    let supervised = argv.get(1).is_some_and(|first| !first.starts_with('-'));
    let probe = argv.iter().any(|arg| arg == "--rest-probe");
    let live_probe_mode = argv.iter().any(|arg| arg == "--live-probe");
    let lake_gc_mode = argv.iter().any(|arg| arg == "--lake-gc");
    let credit_mode = argv.iter().any(|arg| arg == "--credit-daily");
    let result = if lake_gc_mode {
        lake_gc_sweep(argv)
    } else if credit_mode {
        credit_daily(argv).await
    } else if live_probe_mode {
        live_probe(argv).await
    } else if probe {
        rest_probe(argv).await
    } else if supervised {
        match supervised_options(argv) {
            Ok(options) => collector::run(options).await,
            Err(error) => Err(error),
        }
    } else {
        run().await
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // `StreamError` never carries a credential; see `error.rs`.
            tracing::error!(code = err.code(), "{err}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), StreamError> {
    let Some(args) = Args::parse(std::env::args().collect())? else {
        println!("{USAGE}");
        return Ok(());
    };

    let env_file = EnvFile::read(&args.env_file)?;
    let credentials = StreamCredentials::from_env_file(&env_file)?;
    tracing::info!(
        namespace = credentials.namespace().code(),
        env = credentials.env().code(),
        ws_url = credentials.ws_url(),
        dry_run = args.dry_run,
        "stock-stream boot"
    );

    let now_ns = wall_clock_ns()?;
    let date_iso = match args.session_date {
        Some(date) => date,
        None => local_datetime(now_ns, market_tz(args.market))
            .format("%Y-%m-%d")
            .to_string(),
    };
    // The trading-day verdict belongs to the calendar service; until the
    // lifecycle loop supplies it this run assumes the operator started it on a
    // session day, and an out-of-session print is excluded by the session
    // policy rather than silently admitted.
    let session = SessionSpec::resolve(args.market, &date_iso, true, false)?;
    tracing::info!(market = args.market.code(), date = %session.date_iso(), "session bound");

    let (symbols, us_venues) = resolve_symbols(args.market, &args.symbols)?;
    // An operator's list holds the book for every symbol it names when asked (`--quotes`).
    let book = if args.quotes {
        BookFeed::Every
    } else {
        BookFeed::Off
    };
    let hot_config = match args.market {
        MarketId::Kr => HotConfig {
            book,
            ..HotConfig::kr()
        },
        MarketId::Us => HotConfig {
            book,
            ..HotConfig::us(us_venues)
        },
    };
    let mut hot = HotSet::new(hot_config, KIS_WS_SUBSCRIPTION_CAP_DEFAULT, HOT_COOLDOWN_NS)?;
    let demands = symbols
        .iter()
        .map(|symbol| {
            Ok(Demand {
                instrument_id: InstrumentId::new(symbol.as_str())?,
                // An operator-supplied list is a human request: it may take
                // spare capacity but may never push a trading claim out.
                reason: DemandReason::OnDemandUi,
                strategy_id: None,
                requested_at_ns: now_ns,
                // Re-priced by `HotSet::apply` from the feed count of the
                // config; the placeholder is never what the allocator sees.
                weight: 1,
                urgency: stock_feed::alloc::NO_URGENCY,
                socket: true,
            })
        })
        .collect::<Result<Vec<Demand>, StreamError>>()?;
    let update = hot.apply(&demands, now_ns)?;
    for refused in &update.unsupported {
        tracing::error!(instrument = %refused.instrument_id, reason = %refused.reason, "HOT demand refused");
    }
    tracing::info!(
        targets = update.targets.len(),
        instruments = update.allocation.subscribed.len(),
        "initial HOT set"
    );

    let (targets_tx, targets_rx) = watch::channel::<Vec<Subscription>>(update.targets);
    let (events_tx, mut events_rx) = mpsc::channel::<SessionEvent>(EVENT_CHANNEL_CAPACITY);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let http = reqwest::Client::builder()
        .timeout(APPROVAL_TIMEOUT)
        .build()
        .map_err(|_| StreamError::ApprovalTransport {
            stage: "building the http client",
        })?;
    // Re-issued on every connect, as the Python reference implementation does.
    let approval = ApprovalSource::Kis(KisApproval::new(
        http,
        credentials.rest_base(),
        credentials.app_key().clone(),
        credentials.app_secret().clone(),
    ));

    let session_config = SessionConfig::new(credentials.ws_url())?;
    let ws = KisWsSession::new(session_config, approval);
    let metrics = ws.metrics();
    let handle = tokio::spawn(ws.run(targets_rx, events_tx, shutdown_rx));

    let signal_tx = shutdown_tx.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            tracing::info!("ctrl-c received; draining");
            let _ = signal_tx.send(true);
        }
    });

    let mut pipeline = Pipeline::new(PipelineConfig {
        // The flag that subscribes the book is the one that persists it: a
        // book nobody subscribed never arrives, and a subscribed one is not
        // left in memory only.
        persist_quotes: args.quotes,
        ..PipelineConfig::for_session(session)
    })?;
    let writer_id = format!("stock-stream-{}", std::process::id());
    let mut quote_writer = match (&args.lake_root, args.quotes) {
        (Some(root), true) => Some(QuoteWriter::new(root.clone(), writer_id.clone())),
        _ => None,
    };
    let mut writer = args.lake_root.map(|root| LakeWriter::new(root, writer_id));
    let mut report = tokio::time::interval(REPORT_INTERVAL);
    report.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        let event = tokio::select! {
            event = events_rx.recv() => match event {
                Some(event) => event,
                None => break,
            },
            _ = report.tick() => {
                let counters = pipeline.counters();
                tracing::info!(
                    frames = counters.frames,
                    records = counters.records,
                    duplicates = counters.duplicates,
                    dedup_slots = counters.dedup_slots,
                    bars_finalized = counters.bars_finalized,
                    bars_missing = counters.bars_missing,
                    keepalives = counters.keepalives,
                    sequence = %format_args!("{:?}", pipeline.sequence_state()),
                    bar_errors = counters.bar_errors,
                    parse_failures = counters.parse_failures,
                    control_rejected = counters.control_rejected,
                    rows_committed = counters.rows_committed,
                    quotes = counters.quotes,
                    quotes_late = counters.quotes_late,
                    quote_rows_committed = counters.quote_rows_committed,
                    backpressure_waits = metrics.backpressure_waits(),
                    reconnects = metrics.reconnects(),
                    "stock-stream heartbeat"
                );
                continue;
            }
        };

        let now_ns = wall_clock_ns()?;
        match event {
            SessionEvent::Frame(frame) => {
                // A refusal is acted on from the session's acknowledgement,
                // which knows whether a subscribe or an unsubscribe was
                // answered (GPT-AUTO-CHECK B-0016).
                let _ = pipeline.on_frame(frame.as_str(), now_ns)?;
            }
            SessionEvent::Acknowledged {
                action: SubscribeAction::Subscribe,
                subscription,
                accepted: false,
                ..
            } => {
                // The feed we were granted is not live. The instrument is held
                // out for a while so the next cycle does not ask again at once,
                // and the target set is corrected so the session stops
                // believing it wants it.
                if hot
                    .hold_refused(&subscription, now_ns.saturating_add(REFUSAL_HOLD_NS))
                    .is_some()
                    || hot.note_subscribe_rejected(&subscription).is_some()
                {
                    let _ = targets_tx.send(hot.targets());
                }
            }
            // An accepted request, or a refused unsubscribe — the session
            // itself reconnects to a known wire state for the latter.
            SessionEvent::Acknowledged { .. } => {}
            SessionEvent::Idle
            | SessionEvent::Disconnected { .. }
            | SessionEvent::Reconnecting { .. } => {
                pipeline.on_idle(now_ns)?;
            }
            // A keepalive proves the socket, not the feed. It must still
            // advance the market-data staleness clock, or a venue that answers
            // PINGPONG while publishing nothing looks healthy forever.
            SessionEvent::Heartbeat => {
                pipeline.on_transport_keepalive(now_ns)?;
            }
            SessionEvent::Connected | SessionEvent::Requested { .. } => {}
        }

        let units = pipeline.take_ready(now_ns, false)?;
        commit(&mut pipeline, writer.as_mut(), args.dry_run, &units)?;
        let units = pipeline.take_ready_quotes(now_ns, false)?;
        commit_quotes(&mut pipeline, quote_writer.as_mut(), args.dry_run, &units)?;
        let flow = pipeline.take_ready_flow(now_ns, false)?;
        commit_flow(quote_writer.as_mut(), args.dry_run, &flow)?;
    }

    // The socket is gone; close the open second and write what is held rather
    // than losing the tail of the session with the process.
    let now_ns = wall_clock_ns()?;
    pipeline.close_bars_until(now_ns, now_ns)?;
    let units = pipeline.take_ready(now_ns, true)?;
    commit(&mut pipeline, writer.as_mut(), args.dry_run, &units)?;
    let units = pipeline.take_ready_quotes(now_ns, true)?;
    commit_quotes(&mut pipeline, quote_writer.as_mut(), args.dry_run, &units)?;
    let flow = pipeline.take_ready_flow(now_ns, true)?;
    commit_flow(quote_writer.as_mut(), args.dry_run, &flow)?;

    let _ = shutdown_tx.send(true);
    let counters = pipeline.counters();
    tracing::info!(
        frames = counters.frames,
        records = counters.records,
        duplicates = counters.duplicates,
        bars_finalized = counters.bars_finalized,
        bar_errors = counters.bar_errors,
        rows_committed = counters.rows_committed,
        generations = counters.generations_committed,
        quote_rows_committed = counters.quote_rows_committed,
        quote_generations = counters.quote_generations_committed,
        backpressure_waits = metrics.backpressure_waits(),
        reconnects = metrics.reconnects(),
        "stock-stream stopped"
    );
    match handle.await {
        Ok(result) => result,
        Err(_) => Err(StreamError::Config {
            field: "session task",
            reason: "did not finish cleanly".to_string(),
        }),
    }
}
