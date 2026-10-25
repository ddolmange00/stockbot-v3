//! The active packages' data readiness per instrument, as the runner's own
//! scan judges it (`plan/DAT.md` DAT-14, `docs/research/2026-10-08-stage1-readiness.md`
//! §4.2) — `stock-research readiness`.
//!
//! [`probe`] builds what a research run built before its first tick
//! — a fresh state directory with the named packages registered and
//! activated, the runtime and execd services of a `shadow_config.v1`, the
//! runner over its [`RunnerConfig`](crate::composition::runner::RunnerConfig)
//! — boots the runner [`ProbeRequest::lead_ns`] before the probe instant on a
//! scripted clock, and ticks it every [`ProbeRequest::step_ns`] up to the
//! instant. Nothing here derives a capability: the bar store, the daily
//! backfill, the intraday seeds from the lake's minute history, the derived
//! facts (`derive.rs`) and the capability states are the runner's, and each
//! instrument of the configuration is judged by
//! [`ScanRuntime::readiness`](crate::composition::scan::ScanRuntime::readiness)
//! on the view common truth gives of it at the instant — the judgement a
//! decision on that view takes (`scan.rs` "Readiness").
//!
//! # What the instant means
//!
//! The runner is booted, so the view is a **boot view**: the lanes hold what
//! the lake held at the instant (the daily history up to its commit, the
//! intraday seed of the sessions committed whole before it), never a live
//! tape a running runner may also have carried. A probe a few minutes before
//! a regular open judges the state the runner's own pre-open re-seed
//! (`runner.rs` `seed_intraday_due`, 30 minutes before the open) leaves.
//! Capabilities a live tape produces (`SESSION.ACTIVITY`) have no fact
//! before the session's first print, so the scan judges them `MISSING` there
//! — the runner's truth at that instant, reported as such, never filled.
//!
//! The daily history is read **as of the boot instant**: under the commit
//! clock a `bars.v1` month the lake rewrote after the instant reads as
//! nothing knowable at `CURRENT` (`lake_daily.rs`, "A restated history" — the
//! US daily ingest rewrites the month every morning KST, after the previous
//! US pre-open), so the boot reads the newest generation committed by the
//! instant instead (`LakeDailyBackfill::read_as_of_generations`, the probe
//! only). A month whose generation of the instant is no longer on disk is
//! not read and is reported in [`ProbeReport::daily_history`] as not
//! measured, with the reason — its lanes are then not judged as missing data.
//!
//! The lake and the configuration's files are read only; everything written
//! is below [`ProbeRequest::state`], which must not exist yet and which the
//! caller removes. The probe instant must not be after the wall clock: a
//! future instant would judge a lake that has not been written yet as if it
//! were complete.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::market::MarketId;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_domain::time::Pit4;
use stock_runtime::lifecycle::ServiceKind;

use crate::clock_sync::{ClockSyncPolicy, ClockSyncVerdict};
use crate::composition::lake_daily::{AsOfRead, AsOfReads};
use crate::composition::runner::Runner;
use crate::composition::scan::PackageReadiness;
use crate::packages::{self, Member};
use crate::service::{Clock, HostService, Time};
use crate::shadow_config::ShadowConfig;

/// Why a probe could not be carried out.
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    /// The request, a file it names or the state directory is refused.
    #[error("readiness request refused: {0}")]
    Refused(String),
    /// A file could not be read or written.
    #[error("{path}: {error}")]
    Io {
        /// The file.
        path: String,
        /// What failed.
        error: std::io::Error,
    },
    /// The host refused or failed.
    #[error("host: {0}")]
    Host(#[from] crate::service::HostError),
}

/// The result type of this module.
pub type Result<T> = std::result::Result<T, ProbeError>;

/// The report's schema.
pub const REPORT_SCHEMA: &str = "package_readiness.v1";

const ACTOR: &str = "stock-research-readiness";
const NS: i64 = 1_000_000_000;
const DAY: i64 = 86_400 * NS;
/// The scripted clock's synchronization statement (as `research_run.rs`).
const SCRIPT_CLOCK: &str = "readiness-script";
/// The release identity the probe's runner states: provenance only — the
/// probe preregisters no trial and seals no run.
const RELEASE_IDENTITY: &str = "package-readiness-probe";

/// One probe.
#[derive(Clone, Debug)]
pub struct ProbeRequest {
    /// The `shadow_config.v1` the services and the runner are built from.
    pub shadow_config: PathBuf,
    /// Every `strategy.toml` registered.
    pub packages: Vec<PathBuf>,
    /// The active set, `<strategy>@<version>` each.
    pub members: Vec<String>,
    /// Only this market's instruments are judged; `None` = every market.
    pub market: Option<MarketId>,
    /// The probe instant, unix ns.
    pub at_ns: i64,
    /// The boot is this long before the instant.
    pub lead_ns: i64,
    /// The scripted clock's step.
    pub step_ns: i64,
    /// A fresh state directory (must not exist).
    pub state: PathBuf,
    /// The wall clock, unix ns: the instant may not be after it.
    pub wall_ns: i64,
}

