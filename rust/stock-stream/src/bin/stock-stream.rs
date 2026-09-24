//! `stock-stream` — HOT websocket collector.
//!
//! Reads credentials from an explicit env file, opens the KIS realtime socket
//! for the HOT symbols it is given, aggregates 1-second bars and commits them to
//! the canonical lake. With `--quotes` it also holds the KRX book and commits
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

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use stock_data::calendar::session::{local_datetime, market_tz};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, KIS_WS_SUBSCRIPTION_CAP_DEFAULT};
use stock_stream::config::{EnvFile, SessionSpec, StreamCredentials};
use stock_stream::error::StreamError;
use stock_stream::hot::{HotConfig, HotSet, UsVenue};
use stock_stream::pipeline::{CommitUnit, FrameOutcome, LakeWriter, Pipeline, PipelineConfig};
use stock_stream::quotes::{QuoteCommitUnit, QuoteWriter};
use stock_stream::session::{
    ApprovalSource, KisApproval, KisWsSession, SessionConfig, SessionEvent, Subscription,
};
use stock_stream::wall_clock_ns;
use tokio::sync::{mpsc, watch};

/// Bounded capacity of the session event channel. Full means the session waits.
const EVENT_CHANNEL_CAPACITY: usize = 2048;
/// Eviction cooldown handed to the HOT allocator.
const HOT_COOLDOWN_NS: i64 = 30 * 1_000_000_000;
/// Timeout on the approval exchange.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the run reports its counters.
const REPORT_INTERVAL: Duration = Duration::from_secs(10);

const USAGE: &str = "\
stock-stream — KIS HOT websocket collector (S8 E-4a)

  --env-file <path>      env file; KIS_QUOTE_* is preferred, KIS_* is the fallback (required)
  --market <KR|US>       market of the HOT symbols (required)
  --symbols <a,b,c>      initial HOT symbols; US entries are <VENUE>:<TICKER>, e.g. NAS:AAPL
  --lake-root <path>     canonical lake root, e.g. data/lake/canonical (required unless --dry-run)
  --session-date <date>  YYYY-MM-DD; defaults to today in the venue's zone
  --quotes               also hold the KRX order book feed (costs one wire slot per instrument)
                         and commit each instrument's end-of-second book to the quotes dataset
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
    let hot_config = match args.market {
        MarketId::Kr => HotConfig {
            include_quote: args.quotes,
            ..HotConfig::kr()
        },
        MarketId::Us => HotConfig::us(us_venues),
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
                if let FrameOutcome::Control {
                    rejected: Some(subscription),
                    ..
                } = pipeline.on_frame(frame.as_str(), now_ns)?
                    && hot.note_subscribe_rejected(&subscription).is_some()
                {
                    // The feed we were granted is not live. Re-plan is the
                    // lifecycle loop's (S8 D); until then the target set is
                    // corrected so the session stops believing it holds one.
                    let _ = targets_tx.send(hot.targets());
                }
            }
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
    }

    // The socket is gone; close the open second and write what is held rather
    // than losing the tail of the session with the process.
    let now_ns = wall_clock_ns()?;
    pipeline.close_bars_until(now_ns, now_ns)?;
    let units = pipeline.take_ready(now_ns, true)?;
    commit(&mut pipeline, writer.as_mut(), args.dry_run, &units)?;
    let units = pipeline.take_ready_quotes(now_ns, true)?;
    commit_quotes(&mut pipeline, quote_writer.as_mut(), args.dry_run, &units)?;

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

/// Commits the due units, or reports what a dry run would have written.
///
/// A lake failure propagates: a writer that cannot write is data loss, not a
/// gap, and continuing would accumulate a session's bars in memory behind a
/// broken destination.
fn commit(
    pipeline: &mut Pipeline,
    writer: Option<&mut LakeWriter>,
    dry_run: bool,
    units: &[CommitUnit],
) -> Result<(), StreamError> {
    if units.is_empty() {
        return Ok(());
    }
    match (writer, dry_run) {
        (Some(writer), false) => {
            for unit in units {
                let rows = unit.rows();
                // fsync-bound; kept off the reactor thread.
                tokio::task::block_in_place(|| writer.commit(unit))?;
                pipeline.record_commit(rows);
            }
        }
        _ => {
            let rows: usize = units.iter().map(CommitUnit::rows).sum();
            tracing::info!(rows, units = units.len(), "dry-run: bars not committed");
        }
    }
    Ok(())
}

/// [`commit`] for the end-of-second books: the due units are committed, or a
/// dry run reports what it would have written. A lake failure propagates for
/// the same reason.
fn commit_quotes(
    pipeline: &mut Pipeline,
    writer: Option<&mut QuoteWriter>,
    dry_run: bool,
    units: &[QuoteCommitUnit],
) -> Result<(), StreamError> {
    if units.is_empty() {
        return Ok(());
    }
    match (writer, dry_run) {
        (Some(writer), false) => {
            for unit in units {
                let rows = unit.rows();
                // fsync-bound; kept off the reactor thread.
                tokio::task::block_in_place(|| writer.commit(unit))?;
                pipeline.record_quote_commit(rows);
            }
        }
        _ => {
            let rows: usize = units.iter().map(QuoteCommitUnit::rows).sum();
            tracing::info!(
                rows,
                units = units.len(),
                "dry-run: quote rows not committed"
            );
        }
    }
    Ok(())
}
