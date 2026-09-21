//! `stock-stream` — HOT websocket collector.
//!
//! Reads credentials from an explicit env file, opens the KIS realtime socket
//! for the HOT symbols it is given, aggregates 1-second bars and commits them to
//! the canonical lake.
//!
//! ```text
//! stock-stream --env-file env/trade.env --market KR \
//!              --symbols 005930,000660 --lake-root data/lake/canonical [--dry-run]
//! ```
//!
//! The process is **order-incapable by construction**: the credential type has
//! no account field and the boot guard refuses an env file that carries one, or
//! that sets `ENABLE_TRADING` / `CONFIRM_LIVE_TRADING`.
//!
//! `--dry-run` connects, subscribes, parses and aggregates, and commits nothing.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use stock_data::calendar::session::{local_datetime, market_tz};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, KIS_WS_SUBSCRIPTION_CAP_DEFAULT};
use stock_stream::auth::approval_key;
use stock_stream::config::{EnvFile, SessionSpec, StreamCredentials};
use stock_stream::error::StreamError;
use stock_stream::hot::{HotConfig, HotSet};
use stock_stream::pipeline::{LakeWriter, Pipeline, PipelineConfig};
use stock_stream::session::{KisWsSession, SessionConfig, SessionEvent, Subscription};
use stock_stream::wall_clock_ns;
use tokio::sync::{mpsc, watch};

/// Bounded capacity of the session event channel. Full means the session waits.
const EVENT_CHANNEL_CAPACITY: usize = 2048;
/// Eviction cooldown handed to the HOT allocator.
const HOT_COOLDOWN_NS: i64 = 30 * 1_000_000_000;
/// Timeout on the approval exchange.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(10);

const USAGE: &str = "\
stock-stream — KIS HOT websocket collector (S8 E-4a)

  --env-file <path>      env file with KIS_ENV / KIS_APP_KEY / KIS_APP_SECRET (required)
  --market <KR|US>       market of the HOT symbols (required)
  --symbols <a,b,c>      initial HOT symbols; temporary until the lifecycle loop feeds demands
  --lake-root <path>     canonical lake root, e.g. data/lake/canonical (required unless --dry-run)
  --session-date <date>  YYYY-MM-DD; defaults to today in the venue's zone
  --dry-run              connect, subscribe and aggregate; commit nothing
  --help                 this text
";

#[derive(Debug)]
struct Args {
    env_file: PathBuf,
    market: MarketId,
    symbols: Vec<String>,
    lake_root: Option<PathBuf>,
    session_date: Option<String>,
    dry_run: bool,
}

impl Args {
    fn parse(argv: Vec<String>) -> Result<Option<Args>, StreamError> {
        let mut env_file: Option<PathBuf> = None;
        let mut market: Option<MarketId> = None;
        let mut symbols: Vec<String> = Vec::new();
        let mut lake_root: Option<PathBuf> = None;
        let mut session_date: Option<String> = None;
        let mut dry_run = false;

        let mut iter = argv.into_iter().skip(1);
        while let Some(flag) = iter.next() {
            match flag.as_str() {
                "--help" | "-h" => return Ok(None),
                "--dry-run" => dry_run = true,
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

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    match run().await {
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

    if args.market == MarketId::Us {
        // Honest refusal rather than a process that subscribes and writes
        // nothing: `TickAggregator` computes turnover as price x size and
        // refuses a scale mismatch, while an overseas price carries `ZDIV`
        // decimals against a plain share count. Resolving that is S8 E-3's.
        return Err(StreamError::BootRefused {
            reason: "US bars need an overseas turnover scale in stock-provider; \
                     this build streams KR only"
                .to_string(),
        });
    }

    let env_file = EnvFile::read(&args.env_file)?;
    let credentials = StreamCredentials::from_env_file(&env_file)?;
    tracing::info!(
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
    tracing::info!(date = %session.date_iso(), "session bound");

    let mut hot = HotSet::new(
        HotConfig::kr(),
        KIS_WS_SUBSCRIPTION_CAP_DEFAULT,
        HOT_COOLDOWN_NS,
    )?;
    let demands = args
        .symbols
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
            })
        })
        .collect::<Result<Vec<Demand>, StreamError>>()?;
    let update = hot.apply(&demands, now_ns)?;
    tracing::info!(targets = update.targets.len(), "initial HOT set");

    // The sender is held for the whole run: dropping it closes the watch
    // channel and would stop the session. Re-allocation from live demand is the
    // lifecycle loop's (S8 D); until it is wired the target set is the boot set.
    let (_targets_tx, targets_rx) = watch::channel::<Vec<Subscription>>(update.targets);
    let (events_tx, mut events_rx) = mpsc::channel::<SessionEvent>(EVENT_CHANNEL_CAPACITY);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let http = reqwest::Client::builder()
        .timeout(APPROVAL_TIMEOUT)
        .build()
        .map_err(|_| StreamError::ApprovalTransport {
            stage: "building the http client",
        })?;
    let approval = approval_key(
        &http,
        credentials.rest_base(),
        credentials.app_key(),
        credentials.app_secret(),
    )
    .await?;

    let session_config = SessionConfig::new(credentials.ws_url())?;
    let ws = KisWsSession::new(session_config, approval);
    let metrics = ws.metrics();
    let handle = tokio::spawn(ws.run(targets_rx, events_tx, shutdown_rx));

    let mut pipeline = Pipeline::new(PipelineConfig::kr(session))?;
    let mut writer = args
        .lake_root
        .map(|root| LakeWriter::new(root, format!("stock-stream-{}", std::process::id())));

    while let Some(event) = events_rx.recv().await {
        let now_ns = wall_clock_ns()?;
        match event {
            SessionEvent::Frame(line) => {
                pipeline.on_frame(&line, now_ns)?;
            }
            SessionEvent::Idle => {
                pipeline.on_idle(now_ns)?;
            }
            SessionEvent::Disconnected { .. } | SessionEvent::Reconnecting { .. } => {
                pipeline.on_idle(now_ns)?;
            }
            SessionEvent::Connected | SessionEvent::Requested { .. } | SessionEvent::Heartbeat => {}
        }

        let units = pipeline.take_ready(now_ns, false)?;
        if !units.is_empty() {
            match (&mut writer, args.dry_run) {
                (Some(writer), false) => {
                    for unit in &units {
                        // fsync-bound; kept off the reactor thread.
                        let rows = unit.rows();
                        let manifest = tokio::task::block_in_place(|| writer.commit(unit))?;
                        pipeline.record_commit(rows);
                        let _ = manifest;
                    }
                }
                _ => {
                    let rows: usize = units
                        .iter()
                        .map(stock_stream::pipeline::CommitUnit::rows)
                        .sum();
                    tracing::info!(rows, units = units.len(), "dry-run: bars not committed");
                }
            }
        }
    }

    let _ = shutdown_tx.send(true);
    let counters = pipeline.counters();
    tracing::info!(
        frames = counters.frames,
        records = counters.records,
        duplicates = counters.duplicates,
        bars_finalized = counters.bars_finalized,
        rows_committed = counters.rows_committed,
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