/// One instrument's judgement.
#[derive(Clone, Debug, Serialize)]
pub struct InstrumentReadiness {
    /// The instrument id.
    pub instrument: String,
    /// Its market code.
    pub market: String,
    /// Every loaded package, judged on the instrument's view.
    pub packages: Vec<PackageReadiness>,
}

/// `package_readiness.v1`.
#[derive(Clone, Debug, Serialize)]
pub struct ProbeReport {
    /// [`REPORT_SCHEMA`].
    pub schema: String,
    /// sha256 of the configuration's bytes.
    pub shadow_config_sha256: String,
    /// The probe instant, unix ns.
    pub at_ns: i64,
    /// The boot instant, unix ns.
    pub boot_at_ns: i64,
    /// Ticks run from the boot to the instant.
    pub ticks: u32,
    /// The last tick no longer caught a daily feed up (`runner.rs` "Boot"
    /// step 6). `false` = the runner itself would not have decided yet: the
    /// judgements below then read a common truth still short of the boot's
    /// daily facts and are not the runner's decision state.
    pub caught_up: bool,
    /// The packages the scan does not step, with the reason.
    pub packages_not_ready: BTreeMap<String, String>,
    /// The judged market (`None` = all).
    pub market: Option<String>,
    /// One line per instrument of the configuration (of the market), in
    /// instrument order.
    pub instruments: Vec<InstrumentReadiness>,
    /// The daily history months the boot read as of the probe instant rather
    /// than at `CURRENT` — a commit-clock month the lake rewrote after the
    /// instant — or could not read there (`not_measured`: that market's daily
    /// lanes are then not measured at this instant, never missing data).
    /// Absent while empty, so a report without such a month keeps its shape
    /// (module doc, "What the instant means").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub daily_history: Vec<AsOfRead>,
}

fn refused(reason: impl Into<String>) -> ProbeError {
    ProbeError::Refused(reason.into())
}

fn host<T>(result: crate::service::Result<T>) -> Result<T> {
    result.map_err(ProbeError::Host)
}

struct Script(Time);

impl Clock for Script {
    fn sample(&mut self) -> crate::service::Result<Time> {
        Ok(self.0)
    }
}

struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> std::result::Result<i64, DomainError> {
        Ok(self.0)
    }
}

fn script_policy() -> ClockSyncPolicy {
    ClockSyncPolicy {
        servers: vec![SCRIPT_CLOCK.to_owned()],
        timeout_ns: 1_000_000,
        max_rtt_ns: 1_000_000,
        skew_budget_ns: 1_000,
        max_age_ns: i64::MAX,
    }
}

fn synchronized(now: Time) -> ClockSyncVerdict {
    ClockSyncVerdict {
        source: SCRIPT_CLOCK.to_owned(),
        offset_ns: 0,
        rtt_ns: 1,
        measured_mono_ns: now.monotonic_ns,
        measured_unix_ns: now.unix_ns,
    }
}

/// Every frame both services committed, moved to the other and acknowledged
/// (as `research_run.rs`).
fn pump(runtime: &mut HostService, execd: &mut HostService, now: Time) -> Result<()> {
    for _ in 0..256 {
        let mut moved = false;
        for frame in host(runtime.replay(now))? {
            moved = true;
            if let Some(ack) = host(execd.receive_frame(frame, now))? {
                host(runtime.receive_frame(ack, now))?;
            }
        }
        for frame in host(execd.replay(now))? {
            moved = true;
            if let Some(ack) = host(runtime.receive_frame(frame, now))? {
                host(execd.receive_frame(ack, now))?;
            }
        }
        if !moved {
            return Ok(());
        }
    }
    Err(refused("execution frames never settled"))
}

fn check(request: &ProbeRequest) -> Result<()> {
    if request.state.exists() {
        return Err(refused(format!(
            "{} exists already",
            request.state.display()
        )));
    }
    if request.at_ns > request.wall_ns {
        return Err(refused(
            "the probe instant is after the wall clock: the lake of a future instant is not written yet",
        ));
    }
    if request.lead_ns <= 0 || request.step_ns <= 0 || request.step_ns > request.lead_ns {
        return Err(refused("0 < step <= lead"));
    }
    if request.packages.is_empty() || request.members.is_empty() {
        return Err(refused("name at least one package and one active member"));
    }
    Ok(())
}

/// Boots the runner before `request.at_ns`, ticks it up to the instant and
/// judges every instrument of the configuration (module doc).
pub fn probe(request: &ProbeRequest) -> Result<ProbeReport> {
    check(request)?;
    let bytes = fs::read(&request.shadow_config).map_err(|error| ProbeError::Io {
        path: request.shadow_config.display().to_string(),
        error,
    })?;
    let sha256 = hex::encode(Sha256::digest(&bytes));
    let state = &request.state;
    fs::create_dir_all(state).map_err(|error| ProbeError::Io {
        path: state.display().to_string(),
        error,
    })?;
    let boot_at = request.at_ns - request.lead_ns;
    let time = |unix_ns: i64| Time {
        monotonic_ns: unix_ns - boot_at + NS,
        unix_ns,
    };

    // What `stockctl deploy init` and `stockctl packages register/activate`
    // leave behind, as `research_run.rs` builds it.
    sqlite::open_with_wal_at(
        &state.join(packages::RUNTIME_DATABASE),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
        boot_at - 60 * NS,
        LeasePolicy::DEFAULT,
    )
    .and_then(|mut db| db.release_lease())
    .map_err(|error| refused(format!("runtime.sqlite: {error}")))?;
    packages::register(state, &request.packages, &At(boot_at - 50 * NS), ACTOR)
        .map_err(|error| refused(format!("packages register: {error}")))?;
    let members = request
        .members
        .iter()
        .map(|member| Member::parse(member))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| refused(format!("packages: {error}")))?;
    packages::activate(state, &members, 0, &At(boot_at - 40 * NS), ACTOR)
        .map_err(|error| refused(format!("packages activate: {error}")))?;

    let now = time(boot_at);
    let mut execd = host(HostService::open(
        state,
        ServiceKind::Execd,
        ACTOR,
        now,
        LeasePolicy::DEFAULT,
        DAY,
    ))?;
    let mut runtime = host(HostService::open(
        state,
        ServiceKind::Runtime,
        ACTOR,
        now,
        LeasePolicy::DEFAULT,
        DAY,
    ))?;
    runtime.note_clock_sync(Ok(synchronized(now)), &script_policy(), now);
    let hello_runtime = host(runtime.begin_connection(now))?;
    let hello_execd = host(execd.begin_connection(now))?;
    host(runtime.receive_frame(hello_execd, now))?;
    host(execd.receive_frame(hello_runtime, now))?;

    let config = host(ShadowConfig::load(&request.shadow_config, &sha256))?;
    host(config.initialize_accounts(&mut runtime, now))?;
    let mut runner_config = host(config.runner_config(RELEASE_IDENTITY, now))?;
    // The history as it stood at the boot instant, not as the lake was
    // rewritten since (module doc, "What the instant means").
    let as_of: AsOfReads = AsOfReads::default();
    if let Some(daily) = runner_config.daily.as_mut() {
        daily.read_as_of_generations(as_of.clone());
    }
    let budget = config.budget();
    let markets = config.instrument_markets();
    let mut runner = host(Runner::boot(&mut runtime, runner_config, now))?;
    runner.place_instruments(markets.clone());

    let mut clock = Script(now);
    let mut at = boot_at;
    let mut ticks = 0_u32;
    let mut last_sync = boot_at;
    let caught_up = loop {
        let now = time(at);
        clock.0 = now;
        if at - last_sync >= 60 * NS {
            runtime.note_clock_sync(Ok(synchronized(now)), &script_policy(), now);
            last_sync = at;
        }
        let tick = host(runner.tick(&mut runtime, &mut clock, budget))?;
        pump(&mut runtime, &mut execd, now)?;
        ticks += 1;
        if at >= request.at_ns {
            break !tick.catching_up;
        }
        at = (at + request.step_ns).min(request.at_ns);
    };

    let pit = Pit4::new(request.at_ns, request.at_ns, request.at_ns, request.at_ns)
        .map_err(|error| refused(format!("probe instant: {error}")))?;
    let truth = runner.truth();
    let mut instruments = Vec::new();
    for (instrument, market) in &markets {
        if request.market.is_some_and(|wanted| wanted != *market) {
            continue;
        }
        let view = truth
            .view(*market, instrument, 0, request.at_ns)
            .map_err(|error| refused(format!("{instrument}: view: {error}")))?;
        instruments.push(InstrumentReadiness {
            instrument: instrument.clone(),
            market: market.code().to_owned(),
            packages: runner.scan().readiness(&view, runner.bars(), pit),
        });
    }
    Ok(ProbeReport {
        schema: REPORT_SCHEMA.to_owned(),
        shadow_config_sha256: sha256,
        at_ns: request.at_ns,
        boot_at_ns: boot_at,
        ticks,
        caught_up,
        packages_not_ready: runner.scan().not_ready().clone(),
        market: request.market.map(|market| market.code().to_owned()),
        instruments,
        daily_history: as_of
            .lock()
            .map(|reads| {
                reads
                    .iter()
                    .filter(|read| {
                        request
                            .market
                            .is_none_or(|wanted| wanted.code() == read.market)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// The state directory a probe leaves, removed (the caller's last step).
pub fn remove_state(state: &Path) -> std::io::Result<()> {
    if state.exists() {
        fs::remove_dir_all(state)
    } else {
        Ok(())
    }
}
