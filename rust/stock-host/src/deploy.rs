//! `stockctl deploy init <operator.toml>` — the Shadow deployment's files from
//! one operator file, each loaded back through the loader that will read it.
//!
//! A Shadow cutover needs five documents that pin one another: the runtime's
//! boot document (`composition::boot`, whose `runtime` part pins the digests
//! of its own provider registry, fault profile and calendar), the
//! `shadow_config.v1` both execution services read (pinning the boot
//! document's digest), the `host_deployment.v1` manifest (naming the
//! `ReleaseBundle`), and the two `stockctl.toml` files the supervisor starts
//! the platform with (pinning the shadow config's digest). Written by hand
//! they drift; here they are rendered from one input and then verified:
//!
//! 1. **Packages.** Every strategy source the operator names is compiled
//!    under `packages::context` — what `stockctl packages register` will do.
//!    Their `data_contract` is what the boot binds (below), and their bar
//!    warmups are the bar store's depths in the rehearsal (step 6).
//! 2. **Bindings, derived.** Per market the operator deploys, one route per
//!    capability, `<market>-<suffix>` (`kr-s1`, `us-d1`, `kr-structure-zones`):
//!    * `OHLCV.S1` always — the collector's prints the tail follows;
//!    * `OHLCV.M1` when the operator states it (`[capabilities."OHLCV.M1"]`,
//!      the tiered tape): the collector runs its REST minute tape
//!      (`--rest-tape`, token cache = `paths.authority_root`, the Python quote
//!      client's `data/state`), a second tail (`timeframe = "M1"`) follows
//!      `bars_rest`, and the bar lanes take that tape (`bar_lanes.source =
//!      "M1"`) — every HOT instrument's lanes and session activity from one
//!      tape, whichever of them hold a socket slot — in the markets of
//!      [`MINUTE_LANE_MARKETS`] (KR and, since lead 6e 2026-10-14 decision 3,
//!      US: a US name off the socket's 40 slots had no `M1` at all; a US REST
//!      minute is the exchange prints, the socket's basis, and its quality the
//!      prices' since lead 46 2026-10-13, so it passes the capability gate as a
//!      KR minute does). In a minute lane market the lanes' routes and
//!      `SESSION.ACTIVITY` are registered under the minute tape's provider —
//!      the one their facts carry — and elsewhere under the provider the
//!      operator states. SB-47 (lead 46, 2026-10-13, decision (ii)): outside
//!      the minute lane markets (none deployed now) `OHLCV.M1` is the lane
//!      rolled from the prints — registered under the prints' provider,
//!      declared among the lane timeframes, with no minute tail (a REST minute
//!      on the same route would latch a conflict with it);
//!      With it, `[collector] ranks` adds the ranking polls (`--ranks`, lake
//!      `rank_snap.v1`) the intraday momentum discovery reads; a deployed package
//!      of that rule without them is refused (`S11_RANKS_NOT_CONFIGURED`); and
//!      the tape runs on both quote keys (`--tape-keys 2`, a tape per key, the
//!      targets split by a stable hash — decision e, lead 6e 2026-10-14) unless
//!      `[collector] tape_keys = 1` keeps it on the first;
//!    * every other intraday `OHLCV.<TF>` a package declares, as a bar lane
//!      rolled up from `S1` (`REGULAR_ONLY`);
//!    * `OHLCV.D1` when a package declares it or any daily-derived fact is
//!      bound (the daily feed and backfill), `OHLCV.W1` when a package
//!      declares it or the zones or the confluence bands are derived (the
//!      weekly lane);
//!    * every capability a package declares that the host derives
//!      (`derive::DERIVED_CAPABILITIES`, `derive_acc::DERIVED_CAPABILITIES`),
//!      and `FEATURE.atr_14`, which no package declares and the host's own
//!      discovery planner (scenario inputs) and position manager (trail)
//!      read.
//!
//!    A declared capability nothing produces is bound to nothing and reported
//!    — the package stays `DATA_NOT_READY` on it, which is the honest state.
//!    The operator states each bound capability's provider, freshness and
//!    route semantics once (`[capabilities."<id>"]`, mirrored to every
//!    market) and each provider's budget and fault row (`[providers.<id>]`):
//!    none of these has a value in the spec, so none is defaulted.
//! 3. **Calendar.** The KR table is the operator's calendar file (the
//!    `exchange_calendars` export, `stockbot_io.jobs.export_calendar`:
//!    `{"kr","us","kr_early_closes","us_early_closes"}`, optionally
//!    `"kr_session_hours"` and the exporter's `"source_revisions"`) over the
//!    stated range, which must reach back to the Monday of the earliest KR
//!    `daily_history_from` — the daily backfill and the weekly lane refuse a
//!    day the table does not hold. A KR special session the export kept on
//!    the standard grid (`kr_standard_grid_days`) that is still to come is
//!    warned about (its phases would be the standard ones). US runs on the
//!    NYSE rule: the collector's `--calendar` reader takes a boot calendar
//!    with no US table, so the file's US days and early closes are checked
//!    against the rule instead, and any disagreement refuses.
//! 4. **Universe, from the lake.** Instrument ids are the lake's raw tickers.
//!    A market's universe is either every id with a committed `D1` row from
//!    its `daily_history_from` through the last session before today
//!    (`LAKE_D1`), or the members of a `stockbot_universe.v1` file, each of
//!    which must have such a row — an id the lake does not hold (a prefixed
//!    `KRX:005930` included) is refused. A KR member is a company share: an
//!    instrument the committed KR symbol master states to be an ETF or ETN at
//!    its latest `D1` row leaves the universe, warned `NOT_COMMON:<class>`; one
//!    whose class is not read stays as before, warned `CLASS_NOT_READ:<why>`
//!    (`kr_class_rule`, `STRATEGY.md` §2). A benchmark (`benchmarks.v1.json`) is
//!    context, never a universe member, and is named for every market
//!    deployed whatever the packages derive (the KR regime and vol axes, the
//!    KR exit regime and the S04 grade read it; `BENCHMARK.MA50_MA200`
//!    refuses a market the file names none for). Every row of the range must fall on an
//!    open day of its market's calendar; an open day with no row at all is
//!    reported as a lake hole, and rows labelled off their session's regular
//!    open (read by their session date) are counted in a warning. A `FILE`
//!    path naming a folder of versions (the US universe's,
//!    `crate::us_universe`) reads the version valid on the session the
//!    deployment trades next (`us_universe::latest_valid`). Every instrument
//!    the target holds an open lot of (`<state_dir>/runtime.sqlite`,
//!    `open_positions`, read-only) stays in the universe whatever the file
//!    says, each one reported: its protective exit is the runner's to manage —
//!    a US one on the venue the running deployment's `us_venues.json` gives it.
//!    The regime basis table (`paths.regime_basis`, else the repository's
//!    `python/stockbot_io/universe/regime_basis.v1.json` when it exists;
//!    `composition/regime_basis.rs`) is checked and written into the shadow
//!    config with its sha256; its KR basis must be the KR benchmark, and a
//!    deployed market's basis the lake holds fewer than 264 `D1` rows of, or
//!    whose vol target is not measured, is warned. The setup packages'
//!    capital priority table (`paths.setup_priority`, else the repository's
//!    `strategies/capital/setup_priority.v1.json`;
//!    `composition/setup_priority.rs`, `plan/impl/STR-31-setups.md` §5) is
//!    checked and written into the shadow config with its sha256 whenever a
//!    package requires `STRUCTURE.SETUPS` — such a deployment refuses without
//!    it; a deployed setup package the table ranks no pair of, and a row of a
//!    deployed package measured under another stop-width cap or PM axis (read
//!    as no row, `priority_row_missing`), are warned.
//!    **The morning refresh** (C1-4, lead 46 2026-10-13, option (B)): the
//!    universe is resolved at each `deploy init`, so the morning chain runs it
//!    before the runner's restart and a name listed, or over the floor, since
//!    the last one joins then. Same inputs, same files: every pinned document
//!    is a function of the operator file, the lake, the calendar and the
//!    session it reads through — no instant in them — and each market's
//!    session is written as `runner.universe_as_of` (a ranked name outside the
//!    universe is `NOT_IN_DEPLOYED_UNIVERSE:<that session>`). Beside them
//!    [`UNIVERSE_DIFF_FILE`] (not pinned) states every instrument added to or
//!    removed from each market's universe against the shadow config the
//!    output directory held before, with its cause, and the digest of the
//!    shadow config written: a runner that did not restart onto it reports
//!    `UNIVERSE_REFRESH_PENDING` (`composition::runner`).
//!    **Staged** (`deploy init --stage`, lead 46 ↔ 33 2026-10-13): the same
//!    files, byte for byte — every path inside them the output directory's,
//!    where they will run from — are written to `staged.tmp` below the output
//!    directory instead and loaded from there (the shadow config with the
//!    staged boot document, `ShadowConfig::load_staged`); once every loader
//!    and the rehearsal took them, [`STAGE_MANIFEST_FILE`] is written (each
//!    file's sha256, `base` = the live file's sha256 when staged or null,
//!    `removes` = live documents the new set lacks), the output directory
//!    receives the diff (a runner on the files in place reports
//!    `UNIVERSE_REFRESH_PENDING` against the staged shadow config) and
//!    `staged.tmp` replaces [`STAGE_DIR`] whole. [`promote`] (`stockctl deploy
//!    promote`, the restart script's step between the stop and the boot)
//!    refuses unless every staged file and every live one still matches the
//!    manifest (an install or a hand edit since is a `base` mismatch), backs
//!    the live set up to `promote-backup/<run id>/`, swaps each file in
//!    (`<name>.promote-tmp` renamed over it), checks every live file against
//!    the manifest and on any failure restores the whole set from the backup;
//!    a promoted stage is renamed `promoted-<run id>`, never promoted twice. A
//!    refused restart promotes nothing.
//! 5. **Written, then loaded.** `boot.json` → `BootInputs::load` and the
//!    collector's `schedule::calendars_from_boot`, `shadow_config.json` →
//!    `ShadowConfig::load`, `host_deployment.json` → `Deployment::load`,
//!    `us_venues.json` → the collector's `load_us_venues`, both `stockctl`
//!    files → `supervisor::config::Config::parse`.
//! 6. **Rehearsal.** In a scratch state directory (removed afterwards): a
//!    `runtime.sqlite` as a clean stop leaves it, the packages registered and
//!    activated through `packages::{register, activate}`, the accounts opened
//!    and `Runner::boot` over the real lake — the daily backfill, the weekly
//!    roll-up and the derivation's depth checks included. A failed runtime
//!    boot leaves its writer lease held, so this is where a bad deployment is
//!    refused, not at the cutover.
//!
//! With a `[broker_view]` table the Shadow `stockctl.toml` also supervises the
//! Toss account reader (`stock-broker-view.exe --repo-root <paths.repo>
//! --env-file … --salt-file … --account-seq … --token-cache-dir …`): GET-only,
//! into `<repo>/data/state/toss_account.sqlite`, the store the desk's account
//! page reads. Its env and salt paths pass through like the collector's; its
//! token cache directory (`[broker_view] token_cache_dir`, else
//! `<repo>/data/state/toss_token`) is always stated, and every `[[live]]`
//! account must name the same one (re-audit 3).
//!
//! With `[[paper]]` tables (`shadow_config::PaperVenueDecl`, one per KIS
//! 모의투자 account, every key required, `token_cache_dir` and
//! `buying_power_probe` included) the shadow config carries them as its
//! `paper` list, which execd alone opens; without them the `paper` key is not
//! written and the files are the Shadow deployment's, byte for byte. A paper
//! deployment's execd holds broker credentials, so `[[paper]]` is refused
//! unless `[deployment]` states `execd_has_broker_credentials = true` and
//! `isolated_service_identity = true` — caught here, before a deploy; execd
//! itself would open no paper venue without the identity (each `DISABLED`,
//! `PAPER_ISOLATION_REQUIRED`) and run Shadow. The one alternative is
//! 대표님's `paper_identity_exemption = { approved_by, decided_on }`: execd
//! holds the paper venues' keys as the runtime's own user, `isolated_service_identity`
//! and `execd_has_broker_credentials` both `false` (the latter states every
//! other credential, which the exemption never covers), warned on every
//! generation (without `[[paper]]` it is recorded and exempts nothing). A paper deployment's
//! `stock-execd.exe` must also be the `kis-paper-order` build
//! ([`PAPER_EXECD_BUILD`], warned on every generation): a default build
//! disables every paper venue (`PAPER_ORDER_FEATURE_ABSENT`). This generator
//! starts no process, so it cannot ask the binary which build it is.
//!
//! With `[[live]]` tables (`live_config::LiveVenueDecl`, one per Toss live
//! account, every key required) the shadow config carries them as its `live`
//! list and the human pipe serves each live account after the paper ones (its
//! kill, pause and `LIVE_ENABLE` are its own); without them nothing changes.
//! A live account's execd holds Toss credentials, so `[[live]]` is refused
//! unless `[deployment]` states `execd_has_broker_credentials = true` and
//! `isolated_service_identity = true` — the paper identity exemption never
//! covers live keys — or 정민님's same-principal release
//! (`live_same_principal = { approved_by, decided_on }`, 2026-10-25,
//! `safety::LiveSamePrincipal`, [`live_identity`]): the live execd then runs as
//! the runtime's own user (`identities.live_execd_sid` = `runtime_sid`), still
//! its own process with no paper key, spawned by stockctl (`[live_execd]` names
//! no task) and no task file is written; the release goes into
//! `host_deployment.json` and onto every live declaration (`same_principal`, in
//! its digest), so an ON given under the other shape reads OFF. Declaring a live account turns nothing on: each stays
//! `OFF` until 정민님's `LIVE_ENABLE`, and its execd must be the
//! [`LIVE_EXECD_BUILD`] (warned on every generation). The Shadow `stockctl.toml`
//! then also supervises the live execd (`[live_execd]`: `stock-execd-live.exe
//! --execd-role live` in `<state_dir>/live-execd`, [`LIVE_EXECD_STATE_DIR`],
//! on the pipe `<pipe_namespace>-live` under `identities.live_execd_sid`), and
//! the runtime opens its second link to it (`--live-pipe`, `--live-execd-sid`).
//! The first boot's file has neither.
//!
//! Execd itself — the Shadow venues' and the paper venues' — runs in its own
//! state directory in both files, `<state_dir>/paper-execd`
//! ([`PAPER_EXECD_STATE_DIR`], `stockctl.toml` `execd_state_dir`), with its
//! own authority root there and the runtime's directory read only
//! (`--shared-state <state_dir>`): an isolated paper execd's account is given
//! write there, never in `<state_dir>` (item A, lead 6e 2026-10-14). It refuses
//! to start while its execution file still lies in `<state_dir>`
//! ([`EXECD_STATE_NOT_MOVED`]); readers find it through [`execd_state_dir`].
//!
//! With `isolated_service_identity = true` (`[[live]]` forces it) that execd
//! runs as its own Windows account (owner decision 7, 2026-10-15: live ON
//! keeps paper): `identities.execd_sid` must then be that account's SID,
//! declared at install ([`paper_execd_identity`]); the Shadow `stockctl.toml`
//! carries `[execd_task]` (stockctl adopts execd through
//! [`PAPER_EXECD_TASK`] rather than spawning it), [`PAPER_EXECD_TASK_FILE`] is
//! written for its one registration, and `host_deployment.json` pins
//! `paper_identity` (`cutover::PaperIdentityPin`). The first boot's file spawns
//! execd as before. Without the isolation none of this is written and execd is
//! spawned exactly as before.
//!
//! Nothing here starts a process, opens a socket or reads the collector's,
//! the account reader's or a paper account's env file (their paths are passed
//! through). Nothing is
//! written outside the output directory and the scratch directory.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Days, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stock_data::calendar::{
    MarketCalendar, TradingDaySet, TradingDayVerdict, UsRuleCalendar, local_datetime, market_tz,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, LAKE_CANONICAL, bars_partition};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money};
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_domain::time::Clock;
use stock_lake::d1_session::SessionReport;
use stock_provider::orchestrator::registry::ProviderRegistry;
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lifecycle::ServiceKind;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};
use stock_stream::pipeline::{BARS_DATASET, read_committed_bars};
use stock_symbol::{InstrumentClass, Resolution, ResolveQuery, Resolver};

use crate::composition::forecast_inputs::RegimeReading;
use crate::composition::lake_daily::{DailyLabel, OffOpenLabels, daily_fact_labelled};
use crate::composition::plan::BasisEvidence;
use crate::composition::regime_basis::RegimeBasisTable;
use crate::composition::runner::Runner;
use crate::composition::runner_inputs::SYMBOL_PROVIDER;
use crate::composition::setup_priority::SetupPriorityTable;
use crate::composition::{
    BootDocument, BootInputs, CalendarInput, KrCalendarInput, at_market_scale, derive, derive_acc,
    derive_grade, session_revision,
};
use crate::cutover::Deployment;
use crate::packages::{self, Member};
use crate::service::{HostService, Time};
use crate::shadow_config::ShadowConfig;
use crate::supervisor::config::Config;

/// The stage slot below the output directory (module doc, step 4, "Staged").
pub const STAGE_DIR: &str = "staged";
/// Where a stage is written before it replaces [`STAGE_DIR`].
pub const STAGE_TMP_DIR: &str = "staged.tmp";
/// The manifest of a stage.
pub const STAGE_MANIFEST_FILE: &str = "stage_manifest.json";
/// Its schema id.
pub const STAGE_MANIFEST_SCHEMA: &str = "deploy_stage.v1";

/// The universe diff `deploy init` writes beside the documents (module doc, step 4, "The
/// morning refresh"); not pinned by any of them.
pub const UNIVERSE_DIFF_FILE: &str = "universe_diff.json";
/// Its schema id.
pub const UNIVERSE_DIFF_SCHEMA: &str = "universe_diff.v1";

/// An instrument that joined or left a market's universe against the shadow config the output
/// directory held before `deploy init`, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UniverseChange {
    /// `KR` | `US`.
    pub market: String,
    /// The lake's raw ticker.
    pub instrument_id: String,
    /// Added: `NEW_IN_SOURCE:<source>` · `HELD_LOT` (kept for an open lot). Removed:
    /// `NOT_COMMON:<class>` (the KR class rule) · `LAKE_D1_LAST:<day>` (no row from the
    /// window's first day) · `NO_D1_ROW_IN_RANGE` · `BENCHMARK` · `NOT_IN_SOURCE:<source>` ·
    /// `MARKET_NOT_DEPLOYED`.
    pub cause: String,
}

/// What `deploy init` changed of the universes (module doc, "The morning refresh").
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct UniverseDiff {
    /// The digest of the shadow config the output directory held before; `None` = none was there.
    pub previous_shadow_config_sha256: Option<String>,
    /// Why the previous shadow config could not be read (every instrument is then compared
    /// against nothing and listed as added); `None` = read, or none was there.
    pub previous_unreadable: Option<String>,
    /// Instruments added, by market then id.
    pub added: Vec<UniverseChange>,
    /// Instruments removed, by market then id.
    pub removed: Vec<UniverseChange>,
}

/// Schema id of the operator file.
pub const OPERATOR_SCHEMA: &str = "stock_deploy_operator.v1";

/// The files written, by name, below the output directory.
pub const BOOT_FILE: &str = "boot.json";
pub const SHADOW_CONFIG_FILE: &str = "shadow_config.json";
pub const DEPLOYMENT_FILE: &str = "host_deployment.json";
pub const STOCKCTL_FILE: &str = "stockctl.toml";
pub const FIRST_BOOT_FILE: &str = "stockctl.first-boot.toml";
pub const US_VENUES_FILE: &str = "us_venues.json";

const PRINTS: &str = "OHLCV.S1";
/// The REST minute tape's bars (module doc, step 2).
const MINUTES: &str = "OHLCV.M1";
/// The ranking lists `[collector] ranks` may name: the ones lake `rank_snap.v1` records
/// (`stock_stream::ranks`, the intraday momentum discovery's source).
pub const COLLECTOR_RANK_LISTS: [&str; 4] = ["VOLUME", "FLUCT", "US_UP", "US_AMOUNT"];
/// `[collector] ranks` names a list outside [`COLLECTOR_RANK_LISTS`], or one twice.
pub const COLLECTOR_RANK_LIST_INVALID: &str = "COLLECTOR_RANK_LIST_INVALID";
/// `[collector] ranks` without the REST tape (`[capabilities."OHLCV.M1"]`) the polls run beside.
pub const COLLECTOR_RANKS_WITHOUT_REST_TAPE: &str = "COLLECTOR_RANKS_WITHOUT_REST_TAPE";
/// A deployed package discovers with the intraday momentum rule (`S11`) and `[collector] ranks`
/// names no list: its discovery would read no ranking and starve without saying so.
pub const S11_RANKS_NOT_CONFIGURED: &str = "S11_RANKS_NOT_CONFIGURED";
/// The app keys the REST tape runs on when `[collector] tape_keys` is absent: both quote keys
/// (decision e, lead 6e 2026-10-14 — the second key's budget doubles the minutes polled).
pub const DEFAULT_TAPE_KEYS: u8 = 2;
/// `[collector] tape_keys` is neither 1 nor 2.
pub const COLLECTOR_TAPE_KEYS_INVALID: &str = "COLLECTOR_TAPE_KEYS_INVALID";
/// `[collector] tape_keys` without the REST tape (`[capabilities."OHLCV.M1"]`) it splits.
pub const COLLECTOR_TAPE_KEYS_WITHOUT_REST_TAPE: &str = "COLLECTOR_TAPE_KEYS_WITHOUT_REST_TAPE";
/// Markets whose bar lanes take the REST minute tape when it is bound
/// (module doc, step 2): both, US since lead 6e 2026-10-14 (decision 3 — the same depth
/// as KR: every demanded US name's lanes from the tape, the socket's 40 slots or not).
pub const MINUTE_LANE_MARKETS: [MarketId; 2] = [MarketId::Kr, MarketId::Us];
const DAILY: &str = "OHLCV.D1";
const WEEKLY: &str = "OHLCV.W1";
const UNIVERSE_SCHEMA: &str = "stockbot_universe.v1";
const BENCHMARKS_SCHEMA: &str = "stockbot_benchmarks.v1";
/// How far back the last session before today is looked for — the runner's
/// own bound (`shadow_config.rs` `SESSION_SEARCH_DAYS`).
const SESSION_SEARCH_DAYS: u64 = 14;
/// A listing in a refusal or a warning names at most this many items.
const LISTED: usize = 10;
/// Warn when the calendar ends within this many days of today: a quarter, so
/// the next export (a coming special session's table, `export_calendar`) and a
/// redeploy fit before sessions turn `CALENDAR_UNKNOWN`.
pub const CALENDAR_HORIZON_DAYS: u64 = 90;

/// The Shadow venue's declared `[U]` inputs, as `shadow_config.rs` states
/// them (module doc example; `STRATEGY.md` §15): one share lots, no added
/// latency, the stress profile ×2 spread / ÷2 liquidity / ×2 latency with a
/// 0.1 % adverse move, and the Shadow book's routing.
const VENUE_LOT_SIZE: i64 = 1;
const VENUE_STRESS_MULT_PPM: i64 = 2_000_000;
const VENUE_ADVERSE_MOVE_PPM: i64 = 1_000;
const SHADOW_CANO: &str = "SHADOW-BOOK";
const SHADOW_PRODUCT_CODE: &str = "01";

/// Why the generator refused. Nothing is left half-written: the files are
/// rendered and checked before the first one is written, and a loader that
/// refuses afterwards names the file it refused.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct DeployError(String);

type Result<T> = std::result::Result<T, DeployError>;

fn refuse(message: impl Into<String>) -> DeployError {
    DeployError(message.into())
}

fn listed<T: std::fmt::Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|item| item.to_string()).collect();
    let shown = items
        .iter()
        .take(LISTED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > LISTED {
        format!("{shown}, … ({} in all)", items.len())
    } else {
        shown
    }
}

// ── the operator file ────────────────────────────────────────────────────────

/// `stock_deploy_operator.v1` (README "Monday cutover"). Every key is required
/// unless marked optional; an unknown key is refused.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorFile {
    pub schema: String,
    pub paths: PathsDecl,
    pub calendar: CalendarDecl,
    pub boot: BootDecl,
    pub runner: RunnerDecl,
    /// `KR` and/or `US`.
    pub markets: BTreeMap<String, MarketDecl>,
    pub providers: BTreeMap<String, ProviderDecl>,
    pub capabilities: BTreeMap<String, CapabilityDecl>,
    pub identities: IdentitiesDecl,
    pub deployment: DeploymentDecl,
    #[serde(default)]
    pub supervisor: SupervisorDecl,
    /// The Toss account reader; absent = not supervised.
    #[serde(default)]
    pub broker_view: Option<BrokerViewDecl>,
    /// `[[paper]]`: the KIS 모의투자 accounts execd sends `PAPER` orders to,
    /// written to the shadow config's `paper` list; absent = none (module doc).
    #[serde(default)]
    pub paper: Vec<crate::shadow_config::PaperVenueDecl>,
    /// `[[live]]`: the Toss live accounts (`crate::live_config`), written to
    /// the shadow config's `live` list; absent = none (module doc).
    #[serde(default)]
    pub live: Vec<crate::live_config::LiveVenueDecl>,
    /// `[collector]`: what the supervised collector runs beyond what the
    /// capabilities imply; absent = nothing more.
    #[serde(default)]
    pub collector: CollectorDecl,
}

/// `[collector]` (lead 46 2026-10-13).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectorDecl {
    /// The ranking lists the collector polls (`--ranks`, lake `rank_snap.v1`), each of
    /// [`COLLECTOR_RANK_LISTS`] at most once: the intraday momentum discovery reads them.
    /// They run beside the REST tape, so they need `[capabilities."OHLCV.M1"]`. Absent =
    /// none, refused when a deployed package discovers with the momentum rule.
    #[serde(default)]
    pub ranks: Vec<String>,
    /// The app keys the REST tape runs on (`--tape-keys`): 2 = a tape per quote key, the
    /// targets split by a stable hash, the second beside that key's book, VI and ranking
    /// polls; 1 = the first key only. Absent = [`DEFAULT_TAPE_KEYS`]. The collector runs one
    /// tape when its env file holds one key, and says so (`tape_keys` in its health). Needs
    /// the REST tape.
    #[serde(default)]
    pub tape_keys: Option<u8>,
}

/// `[broker_view]`: the Toss account reader's credentials, by path.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerViewDecl {
    /// The dedicated Toss env file (exactly `TOSS_CLIENT_ID`,
    /// `TOSS_CLIENT_SECRET`); passed through, never read here.
    pub env_file: PathBuf,
    /// The pseudonymisation salt file; passed through, never read here.
    pub salt_file: PathBuf,
    /// Toss `accountSeq`. Absent = 1.
    #[serde(default)]
    pub account_seq: Option<u32>,
    /// The token cache directory the reader is started with (`--token-cache-dir`,
    /// always rendered — [`broker_view_token_cache`]); absent = its own default,
    /// `<paths.repo>/`[`BROKER_VIEW_TOKEN_CACHE_REL`]. Every `[[live]]` account names
    /// this one (re-audit 3).
    #[serde(default)]
    pub token_cache_dir: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathsDecl {
    /// The repository the retired Python deployment lives in: `legacy_root`.
    pub repo: PathBuf,
    /// Where `stockctl.exe`, `stock-runtime.exe`, `stock-execd.exe`,
    /// `stock-surface.exe`, `stock-human.exe` and `stock-stream.exe` are.
    pub install_dir: PathBuf,
    /// The services' state directory (the SQLite home).
    pub state_dir: PathBuf,
    /// Where the Python fence reads the authority marker (`<repo>/data/state`).
    pub authority_root: PathBuf,
    pub lake_root: PathBuf,
    pub output_dir: PathBuf,
    /// The `ReleaseBundle` manifest `release_bundle` wrote.
    pub release_bundle: PathBuf,
    /// The calendar export (`{"kr","us","kr_early_closes","us_early_closes"}`).
    pub calendar: PathBuf,
    /// `stockbot_benchmarks.v1`.
    pub benchmarks: PathBuf,
    /// Where the `acc_inputs.v1` snapshots are written
    /// (`python/stockbot_io/jobs/ingest_acc_inputs.py --out-dir`): required
    /// when a package declares `HIDDEN_GEM.GRADE` or `THESIS.INVALIDATION`,
    /// which the host then derives from them (`composition/acc_inputs.rs`);
    /// passed through whenever named, since the A11 disclosure gate reads it
    /// (`composition/disclosure.rs`). It may not exist yet.
    #[serde(default)]
    pub acc_inputs: Option<PathBuf>,
    /// The analysis lake (`<repo>/data/lake/analysis`) whose
    /// `instrument_reference` rows give the S04 grade its sector membership
    /// and market caps (`composition/derive_reference.rs`); passed through as
    /// `runner.derivations.analysis_lake`, and only when named — a shadow
    /// config without it is the one an earlier build parses. It may not
    /// exist yet.
    #[serde(default)]
    pub analysis_lake: Option<PathBuf>,
    /// The features lake (`<repo>/data/lake/features`) whose DAT-24
    /// instrument-scope sets — `kr_status`, the screeners' input tags — the
    /// runner reads (`composition/runner_inputs.rs`); passed through as
    /// `runner.derivations.features_lake`, and only when named. Without it
    /// KR new risk is refused `DESIGNATION_UNKNOWN` (A16). It may not exist
    /// yet.
    #[serde(default)]
    pub features_lake: Option<PathBuf>,
    /// The regime basis table (`stockbot_regime_basis.v1`,
    /// `composition/regime_basis.rs`): the KR basis, the US sector →
    /// `SPY`/`QQQ` table and the per-basis vol targets of the §5-3
    /// `regime_mult` and `vol_mult`. Absent = the repository's
    /// (`<repo>/python/stockbot_io/universe/regime_basis.v1.json`), read when
    /// it exists. Written into the shadow config with its sha256
    /// (`runner.derivations.regime_basis`); a named file that does not load
    /// refuses.
    #[serde(default)]
    pub regime_basis: Option<PathBuf>,
    /// The setup packages' capital priority table
    /// (`stockbot_setup_priority.v1`, `composition/setup_priority.rs`,
    /// `plan/impl/STR-31-setups.md` §5): each runner pair's rank, ranking
    /// value and concurrency cap in its package. Absent = the repository's
    /// (`<repo>/strategies/capital/setup_priority.v1.json`). Read only when a
    /// package requires `STRUCTURE.SETUPS` — then required — and written into
    /// the shadow config with its sha256 (`runner.derivations.setup_priority`).
    #[serde(default)]
    pub setup_priority: Option<PathBuf>,
    /// The collector's `--env-file`; passed through, never read.
    pub collector_env_file: PathBuf,
    /// The strategy sources to register and activate.
    pub packages: Vec<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarDecl {
    /// First and last day the calendar file answers for (quoted ISO dates).
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub kr_revision: String,
    pub us_revision: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootDecl {
    pub queue_capacity: usize,
    pub clock_tolerance_ns: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerDecl {
    pub quote_max_age_ns: i64,
    /// RFC 3339 instant from which the collector's prints are complete
    /// (`Derivations::tape_from_ns`).
    pub tape_from: String,
    pub corporate_action_revision: String,
    pub preregistered_change_axis: String,
    /// The gate preview's interval, seconds (`shadow_config.rs`, "The gate
    /// preview"): absent = 15, `0` = off; written into the shadow config
    /// only when named.
    #[serde(default)]
    pub gate_preview_every_s: Option<i64>,
    /// The grades every entry is admitted at (`shadow_config.rs`, "The planning pass"; FIX-1025
    /// C1): absent = A and B; written into the shadow config only when named.
    #[serde(default)]
    pub entry_grades: Option<Vec<String>>,
    /// The planning pass's selection (`shadow_config.rs`, "The planning pass"): absent = 5
    /// planned and 3 resting per sector; written into the shadow config only when named.
    #[serde(default)]
    pub resting: Option<crate::shadow_config::RestingDecl>,
    /// The planning pass's pre-open read (`shadow_config.rs`, "The planning pass"; OVERHAUL-1103
    /// D10): absent = on, NXT's floor 3 minutes · 1,000 shares; written into the shadow config
    /// only when named.
    #[serde(default)]
    pub pre_open: Option<crate::shadow_config::PreOpenDecl>,
    /// The earnings gate (`shadow_config.rs`, "The planning pass"; OVERHAUL-1103 O-17 · O-17b):
    /// absent = a window of 2 sessions, both markets judged alike, no rule hold; written into the
    /// shadow config only when named.
    #[serde(default)]
    pub earnings: Option<crate::shadow_config::EarningsDecl>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketDecl {
    /// The market's Shadow account — absent in a deployment that trades its broker accounts
    /// alone (owner 2026-10-21: Shadow removed; the venue stays as the market's tape).
    #[serde(default)]
    pub account_id: Option<String>,
    /// The Shadow account's opening cash, at the market's price scale; with `account_id` only.
    #[serde(default)]
    pub opening_cash: Option<Money>,
    /// A fee schedule version tag this build carries: the Shadow account's, or the venue's
    /// when there is none.
    pub fee_schedule: String,
    pub universe: UniverseDecl,
    /// First day of the daily backfill (quoted ISO date).
    pub daily_history_from: NaiveDate,
}

impl MarketDecl {
    /// The scale of the market's money: its Shadow account's opening cash, or the market's price
    /// scale when it has none.
    pub fn money_scale(&self, market: MarketId) -> u8 {
        self.opening_cash
            .map_or(market.price_scale(), |cash| cash.scale())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "source", deny_unknown_fields)]
pub enum UniverseDecl {
    /// Every raw ticker with a committed `D1` row in the backfill range — or,
    /// with `from`, from that day through the range's end: the universe
    /// keeps its own window when `daily_history_from` reaches further back
    /// for the history (the S04 grade's 620 / 700 days), so tickers that
    /// stopped trading before `from` do not join it.
    #[serde(rename = "LAKE_D1")]
    LakeD1 {
        #[serde(default)]
        from: Option<NaiveDate>,
    },
    /// The members of a `stockbot_universe.v1` file — or, when `path` is a
    /// folder of versions (`<universe id>@<valid_from>.json`, the US
    /// universe's), of the version valid on the session the deployment trades
    /// next.
    #[serde(rename = "FILE")]
    File { path: PathBuf },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderDecl {
    /// The registry's budget object, as `ProviderRegistry` reads it.
    pub budget: Value,
    /// The fault profile row, as `FaultProfile` reads it.
    pub fault: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityDecl {
    pub provider: String,
    pub freshness_ns: i64,
    pub freshness_clock: Clock,
    pub class: String,
    pub budget_priority: String,
    pub timestamp_semantics: String,
    pub revision_policy: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentitiesDecl {
    /// The execution and human pipe namespace.
    pub pipe_namespace: String,
    pub runtime_sid: String,
    /// Execd's principal: its pipe's identity (`--execd-sid`). With
    /// `isolated_service_identity = false` the pipe's second principal only
    /// (execd runs as the runtime's user; a service SID such as
    /// `NT SERVICE\W32Time`'s is a valid placeholder). With
    /// `isolated_service_identity = true` it is the account the install
    /// creates for execd and its task runs it as (owner decision 7): a local
    /// or domain account SID (`S-1-5-21-…`), declared at install — anything
    /// else refuses the deployment ([`paper_execd_identity`]).
    pub execd_sid: String,
    /// The Windows principal that runs `stockctl stop|drain|reconcile`.
    ///
    /// The accounts the human pipe serves are not declared here: they are
    /// every `markets.<code>.account_id`, every `[[paper]]` and every `[[live]]`
    /// `account_id` (one `--human-account` each), so each account's kill, pause,
    /// release and resume are addressed to it and no account is left
    /// unreachable.
    pub operator_sid: String,
    /// `--session`; absent = the services' default.
    #[serde(default)]
    pub session: Option<String>,
    /// The live accounts' execd's Windows principal (`[[live]]`, the isolated
    /// service account the install creates): its pipe's identity. Required
    /// with `[[live]]`, distinct from the runtime's and execd's.
    #[serde(default)]
    pub live_execd_sid: Option<String>,
}

const fn execd_holds_credentials() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeploymentDecl {
    /// Whether execd holds broker credentials (`CredentialOwnership`). A Shadow
    /// deployment's execd holds none: `false`. Absent = `true`, the stricter reading.
    /// Under [`Self::paper_identity_exemption`] it states the credentials other
    /// than the paper venues', which the exemption does not cover: `false`.
    #[serde(default = "execd_holds_credentials")]
    pub execd_has_broker_credentials: bool,
    /// The installer's attestation (`CredentialOwnership`): execd runs as its own
    /// service identity. Required (`false` refuses) whenever execd holds broker
    /// credentials; a credential-free Shadow execd states the truth, normally `false`.
    pub isolated_service_identity: bool,
    /// 대표님's exemption from the isolated identity for `[[paper]]` venue
    /// credentials alone (`safety::PaperIdentityExemption`: `approved_by`,
    /// `decided_on`). Absent = none; refused beside the
    /// isolated identity, or with execd declared to hold other credentials.
    #[serde(default)]
    pub paper_identity_exemption: Option<crate::safety::PaperIdentityExemption>,
    /// 정민님's release of the live execd's own Windows account
    /// (`safety::LiveSamePrincipal`: `approved_by`, `decided_on`): the live execd
    /// runs as the runtime's user ([`live_identity`]). Absent = none; refused
    /// beside the isolated identity, without `[[live]]`'s identity being the
    /// runtime's, or with execd declared to hold other credentials.
    #[serde(default)]
    pub live_same_principal: Option<crate::safety::LiveSamePrincipal>,
    pub minimum_disk_bytes: u64,
    pub observation_max_age_ns: i64,
    /// Absent = `ClockSyncPolicy::default()`.
    #[serde(default)]
    pub clock_sync: Option<Value>,
    /// Absent = this machine's own task store.
    #[serde(default)]
    pub legacy_task_store: Option<PathBuf>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupervisorDecl {
    /// Absent = `stockctl`'s own default (1).
    #[serde(default)]
    pub restart_limit: Option<u32>,
    /// A child running this long after a restart gets its restart budget back. Absent =
    /// `stockctl`'s default (never).
    #[serde(default)]
    pub restart_reset_after_ms: Option<u64>,
    /// Upper bound on the whole boot order (runtime serving + execution handshake). Absent =
    /// `stockctl`'s default (30 s) — too short once the runner backfills the full KR board.
    #[serde(default)]
    pub start_timeout_ms: Option<u64>,
    /// Upper bound on drain + stop. Absent = `stockctl`'s default (30 s).
    #[serde(default)]
    pub stop_timeout_ms: Option<u64>,
    /// A child with no snapshot for this long is stale. Absent = `stockctl`'s default (5 s).
    #[serde(default)]
    pub health_stale_after_ms: Option<u64>,
    /// The stack's stderr into `<log_dir>/stack.log`, rotated
    /// (`supervisor::log_capture`, the Shadow `stockctl.toml`'s `[log]`).
    /// Absent = no `[log]` (stderr stays the launcher's).
    #[serde(default)]
    pub log_dir: Option<PathBuf>,
    /// Rotate the live log at this size. Absent = `stockctl`'s default (64 MiB).
    #[serde(default)]
    pub log_max_bytes: Option<u64>,
    /// Rotated logs kept. Absent = `stockctl`'s default (14).
    #[serde(default)]
    pub log_keep: Option<usize>,
}

impl OperatorFile {
    /// Parses the operator file.
    pub fn parse(text: &str) -> Result<OperatorFile> {
        let file: OperatorFile =
            toml::from_str(text).map_err(|error| refuse(format!("operator file: {error}")))?;
        if file.schema != OPERATOR_SCHEMA {
            return Err(refuse(format!(
                "operator file: schema is not {OPERATOR_SCHEMA}"
            )));
        }
        Ok(file)
    }
}

// ── the other inputs ─────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CalendarFile {
    kr: BTreeSet<NaiveDate>,
    us: BTreeSet<NaiveDate>,
    kr_early_closes: BTreeSet<NaiveDate>,
    us_early_closes: BTreeSet<NaiveDate>,
    #[serde(default)]
    kr_session_hours: BTreeMap<NaiveDate, stock_data::calendar::SessionHours>,
    /// Days of `kr_session_hours` whose table is provisional (`[U]`, the
    /// pattern of cited days, no exchange announcement yet — the exporter's
    /// `provisional` rows): carried into the boot calendar
    /// (`KrCalendarInput::provisional_days`) and warned about while coming.
    #[serde(default)]
    kr_provisional_days: BTreeSet<NaiveDate>,
    /// The exporter's source metadata (`stockbot_io.jobs.export_calendar`):
    /// not a table, read for what it says about the KR special sessions it
    /// kept on the standard grid (`kr_standard_grid_days`).
    #[serde(default)]
    source_revisions: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct UniverseFile {
    schema: String,
    market: String,
    id_scheme: String,
    members: Vec<UniverseMember>,
}

#[derive(Deserialize)]
struct UniverseMember {
    instrument_id: String,
    symbol: String,
    #[serde(default)]
    kis_excd: Option<String>,
}

#[derive(Deserialize)]
struct BenchmarksFile {
    schema: String,
    benchmarks: Vec<BenchmarkEntry>,
    /// SB-56: each listing board's index, the benchmark its names' relative strength is
    /// read against (`runner.derivations.board_benchmarks`); absent = none.
    #[serde(default)]
    board_benchmarks: Vec<BoardBenchmarkEntry>,
}

#[derive(Deserialize)]
struct BoardBenchmarkEntry {
    market: String,
    board: String,
    instrument_id: String,
}

#[derive(Deserialize)]
struct BenchmarkEntry {
    market: String,
    instrument_id: String,
}

fn read(path: &Path, what: &str) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|error| refuse(format!("{what} {}: {error}", path.display())))
}

fn json_file<T: for<'de> Deserialize<'de>>(path: &Path, what: &str) -> Result<T> {
    serde_json::from_slice(&read(path, what)?)
        .map_err(|error| refuse(format!("{what} {}: {error}", path.display())))
}

// ── the capability plan ──────────────────────────────────────────────────────

/// One compiled package: its identity and its data contract.
struct Package {
    source: PathBuf,
    strategy_id: String,
    version: String,
    /// `(capability, required)`.
    requirements: Vec<(String, bool)>,
    /// The §4-1 stop-width cap (`stop_width_cap_pct`), ppm of the anchor;
    /// `None` for a package without the invalidation model.
    cap_ppm: Option<u32>,
    /// The fingerprint's PM axis (`pm_policy_version`): what a capital
    /// priority row must have been measured under.
    pm_axis: String,
    /// The package discovers with the intraday momentum rule (`S11`): it reads
    /// the collector's ranking lists (`[collector] ranks`).
    momentum: bool,
}

fn compile_packages(sources: &[PathBuf], now_ns: i64) -> Result<Vec<Package>> {
    if sources.is_empty() {
        return Err(refuse("paths.packages names no strategy source"));
    }
    let ctx = packages::context(now_ns).map_err(|error| refuse(error.to_string()))?;
    let mut compiled = Vec::with_capacity(sources.len());
    for source in sources {
        let text = String::from_utf8(read(source, "strategy source")?)
            .map_err(|_| refuse(format!("{} is not UTF-8", source.display())))?;
        let package = stock_strategy::compile(&text, &ctx).map_err(|error| {
            refuse(format!(
                "{} does not compile (stockctl packages register would refuse it): {error}",
                source.display()
            ))
        })?;
        let ir = &package.frozen.ir;
        let contract = &ir.data_contract;
        let requirements = contract
            .required
            .iter()
            .map(|r| (r, true))
            .chain(contract.optional.iter().map(|r| (r, false)))
            .map(|(r, required)| (r.capability.0.clone(), required))
            .collect();
        let cap_ppm = stock_strategy::position_policy_params(ir)
            .ok()
            .and_then(|params| {
                params
                    .invalidation_model()
                    .map(|v3| v3.stop_width_cap_ppm())
            });
        compiled.push(Package {
            source: source.clone(),
            strategy_id: ir.identity.strategy_id.clone(),
            version: ir.identity.version.clone(),
            requirements,
            cap_ppm,
            pm_axis: package.abi.pm_policy_version.clone(),
            momentum: ir
                .discovery
                .policy_ref
                .as_ref()
                .and_then(DiscoveryRule::of)
                .is_some_and(|rule| rule.kind() == DiscoveryKind::IntradayMomentum),
        });
    }
    Ok(compiled)
}

fn bar_timeframe(capability: &str) -> Option<Timeframe> {
    let code = capability.strip_prefix("OHLCV.")?;
    Timeframe::ALL.into_iter().find(|tf| tf.code() == code)
}

/// What the boot binds per market, and what it cannot.
struct Plan {
    /// Bound capabilities, in binding order.
    capabilities: Vec<String>,
    /// Intraday bar lanes rolled up from `S1`.
    lanes: Vec<Timeframe>,
    /// Facts the host derives.
    derived: Vec<&'static str>,
    weekly: bool,
    daily: bool,
    /// The tiered tape: `OHLCV.M1` bound, a minute tail, lanes from `M1`.
    minutes: bool,
    /// `strategy@version: capability (required|optional)` nothing produces.
    unbound: Vec<String>,
}

fn plan(packages: &[Package], minutes: bool, intraday_setups: bool) -> Plan {
    let derivable: Vec<&'static str> = derive::DERIVED_CAPABILITIES
        .into_iter()
        .chain(derive_acc::DERIVED_CAPABILITIES)
        .chain(crate::composition::derive_regime::DERIVED_CAPABILITIES)
        .collect();
    let mut bars: BTreeSet<&'static str> = BTreeSet::new();
    let mut derived: BTreeSet<&'static str> = BTreeSet::new();
    // The host's own readers of the daily ATR (`discovery.rs` scenario
    // inputs, `manage.rs` trail): bound whatever the packages declare.
    derived.insert(derive::ATR_14);
    let mut unbound = Vec::new();
    for package in packages {
        for (capability, required) in &package.requirements {
            if let Some(tf) = bar_timeframe(capability) {
                bars.insert(tf.code());
            } else if let Some(known) = derivable.iter().find(|known| **known == capability) {
                derived.insert(*known);
            } else {
                unbound.push(format!(
                    "{}@{}: {capability} ({})",
                    package.strategy_id,
                    package.version,
                    if *required { "required" } else { "optional" }
                ));
            }
        }
    }
    // The intraday setups (`derive.rs`, "Intraday setups"; B v1): wherever the daily ones are
    // derived and the operator states their route (`[capabilities."STRUCTURE.SETUPS_M15"]`), read
    // by the same setup rules' `M15_SETUP_*` scopes — no package declares them.
    if intraday_setups && derived.contains(derive::SETUPS) {
        derived.insert(derive::SETUPS_M15);
    }
    let lanes: Vec<Timeframe> = Timeframe::ALL
        .into_iter()
        .filter(|tf| {
            bars.contains(tf.code())
                && ![Timeframe::S1, Timeframe::D1, Timeframe::W1].contains(tf)
                && !(minutes && *tf == Timeframe::M1)
        })
        .collect();
    let daily = bars.contains(Timeframe::D1.code()) || !derived.is_empty();
    let weekly = bars.contains(Timeframe::W1.code())
        || derived.contains(derive::ZONES)
        || derived.contains(derive::CONFLUENCE)
        || derived.contains(derive::TIERS);
    let mut capabilities = vec![PRINTS.to_owned()];
    if minutes {
        capabilities.push(MINUTES.to_owned());
    }
    capabilities.extend(lanes.iter().map(|tf| format!("OHLCV.{}", tf.code())));
    if daily {
        capabilities.push(DAILY.to_owned());
    }
    if weekly {
        capabilities.push(WEEKLY.to_owned());
    }
    // Derived facts in the vocabulary's own order.
    let derived: Vec<&'static str> = derivable
        .into_iter()
        .filter(|known| derived.contains(known))
        .collect();
    capabilities.extend(derived.iter().map(|known| (*known).to_owned()));
    Plan {
        capabilities,
        lanes,
        derived,
        weekly,
        daily,
        minutes,
        unbound,
    }
}

/// The route a market binds `capability` to.
pub fn route_id(market: MarketId, capability: &str) -> String {
    let tail = match capability.strip_prefix("OHLCV.") {
        Some(tf) => tf.to_ascii_lowercase(),
        None => capability.to_ascii_lowercase().replace(['.', '_'], "-"),
    };
    format!("{}-{tail}", market.code().to_ascii_lowercase())
}

const fn currency(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "KRW",
        MarketId::Us => "USD",
    }
}

// ── the calendar ─────────────────────────────────────────────────────────────

struct Calendars {
    input: CalendarInput,
    kr: TradingDaySet,
    us: UsRuleCalendar,
}

impl Calendars {
    fn calendar(&self, market: MarketId) -> &dyn MarketCalendar {
        match market {
            MarketId::Kr => &self.kr,
            MarketId::Us => &self.us,
        }
    }

    fn is_open(&self, market: MarketId, day: NaiveDate) -> Result<bool> {
        let verdict = match market {
            MarketId::Kr => self.kr.is_open_day(day),
            MarketId::Us => self.us.is_trading_day(day).ok(),
        };
        verdict.ok_or_else(|| refuse(format!("the {market} calendar has no verdict for {day}")))
    }

    /// The session a deployment made at `now_ns` trades next: the market-local
    /// day's while its regular session has not closed, else the next one.
    /// (`us_universe::session_traded_next`, the bin's `latest --next-session`).
    fn next_session(&self, market: MarketId, now_ns: i64) -> Result<NaiveDate> {
        crate::us_universe::session_traded_next(self.calendar(market), now_ns).map_err(refuse)
    }

    /// The last trading day before `now`'s market-local date.
    fn last_session_before(&self, market: MarketId, now_ns: i64) -> Result<NaiveDate> {
        let mut day = local_date(market, now_ns);
        for _ in 0..SESSION_SEARCH_DAYS {
            day = day
                .checked_sub_days(Days::new(1))
                .ok_or_else(|| refuse("date underflow"))?;
            if self.is_open(market, day)? {
                return Ok(day);
            }
        }
        Err(refuse(format!(
            "the {market} calendar has no trading day in the {SESSION_SEARCH_DAYS} days before today"
        )))
    }
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

fn monday_of(day: NaiveDate) -> NaiveDate {
    day - Days::new(u64::from(day.weekday().num_days_from_monday()))
}

fn calendars(
    decl: &CalendarDecl,
    path: &Path,
    now_ns: i64,
    warnings: &mut Vec<String>,
) -> Result<Calendars> {
    if decl.kr_revision.trim().is_empty() || decl.us_revision.trim().is_empty() {
        return Err(refuse("calendar: a revision is blank"));
    }
    if decl.end < decl.start {
        return Err(refuse("calendar: end is before start"));
    }
    let file: CalendarFile = json_file(path, "calendar file")?;
    let range = decl.start..=decl.end;
    for (name, days) in [
        ("kr", &file.kr),
        ("us", &file.us),
        ("kr_early_closes", &file.kr_early_closes),
        ("us_early_closes", &file.us_early_closes),
    ] {
        let stray: Vec<&NaiveDate> = days.iter().filter(|day| !range.contains(day)).collect();
        if !stray.is_empty() {
            return Err(refuse(format!(
                "calendar file `{name}` lists days outside the stated {}..={}: {}",
                decl.start,
                decl.end,
                listed(stray)
            )));
        }
    }
    if !file.kr_early_closes.is_empty() {
        return Err(refuse(format!(
            "calendar file lists KR early closes ({}); the KR boot table has none to state",
            listed(&file.kr_early_closes)
        )));
    }
    let kr = TradingDaySet::kr(file.kr.clone(), (decl.start, decl.end), &decl.kr_revision)
        .and_then(|calendar| calendar.with_session_hours(file.kr_session_hours.clone()))
        .map_err(|error| refuse(format!("KR table: {error}")))?;
    let closed_by_kernel: Vec<&NaiveDate> = file
        .kr
        .iter()
        .filter(|day| kr.is_open_day(**day) == Some(false))
        .collect();
    if !closed_by_kernel.is_empty() {
        // `TradingDaySet::kr` closes them whatever the table says, in the
        // runtime and the collector alike: stated, not refused.
        warnings.push(format!(
            "the calendar file opens KR days the kernel closes (KR_AD_HOC_CLOSURES, closures \
             the packaged exchange calendar lacks): {} — closed in the runtime and the collector",
            listed(closed_by_kernel)
        ));
    }
    let us = UsRuleCalendar::nyse(&decl.us_revision)
        .map_err(|error| refuse(format!("NYSE rule: {error}")))?;
    let mut disagree = Vec::new();
    let mut early = Vec::new();
    let mut day = decl.start;
    while day <= decl.end {
        let rule = us
            .is_trading_day(day)
            .map_err(|error| refuse(format!("NYSE rule {day}: {error}")))?;
        if rule != file.us.contains(&day) {
            disagree.push(format!(
                "{day} (rule {}, file {})",
                if rule { "open" } else { "closed" },
                if rule { "closed" } else { "open" }
            ));
        }
        if rule {
            let rule_early = us
                .is_early_close_day(day)
                .map_err(|error| refuse(format!("NYSE rule {day}: {error}")))?;
            if rule_early != file.us_early_closes.contains(&day) {
                early.push(day);
            }
        }
        day = day.succ_opt().ok_or_else(|| refuse("date overflow"))?;
    }
    if !disagree.is_empty() || !early.is_empty() {
        return Err(refuse(format!(
            "the calendar file's US sessions disagree with the NYSE rule the boot runs US on \
             (the collector's --calendar reader takes no US table): days {}; early closes {}",
            if disagree.is_empty() {
                "none".to_owned()
            } else {
                listed(disagree)
            },
            if early.is_empty() {
                "none".to_owned()
            } else {
                listed(early)
            }
        )));
    }
    let today = local_date(MarketId::Kr, now_ns);
    // A special KR session the exporter kept on the standard grid is read by
    // its session date whatever its rows' labels (`lake_daily.rs`, "The
    // session, not the label"), but on a coming one the runtime would run the
    // standard phases (open, auctions, completion) while the exchange opens
    // late — the table needs the day's sourced hours before then.
    let grid_days: Vec<NaiveDate> = file
        .source_revisions
        .get("kr_standard_grid_days")
        .and_then(Value::as_array)
        .map(|days| {
            days.iter()
                .filter_map(Value::as_str)
                .filter_map(|day| day.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    let coming: Vec<&NaiveDate> = grid_days.iter().filter(|day| **day >= today).collect();
    if !coming.is_empty() {
        warnings.push(format!(
            "the calendar file keeps KR special session(s) {} on the standard 09:00 grid: the \
             exchange opens those days late, so the runtime's session phases and completion \
             would be the standard ones — state their sourced phase hours (export_calendar \
             --kr-phase-hours) before then",
            listed(coming)
        ));
    }
    // An announced special session (a CSAT day) whose hours no source states
    // yet (`source_revisions.kr_special_sessions.pending`): the file carries
    // the standard hours for it, which the exchange will not keep.
    let pending: Vec<NaiveDate> = file
        .source_revisions
        .get("kr_special_sessions")
        .and_then(|special| special.get("pending"))
        .and_then(Value::as_array)
        .map(|days| {
            days.iter()
                .filter_map(Value::as_str)
                .filter_map(|day| day.parse().ok())
                .filter(|day| *day >= today)
                .collect()
        })
        .unwrap_or_default();
    if !pending.is_empty() {
        warnings.push(format!(
            "the calendar file runs announced KR special session(s) {} on the standard hours: \
             their trading hours are not stated yet — add the exchange's announcement to \
             python/stockbot_io/normalize/kr_special_sessions.v1.json and re-export before then",
            listed(pending.iter())
        ));
    }
    // A provisional special session (`kr_provisional_days`): dated hours
    // taken from the pattern of cited days, marked [U] — the exchange has not
    // announced them. The runtime runs them; the cited release replaces them.
    let unstated: Vec<&NaiveDate> = file
        .kr_provisional_days
        .iter()
        .filter(|day| !file.kr_session_hours.contains_key(day))
        .collect();
    if !unstated.is_empty() {
        return Err(refuse(format!(
            "calendar file lists provisional KR special session(s) {} without dated hours in \
             `kr_session_hours`",
            listed(unstated)
        )));
    }
    let provisional: Vec<&NaiveDate> = file
        .kr_provisional_days
        .iter()
        .filter(|day| **day >= today)
        .collect();
    if !provisional.is_empty() {
        warnings.push(format!(
            "provisional special session (KRX not yet announced): the calendar file runs KR \
             day(s) {} on [U] hours taken from the pattern of the cited special sessions \
             (regular {}) — when the exchange announces them, replace the provisional row in \
             python/stockbot_io/normalize/kr_special_sessions.v1.json with the cited one and \
             re-export",
            listed(provisional.iter()),
            listed(provisional.iter().filter_map(|day| {
                file.kr_session_hours.get(day).map(|hours| {
                    format!(
                        "{day} {:02}:{:02}-{:02}:{:02}",
                        hours.regular_open.hour(),
                        hours.regular_open.minute(),
                        hours.session_complete.hour(),
                        hours.session_complete.minute()
                    )
                })
            }))
        ));
    }
    if decl.end < today {
        return Err(refuse(format!(
            "calendar ends {} — before today ({today}): every session would be CALENDAR_UNKNOWN",
            decl.end
        )));
    }
    if decl.end < today + Days::new(CALENDAR_HORIZON_DAYS) {
        warnings.push(format!(
            "calendar ends {} ({} days ahead, under {CALENDAR_HORIZON_DAYS}): extend it before \
             then (sessions after it are CALENDAR_UNKNOWN)",
            decl.end,
            (decl.end - today).num_days()
        ));
    }
    let input = CalendarInput {
        kr: KrCalendarInput {
            session_hours: file.kr_session_hours,
            provisional_days: file.kr_provisional_days,
            revision: decl.kr_revision.clone(),
            start: decl.start,
            end: decl.end,
            open_days: file.kr,
        },
        us_revision: decl.us_revision.clone(),
        us: None,
    };
    Ok(Calendars { input, kr, us })
}

// ── the lake ─────────────────────────────────────────────────────────────────

/// What a market's committed `D1` partitions hold over the backfill range.
#[derive(Default)]
struct LakeScan {
    /// Rows per instrument id.
    rows: BTreeMap<String, usize>,
    /// The latest day of a row, per instrument id.
    last: BTreeMap<String, NaiveDate>,
    /// The instant of the latest row, per instrument id: where the KR
    /// universe's class rule resolves the ticker ([`kr_class_rule`]).
    last_ns: BTreeMap<String, i64>,
    /// Days with any row.
    days: BTreeSet<NaiveDate>,
    /// Per instrument, the price scales of its rows as the runner reads them:
    /// after the market-scale normalization every lake reader of the runner
    /// applies (`source::at_market_scale` — a coarser row raised to the
    /// market's scale, a finer one kept as a context lane in points). A row
    /// the normalization refuses is not here; the backfill's conversion
    /// refuses it ([`LakeScan::refused`]).
    read_scales: BTreeMap<String, BTreeSet<u8>>,
    /// Per instrument, the sessions of the rows the backfill's own
    /// conversion refuses — no newer converting revision of the session
    /// beside them — each with why (`lake_daily.rs`, "A refused row": the
    /// runner reads that instrument only after them).
    refused: BTreeMap<String, Vec<(NaiveDate, String)>>,
    /// Per instrument, the latest commit instant of a generation holding a
    /// row of it: the instant its history became knowable to the runner.
    committed: BTreeMap<String, i64>,
    /// Per instrument, its rows labelled off the calendar's regular open of
    /// their session — read by their session date
    /// (`lake_daily::daily_fact_labelled`), counted, not refused.
    off_open: BTreeMap<String, OffOpenLabels>,
    /// What the one-bar-per-session rule dropped from the generations read.
    sessions: SessionReport,
}

/// Reads the committed `D1` generation of every month of `from..=to`, and
/// puts each row of the range through the conversion the runner's backfill
/// applies (`lake_daily::daily_fact_labelled`, the generation's commit instant
/// as its ingest): a row it refuses is kept with its session and why (the
/// runner contains it to its instrument, `lake_daily.rs` "A refused row"); a
/// row labelled off its session's regular open is counted.
fn scan_lake(
    root: &Path,
    calendar: &dyn MarketCalendar,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<LakeScan> {
    let market = calendar.market();
    let provider = stock_provider::orchestrator::registry::ProviderId::new("deploy-scan")
        .map_err(|error| refuse(error.to_string()))?;
    let prefix = format!("{LAKE_CANONICAL}/{BARS_DATASET}/");
    let mut scan = LakeScan::default();
    // (instrument, session) → the newest revision that converts, and the
    // refusals: one a converting row of its session at its revision or a
    // later one supersedes is none (`lake_daily.rs`, "A refused row").
    let mut converted: BTreeMap<(String, NaiveDate), u32> = BTreeMap::new();
    let mut refusals: Vec<(String, NaiveDate, u32, String)> = Vec::new();
    let mut month = from
        .with_day(1)
        .ok_or_else(|| refuse(format!("{from} has no first of the month")))?;
    while month <= to {
        let path = bars_partition(market, Timeframe::D1, &month.to_string())
            .map_err(|error| refuse(error.to_string()))?;
        let partition = path
            .strip_prefix(&prefix)
            .ok_or_else(|| refuse(format!("{path} is not below {prefix}")))?;
        let committed = read_committed_bars(root, partition)
            .map_err(|error| refuse(format!("{partition}: {error}")))?
            .ok_or_else(|| {
                refuse(format!(
                    "{partition} has no committed generation: the daily backfill refuses a month \
                     of its range with none (move daily_history_from, or fill the lake)"
                ))
            })?;
        if !committed.quarantined.is_empty() {
            return Err(refuse(format!(
                "{partition} generation {} has files that did not verify: {}",
                committed.generation,
                listed(&committed.quarantined)
            )));
        }
        for row in &committed.rows {
            let day = local_date(market, row.ts_ns);
            if day < from || day > to {
                continue;
            }
            *scan.rows.entry(row.instrument_id.clone()).or_default() += 1;
            let last = scan.last.entry(row.instrument_id.clone()).or_insert(day);
            *last = (*last).max(day);
            let last_ns = scan
                .last_ns
                .entry(row.instrument_id.clone())
                .or_insert(row.ts_ns);
            *last_ns = (*last_ns).max(row.ts_ns);
            let committed_at = scan
                .committed
                .entry(row.instrument_id.clone())
                .or_insert(committed.committed_at_ns);
            *committed_at = (*committed_at).max(committed.committed_at_ns);
            scan.days.insert(day);
            let mut read = row.clone();
            if at_market_scale(&mut read).is_ok() {
                scan.read_scales
                    .entry(row.instrument_id.clone())
                    .or_default()
                    .insert(read.price_scale);
            }
            match daily_fact_labelled(
                row,
                calendar,
                "deploy-scan",
                provider.clone(),
                committed.committed_at_ns,
            ) {
                Ok((_, label)) => {
                    let newest = converted
                        .entry((row.instrument_id.clone(), day))
                        .or_insert(row.revision);
                    *newest = (*newest).max(row.revision);
                    if label != DailyLabel::AtOpen {
                        scan.off_open
                            .entry(row.instrument_id.clone())
                            .or_default()
                            .note(day, label);
                    }
                }
                Err(error) => {
                    refusals.push((
                        row.instrument_id.clone(),
                        day,
                        row.revision,
                        error.to_string(),
                    ));
                }
            }
        }
        scan.sessions.absorb(committed.sessions);
        month = month
            .checked_add_months(Months::new(1))
            .ok_or_else(|| refuse("month overflow"))?;
    }
    for (instrument, day, revision, reason) in refusals {
        if converted
            .get(&(instrument.clone(), day))
            .is_some_and(|newest| *newest >= revision)
        {
            continue;
        }
        scan.refused
            .entry(instrument)
            .or_default()
            .push((day, reason));
    }
    Ok(scan)
}

/// One instrument of the universe, as `shadow_config.v1` declares it.
#[derive(Serialize)]
struct InstrumentOut {
    instrument_id: String,
    venue_symbol: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    exchange: Option<&'static str>,
}

/// A US listing exchange, from the KIS exchange code the universe file
/// carries: `NAS`/`NYS`/`AMS` → the overseas order's `NASD`/`NYSE`/`AMEX`.
fn us_exchange(kis_excd: &str) -> Option<&'static str> {
    match kis_excd {
        "NAS" => Some("NASD"),
        "NYS" => Some("NYSE"),
        "AMS" => Some("AMEX"),
        _ => None,
    }
}

/// One market's universe: its instruments, and the collector's venue map.
struct Universe {
    instruments: Vec<InstrumentOut>,
    /// `{ticker: NAS|NYS|AMS}`, US only.
    venues: BTreeMap<String, String>,
    source: String,
    /// The held instruments the source did not list, kept for their lots
    /// ([`keep_held`]).
    kept: Vec<String>,
    /// The instruments the source listed and a rule left out, each with its cause
    /// (`NOT_COMMON:<class>`, [`kr_class_rule`]).
    left_out: BTreeMap<String, String>,
}

/// An instrument's `venue_symbol`, as `shadow_config.v1` declares it.
fn venue_symbol(market: MarketId, id: &str) -> Value {
    json!({"market": market.code(), "symbol": id, "valid_from_ns": 0, "valid_to_ns": null})
}

/// A universe file: `path` itself, or the version of the folder `path` valid
/// on `on` (`us_universe::latest_valid`).
fn universe_file(path: &Path, on: NaiveDate) -> Result<PathBuf> {
    if !path.is_dir() {
        return Ok(path.to_path_buf());
    }
    crate::us_universe::latest_valid(path, on)
        .map_err(refuse)?
        .ok_or_else(|| {
            refuse(format!(
                "{}: no universe version is valid on {on} (the session the deployment trades \
                 next)",
                path.display()
            ))
        })
}

fn universe(
    market: MarketId,
    decl: &UniverseDecl,
    scan: &LakeScan,
    context: &[&str],
    (from, to): (NaiveDate, NaiveDate),
    on: NaiveDate,
) -> Result<Universe> {
    let symbol = |id: &str| venue_symbol(market, id);
    match decl {
        UniverseDecl::LakeD1 { from: window } => {
            if market == MarketId::Us {
                return Err(refuse(
                    "markets.US.universe: LAKE_D1 carries no listing exchange for the US order; \
                     name a stockbot_universe.v1 file",
                ));
            }
            let first = match window {
                Some(day) if *day < from => {
                    return Err(refuse(format!(
                        "markets.{market}.universe.from {day} is before daily_history_from \
                         {from}: the backfill reads no row before it"
                    )));
                }
                Some(day) => *day,
                None => from,
            };
            let instruments: Vec<InstrumentOut> = scan
                .rows
                .keys()
                .filter(|id| !context.contains(&id.as_str()))
                .filter(|id| scan.last.get(*id).is_some_and(|last| *last >= first))
                .map(|id| InstrumentOut {
                    instrument_id: id.clone(),
                    venue_symbol: symbol(id),
                    exchange: None,
                })
                .collect();
            Ok(Universe {
                instruments,
                venues: BTreeMap::new(),
                source: format!("LAKE_D1 {first}..={to}"),
                kept: Vec::new(),
                left_out: BTreeMap::new(),
            })
        }
        UniverseDecl::File { path: named } => {
            let resolved = universe_file(named, on)?;
            let path = &resolved;
            let file: UniverseFile = json_file(path, "universe file")?;
            if file.schema != UNIVERSE_SCHEMA || file.market != market.code() {
                return Err(refuse(format!(
                    "{} is not a {UNIVERSE_SCHEMA} file of market {market}",
                    path.display()
                )));
            }
            if file.id_scheme != "raw" {
                return Err(refuse(format!(
                    "{}: id_scheme `{}` — instrument ids are the lake's raw tickers",
                    path.display(),
                    file.id_scheme
                )));
            }
            let missing: Vec<&str> = file
                .members
                .iter()
                .map(|member| member.instrument_id.as_str())
                .filter(|id| !scan.rows.contains_key(*id))
                .collect();
            if !missing.is_empty() {
                return Err(refuse(format!(
                    "{}: {} instrument id(s) have no committed {market} D1 row in {from}..={to} \
                     (ids are the lake's raw tickers, never prefixed): {}",
                    path.display(),
                    missing.len(),
                    listed(missing)
                )));
            }
            let mut instruments = Vec::with_capacity(file.members.len());
            let mut venues = BTreeMap::new();
            for member in &file.members {
                if context.contains(&member.instrument_id.as_str()) {
                    return Err(refuse(format!(
                        "{}: {} is a {market} benchmark — context, never a universe member",
                        path.display(),
                        member.instrument_id
                    )));
                }
                let exchange = match market {
                    MarketId::Kr => None,
                    MarketId::Us => {
                        let code = member.kis_excd.as_deref().unwrap_or_default();
                        let exchange = us_exchange(code).ok_or_else(|| {
                            refuse(format!(
                                "{}: {} has kis_excd `{code}`, not NAS/NYS/AMS",
                                path.display(),
                                member.instrument_id
                            ))
                        })?;
                        venues.insert(member.instrument_id.clone(), code.to_owned());
                        Some(exchange)
                    }
                };
                instruments.push(InstrumentOut {
                    instrument_id: member.instrument_id.clone(),
                    venue_symbol: symbol(&member.symbol),
                    exchange,
                });
            }
            Ok(Universe {
                instruments,
                venues,
                source: if resolved == *named {
                    path.display().to_string()
                } else {
                    format!(
                        "{} (the version of {} valid on {on})",
                        path.display(),
                        named.display()
                    )
                },
                kept: Vec::new(),
                left_out: BTreeMap::new(),
            })
        }
    }
}

/// The instruments the target deployment holds open lots of, and the venue
/// map it runs on ([`held_instruments`], [`running_venues`]).
struct Held {
    ids: BTreeSet<String>,
    venues: BTreeMap<String, String>,
}

/// The instruments of `market` the target's runtime holds an open lot of —
/// `open_positions` rows with a quantity, `<state_dir>/runtime.sqlite` opened
/// read-only; none when there is no database yet (a first deployment). A
/// database that cannot be read refuses: a held lot whose instrument the
/// universe dropped would lose its protective exit.
fn held_instruments(state_dir: &Path, market: MarketId) -> Result<BTreeSet<String>> {
    let path = state_dir.join(packages::RUNTIME_DATABASE);
    if !path.is_file() {
        return Ok(BTreeSet::new());
    }
    let unread = |error: rusqlite::Error| {
        refuse(format!(
            "{}: the open lots cannot be read ({error}) — a lot the universe dropped would lose \
             its protective exit",
            path.display()
        ))
    };
    let connection = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(unread)?;
    let mut statement = connection
        .prepare(
            "SELECT DISTINCT instrument_id FROM open_positions \
             WHERE market = ?1 AND qty_raw != 0 ORDER BY instrument_id",
        )
        .map_err(unread)?;
    let ids = statement
        .query_map([market.code()], |row| row.get::<_, String>(0))
        .map_err(unread)?
        .collect::<std::result::Result<BTreeSet<String>, _>>()
        .map_err(unread)?;
    Ok(ids)
}

/// The venue map the deployment in `output_dir` runs on now (its
/// `us_venues.json`, the last `deploy init`'s); empty when there is none.
fn running_venues(output_dir: &Path) -> Result<BTreeMap<String, String>> {
    let path = output_dir.join(US_VENUES_FILE);
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    json_file(&path, "the running deployment's venue map")
}

/// Adds to `universe` each instrument of `market` the target holds an open
/// lot of that the universe does not list (4f 2026-10-05: the runner manages
/// a held lot whatever the next universe file says; the §2 gate stands before
/// a new entry only). A held instrument needs its daily rows like any member,
/// and a US one a venue — the running deployment's.
fn keep_held(
    universe: &mut Universe,
    market: MarketId,
    scan: &LakeScan,
    held: &Held,
) -> Result<()> {
    let listed: BTreeSet<String> = universe
        .instruments
        .iter()
        .map(|instrument| instrument.instrument_id.clone())
        .collect();
    for id in held.ids.iter().filter(|id| !listed.contains(*id)) {
        if !scan.rows.contains_key(id) {
            return Err(refuse(format!(
                "{id} is held (an open {market} lot) and the lake holds no committed D1 row of \
                 it in the backfill range: the runner could not value the lot"
            )));
        }
        let exchange = match market {
            MarketId::Kr => None,
            MarketId::Us => {
                let code = held.venues.get(id).ok_or_else(|| {
                    refuse(format!(
                        "{id} is held (an open US lot), {} does not list it, and the running \
                         deployment's {US_VENUES_FILE} names no venue of it",
                        universe.source
                    ))
                })?;
                let exchange = us_exchange(code).ok_or_else(|| {
                    refuse(format!(
                        "{id} is held (an open US lot) on venue `{code}`, not NAS/NYS/AMS"
                    ))
                })?;
                universe.venues.insert(id.clone(), code.clone());
                Some(exchange)
            }
        };
        universe.instruments.push(InstrumentOut {
            instrument_id: id.clone(),
            venue_symbol: venue_symbol(market, id),
            exchange,
        });
        universe.kept.push(id.clone());
    }
    Ok(())
}

/// The cause code of a KR instrument the universe leaves out for its class:
/// `NOT_COMMON:<class>` (`kr_class_rule`, `STRATEGY.md` §2).
pub const NOT_COMMON: &str = "NOT_COMMON";
/// The cause code of a KR instrument whose class was not read:
/// `CLASS_NOT_READ:<why>` — it stays a member, as before the class rule
/// (`kr_class_rule`).
pub const CLASS_NOT_READ: &str = "CLASS_NOT_READ";
/// The record code of a KR member whose stated class is a listed vehicle
/// other than an ordinary share — a REIT, an infrastructure fund, a
/// depositary receipt, a foreign share or an investment company:
/// `MEMBER_CLASS:<class>`. It stays a member (lead 46 2026-10-13: recorded,
/// no gate), and the line lets a measurement count it apart.
pub const MEMBER_CLASS: &str = "MEMBER_CLASS";

/// What the KR class rule says of one instrument ([`class_verdict`]).
#[derive(Debug, PartialEq, Eq)]
enum ClassVerdict {
    /// The master states `STOCK`: a member.
    Member,
    /// The master states a listed vehicle that is not an ordinary share and
    /// not a product wrapper: a member, recorded `MEMBER_CLASS:<class>`.
    MemberClass(InstrumentClass),
    /// The master states a product wrapper: not a member,
    /// `NOT_COMMON:<class>`.
    NotCommon(InstrumentClass),
    /// No one class was read: a member as before the rule,
    /// `CLASS_NOT_READ:<why>`.
    NotRead(&'static str),
}

/// The KR universe's class rule over the classes the symbol master states
/// for an instrument at one instant (`STRATEGY.md` §2, lead 46 2026-10-13):
/// one `STOCK` is a member; one `ETF`, `ETN` (or `ETP`) is not — a fund or a
/// note is not a company share; one `REIT`, `INFRA_FUND`, `DR`,
/// `FOREIGN_SHARE` or `INVESTMENT_COMPANY` (KIS master groups
/// `RT`/`IF`/`DR`/`FS`/`MF`) is a member as before, recorded by its class;
/// none is `UNSTATED` and two are `CONTRADICTION`, neither read as a class.
/// The match names every class, so a new one is a compile error here rather
/// than a silent verdict. The KIS masters carry no ELW (the class vocabulary
/// has none).
fn class_verdict(classes: &[InstrumentClass]) -> ClassVerdict {
    match classes {
        [class] => match class {
            InstrumentClass::Stock => ClassVerdict::Member,
            InstrumentClass::Etf | InstrumentClass::Etn | InstrumentClass::Etp => {
                ClassVerdict::NotCommon(*class)
            }
            InstrumentClass::Reit
            | InstrumentClass::InfraFund
            | InstrumentClass::DepositaryReceipt
            | InstrumentClass::ForeignShare
            | InstrumentClass::InvestmentCompany => ClassVerdict::MemberClass(*class),
        },
        [] => ClassVerdict::NotRead("UNSTATED"),
        _ => ClassVerdict::NotRead("CONTRADICTION"),
    }
}

/// Why each `CLASS_NOT_READ` reason was not read, for its warning.
fn class_not_read_cause(why: &str) -> &'static str {
    match why {
        "UNSTATED" => {
            "the symbol master resolves the ticker and states no class (it states STOCK for KRX \
             listing group 주권 and a class for the KIS master groups EF/EN/RT/IF/DR/FS/MF only, \
             the last five once the KIS class document carrying them is bootstrapped)"
        }
        "CONTRADICTION" => "the symbol master states two classes of the instrument at once",
        "AMBIGUOUS" => "two instruments of the symbol master claim the ticker",
        "UNRESOLVED" => "the symbol master has no kis mapping of the ticker",
        "NO_D1_ROW" => "the scan read no D1 row of it to resolve the ticker at",
        _ => "the KR symbol master could not be read",
    }
}

/// Applies the KR universe's class rule ([`class_verdict`]) to `universe`:
/// each instrument's ticker is resolved in the committed KR symbol master
/// below `lake_root` (provider `kis`, the runner's) at its latest `D1` row,
/// and a product wrapper leaves the universe. A REIT, an infrastructure fund,
/// a depositary receipt, a foreign share or an investment company stays and is
/// recorded by its class; an instrument whose class is not read stays, as
/// before the rule — neither admitted as a stock nor left out by it — and
/// every one of the three lists is warned with its code, so the
/// deployment report is where the rule's verdicts are recorded. A held lot
/// re-enters through [`keep_held`] afterwards whatever its class: its exit
/// is the runner's.
fn kr_class_rule(
    universe: &mut Universe,
    scan: &LakeScan,
    lake_root: &Path,
    warnings: &mut Vec<String>,
) {
    let dataset = lake_root.join(stock_symbol::arrow_io::DATASET);
    let master = match stock_symbol::arrow_io::committed_periods(lake_root, MarketId::Kr) {
        Ok(periods) if periods.is_empty() => Err((
            "NO_MASTER",
            format!("no committed KR symbol master below {}", dataset.display()),
        )),
        Ok(periods) => stock_symbol::arrow_io::load_master(lake_root, MarketId::Kr, &periods)
            .map_err(|error| {
                (
                    "MASTER_UNREADABLE",
                    format!("{}: {error}", dataset.display()),
                )
            }),
        Err(error) => Err((
            "MASTER_UNREADABLE",
            format!("{}: {error}", dataset.display()),
        )),
    };
    let master = match master {
        Ok(master) => master,
        Err((why, detail)) => {
            warnings.push(format!(
                "markets.KR.universe: all {} instrument(s) {CLASS_NOT_READ}:{why} ({detail}) — \
                 kept as before the class rule, so an ETF or ETN with lake D1 rows is not left \
                 out (STRATEGY.md §2)",
                universe.instruments.len()
            ));
            return;
        }
    };
    let mut left_out: BTreeMap<InstrumentClass, Vec<String>> = BTreeMap::new();
    let mut member_class: BTreeMap<InstrumentClass, Vec<String>> = BTreeMap::new();
    let mut not_read: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut causes: BTreeMap<String, String> = BTreeMap::new();
    universe.instruments.retain(|instrument| {
        let id = instrument.instrument_id.as_str();
        let verdict = match scan.last_ns.get(id) {
            None => ClassVerdict::NotRead("NO_D1_ROW"),
            Some(&at_ns) => {
                match master.resolve(&ResolveQuery::any_venue(SYMBOL_PROVIDER, id, at_ns)) {
                    Resolution::Resolved { instrument, .. } => class_verdict(
                        &master.instrument_classes(SYMBOL_PROVIDER, &instrument, at_ns),
                    ),
                    Resolution::Ambiguous(_) => ClassVerdict::NotRead("AMBIGUOUS"),
                    Resolution::Unknown => ClassVerdict::NotRead("UNRESOLVED"),
                }
            }
        };
        match verdict {
            ClassVerdict::Member => true,
            ClassVerdict::MemberClass(class) => {
                member_class.entry(class).or_default().push(id.to_owned());
                true
            }
            ClassVerdict::NotCommon(class) => {
                left_out.entry(class).or_default().push(id.to_owned());
                causes.insert(id.to_owned(), format!("{NOT_COMMON}:{class}"));
                false
            }
            ClassVerdict::NotRead(why) => {
                not_read.entry(why).or_default().push(id.to_owned());
                true
            }
        }
    });
    universe.left_out.extend(causes);
    for (class, ids) in &left_out {
        warnings.push(format!(
            "markets.KR.universe: {} instrument(s) left out {NOT_COMMON}:{class} — the symbol \
             master ({}) states class {class} at the instrument's latest D1 row, and a KR \
             universe member is a company share (STRATEGY.md §2): {}",
            ids.len(),
            dataset.display(),
            listed(ids)
        ));
    }
    for (class, ids) in &member_class {
        warnings.push(format!(
            "markets.KR.universe: {} instrument(s) kept {MEMBER_CLASS}:{class} — the symbol \
             master ({}) states class {class} at the instrument's latest D1 row; a member as \
             before, recorded so a measurement can count it apart, no gate (STRATEGY.md §2): {}",
            ids.len(),
            dataset.display(),
            listed(ids)
        ));
    }
    for (why, ids) in &not_read {
        warnings.push(format!(
            "markets.KR.universe: {} instrument(s) kept {CLASS_NOT_READ}:{why} — {} at the \
             instrument's latest D1 row ({}); kept as before the class rule, the §2 gate stands \
             before any new entry: {}",
            ids.len(),
            class_not_read_cause(why),
            dataset.display(),
            listed(ids)
        ));
    }
}

// ── the documents ────────────────────────────────────────────────────────────

/// One deployed market, resolved.
struct MarketPlan {
    market: MarketId,
    /// The last session the universe was resolved through (`runner.universe_as_of`).
    as_of: NaiveDate,
    decl: MarketDecl,
    scan: LakeScan,
    universe: Universe,
    benchmark: Option<String>,
    /// SB-56: `(board, index)` of each board benchmark of the market.
    boards: Vec<(String, String)>,
}

/// The price scales of the D1 rows the runner reads — the universe's and the
/// benchmark's — after its market-scale normalization ([`LakeScan::read_scales`]).
struct ReadScales {
    /// Every scale of such a row.
    all: BTreeSet<u8>,
    /// `<id> at scale <s>` of each universe instrument with a row off the
    /// account's money scale: the planner refuses its scenarios.
    tradable_off: Vec<String>,
    /// The same for a read instrument the universe does not trade — the
    /// benchmark index, a context lane in points that sizes nothing.
    context_off: Vec<String>,
}

impl MarketPlan {
    fn read_scales(&self) -> ReadScales {
        let money = self.decl.money_scale(self.market);
        let tradable: BTreeSet<&str> = self
            .universe
            .instruments
            .iter()
            .map(|instrument| instrument.instrument_id.as_str())
            .collect();
        let read = tradable
            .iter()
            .copied()
            .chain(self.benchmark.as_deref())
            .chain(self.boards.iter().map(|(_, id)| id.as_str()))
            .collect::<BTreeSet<&str>>();
        let mut scales = ReadScales {
            all: BTreeSet::new(),
            tradable_off: Vec::new(),
            context_off: Vec::new(),
        };
        for id in read {
            let Some(of) = self.scan.read_scales.get(id) else {
                continue;
            };
            scales.all.extend(of.iter().copied());
            let off: Vec<u8> = of.iter().copied().filter(|s| *s != money).collect();
            if off.is_empty() {
                continue;
            }
            let named = format!("{id} at scale {}", listed(off));
            if tradable.contains(id) {
                scales.tradable_off.push(named);
            } else {
                scales.context_off.push(named);
            }
        }
        scales
    }
}

fn boot_document(
    operator: &OperatorFile,
    plan: &Plan,
    markets: &[MarketPlan],
    calendar: &CalendarInput,
) -> Result<BootDocument> {
    let mut routes = Vec::new();
    let mut bindings = Vec::new();
    let mut providers: BTreeSet<&str> = BTreeSet::new();
    for market in markets {
        for capability in &plan.capabilities {
            let decl = operator.capabilities.get(capability).ok_or_else(|| {
                refuse(format!(
                    "capabilities.\"{capability}\" is not stated; the deployment binds it"
                ))
            })?;
            // A lane or the session activity of a minute lane market carries
            // the minute tape's provider (module doc, step 2).
            let tape_derived = capability == derive::SESSION_ACTIVITY
                || plan
                    .lanes
                    .iter()
                    .any(|tf| *capability == format!("OHLCV.{}", tf.code()));
            let minute_lane = MINUTE_LANE_MARKETS.contains(&market.market);
            let primary = match operator.capabilities.get(MINUTES) {
                Some(minutes) if plan.minutes && tape_derived && minute_lane => &minutes.provider,
                // SB-47: outside the minute lane markets `OHLCV.M1` is the lane rolled
                // from the prints.
                _ if plan.minutes && capability == MINUTES && !minute_lane => {
                    &operator
                        .capabilities
                        .get(PRINTS)
                        .ok_or_else(|| {
                            refuse(format!(
                                "capabilities.\"{PRINTS}\" is not stated; the deployment binds it"
                            ))
                        })?
                        .provider
                }
                _ => &decl.provider,
            };
            providers.insert(&decl.provider);
            let route = route_id(market.market, capability);
            routes.push(json!({
                "capability": route, "primary": primary, "fallback": [],
                "semantic_equivalence": "EXACT",
                "timestamp_semantics": decl.timestamp_semantics,
                "revision_policy": decl.revision_policy,
                "unit": currency(market.market),
                "class": decl.class, "budget_priority": decl.budget_priority
            }));
            bindings.push(CapabilityBinding {
                capability: capability.clone(),
                route,
                market: market.market,
                freshness_ns: decl.freshness_ns,
                freshness_clock: decl.freshness_clock,
                conflict_tolerance: Fixed::new(0, 0).map_err(|error| refuse(error.to_string()))?,
            });
        }
    }
    let stated: BTreeSet<&str> = plan.capabilities.iter().map(String::as_str).collect();
    let extra: Vec<&String> = operator
        .capabilities
        .keys()
        .filter(|key| !stated.contains(key.as_str()))
        .collect();
    if !extra.is_empty() {
        return Err(refuse(format!(
            "capabilities states what the deployment does not bind: {} (bound: {})",
            listed(extra),
            listed(&plan.capabilities)
        )));
    }
    let named: BTreeSet<&str> = operator.providers.keys().map(String::as_str).collect();
    if named != providers {
        return Err(refuse(format!(
            "providers must be exactly the providers the capabilities name: stated {}, named {}",
            listed(&named),
            listed(&providers)
        )));
    }
    let mut budgets = serde_json::Map::new();
    let mut rows = serde_json::Map::new();
    for (id, provider) in &operator.providers {
        budgets.insert(id.clone(), provider.budget.clone());
        rows.insert(id.clone(), provider.fault.clone());
    }
    let registry = json!({"route": routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let registry_hash = ProviderRegistry::from_json(&registry.to_string())
        .and_then(|registry| registry.config_hash())
        .map_err(|error| refuse(format!("provider registry: {error}")))?;
    let compact = |bytes: serde_json::Result<Vec<u8>>| bytes.map_err(|e| refuse(e.to_string()));
    Ok(BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: ExecutionMode::Shadow,
            provider_registry_hash: registry_hash,
            // The compact bytes `BootInputs::load` digests each part by.
            fault_profile_hash: digest(&compact(serde_json::to_vec(&profile))?),
            calendar_hash: digest(&compact(serde_json::to_vec(calendar))?),
            session_revision: session_revision(),
            bindings,
            common_required: Vec::new(),
            queue_capacity: operator.boot.queue_capacity,
            clock_tolerance_ns: operator.boot.clock_tolerance_ns,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar: calendar.clone(),
    })
}

#[allow(clippy::too_many_arguments)]
fn shadow_config(
    operator: &OperatorFile,
    plan: &Plan,
    markets: &[MarketPlan],
    boot_path: &Path,
    boot_sha256: &str,
    tape_from_ns: i64,
    regime_basis: Option<&RegimeBasisPin>,
    setup_priority: Option<&SetupPriorityPin>,
) -> Result<Value> {
    let provider = |capability: &str| -> Result<&str> {
        operator
            .capabilities
            .get(capability)
            .map(|decl| decl.provider.as_str())
            .ok_or_else(|| refuse(format!("capabilities.\"{capability}\" is not stated")))
    };
    let mut accounts = Vec::new();
    let mut instruments = Vec::new();
    let mut feeds = Vec::new();
    let mut daily_feeds = Vec::new();
    let mut daily_history = Vec::new();
    let mut benchmarks = Vec::new();
    let mut board_benchmarks = Vec::new();
    let mut venues = Vec::new();
    for market in markets {
        let code = market.market.code();
        let shadow = match (&market.decl.account_id, &market.decl.opening_cash) {
            (Some(account_id), Some(opening_cash)) => {
                accounts.push(json!({
                    "market": code, "account_id": account_id,
                    "opening_cash": opening_cash,
                    "fee_schedule": market.decl.fee_schedule
                }));
                true
            }
            (None, None) => false,
            _ => {
                return Err(refuse(format!(
                    "markets.{code}: account_id and opening_cash are stated together or not at all"
                )));
            }
        };
        for instrument in &market.universe.instruments {
            instruments.push(serde_json::to_value(instrument).map_err(|e| refuse(e.to_string()))?);
        }
        feeds.push(json!({
            "kind": "TAIL", "market": code, "route": route_id(market.market, PRINTS),
            "provider": provider(PRINTS)?
        }));
        // The minute tail only where the lanes take it (SB-47: elsewhere `OHLCV.M1`
        // is rolled from the prints, and a second source on its route would conflict).
        if plan.minutes && MINUTE_LANE_MARKETS.contains(&market.market) {
            feeds.push(json!({
                "kind": "TAIL", "market": code, "route": route_id(market.market, MINUTES),
                "provider": provider(MINUTES)?, "timeframe": "M1"
            }));
        }
        if plan.daily {
            let route = route_id(market.market, DAILY);
            daily_feeds.push(json!({
                "market": code, "route": route, "provider": provider(DAILY)?,
                "ingest": "GENERATION_COMMIT"
            }));
            daily_history.push(json!({
                "market": code, "route": route, "provider": provider(DAILY)?,
                "ingest": "GENERATION_COMMIT", "from": market.decl.daily_history_from
            }));
        }
        if let Some(benchmark) = &market.benchmark {
            benchmarks.push(json!({"market": code, "instrument_id": benchmark}));
        }
        for (board, id) in &market.boards {
            board_benchmarks.push(json!({"market": code, "board": board, "instrument_id": id}));
        }
        venues.push(json!({
            "market": code, "lot_size": VENUE_LOT_SIZE,
            "decision_latency_ns": 0, "submit_latency_ns": 0,
            "stress": {"spread_mult_ppm": VENUE_STRESS_MULT_PPM,
                       "liquidity_div_ppm": VENUE_STRESS_MULT_PPM,
                       "latency_mult_ppm": VENUE_STRESS_MULT_PPM,
                       "adverse_move_ppm": VENUE_ADVERSE_MOVE_PPM},
            "routing": {"cano": SHADOW_CANO, "account_product_code": SHADOW_PRODUCT_CODE},
            "s1_buckets": INTRADAY_DEFAULT_BUCKETS
        }));
        if !shadow
            && let Some(venue) = venues.last_mut()
        {
            venue["fee_schedule"] = json!(market.decl.fee_schedule);
        }
    }
    // The trial's universe axis is the universe this file declares, by
    // content: the instruments array's digest.
    let universe_snapshot = format!(
        "instruments-sha256:{}",
        digest(&serde_json::to_vec(&instruments).map_err(|e| refuse(e.to_string()))?)
    );
    // SB-47: with the minute tape, `M1` is a lane where a market's lanes roll
    // from the prints (outside the minute lane markets).
    let mut lane_timeframes: Vec<Timeframe> = plan.lanes.clone();
    if plan.minutes
        && markets
            .iter()
            .any(|deployed| !MINUTE_LANE_MARKETS.contains(&deployed.market))
    {
        lane_timeframes.insert(0, Timeframe::M1);
    }
    let lanes = if lane_timeframes.is_empty() {
        Value::Null
    } else {
        let mut lanes = json!({
            "timeframes": lane_timeframes.iter().map(|tf| tf.code()).collect::<Vec<_>>(),
            "session_policy": "REGULAR_ONLY"
        });
        if plan.minutes {
            // The minute tape takes the lanes of the minute lane markets (KR and
            // US: a US REST minute is the exchange prints, rated by its prices).
            let sources: serde_json::Map<String, Value> = MINUTE_LANE_MARKETS
                .iter()
                .filter(|market| markets.iter().any(|plan| plan.market == **market))
                .map(|market| (market.code().to_owned(), json!("M1")))
                .collect();
            lanes["source"] = Value::Object(sources);
        }
        lanes
    };
    let mut document = json!({
        "schema": crate::shadow_config::SHADOW_CONFIG_SCHEMA,
        "boot": {"path": boot_path, "sha256": boot_sha256},
        "lake_root": operator.paths.lake_root,
        "quote_max_age_ns": operator.runner.quote_max_age_ns,
        "accounts": accounts,
        "instruments": instruments,
        "runner": {
            "feeds": feeds,
            "daily_feeds": daily_feeds,
            "history": [],
            "daily_history": if daily_history.is_empty() { Value::Null } else { json!(daily_history) },
            "bar_lanes": lanes,
            "derivations": {
                "weekly_from_daily": plan.weekly,
                "facts": plan.derived,
                "tape_from_ns": tape_from_ns,
                "benchmarks": benchmarks,
                // The A11 disclosure gate reads it whatever is derived
                // (`composition/disclosure.rs`).
                "acc_inputs": json!(operator.paths.acc_inputs)
            },
            "trial": {
                "universe_snapshot": universe_snapshot,
                "corporate_action_revision": operator.runner.corporate_action_revision,
                "preregistered_change_axis": operator.runner.preregistered_change_axis
            },
            "quotes": {"source": "LAKE", "lake_root": operator.paths.lake_root,
                       "buckets": INTRADAY_DEFAULT_BUCKETS}
        },
        "venue": venues
    });
    // Written only when named: a document without it is the one an earlier
    // build parses (`shadow_config.rs`, "S04 grade references").
    if let Some(lake) = &operator.paths.analysis_lake {
        document["runner"]["derivations"]["analysis_lake"] = json!(lake);
    }
    // SB-56, written only when named for the same reason.
    if !board_benchmarks.is_empty() {
        document["runner"]["derivations"]["board_benchmarks"] = json!(board_benchmarks);
    }
    if let Some(lake) = &operator.paths.features_lake {
        document["runner"]["derivations"]["features_lake"] = json!(lake);
    }
    // Likewise the regime basis table (`shadow_config.rs`, "Regime
    // basis"): its content, pinned by this document's digest.
    if let Some(pin) = regime_basis {
        document["runner"]["derivations"]["regime_basis"] = json!({
            "path": pin.path, "sha256": pin.sha256, "table": pin.document
        });
    }
    // Likewise the setup packages' capital priority table (`shadow_config.rs`,
    // "Setup priority"), which only a deployment of a setup package carries.
    if let Some(pin) = setup_priority {
        document["runner"]["derivations"]["setup_priority"] = json!({
            "path": pin.path, "sha256": pin.sha256, "table": pin.document
        });
    }
    // Likewise the gate preview's switch (`shadow_config.rs`, "The gate
    // preview"): checked when the document is loaded back.
    if let Some(every) = operator.runner.gate_preview_every_s {
        document["runner"]["gate_preview_every_s"] = json!(every);
    }
    // Likewise the entry grades and the planning pass's selection (`shadow_config.rs`, "The
    // planning pass").
    if let Some(grades) = &operator.runner.entry_grades {
        document["runner"]["entry_grades"] = json!(grades);
    }
    if let Some(resting) = &operator.runner.resting {
        document["runner"]["resting"] = json!(resting);
    }
    if let Some(pre_open) = &operator.runner.pre_open {
        document["runner"]["pre_open"] = json!(pre_open);
    }
    if let Some(earnings) = &operator.runner.earnings {
        document["runner"]["earnings"] = json!(earnings);
    }
    // The session each market's universe was resolved through (module doc, step 4, "The
    // morning refresh"; `shadow_config.rs`, "The universe's session").
    document["runner"]["universe_as_of"] = markets
        .iter()
        .map(|market| {
            (
                market.market.code().to_owned(),
                json!(market.as_of.to_string()),
            )
        })
        .collect::<serde_json::Map<String, Value>>()
        .into();
    // Likewise the paper venues: a Shadow-only deployment's document is
    // unchanged (`shadow_config.rs`, "Paper venues").
    if !operator.paper.is_empty() {
        document["paper"] =
            serde_json::to_value(&operator.paper).map_err(|e| refuse(e.to_string()))?;
    }
    // And the live accounts (`live_config.rs`, "[[live]]").
    // Each stamped with the same-principal release the deployment records, so the
    // release is in its declaration digest (an ON given under the other shape reads
    // OFF) and execd opens it only beside the same manifest record.
    if !operator.live.is_empty() {
        let stamped: Vec<crate::live_config::LiveVenueDecl> = operator
            .live
            .iter()
            .cloned()
            .map(|mut live| {
                live.same_principal = operator.deployment.live_same_principal.clone();
                live
            })
            .collect();
        document["live"] = serde_json::to_value(&stamped).map_err(|e| refuse(e.to_string()))?;
    }
    Ok(document)
}

fn host_deployment(operator: &OperatorFile) -> Value {
    let mut document = json!({
        "schema": "host_deployment.v1",
        "release_bundle": operator.paths.release_bundle,
        "legacy_root": operator.paths.repo,
        "credentials": {
            "broker_owner": "STOCK_EXECD",
            "runtime_has_broker_credentials": false,
            "surface_has_broker_credentials": false,
            "execd_has_broker_credentials": operator.deployment.execd_has_broker_credentials,
            "isolated_service_identity": operator.deployment.isolated_service_identity
        },
        "minimum_disk_bytes": operator.deployment.minimum_disk_bytes,
        "observation_max_age_ns": operator.deployment.observation_max_age_ns,
    });
    if let Some(exemption) = &operator.deployment.paper_identity_exemption {
        document["credentials"]["paper_identity_exemption"] = json!({
            "approved_by": exemption.approved_by,
            "decided_on": exemption.decided_on,
        });
    }
    if let Some(release) = &operator.deployment.live_same_principal {
        document["credentials"]["live_same_principal"] = json!({
            "approved_by": release.approved_by,
            "decided_on": release.decided_on,
        });
    }
    if let Some(clock_sync) = &operator.deployment.clock_sync {
        document["clock_sync"] = clock_sync.clone();
    }
    if let Some(store) = &operator.deployment.legacy_task_store {
        document["legacy_task_store"] = json!(store);
    }
    // A live deployment pins its two principals beside the command line that names them
    // (re-audit 1c, `cutover::LiveIdentityPin`): the live execd holds its `--execd-sid`,
    // its process token and its `--runtime-sid` to these (`live_identity` checked them).
    if let Some(live_sid) = operator
        .identities
        .live_execd_sid
        .as_ref()
        .filter(|_| !operator.live.is_empty())
    {
        document["live_identity"] = json!({
            "runtime_sid": operator.identities.runtime_sid,
            "live_execd_sid": live_sid,
        });
    }
    // An isolated deployment pins the Shadow / paper execd's two principals the same way
    // (owner decision 7, `cutover::PaperIdentityPin`): that execd holds its `--execd-sid`,
    // its process token and its `--runtime-sid` to these (`paper_execd_identity` checked them).
    if operator.deployment.isolated_service_identity {
        document["paper_identity"] = json!({
            "runtime_sid": operator.identities.runtime_sid,
            "execd_sid": operator.identities.execd_sid,
        });
    }
    document
}

#[derive(Serialize)]
struct StockctlToml {
    runtime_exe: PathBuf,
    execd_exe: PathBuf,
    surface_exe: PathBuf,
    human_exe: PathBuf,
    runtime_args: Vec<String>,
    execd_args: Vec<String>,
    surface_args: Vec<String>,
    execd_state_dir: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    restart_limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    restart_reset_after_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_timeout_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stop_timeout_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    health_stale_after_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collector: Option<CollectorToml>,
    #[serde(skip_serializing_if = "Option::is_none")]
    broker_view: Option<CollectorToml>,
    #[serde(skip_serializing_if = "Option::is_none")]
    live_execd: Option<LiveExecdToml>,
    #[serde(skip_serializing_if = "Option::is_none")]
    execd_task: Option<ExecdTaskToml>,
    #[serde(skip_serializing_if = "Option::is_none")]
    log: Option<LogToml>,
}

/// `[execd_task]` (`supervisor::config::ExecdTaskConfig`).
#[derive(Serialize)]
struct ExecdTaskToml {
    task: String,
    pipe_namespace: String,
    sid: String,
}

/// `[live_execd]` (`supervisor::config::LiveExecdConfig`).
#[derive(Serialize)]
struct LiveExecdToml {
    exe: PathBuf,
    state_dir: PathBuf,
    args: Vec<String>,
    /// Absent under the same-principal release: stockctl spawns it.
    #[serde(skip_serializing_if = "Option::is_none")]
    task: Option<String>,
    pipe_namespace: String,
    /// Absent under the same-principal release.
    #[serde(skip_serializing_if = "Option::is_none")]
    sid: Option<String>,
}

#[derive(Serialize)]
struct LogToml {
    dir: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    keep: Option<usize>,
}

#[derive(Serialize)]
struct CollectorToml {
    exe: PathBuf,
    args: Vec<String>,
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

/// Both supervisor files: the Shadow one, and the first boot's — the same
/// platform without the Shadow runner and venue and without the collector,
/// which creates `runtime.sqlite` (and writes the authority marker) so the
/// packages can be registered into it before the runner first boots.
fn stockctl_files(
    operator: &OperatorFile,
    deployment: &Path,
    shadow: Option<(&Path, &str)>,
    boot: &Path,
    markets: &[MarketPlan],
    us_venues: Option<&Path>,
) -> Result<String> {
    let bin = |name: &str| operator.paths.install_dir.join(name);
    let ids = &operator.identities;
    let mut common = vec![
        "--deployment".to_owned(),
        text(deployment),
        "--authority-root".to_owned(),
        text(&operator.paths.authority_root),
    ];
    if let Some(session) = &ids.session {
        common.extend(["--session".to_owned(), session.clone()]);
    }
    common.extend([
        "--pipe".to_owned(),
        ids.pipe_namespace.clone(),
        "--runtime-sid".to_owned(),
        ids.runtime_sid.clone(),
        "--execd-sid".to_owned(),
        ids.execd_sid.clone(),
    ]);
    let mut runtime_args = common.clone();
    runtime_args.extend([
        "--human-pipe".to_owned(),
        ids.pipe_namespace.clone(),
        "--human-sid".to_owned(),
        ids.operator_sid.clone(),
    ]);
    // Every account the deployment opens, in market order, then every
    // `[[paper]]` account in declaration order: the human pipe serves each, and
    // nothing else. A paper account's kill, pause, release and resume are its
    // own (`plan/LIVE.md` LIVE-13 — `stockctl kill|pause|release|resume
    // --account <paper account>`); without it on the pipe no control row of
    // that account could be written and its kill would not exist.
    for market in markets {
        if let Some(account_id) = &market.decl.account_id {
            runtime_args.extend(["--human-account".to_owned(), account_id.clone()]);
        }
    }
    for paper in &operator.paper {
        runtime_args.extend(["--human-account".to_owned(), paper.account_id.clone()]);
    }
    // Then every `[[live]]` account: its kill and pause, and the owner's
    // `LIVE_ENABLE` / `LIVE_DISABLE`, are addressed to it alone.
    for live in &operator.live {
        runtime_args.extend(["--human-account".to_owned(), live.account_id.clone()]);
    }
    // The Shadow / paper execd in its own state directory (item A,
    // [`PAPER_EXECD_STATE_DIR`]): its own authority root there — the marker
    // binds a root to one state directory, and the runtime's root is the
    // runtime's, as the live execd's is — and the runtime's directory read only.
    let execd_state = operator.paths.state_dir.join(PAPER_EXECD_STATE_DIR);
    let mut execd_args: Vec<String> = Vec::with_capacity(common.len() + 2);
    for pair in common.chunks(2) {
        execd_args.push(pair[0].clone());
        if let Some(value) = pair.get(1) {
            execd_args.push(if pair[0] == "--authority-root" {
                text(&execd_state)
            } else {
                value.clone()
            });
        }
    }
    execd_args.extend(["--shared-state".to_owned(), text(&operator.paths.state_dir)]);
    let mut collector = None;
    let mut broker_view = None;
    let mut live_execd = None;
    // Owner decision 7: an isolated deployment's execd is started by its task as
    // identities.execd_sid and adopted by stockctl ([`paper_execd_identity`] checked the
    // identity before). The first boot's file (no shadow config) spawns it as before - step
    // o's decision, [`adopts_execd`]: the task's one action names the Shadow file, and a
    // first boot opens no venue.
    let execd_task = adopts_execd(
        operator.deployment.isolated_service_identity,
        shadow.is_none(),
    )
    .then(|| ExecdTaskToml {
        task: PAPER_EXECD_TASK.to_owned(),
        pipe_namespace: ids.pipe_namespace.clone(),
        sid: ids.execd_sid.clone(),
    });
    if let Some((path, sha256)) = shadow {
        // The live accounts' execd and the runtime's second link to it
        // (`[[live]]`, `live_identity` checked the identity before).
        if let Some(live_sid) = ids
            .live_execd_sid
            .as_ref()
            .filter(|_| !operator.live.is_empty())
        {
            let namespace = live_pipe_namespace(&ids.pipe_namespace);
            runtime_args.extend([
                "--live-pipe".to_owned(),
                namespace.clone(),
                "--live-execd-sid".to_owned(),
                live_sid.clone(),
            ]);
            let state_dir = operator.paths.state_dir.join(LIVE_EXECD_STATE_DIR);
            let session = ids
                .session
                .clone()
                .unwrap_or_else(|| crate::local::DEFAULT_SESSION_ID.to_owned());
            // Under the same-principal release stockctl spawns it as its own child:
            // no task, no principal to adopt it as.
            let adopted = operator.deployment.live_same_principal.is_none();
            live_execd = Some(LiveExecdToml {
                task: adopted.then(|| LIVE_EXECD_TASK.to_owned()),
                pipe_namespace: namespace.clone(),
                sid: adopted.then(|| live_sid.clone()),
                exe: bin(crate::cutover::LIVE_EXECD_IMAGE),
                args: vec![
                    "--deployment".to_owned(),
                    text(deployment),
                    // Its own authority root: the marker binds a root to one
                    // state directory, and the runtime's root is the runtime's.
                    "--authority-root".to_owned(),
                    text(&state_dir),
                    "--session".to_owned(),
                    crate::live_config::live_session_id(&session),
                    "--pipe".to_owned(),
                    namespace,
                    "--runtime-sid".to_owned(),
                    ids.runtime_sid.clone(),
                    "--execd-sid".to_owned(),
                    live_sid.clone(),
                    "--shadow-config".to_owned(),
                    text(path),
                    "--shadow-config-sha256".to_owned(),
                    sha256.to_owned(),
                    "--execd-role".to_owned(),
                    "live".to_owned(),
                    "--shared-state".to_owned(),
                    text(&operator.paths.state_dir),
                ],
                state_dir,
            });
        }
        if let Some(reader) = &operator.broker_view {
            broker_view = Some(CollectorToml {
                exe: bin("stock-broker-view.exe"),
                args: vec![
                    "--repo-root".to_owned(),
                    text(&operator.paths.repo),
                    "--env-file".to_owned(),
                    text(&reader.env_file),
                    "--salt-file".to_owned(),
                    text(&reader.salt_file),
                    "--account-seq".to_owned(),
                    reader.account_seq.unwrap_or(1).to_string(),
                    // Always stated (re-audit 3): the directory every [[live]]
                    // account is held to is the one the reader runs with.
                    "--token-cache-dir".to_owned(),
                    text(&broker_view_token_cache(operator, reader)),
                ],
            });
        }
        for args in [&mut runtime_args, &mut execd_args] {
            args.extend([
                "--shadow-config".to_owned(),
                text(path),
                "--shadow-config-sha256".to_owned(),
                sha256.to_owned(),
            ]);
        }
        let mut args = vec![
            "--env-file".to_owned(),
            text(&operator.paths.collector_env_file),
            "--market".to_owned(),
            markets
                .iter()
                .map(|market| market.market.code())
                .collect::<Vec<_>>()
                .join(","),
            "--calendar".to_owned(),
            text(boot),
            "--lake-root".to_owned(),
            text(&operator.paths.lake_root),
            "--quotes".to_owned(),
            // The lake pin authority the collector's gc of `bars` S1 and
            // `bars_rest` reads (`stock_stream::lake_gc`): the runtime's own
            // database, so a generation a trial or an open run read is kept.
            "--runtime-db".to_owned(),
            text(&operator.paths.state_dir.join(packages::RUNTIME_DATABASE)),
        ];
        if operator.capabilities.contains_key(MINUTES) {
            // The REST tape shares the Python quote client's token cache:
            // one issued token per app key (`stock_stream::rest`).
            args.extend([
                "--rest-tape".to_owned(),
                "--token-cache-dir".to_owned(),
                text(&operator.paths.authority_root),
            ]);
            // The ranking polls ride the tape's REST session (`[collector] ranks`,
            // checked by [`collector_ranks`]).
            if !operator.collector.ranks.is_empty() {
                args.extend(["--ranks".to_owned(), operator.collector.ranks.join(",")]);
            }
            // A tape per quote key (`[collector] tape_keys`, checked by [`collector_tape_keys`]).
            let tape_keys = operator.collector.tape_keys.unwrap_or(DEFAULT_TAPE_KEYS);
            if tape_keys > 1 {
                args.extend(["--tape-keys".to_owned(), tape_keys.to_string()]);
            }
        }
        if let Some(venues) = us_venues {
            args.extend(["--us-venues".to_owned(), text(venues)]);
        }
        collector = Some(CollectorToml {
            exe: bin("stock-stream.exe"),
            args,
        });
    }
    let document = StockctlToml {
        runtime_exe: bin("stock-runtime.exe"),
        execd_exe: bin("stock-execd.exe"),
        surface_exe: bin("stock-surface.exe"),
        human_exe: bin("stock-human.exe"),
        runtime_args,
        execd_args,
        surface_args: vec!["--deployment".to_owned(), text(deployment)],
        execd_state_dir: execd_state,
        restart_limit: operator.supervisor.restart_limit,
        restart_reset_after_ms: operator.supervisor.restart_reset_after_ms,
        start_timeout_ms: operator.supervisor.start_timeout_ms,
        stop_timeout_ms: operator.supervisor.stop_timeout_ms,
        health_stale_after_ms: operator.supervisor.health_stale_after_ms,
        log: match (&operator.supervisor.log_dir, shadow) {
            (Some(dir), Some(_)) => Some(LogToml {
                dir: dir.clone(),
                max_bytes: operator.supervisor.log_max_bytes,
                keep: operator.supervisor.log_keep,
            }),
            (None, _)
                if operator.supervisor.log_max_bytes.is_some()
                    || operator.supervisor.log_keep.is_some() =>
            {
                return Err(refuse(
                    "[supervisor] log_max_bytes / log_keep without log_dir: name the directory",
                ));
            }
            _ => None,
        },
        collector,
        broker_view,
        live_execd,
        execd_task,
    };
    let body = toml::to_string(&document).map_err(|error| refuse(error.to_string()))?;
    Ok(format!(
        "# Generated by `stockctl deploy init`; regenerate rather than edit — the\n\
         # shadow config digest below is the file's own.\n{body}"
    ))
}

// ── writing and loading ──────────────────────────────────────────────────────

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes)
        .and_then(|()| std::fs::rename(&temporary, path))
        .map_err(|error| refuse(format!("write {}: {error}", path.display())))
}

/// A lease clock that reads one instant, for the rehearsal's registry calls.
struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> std::result::Result<i64, DomainError> {
        Ok(self.0)
    }
}

/// What the rehearsal's runner held after its boot.
#[derive(Debug)]
pub struct Rehearsal {
    /// `(market, universe size, instruments with ≥ 60 D1, ≥ 252 D1)`.
    pub daily: Vec<(MarketId, usize, usize, usize)>,
    /// `(market, benchmark, D1 bars held)`.
    pub benchmarks: Vec<(MarketId, String, usize)>,
    /// `(market, the benchmark's regime as the runner reads it at the
    /// rehearsal instant)` — every market with a benchmark
    /// (`Runner::market_regime`: the KR §5-3 regime and vol axes and the KR
    /// exit regime).
    pub regimes: Vec<(MarketId, Option<RegimeReading>)>,
    /// `(market, instrument, the regime basis its §5-3 vol axis reads at the
    /// rehearsal instant)` — each market's first universe instrument
    /// (`Runner::sizing_basis`; `None` = none stated, the axis not ready).
    pub bases: Vec<(MarketId, String, Option<BasisEvidence>)>,
    /// `strategy@version` activated.
    pub activated: Vec<String>,
    /// `(market, instruments the lake holds D1 rows of but the runner's store
    /// holds none of after its boot, why)` — every market with such an
    /// instrument; a market where it is every instrument refuses the
    /// rehearsal instead.
    pub without_history: Vec<(MarketId, usize, String)>,
}

/// Why the lake's rows of `ids` are not in the store the runner booted with:
/// the latest commit instant of their generations against the instant the
/// boot took its history up to.
fn history_gap(market: &MarketPlan, ids: &[&str], cut_ns: i64) -> String {
    let after = ids
        .iter()
        .filter(|id| {
            market
                .scan
                .committed
                .get(**id)
                .is_some_and(|at| *at > cut_ns)
        })
        .count();
    let latest = ids
        .iter()
        .filter_map(|id| market.scan.committed.get(*id))
        .max()
        .copied();
    let instant = |ns: i64| chrono::DateTime::from_timestamp_nanos(ns).to_rfc3339();
    if after > 0 {
        format!(
            "{after} of them are held only by generations committed after {} (latest {}): \
             not knowable at the runner's boot",
            instant(cut_ns),
            latest.map_or_else(|| "-".to_owned(), instant)
        )
    } else {
        format!(
            "their generations were committed by {} and knowable at {}: the runner's daily \
             backfill took them and the store holds none — a runner defect",
            latest.map_or_else(|| "-".to_owned(), instant),
            instant(cut_ns)
        )
    }
}

/// Boots the Shadow runner from the written config in a scratch state
/// directory (module doc, step 6).
fn rehearse(
    config: &ShadowConfig,
    release_identity: &str,
    packages: &[Package],
    markets: &[MarketPlan],
    now_ns: i64,
) -> Result<Rehearsal> {
    let scratch = std::env::temp_dir().join(format!(
        "stock-deploy-rehearsal-{}-{now_ns}",
        std::process::id()
    ));
    std::fs::create_dir(&scratch)
        .map_err(|error| refuse(format!("rehearsal {}: {error}", scratch.display())))?;
    let result = rehearse_in(
        &scratch,
        config,
        release_identity,
        packages,
        markets,
        now_ns,
    );
    let cleaned = std::fs::remove_dir_all(&scratch);
    let rehearsal = result?;
    cleaned.map_err(|error| {
        refuse(format!(
            "the rehearsal passed but its scratch directory {} could not be removed: {error}",
            scratch.display()
        ))
    })?;
    Ok(rehearsal)
}

fn rehearse_in(
    scratch: &Path,
    config: &ShadowConfig,
    release_identity: &str,
    packages: &[Package],
    markets: &[MarketPlan],
    now_ns: i64,
) -> Result<Rehearsal> {
    let actor = "stockctl-deploy-rehearsal";
    let failed = |stage: &str, error: &dyn std::fmt::Display| {
        refuse(format!(
            "rehearsal: {stage}: {error} — the runtime would refuse this deployment at boot"
        ))
    };
    sqlite::open_with_wal_at(
        &scratch.join(packages::RUNTIME_DATABASE),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
        now_ns - 3_000_000_000,
        LeasePolicy::DEFAULT,
    )
    .and_then(|mut db| db.release_lease())
    .map_err(|error| failed("runtime.sqlite", &error))?;
    let sources: Vec<PathBuf> = packages.iter().map(|p| p.source.clone()).collect();
    packages::register(scratch, &sources, &At(now_ns - 2_000_000_000), actor)
        .map_err(|error| failed("packages register", &error))?;
    let activated: Vec<String> = packages
        .iter()
        .map(|p| format!("{}@{}", p.strategy_id, p.version))
        .collect();
    let members = activated
        .iter()
        .map(|token| Member::parse(token))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| failed("packages activate", &error))?;
    packages::activate(scratch, &members, 0, &At(now_ns - 1_000_000_000), actor)
        .map_err(|error| failed("packages activate", &error))?;
    let at = Time {
        monotonic_ns: 0,
        unix_ns: now_ns,
    };
    let mut host = HostService::open(
        scratch,
        ServiceKind::Runtime,
        "stock-deploy-rehearsal",
        at,
        LeasePolicy::DEFAULT,
        2_000_000_000,
    )
    .map_err(|error| failed("runtime open", &error))?;
    config
        .initialize_accounts(&mut host, at)
        .map_err(|error| failed("accounts", &error))?;
    let runner_config = config
        .runner_config(release_identity, at)
        .map_err(|error| failed("runner config", &error))?;
    let runner = Runner::boot(&mut host, runner_config, at)
        .map_err(|error| failed("Runner::boot", &error))?;
    let bars = runner.bars();
    let mut daily = Vec::new();
    let mut benchmarks = Vec::new();
    let mut regimes = Vec::new();
    let mut bases = Vec::new();
    let mut without_history = Vec::new();
    for market in markets {
        // An instrument the lake holds rows of and the store holds none of
        // is named, never counted as a silent zero (a first boot takes the
        // history knowable at its own instant, `runner.rs` "Boot").
        let mut expected: Vec<&str> = market
            .universe
            .instruments
            .iter()
            .map(|i| i.instrument_id.as_str())
            .chain(market.benchmark.as_deref())
            .chain(market.boards.iter().map(|(_, id)| id.as_str()))
            .filter(|id| market.scan.rows.contains_key(*id))
            .collect();
        expected.sort_unstable();
        let empty: Vec<&str> = expected
            .iter()
            .copied()
            .filter(|id| bars.completed_len(id, Timeframe::D1) == 0)
            .collect();
        if !empty.is_empty() {
            let why = history_gap(market, &empty, now_ns);
            if empty.len() == expected.len() {
                return Err(refuse(format!(
                    "rehearsal: the runner booted holding no {} D1 bar of the {} instruments the \
                     lake holds rows of ({}); {why}",
                    market.market,
                    expected.len(),
                    listed(&empty)
                )));
            }
            without_history.push((
                market.market,
                empty.len(),
                format!("{}; {why}", listed(&empty)),
            ));
        }
        let held: Vec<usize> = market
            .universe
            .instruments
            .iter()
            .map(|i| bars.completed_len(&i.instrument_id, Timeframe::D1))
            .collect();
        daily.push((
            market.market,
            held.len(),
            held.iter()
                .filter(|n| **n >= stock_data::structure::breakout::RECTANGLE_MIN_BARS)
                .count(),
            held.iter()
                .filter(|n| **n >= stock_data::structure::breakout::MOMENTUM_52W_MIN_BARS)
                .count(),
        ));
        if let Some(benchmark) = &market.benchmark {
            // Context, never a candidate, whatever the packages derive.
            if !runner.is_benchmark(benchmark) {
                return Err(refuse(format!(
                    "rehearsal: the runner does not hold {benchmark} as the {} benchmark — it                      would be read as a universe member",
                    market.market
                )));
            }
            benchmarks.push((
                market.market,
                benchmark.clone(),
                bars.completed_len(benchmark, Timeframe::D1),
            ));
            regimes.push((market.market, runner.market_regime(market.market, now_ns)));
        }
        // SB-56: a board benchmark is context too, never a universe member.
        for (board, id) in &market.boards {
            if !runner.is_benchmark(id) {
                return Err(refuse(format!(
                    "rehearsal: the runner does not hold {id} as the {} {board} benchmark — it                      would be read as a universe member",
                    market.market
                )));
            }
        }
        if let Some(first) = market.universe.instruments.first() {
            bases.push((
                market.market,
                first.instrument_id.clone(),
                runner.sizing_basis(market.market, &first.instrument_id, now_ns),
            ));
        }
    }
    drop(runner);
    drop(host);
    Ok(Rehearsal {
        daily,
        benchmarks,
        regimes,
        bases,
        activated,
        without_history,
    })
}

// ── the generator ────────────────────────────────────────────────────────────

/// One market's line of [`Generated::universes`].
pub type UniverseSummary = (MarketId, String, usize, usize, Vec<u8>, u8, Vec<String>);

/// What `deploy init` wrote and verified.
#[derive(Debug)]
pub struct Generated {
    /// `(file, sha256)` of every file written, in writing order.
    pub files: Vec<(PathBuf, String)>,
    pub boot_sha256: String,
    pub shadow_config_sha256: String,
    /// `(market, universe source, instruments, rows, price scales, account
    /// scale, context lanes off it)`: the price scales are those of the rows
    /// the runner reads (the universe's and the benchmark's) after its
    /// market-scale normalization; a context lane is a read instrument the
    /// universe does not trade (the benchmark index, in points), named with
    /// its scales off the account's — it sizes nothing, so it is not warned.
    pub universes: Vec<UniverseSummary>,
    pub bound: Vec<String>,
    pub unbound: Vec<String>,
    pub warnings: Vec<String>,
    pub rehearsal: Rehearsal,
    /// The Monday commands, in order.
    pub commands: Vec<String>,
    /// The regime basis table pinned (`runner.derivations.regime_basis`):
    /// `(file, version, sha256)`; `None` = none.
    pub regime_basis: Option<(PathBuf, String, String)>,
    /// The capital priority table pinned (`runner.derivations.setup_priority`):
    /// `(file, as_of, sha256)`; `None` = none (no setup package deployed).
    pub setup_priority: Option<(PathBuf, String, String)>,
    /// The universes against the shadow config in place before (module doc, "The morning
    /// refresh"), also written to [`UNIVERSE_DIFF_FILE`].
    pub universe_diff: UniverseDiff,
}

/// Reads the operator file at `path`, writes the deployment's files into its
/// output directory, and loads each back (module doc). `now_ns` is today:
/// the backfill's last day and the rehearsal's instant.
pub fn init(path: &Path, now_ns: i64) -> Result<Generated> {
    init_staged(path, now_ns, false)
}

/// [`init`], into the output directory's stage slot when `staged` (module doc, step 4,
/// "Staged").
pub fn init_staged(path: &Path, now_ns: i64, staged: bool) -> Result<Generated> {
    let text = String::from_utf8(read(path, "operator file")?)
        .map_err(|_| refuse("operator file is not UTF-8"))?;
    let operator = OperatorFile::parse(&text)?;
    generate(operator, now_ns, staged)
}

/// What [`promote`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Promoted {
    /// The output directory promoted into.
    pub output_dir: PathBuf,
    /// `(file, sha256)` of every file promoted, in the manifest's order.
    pub files: Vec<(String, String)>,
    /// The live documents the new set lacks, moved into the backup.
    pub removed: Vec<String>,
    /// The backup of the set in place before.
    pub backup: PathBuf,
    /// The stage, renamed `promoted-<run id>`.
    pub promoted_stage: PathBuf,
}

/// Promotes `<output_dir>/staged` into `output_dir` (module doc, step 4, "Staged") as run
/// `run_id` (a file-name-safe id, the restart's): `Err` with why — no stage, a staged or live
/// file off the manifest (nothing changed, the stage kept), or `PROMOTE_FAILED` (every file
/// restored from the backup).
pub fn promote(output_dir: &Path, run_id: &str) -> Result<Promoted> {
    promote_failing_after(output_dir, run_id, None)
}

/// [`promote`], failing after `fail_after` files were swapped (a test of the restore; `None` =
/// never).
#[doc(hidden)]
pub fn promote_failing_after(
    output_dir: &Path,
    run_id: &str,
    fail_after: Option<usize>,
) -> Result<Promoted> {
    if run_id.is_empty()
        || !run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(refuse(format!("run id {run_id:?}: [A-Za-z0-9_-]+ only")));
    }
    let stage = output_dir.join(STAGE_DIR);
    let manifest_path = stage.join(STAGE_MANIFEST_FILE);
    if !manifest_path.exists() {
        return Err(refuse(format!(
            "NO_STAGE: {} does not exist — nothing to promote",
            manifest_path.display()
        )));
    }
    let manifest: Value = serde_json::from_slice(&read(&manifest_path, "stage manifest")?)
        .map_err(|error| refuse(format!("{}: {error}", manifest_path.display())))?;
    if manifest["schema"] != STAGE_MANIFEST_SCHEMA {
        return Err(refuse(format!(
            "{}: not a {STAGE_MANIFEST_SCHEMA} manifest",
            manifest_path.display()
        )));
    }
    let name_of = |value: &Value| -> Result<String> {
        let name = value.as_str().unwrap_or_default();
        if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(refuse(format!(
                "{}: {name:?} is not a file name",
                manifest_path.display()
            )));
        }
        Ok(name.to_owned())
    };
    let mut files: Vec<(String, String)> = Vec::new();
    for file in manifest["files"].as_array().into_iter().flatten() {
        let sha256 = file["sha256"].as_str().unwrap_or_default().to_owned();
        files.push((name_of(&file["name"])?, sha256));
    }
    let mut base: BTreeMap<String, Option<String>> = BTreeMap::new();
    for file in manifest["base"].as_array().into_iter().flatten() {
        base.insert(
            name_of(&file["name"])?,
            file["sha256"].as_str().map(str::to_owned),
        );
    }
    let removes: Vec<String> = manifest["removes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(name_of)
        .collect::<Result<_>>()?;
    if files.is_empty() {
        return Err(refuse(format!(
            "{}: no file to promote",
            manifest_path.display()
        )));
    }
    let live_sha = |name: &str| -> Result<Option<String>> {
        match std::fs::read(output_dir.join(name)) {
            Ok(bytes) => Ok(Some(digest(&bytes))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(refuse(format!(
                "{}: {error}",
                output_dir.join(name).display()
            ))),
        }
    };
    // 1: the stage and the live set as the manifest states them — nothing changes otherwise.
    for (name, sha256) in &files {
        let bytes = read(&stage.join(name), "staged file")?;
        if digest(&bytes) != *sha256 {
            return Err(refuse(format!(
                "STAGE_MISMATCH: {} has sha256 {}, the manifest {sha256}",
                stage.join(name).display(),
                digest(&bytes)
            )));
        }
    }
    let touched: Vec<String> = files
        .iter()
        .map(|(name, _)| name.clone())
        .chain(removes.iter().cloned())
        .collect();
    for name in &touched {
        let stated = base.get(name).cloned().flatten();
        let live = live_sha(name)?;
        if live != stated {
            return Err(refuse(format!(
                "BASE_MISMATCH: {} is {} in place, {} when staged — an install or a hand edit \
                 since; nothing promoted",
                output_dir.join(name).display(),
                live.as_deref().unwrap_or("absent"),
                stated.as_deref().unwrap_or("absent")
            )));
        }
    }
    // 2: the backup of the live set.
    let backup = output_dir.join("promote-backup").join(run_id);
    std::fs::create_dir_all(&backup)
        .map_err(|error| refuse(format!("{}: {error}", backup.display())))?;
    for name in &touched {
        let live = output_dir.join(name);
        if live.exists() {
            std::fs::copy(&live, backup.join(name))
                .map_err(|error| refuse(format!("backup {}: {error}", live.display())))?;
        }
    }
    // 3: the swap; 4: the check; any failure restores the whole set from the backup.
    let swap = || -> std::result::Result<(), String> {
        for (index, (name, _)) in files.iter().enumerate() {
            if fail_after == Some(index) {
                return Err(format!("stopped after {index} file(s) (test)"));
            }
            let temporary = output_dir.join(format!("{name}.promote-tmp"));
            std::fs::copy(stage.join(name), &temporary)
                .map_err(|error| format!("{}: {error}", temporary.display()))?;
            std::fs::rename(&temporary, output_dir.join(name))
                .map_err(|error| format!("{}: {error}", output_dir.join(name).display()))?;
        }
        for name in &removes {
            let live = output_dir.join(name);
            if live.exists() {
                std::fs::remove_file(&live)
                    .map_err(|error| format!("{}: {error}", live.display()))?;
            }
        }
        for (name, sha256) in &files {
            let live = std::fs::read(output_dir.join(name))
                .map_err(|error| format!("{}: {error}", output_dir.join(name).display()))?;
            if digest(&live) != *sha256 {
                return Err(format!("{name} is not the staged file after the swap"));
            }
        }
        Ok(())
    };
    if let Err(why) = swap() {
        let mut restore_failed = Vec::new();
        for name in &touched {
            let live = output_dir.join(name);
            let _ = std::fs::remove_file(output_dir.join(format!("{name}.promote-tmp")));
            let saved = backup.join(name);
            let restored = if saved.exists() {
                std::fs::copy(&saved, &live).map(|_| ())
            } else if live.exists() {
                std::fs::remove_file(&live)
            } else {
                Ok(())
            };
            if let Err(error) = restored {
                restore_failed.push(format!("{}: {error}", live.display()));
            }
        }
        return Err(refuse(if restore_failed.is_empty() {
            format!(
                "PROMOTE_FAILED {why} — every file restored from {}",
                backup.display()
            )
        } else {
            format!(
                "PROMOTE_FAILED {why} — and the restore from {} failed for {}",
                backup.display(),
                restore_failed.join("; ")
            )
        }));
    }
    // 5: the stage is spent.
    let promoted_stage = output_dir.join(format!("promoted-{run_id}"));
    std::fs::rename(&stage, &promoted_stage).map_err(|error| {
        refuse(format!(
            "{} promoted, but renaming it: {error}",
            stage.display()
        ))
    })?;
    Ok(Promoted {
        output_dir: output_dir.to_path_buf(),
        files,
        removed: removes,
        backup,
        promoted_stage,
    })
}

fn absolute(paths: &PathsDecl) -> Result<()> {
    let mut all = vec![
        ("repo", &paths.repo),
        ("install_dir", &paths.install_dir),
        ("state_dir", &paths.state_dir),
        ("authority_root", &paths.authority_root),
        ("lake_root", &paths.lake_root),
        ("output_dir", &paths.output_dir),
        ("release_bundle", &paths.release_bundle),
        ("calendar", &paths.calendar),
        ("benchmarks", &paths.benchmarks),
        ("collector_env_file", &paths.collector_env_file),
    ];
    all.extend(paths.acc_inputs.iter().map(|p| ("acc_inputs", p)));
    all.extend(paths.analysis_lake.iter().map(|p| ("analysis_lake", p)));
    all.extend(paths.features_lake.iter().map(|p| ("features_lake", p)));
    all.extend(paths.regime_basis.iter().map(|p| ("regime_basis", p)));
    all.extend(paths.setup_priority.iter().map(|p| ("setup_priority", p)));
    all.extend(paths.packages.iter().map(|p| ("packages", p)));
    for (name, path) in all {
        if !path.is_absolute() {
            return Err(refuse(format!(
                "paths.{name} must be absolute: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

/// `[collector] ranks` (lead 46 2026-10-13): each a list `rank_snap.v1` records, once; only
/// with the REST tape the polls run beside; and named whenever a deployed package discovers
/// with the intraday momentum rule — never turned on by itself.
fn collector_ranks(operator: &OperatorFile, packages: &[Package]) -> Result<()> {
    let ranks = &operator.collector.ranks;
    let mut seen = BTreeSet::new();
    for list in ranks {
        if !COLLECTOR_RANK_LISTS.contains(&list.as_str()) || !seen.insert(list.as_str()) {
            return Err(refuse(format!(
                "{COLLECTOR_RANK_LIST_INVALID}: [collector] ranks names {list:?} - each of {} at most once (the lists rank_snap.v1 records)",
                COLLECTOR_RANK_LISTS.join(", ")
            )));
        }
    }
    if !ranks.is_empty() && !operator.capabilities.contains_key(MINUTES) {
        return Err(refuse(format!(
            "{COLLECTOR_RANKS_WITHOUT_REST_TAPE}: [collector] ranks needs the REST tape the polls run beside ([capabilities.\"{MINUTES}\"])"
        )));
    }
    let momentum: Vec<String> = packages
        .iter()
        .filter(|package| package.momentum)
        .map(|package| format!("{}@{}", package.strategy_id, package.version))
        .collect();
    if ranks.is_empty() && !momentum.is_empty() {
        return Err(refuse(format!(
            "{S11_RANKS_NOT_CONFIGURED}: {} discover(s) with the intraday momentum rule, which reads the collector's ranking lists, and [collector] ranks names none - state them ({})",
            momentum.join(", "),
            COLLECTOR_RANK_LISTS.join(", ")
        )));
    }
    Ok(())
}

/// `[collector] tape_keys`: 1 or 2, and only with the REST tape it splits.
fn collector_tape_keys(operator: &OperatorFile) -> Result<()> {
    let Some(keys) = operator.collector.tape_keys else {
        return Ok(());
    };
    if !(1..=2).contains(&keys) {
        return Err(refuse(format!(
            "{COLLECTOR_TAPE_KEYS_INVALID}: [collector] tape_keys = {keys} - 1 (the first quote key) or 2 (a tape per key)"
        )));
    }
    if !operator.capabilities.contains_key(MINUTES) {
        return Err(refuse(format!(
            "{COLLECTOR_TAPE_KEYS_WITHOUT_REST_TAPE}: [collector] tape_keys needs the REST tape it splits ([capabilities.\"{MINUTES}\"])"
        )));
    }
    Ok(())
}

fn broker_view(decl: Option<&BrokerViewDecl>) -> Result<()> {
    let Some(decl) = decl else {
        return Ok(());
    };
    let paths = [("env_file", &decl.env_file), ("salt_file", &decl.salt_file)];
    let cache = decl
        .token_cache_dir
        .as_ref()
        .map(|dir| ("token_cache_dir", dir));
    for (name, path) in paths.into_iter().chain(cache) {
        if !path.is_absolute() {
            return Err(refuse(format!(
                "broker_view.{name} must be absolute: {}",
                path.display()
            )));
        }
    }
    if decl.account_seq == Some(0) {
        return Err(refuse("broker_view.account_seq must be positive"));
    }
    Ok(())
}

fn identities(ids: &IdentitiesDecl) -> Result<()> {
    for (name, sid) in [
        ("runtime_sid", &ids.runtime_sid),
        ("execd_sid", &ids.execd_sid),
        ("operator_sid", &ids.operator_sid),
    ] {
        let numeric = sid.strip_prefix("S-1-").is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-')
        });
        if !numeric {
            return Err(refuse(format!(
                "identities.{name} is not a numeric Windows SID: `{sid}`"
            )));
        }
    }
    if ids.runtime_sid == ids.execd_sid {
        return Err(refuse(
            "identities: runtime and execd must have distinct Windows SIDs",
        ));
    }
    if ids.pipe_namespace.trim().is_empty() {
        return Err(refuse("identities: pipe_namespace is required"));
    }
    Ok(())
}

/// The build a paper deployment's `stock-execd.exe` must come from, after
/// the default build of every other binary (`rust/stock-host/Cargo.toml`,
/// feature `kis-paper-order`): it replaces `stock-execd.exe` alone.
pub const PAPER_EXECD_BUILD: &str =
    "cargo build --release --locked -p stock-host --bin stock-execd --features kis-paper-order";

/// The build a live deployment's `stock-execd.exe` must come from, after the
/// default build (`rust/stock-host/Cargo.toml`, features `kis-paper-order`
/// and `toss-live-order`): one binary for both roles — the Shadow role opens
/// the paper venues, the live role the Toss ones, and no process holds both
/// keys (`live_config`, "The live execd").
pub const LIVE_EXECD_BUILD: &str = "cargo build --release --locked -p stock-host --bin stock-execd \
     --features kis-paper-order,toss-live-order";

/// The live execd's state directory under `paths.state_dir`: its own
/// `execution.sqlite`, lock and `live_venue_status.json`.
pub const LIVE_EXECD_STATE_DIR: &str = "live-execd";

/// The Shadow / paper execd's state directory under `paths.state_dir` (item A,
/// lead 6e 2026-10-14): its own `execution.sqlite` (with `-wal` / `-shm`),
/// process lock (`STOCK_EXECD.lock`), `paper_venue_status.json` and authority
/// marker — the pattern of [`LIVE_EXECD_STATE_DIR`]. An isolated paper
/// execd's account may then be given modify here and on its token cache and
/// nowhere in `paths.state_dir` itself, which the live execd holds to the
/// runtime's writers (`live_config::LIVE_INPUT_WRITABLE`). stockctl starts it
/// there (`stockctl.toml` `execd_state_dir`) with the runtime's directory read
/// only (`--shared-state`: the kill rows in `runtime.sqlite`, the HOT demand).
/// `deploy-20261006.ps1` step p moves an existing install's files in.
pub const PAPER_EXECD_STATE_DIR: &str = "paper-execd";

/// The Shadow / paper execd's execution file and its SQLite companions, by
/// name (`service::durable` names the file).
pub const EXECD_STATE_FILES: [&str; 3] = [
    "execution.sqlite",
    "execution.sqlite-wal",
    "execution.sqlite-shm",
];

/// A Shadow / paper execd started in its own state directory refuses to start
/// while one of [`EXECD_STATE_FILES`] still lies in the runtime's
/// (`--shared-state`): the install's existing book has not been moved (deploy
/// step p), and an execd that opened an empty file beside it would trade
/// without its orders, fills and reconcile rows.
pub const EXECD_STATE_NOT_MOVED: &str = "EXECD_STATE_NOT_MOVED";

/// [`EXECD_STATE_FILES`] that still lie in the runtime's state directory
/// `shared` ([`EXECD_STATE_NOT_MOVED`]).
pub fn unmoved_execd_files(shared: &Path) -> Vec<PathBuf> {
    EXECD_STATE_FILES
        .iter()
        .map(|name| shared.join(name))
        .filter(|path| path.exists())
        .collect()
}

/// Where a reader of the supervisor's state directory `state_dir` finds the
/// Shadow / paper execd's files (`execution.sqlite`,
/// `paper_venue_status.json`): its own directory
/// ([`PAPER_EXECD_STATE_DIR`]) once its execution file is there, else
/// `state_dir` — an install whose files step p has not moved yet, where they
/// still are (an execd never runs beside them: [`EXECD_STATE_NOT_MOVED`]).
pub fn execd_state_dir(state_dir: &Path) -> PathBuf {
    let own = state_dir.join(PAPER_EXECD_STATE_DIR);
    if own.join(EXECD_STATE_FILES[0]).is_file() {
        own
    } else {
        state_dir.to_path_buf()
    }
}

/// The live execd's scheduled task (`[live_execd] task`): registered at
/// install to run as `identities.live_execd_sid`, run and ended by stockctl
/// through Task Scheduler (`crate::supervisor`, "The live execd").
pub const LIVE_EXECD_TASK: &str = "\\STOCK\\STOCK Live execd";

/// The live execd's task definition beside the deployment's files
/// ([`live_execd_task_xml`]): registered once, at install, by the owner.
pub const LIVE_EXECD_TASK_FILE: &str = "live_execd_task.xml";

/// The Shadow / paper execd's scheduled task (`[execd_task] task`) in a
/// deployment declaring `isolated_service_identity = true` (owner decision 7,
/// 2026-10-15): registered at install to run as `identities.execd_sid`, run and
/// ended by stockctl through Task Scheduler (`crate::supervisor`, "The adopted
/// execd").
pub const PAPER_EXECD_TASK: &str = "\\STOCK\\STOCK Paper execd";

/// Its task definition beside the deployment's files ([`paper_execd_task_xml`]):
/// registered once, at install, by the owner.
pub const PAPER_EXECD_TASK_FILE: &str = "paper_execd_task.xml";

/// Whether a `stockctl.toml` adopts the Shadow / paper execd through
/// [`PAPER_EXECD_TASK`] (`[execd_task]`): the Shadow file of a deployment
/// declaring `isolated_service_identity = true`, and nothing else.
///
/// Step o's decision (lead 6e, 2026-10-15): the first boot's file
/// ([`FIRST_BOOT_FILE`], deploy step o's migration boot — no runner, no venue,
/// no collector) **never** adopts, isolation or not. Execd is spawned there
/// as the deploy script's own elevated user, and that identity differing from
/// `identities.execd_sid` is accepted because the boot trades nothing: it is
/// given no `--shadow-config`, so it opens no venue and reads no credential
/// (`local.rs`: no paper venue is declared, so no paper identity or input
/// check runs), and it takes its own cold-boot inventory as the very user its
/// runtime runs as — the runtime's own cutover gates that boot first, so the
/// execd's completes whenever the runtime's did (the Shadow steps run in an
/// administrator console) — and no inventory is handed down or written
/// (`supervisor::handoff`). Adoption is the one of the two that could hang or
/// trade:
///
/// * the task's one fixed action names the Shadow `stockctl.toml`, so a task
///   run from the first boot would start the Shadow / paper execd with its
///   venues — not a migration boot;
/// * the first boot's stop waits on broker evidence nothing states
///   (`RECONCILE_PENDING_BROKER`, 2026-10-12, `deploy-20261006.ps1`
///   `Stop-FirstBoot`) and is bounded only because stockctl's exit path
///   terminates the execd it spawned; an adopted execd is never terminated by
///   stockctl — only its task ended through `schtasks /End`, which step o has
///   never exercised — and a process of another account left running keeps
///   step o waiting on it.
///
/// The runtime takes the same decision from its own inputs (the manifest's
/// isolation, its `--shadow-config`) to know whether the execution pipe's
/// server must run as `identities.execd_sid` (`local.rs` `execution_peer`,
/// safety audit 4 LOW-5): the first boot's spawned execd is not held to it.
pub(crate) fn adopts_execd(isolated_service_identity: bool, first_boot: bool) -> bool {
    isolated_service_identity && !first_boot
}

/// The live execd's scheduled task ([`execd_task_xml`]) when `[[live]]` is
/// declared: principal `identities.live_execd_sid`, action
/// `stock-execd-live.exe --stockctl-config <output_dir>\stockctl.toml` in
/// `<state_dir>\live-execd`.
fn live_execd_task_xml(operator: &OperatorFile) -> Option<Vec<u8>> {
    // Under the same-principal release it is stockctl's own child: no task.
    if operator.deployment.live_same_principal.is_some() {
        return None;
    }
    let live_sid = operator
        .identities
        .live_execd_sid
        .as_ref()
        .filter(|_| !operator.live.is_empty())?;
    Some(execd_task_xml(
        operator,
        live_sid,
        crate::cutover::LIVE_EXECD_IMAGE,
        LIVE_EXECD_STATE_DIR,
        "STOCKBOT live execd: started here as the live account, adopted by stockctl. Generated \
         by stockctl deploy init; register once (STAGE-BOUNDARIES 9-5).",
    ))
}

/// The Shadow / paper execd's scheduled task ([`execd_task_xml`]) when the
/// deployment declares `isolated_service_identity = true` (owner decision 7):
/// principal `identities.execd_sid`, action
/// `stock-execd.exe --stockctl-config <output_dir>\stockctl.toml` in
/// `<state_dir>\paper-execd` ([`PAPER_EXECD_STATE_DIR`]).
fn paper_execd_task_xml(operator: &OperatorFile) -> Option<Vec<u8>> {
    operator.deployment.isolated_service_identity.then(|| {
        execd_task_xml(
            operator,
            &operator.identities.execd_sid,
            "stock-execd.exe",
            PAPER_EXECD_STATE_DIR,
            "STOCKBOT paper execd: started here as the paper account, adopted by stockctl. \
             Generated by stockctl deploy init; register once (owner decision 7, 2026-10-15).",
        )
    })
}

/// An adopted execd's scheduled task (Task Scheduler XML, UTF-16 with its BOM,
/// as `schtasks /Create /XML` reads it) — the live execd's and the isolated
/// paper execd's, one shape:
///
/// * principal = `principal` (that execd's own account), `LogonType Password`
///   (the owner types that account's password into `schtasks` itself at
///   registration — nothing here or in the deploy script handles it),
///   `RunLevel LeastPrivilege`;
/// * the task's own security descriptor: owned by Administrators (an owner may
///   rewrite the DACL — re-audit 1d), Administrators and SYSTEM full, the
///   runtime's principal read and execute only — what lets stockctl run and
///   end it, never change it (a writable task would run any command as that
///   account); `deploy-20261006.ps1` step p reads it back (`Test-ExecdTask`);
/// * one action that never changes with a release:
///   `<install_dir>\<image> --stockctl-config <output_dir>\stockctl.toml`
///   in `<state_dir>\<state>` (`live_config::adopted_argv`), so the task is
///   registered once;
/// * no trigger (stockctl runs it), `MultipleInstancesPolicy IgnoreNew` (a
///   run against a live instance is harmless), no execution time limit, not
///   held to batteries, normal priority.
fn execd_task_xml(
    operator: &OperatorFile,
    principal: &str,
    image: &str,
    state: &str,
    description: &str,
) -> Vec<u8> {
    let ids = &operator.identities;
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    };
    let path = |path: &Path| escape(&path.display().to_string());
    let exe = operator.paths.install_dir.join(image);
    let config = operator.paths.output_dir.join(STOCKCTL_FILE);
    let state = operator.paths.state_dir.join(state);
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
         <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
         \x20 <RegistrationInfo>\r\n\
         \x20   <Description>{description}</Description>\r\n\
         \x20   <SecurityDescriptor>O:BAD:(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;{runtime})</SecurityDescriptor>\r\n\
         \x20 </RegistrationInfo>\r\n\
         \x20 <Principals>\r\n\
         \x20   <Principal id=\"Author\">\r\n\
         \x20     <UserId>{principal}</UserId>\r\n\
         \x20     <LogonType>Password</LogonType>\r\n\
         \x20     <RunLevel>LeastPrivilege</RunLevel>\r\n\
         \x20   </Principal>\r\n\
         \x20 </Principals>\r\n\
         \x20 <Settings>\r\n\
         \x20   <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
         \x20   <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
         \x20   <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
         \x20   <AllowHardTerminate>true</AllowHardTerminate>\r\n\
         \x20   <StartWhenAvailable>false</StartWhenAvailable>\r\n\
         \x20   <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
         \x20   <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
         \x20   <Enabled>true</Enabled>\r\n\
         \x20   <Hidden>false</Hidden>\r\n\
         \x20   <RunOnlyIfIdle>false</RunOnlyIfIdle>\r\n\
         \x20   <WakeToRun>false</WakeToRun>\r\n\
         \x20   <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
         \x20   <Priority>4</Priority>\r\n\
         \x20 </Settings>\r\n\
         \x20 <Actions Context=\"Author\">\r\n\
         \x20   <Exec>\r\n\
         \x20     <Command>{exe}</Command>\r\n\
         \x20     <Arguments>--stockctl-config &quot;{config}&quot;</Arguments>\r\n\
         \x20     <WorkingDirectory>{state}</WorkingDirectory>\r\n\
         \x20   </Exec>\r\n\
         \x20 </Actions>\r\n\
         </Task>\r\n",
        description = escape(description),
        runtime = escape(&ids.runtime_sid),
        principal = escape(principal),
        exe = path(&exe),
        config = path(&config),
        state = path(&state),
    );
    let mut bytes = vec![0xFF, 0xFE];
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// The live execd's pipe namespace: the deployment's with `-live`.
fn live_pipe_namespace(namespace: &str) -> String {
    format!("{namespace}-live")
}

/// `[[live]]` needs an execd declared to hold broker credentials under its own
/// service identity; the paper identity exemption covers paper keys alone
/// (module doc). Returns the warning a live deployment carries.
fn live_identity(operator: &OperatorFile) -> Result<Option<String>> {
    // The stamp is deploy's alone, from the [deployment] release.
    if let Some(live) = operator
        .live
        .iter()
        .find(|live| live.same_principal.is_some())
    {
        return Err(refuse(format!(
            "[[live]] {} states same_principal: the release is [deployment] \
             live_same_principal's, stamped on every live account by deploy",
            live.account_id
        )));
    }
    if let Some(release) = &operator.deployment.live_same_principal {
        return live_same_principal(operator, release);
    }
    if operator.live.is_empty() {
        return Ok(None);
    }
    let deployment = &operator.deployment;
    if deployment.paper_identity_exemption.is_some()
        || !(deployment.execd_has_broker_credentials && deployment.isolated_service_identity)
    {
        return Err(refuse(
            "[[live]] needs deployment.execd_has_broker_credentials = true and \
             deployment.isolated_service_identity = true, without a paper identity exemption: \
             the live execd holds Toss credentials, which no exemption covers",
        ));
    }
    let ids = &operator.identities;
    let Some(live_sid) = &ids.live_execd_sid else {
        return Err(refuse(
            "[[live]] needs identities.live_execd_sid: the live execd's own Windows principal, \
             its pipe's identity",
        ));
    };
    if !numeric_sid(live_sid) {
        return Err(refuse(format!(
            "identities.live_execd_sid is not a numeric Windows SID: `{live_sid}`"
        )));
    }
    if *live_sid == ids.runtime_sid || *live_sid == ids.execd_sid {
        return Err(refuse(
            "identities: the live execd's SID must differ from the runtime's and execd's",
        ));
    }
    if live_pipe_namespace(&ids.pipe_namespace).len() > 64 {
        return Err(refuse(
            "identities.pipe_namespace leaves no room for the live pipe's `-live` (64 at most)",
        ));
    }
    let accounts: Vec<&str> = operator
        .live
        .iter()
        .map(|live| live.account_id.as_str())
        .collect();
    Ok(Some(format!(
        "[[live]] declared ({}): every account stays OFF until 정민님's LIVE_ENABLE; \
         stock-execd-live.exe must be a copy of the toss-live-order build ({LIVE_EXECD_BUILD}) \
         and runs as identities.live_execd_sid itself, started by its scheduled task \
         {LIVE_EXECD_TASK} and adopted by stockctl — register the task once, as \
         Administrator, typing that account's password into schtasks's own prompt: \
         schtasks /Create /TN \"{LIVE_EXECD_TASK}\" /XML \"{}\" /RU <that account> /RP * \
         (the account must not be an administrator; it needs \"Log on as a batch job\"). \
         Run as another principal every live venue is DISABLED (LIVE_IDENTITY_MISMATCH) and \
         the runtime refuses its pipe; the Toss env file must be readable by that identity, \
         SYSTEM and Administrators alone (LIVE_ENV_EXPOSED) (STAGE-BOUNDARIES §9-5, safety \
         audit HIGH-1); its image, stockctl.toml, the shadow config, host_deployment.json, \
         human.sqlite, runtime.sqlite and their directories writable by SYSTEM, \
         Administrators, TrustedInstaller and identities.runtime_sid alone, or every live \
         venue is DISABLED (LIVE_INPUT_WRITABLE; deploy-20261006.ps1 step p sets the ACLs, \
         re-audit 1b)",
        accounts.join(", "),
        operator
            .paths
            .output_dir
            .join(LIVE_EXECD_TASK_FILE)
            .display()
    )))
}

/// `[[live]]` under 정민님's same-principal release (2026-10-25, "토스 키 넣어놨고 …
/// 계정추가없이 그냥 데스크에 연결"): the live execd runs as the runtime's own user —
/// `identities.live_execd_sid` the runtime's SID, a local or domain account — in its
/// own process, spawned by stockctl, with no paper key; the isolated identity is not
/// declared (the release replaces it for the live execd alone) and execd is declared to
/// hold no other credential (the paper exemption, when there is one, covers the paper
/// keys). Everything else a live account is held to stays: OFF until `LIVE_ENABLE`, the
/// caps, the env file and token cache privacy at open. Returns the warning such a
/// deployment carries.
fn live_same_principal(
    operator: &OperatorFile,
    release: &crate::safety::LiveSamePrincipal,
) -> Result<Option<String>> {
    if !release.is_stated() {
        return Err(refuse(
            "deployment.live_same_principal needs a non-blank approved_by and a decided_on \
             date (YYYY-MM-DD)",
        ));
    }
    let deployment = &operator.deployment;
    if deployment.isolated_service_identity {
        return Err(refuse(
            "deployment.live_same_principal beside isolated_service_identity = true: the \
             isolated live execd needs no release, so state one of the two",
        ));
    }
    if deployment.execd_has_broker_credentials {
        return Err(refuse(
            "deployment.live_same_principal covers the live execd's Toss credentials alone: \
             execd_has_broker_credentials states any other execd holds, and must be false",
        ));
    }
    if operator.live.is_empty() {
        return Ok(Some(format!(
            "live same-principal release ({}, {}) recorded, and no [[live]] account declared: it \
             releases nothing until one is",
            release.approved_by, release.decided_on
        )));
    }
    let ids = &operator.identities;
    let Some(live_sid) = &ids.live_execd_sid else {
        return Err(refuse(
            "[[live]] needs identities.live_execd_sid: under the same-principal release, the \
             runtime's own SID (identities.runtime_sid)",
        ));
    };
    if *live_sid != ids.runtime_sid {
        return Err(refuse(format!(
            "identities.live_execd_sid = `{live_sid}` beside deployment.live_same_principal: the \
             release runs the live execd as the runtime's user, so it must be runtime_sid \
             (`{}`); a separate account needs isolated_service_identity instead",
            ids.runtime_sid
        )));
    }
    if !account_sid(live_sid) {
        return Err(refuse(format!(
            "identities.live_execd_sid is not a local or domain account's SID (S-1-5-21-…): \
             `{live_sid}`"
        )));
    }
    if live_pipe_namespace(&ids.pipe_namespace).len() > 64 {
        return Err(refuse(
            "identities.pipe_namespace leaves no room for the live pipe's `-live` (64 at most)",
        ));
    }
    let accounts: Vec<&str> = operator
        .live
        .iter()
        .map(|live| live.account_id.as_str())
        .collect();
    Ok(Some(format!(
        "[[live]] declared ({}) under 정민님's same-principal release ({}, {}): every account \
         stays OFF until 정민님's LIVE_ENABLE; stock-execd-live.exe must be a copy of the \
         toss-live-order build ({LIVE_EXECD_BUILD}) and runs as the runtime's own user \
         (identities.runtime_sid), spawned by stockctl as its own child in its own process \
         beside execd (no scheduled task, no live_execd_task.xml). Its Toss env file must be \
         readable by that user, SYSTEM and Administrators alone (LIVE_ENV_EXPOSED), its token \
         cache writable by them alone (LIVE_TOKEN_CACHE_EXPOSED); its image, the shadow \
         config, host_deployment.json, human.sqlite, runtime.sqlite and their directories \
         writable by SYSTEM, Administrators, TrustedInstaller and the runtime's user alone, or \
         every live venue is DISABLED (LIVE_INPUT_WRITABLE; deploy-20261006.ps1 step p sets \
         the ACLs)",
        accounts.join(", "),
        release.approved_by,
        release.decided_on,
    )))
}

/// Whether `sid` is a local or domain account's SID (`S-1-5-21-…`): a principal
/// a scheduled task can log on as with a password — not a well-known or a
/// service SID (`S-1-5-80-…`, `NT SERVICE\…`).
fn account_sid(sid: &str) -> bool {
    numeric_sid(sid) && sid.starts_with("S-1-5-21-")
}

/// Owner decision 7 (2026-10-15): a deployment declaring
/// `isolated_service_identity = true` — `[[live]]` forces it — runs the Shadow /
/// paper execd as its own Windows account, started by its scheduled task
/// [`PAPER_EXECD_TASK`] and adopted by stockctl (`stockctl.toml`
/// `[execd_task]`), its principals pinned in `host_deployment.json`
/// (`paper_identity`). `identities.execd_sid` is then that account, declared
/// at install: a local or domain account SID ([`account_sid`]) apart from the
/// runtime's (checked by [`identities`]), the operator's and the live
/// execd's. The placeholder a spawned execd's pipe carries (`NT SERVICE\W32Time`'s
/// `S-1-5-80-…` in this machine's file) cannot be held by any process and
/// refuses the deployment while the isolation is declared. Returns the
/// warning such a deployment carries; nothing without the isolation.
fn paper_execd_identity(operator: &OperatorFile) -> Result<Option<String>> {
    if !operator.deployment.isolated_service_identity {
        return Ok(None);
    }
    let ids = &operator.identities;
    if !account_sid(&ids.execd_sid) {
        return Err(refuse(format!(
            "identities.execd_sid = `{}` beside isolated_service_identity = true: execd then \
             runs as its own account, started by its scheduled task, and execd_sid must be \
             that account's SID (S-1-5-21-…, the account the install creates - \
             `Get-LocalUser <name> | Select Sid`); a service SID such as NT SERVICE\\W32Time's \
             (S-1-5-80-…) is a placeholder no process holds: declare it at install",
            ids.execd_sid
        )));
    }
    if ids.execd_sid == ids.operator_sid {
        return Err(refuse(
            "identities: the isolated execd's account must differ from the operator's",
        ));
    }
    if ids.live_execd_sid.as_deref() == Some(ids.execd_sid.as_str()) {
        return Err(refuse(
            "identities: the isolated execd's account must differ from the live execd's",
        ));
    }
    let output = &operator.paths.output_dir;
    let mut warning = format!(
        "isolated_service_identity = true: stock-execd.exe runs as identities.execd_sid \
         ({sid}) itself, started by its scheduled task {PAPER_EXECD_TASK} and adopted by \
         stockctl (owner decision 7) - register the task once, as Administrator, typing that \
         account's password into schtasks's own prompt: schtasks /Create /TN \
         \"{PAPER_EXECD_TASK}\" /XML \"{xml}\" /RU <that account> /RP * (the account must not \
         be an administrator; it needs \"Log on as a batch job\"; deploy-20261006.ps1 step p \
         -RegisterPaperTask does it). Unregistered, the stack does not boot \
         (PAPER_EXECD_TASK_RUN_FAILED); run as another principal every paper venue is DISABLED \
         (PAPER_IDENTITY_MISMATCH); its image, stockctl.toml, the shadow config, \
         host_deployment.json, runtime.sqlite and their folders writable by SYSTEM, \
         Administrators, TrustedInstaller and identities.runtime_sid alone, or every paper \
         venue is DISABLED (PAPER_INPUT_WRITABLE; step p sets the ACLs)",
        sid = ids.execd_sid,
        xml = output.join(PAPER_EXECD_TASK_FILE).display(),
    );
    // Its env files are read by that account: a copy it alone (SYSTEM and
    // Administrators aside) may read, named here — a file under the owner's profile is
    // not readable by it (PAPER_ENV_MISSING). Step p checks the copy's ACL.
    for paper in &operator.paper {
        let _ = write!(
            warning,
            "; [[paper]] {} env_file {} is read as that account: place a copy readable by it, \
             SYSTEM and Administrators alone and name it in env_file (step p refuses any other \
             reader, and execd reads no other: its venue is DISABLED, PAPER_ENV_EXPOSED)",
            paper.account_id,
            paper.env_file.display()
        );
    }
    Ok(Some(warning))
}

/// The broker view's default token cache under the repository root
/// (`stock_broker_toss::auth::TOKEN_CACHE_REL`): its directory when `[broker_view]`
/// names no `token_cache_dir`.
pub const BROKER_VIEW_TOKEN_CACHE_REL: &str = "data/state/toss_token";

/// The token cache directory the broker view is started with: `[broker_view]
/// token_cache_dir`, else `<paths.repo>/`[`BROKER_VIEW_TOKEN_CACHE_REL`] — rendered
/// as its `--token-cache-dir` either way, so the directory the live accounts are held
/// to ([`live_token_caches`]) is the one it runs with, not an assumed default.
fn broker_view_token_cache(operator: &OperatorFile, reader: &BrokerViewDecl) -> PathBuf {
    reader
        .token_cache_dir
        .clone()
        .unwrap_or_else(|| operator.paths.repo.join(BROKER_VIEW_TOKEN_CACHE_REL))
}

/// Toss keeps one token per client id and an issuance revokes the last: the broker view
/// and a live account on one client id must share one token cache directory, or they
/// revoke each other's token and every live write — a protective sell included — meets
/// `401`s (safety audit MED, re-audit 3). Which env files hold one client id is not
/// knowable here (a live account's env file is a private copy, never read by deploy), so
/// whenever a broker view is declared every `[[live]]` account must name the directory the
/// broker view is started with ([`broker_view_token_cache`]); two client ids in one
/// directory keep two files (`toss_token.<fp16>.json`) and share nothing. The live execd
/// checks the rest at venue open: accounts whose credentials are one client id name one
/// directory (`live_config::LIVE_TOKEN_CACHE_SPLIT`), and only the live execd's principal,
/// the runtime's (the broker view's), SYSTEM and Administrators may write it
/// (`live_config::LIVE_TOKEN_CACHE_EXPOSED`).
fn live_token_caches(operator: &OperatorFile) -> Result<()> {
    let Some(reader) = &operator.broker_view else {
        return Ok(());
    };
    let shared = broker_view_token_cache(operator, reader);
    for live in &operator.live {
        if live.token_cache_dir.as_ref() != Some(&shared) {
            return Err(refuse(format!(
                "[[live]] {} must name the broker view's token cache directory as its \
                 token_cache_dir ({}): one client id keeps one token, shared through one \
                 directory (re-audit 3)",
                live.account_id,
                shared.display()
            )));
        }
    }
    Ok(())
}

/// Whether `sid` is a numeric Windows SID (`S-1-…`).
fn numeric_sid(sid: &str) -> bool {
    sid.strip_prefix("S-1-").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-')
    })
}

#[allow(clippy::too_many_lines)]
/// `[[paper]]` needs an execd that is declared to hold broker credentials and
/// runs as its own service identity — or 대표님's paper identity exemption,
/// which covers the paper venues' credentials alone (module doc). Returns the
/// warning an exempted deployment carries on every generation.
fn paper_identity(operator: &OperatorFile) -> Result<Option<String>> {
    let deployment = &operator.deployment;
    let Some(exemption) = &deployment.paper_identity_exemption else {
        if !operator.paper.is_empty()
            && !(deployment.execd_has_broker_credentials && deployment.isolated_service_identity)
        {
            return Err(refuse(
                "[[paper]] needs deployment.execd_has_broker_credentials = true and \
                 deployment.isolated_service_identity = true: execd then holds the paper \
                 credentials (or 대표님's deployment.paper_identity_exemption)",
            ));
        }
        return Ok(None);
    };
    if !exemption.is_stated() {
        return Err(refuse(
            "deployment.paper_identity_exemption needs a non-blank approved_by and a \
             decided_on date (YYYY-MM-DD)",
        ));
    }
    if deployment.isolated_service_identity {
        return Err(refuse(
            "deployment.paper_identity_exemption beside isolated_service_identity = true: an \
             isolated execd needs no exemption, so state one of the two",
        ));
    }
    if deployment.execd_has_broker_credentials {
        return Err(refuse(
            "deployment.paper_identity_exemption covers the [[paper]] venues' credentials alone: \
             execd_has_broker_credentials states any other execd holds, which need the isolated \
             service identity, and must be false",
        ));
    }
    if operator.paper.is_empty() {
        return Ok(Some(format!(
            "paper identity exemption ({}, {}) recorded, and no [[paper]] venue declared: it \
             exempts nothing until one is",
            exemption.approved_by, exemption.decided_on
        )));
    }
    Ok(Some(format!(
        "[[paper]] runs under 대표님's paper identity exemption ({}, {}): execd holds the \
         모의투자 keys as the runtime's own user, without the isolated service identity; any \
         other broker credential still needs it",
        exemption.approved_by, exemption.decided_on
    )))
}

fn generate(operator: OperatorFile, now_ns: i64, staged: bool) -> Result<Generated> {
    let mut warnings = Vec::new();
    absolute(&operator.paths)?;
    broker_view(operator.broker_view.as_ref())?;
    identities(&operator.identities)?;
    if let Some(exempted) = paper_identity(&operator)? {
        warnings.push(exempted);
    }
    if let Some(live) = live_identity(&operator)? {
        warnings.push(live);
    }
    if let Some(isolated) = paper_execd_identity(&operator)? {
        warnings.push(isolated);
    }
    live_token_caches(&operator)?;
    if !operator.paper.is_empty() {
        warnings.push(format!(
            "[[paper]] declared: stock-execd.exe must be the kis-paper-order build \
             ({PAPER_EXECD_BUILD}, after the default build) — a default build disables \
             every paper venue (PAPER_ORDER_FEATURE_ABSENT) while Shadow runs"
        ));
    }
    let tape_from_ns = DateTime::parse_from_rfc3339(&operator.runner.tape_from)
        .ok()
        .and_then(|at| at.timestamp_nanos_opt())
        .filter(|at| *at >= 0)
        .ok_or_else(|| refuse("runner.tape_from is not an RFC 3339 instant"))?;

    // 1–2: the packages and what they need bound.
    let packages = compile_packages(&operator.paths.packages, now_ns)?;
    collector_ranks(&operator, &packages)?;
    collector_tape_keys(&operator)?;
    let plan = plan(
        &packages,
        operator.capabilities.contains_key(MINUTES),
        operator.capabilities.contains_key(derive::SETUPS_M15),
    );
    if plan.derived.contains(&derive::SETUPS)
        && !operator.capabilities.contains_key(derive::SETUPS_M15)
    {
        warnings.push(format!(
            "capabilities.\"{}\" is not stated: the setup packages are discovered from the daily \
             judgment only — no intraday setups (B v1; state its provider and freshness to \
             bind it)",
            derive::SETUPS_M15
        ));
    }

    // 3: the calendar.
    let calendars = calendars(
        &operator.calendar,
        &operator.paths.calendar,
        now_ns,
        &mut warnings,
    )?;

    // 4: per market, the lake and the universe.
    let benchmark_file: BenchmarksFile = json_file(&operator.paths.benchmarks, "benchmarks")?;
    if benchmark_file.schema != BENCHMARKS_SCHEMA {
        return Err(refuse(format!(
            "{} is not {BENCHMARKS_SCHEMA}",
            operator.paths.benchmarks.display()
        )));
    }
    let gate = plan.derived.contains(&derive_acc::BENCHMARK_GATE);
    if let Some(reader) = derive_acc::ACC_INPUT_CAPABILITIES
        .iter()
        .find(|capability| plan.derived.contains(capability))
        && operator.paths.acc_inputs.is_none()
    {
        return Err(refuse(format!(
            "a package declares {reader} and paths.acc_inputs names no snapshot directory"
        )));
    }
    if operator.markets.is_empty() {
        return Err(refuse("markets names no market"));
    }
    let graded = packages
        .iter()
        .any(|package| package.strategy_id == stock_strategy::candidate_grade::S04_STRATEGY_ID);
    let mut markets: Vec<MarketPlan> = Vec::new();
    for (code, decl) in &operator.markets {
        let market = MarketId::from_code(code)
            .map_err(|_| refuse(format!("markets.{code}: not KR or US")))?;
        let from = decl.daily_history_from;
        if market == MarketId::Kr && monday_of(from) < operator.calendar.start {
            return Err(refuse(format!(
                "markets.KR.daily_history_from {from}: the KR calendar starts {} and the \
                 backfill's weekly lane reads from the Monday {} — state a calendar file whose \
                 range covers it",
                operator.calendar.start,
                monday_of(from)
            )));
        }
        let to = calendars.last_session_before(market, now_ns)?;
        if from > to {
            return Err(refuse(format!(
                "markets.{code}.daily_history_from {from} is after the last session {to}"
            )));
        }
        let scan = scan_lake(
            &operator.paths.lake_root,
            calendars.calendar(market),
            from,
            to,
        )?;
        let benchmark = benchmark_file
            .benchmarks
            .iter()
            .find(|entry| entry.market == market.code())
            .map(|entry| entry.instrument_id.clone());
        let boards: Vec<(String, String)> = benchmark_file
            .board_benchmarks
            .iter()
            .filter(|entry| entry.market == market.code())
            .map(|entry| (entry.board.clone(), entry.instrument_id.clone()))
            .collect();
        let context: Vec<&str> = benchmark
            .as_deref()
            .into_iter()
            .chain(boards.iter().map(|(_, id)| id.as_str()))
            .collect();
        if gate && benchmark.is_none() {
            return Err(refuse(format!(
                "{} names no {market} benchmark and the deployment derives {}",
                operator.paths.benchmarks.display(),
                derive_acc::BENCHMARK_GATE
            )));
        }
        // The market's benchmark is held whether or not the gate is derived:
        // the KR §5-3 regime and vol axes, the KR exit regime and the S04
        // grade's residual momentum read it (`shadow_config.rs`,
        // "Benchmarks"); it stays out of the universe either way.
        if benchmark.is_none() {
            warnings.push(format!(
                "{} names no {market} benchmark — {}the S04 grade's residual momentum has                  no market series",
                operator.paths.benchmarks.display(),
                if market == MarketId::Kr {
                    "the KR regime_mult and vol_mult and the KR exit regime stay NOT_READY; "
                } else {
                    ""
                }
            ));
        }
        let mut universe = universe(
            market,
            &decl.universe,
            &scan,
            &context,
            (from, to),
            calendars.next_session(market, now_ns)?,
        )?;
        // What a KR member is (STRATEGY.md §2, lead 46 2026-10-13): a company
        // share, never an ETF or ETN — whatever the source listed.
        if market == MarketId::Kr {
            kr_class_rule(
                &mut universe,
                &scan,
                &operator.paths.lake_root,
                &mut warnings,
            );
        }
        if universe.instruments.is_empty() {
            return Err(refuse(format!("markets.{code}: the universe is empty")));
        }
        let held = Held {
            ids: held_instruments(&operator.paths.state_dir, market)?,
            venues: running_venues(&operator.paths.output_dir)?,
        };
        keep_held(&mut universe, market, &scan, &held)?;
        for id in &universe.kept {
            warnings.push(format!(
                "markets.{code}.universe: {id} is held (an open lot in {}) and not in {} — kept \
                 for its lot; the §2 gate stands before any new entry",
                operator
                    .paths
                    .state_dir
                    .join(packages::RUNTIME_DATABASE)
                    .display(),
                universe.source
            ));
        }
        // The rows the backfill reads — the universe's and the benchmark's;
        // an open day with no row at all is a lake hole.
        let read: BTreeSet<&str> = universe
            .instruments
            .iter()
            .map(|instrument| instrument.instrument_id.as_str())
            .chain(context.iter().copied())
            .collect();
        // A row the runner's conversion refuses is contained to its
        // instrument (`lake_daily.rs`, "A refused row"): the runtime boots,
        // and that instrument reads NOT_READY for every window reaching the
        // session — said here, so the lake can be rewritten.
        let refused: Vec<String> = scan
            .refused
            .iter()
            .filter(|(id, _)| read.contains(id.as_str()))
            .flat_map(|(id, rows)| {
                rows.iter()
                    .map(move |(day, reason)| format!("{id} {day} ({reason})"))
            })
            .collect();
        if !refused.is_empty() {
            let instruments: BTreeSet<&str> = scan
                .refused
                .keys()
                .map(String::as_str)
                .filter(|id| read.contains(id))
                .collect();
            let basis = benchmark
                .as_deref()
                .filter(|id| instruments.contains(id))
                .map(|id| {
                    format!(
                        " The benchmark {id} is among them: the market regime and the regime \
                         basis read from it are NOT_READY (regime_basis_refused) for every \
                         window reaching its refused session(s)."
                    )
                })
                .unwrap_or_default();
            warnings.push(format!(
                "the {market} lake holds {} D1 row(s) of {from}..={to} the runner's daily \
                 conversion refuses (lake_daily::daily_fact_labelled); the runner contains each \
                 to its instrument — {} instrument(s) read NOT_READY for every window reaching \
                 the refused session, every other instrument reads normally — rewrite those \
                 generations to lift it: {}.{basis}",
                refused.len(),
                instruments.len(),
                listed(refused)
            ));
        }
        // Read by their session date, not refused (`lake_daily.rs`, "The
        // session, not the label") — said, so the labels are not mistaken for
        // the calendar's.
        let mut off_open = OffOpenLabels::default();
        for (_, labels) in scan
            .off_open
            .iter()
            .filter(|(id, _)| read.contains(id.as_str()))
        {
            off_open.absorb(labels);
        }
        if !off_open.is_empty() {
            warnings.push(format!(
                "{market} lake {from}..={to}: {} — the runner's daily backfill takes each as the \
                 bar of that session (the lake rows are kept as written)",
                off_open.summary()
            ));
        }
        if !scan.sessions.is_clean() {
            warnings.push(format!(
                "{market} lake {from}..={to}: sessions held under two labels are read one bar \
                 per session — {}",
                scan.sessions.summary()
            ));
        }
        let mut holes = Vec::new();
        let mut day = from;
        while day <= to {
            if calendars.is_open(market, day)? && !scan.days.contains(&day) {
                holes.push(day);
            }
            day = day.succ_opt().ok_or_else(|| refuse("date overflow"))?;
        }
        if !holes.is_empty() {
            warnings.push(format!(
                "{market} lake: open days with no D1 row at all (a hole the daily windows span): {}",
                listed(holes)
            ));
        }
        if let Some(id) = benchmark.as_ref().filter(|_| gate) {
            let rows = scan.rows.get(id).copied().unwrap_or(0);
            if rows < derive_acc::SLOW_WINDOW {
                warnings.push(format!(
                    "{market} benchmark {id}: {rows} D1 rows in {from}..={to}; the gate stays \
                     unknown (ACC DATA_NOT_READY) until {} are held",
                    derive_acc::SLOW_WINDOW
                ));
            }
        }
        // The S04 grade's history and references (`derive_grade.rs`): said,
        // not refused — what is short leaves its maps unbuilt (undecided).
        if graded {
            let days = derive_grade::factor_history_days(market);
            let reach = to - chrono::Duration::days(days);
            if from > reach {
                warnings.push(format!(
                    "{market}: daily_history_from {from} — the S04 grade reads every D1 bar \
                     within {days} calendar days of the as-of session (from {reach} for {to}; \
                     residual momentum needs {} sessions, the engines 450 days): those maps \
                     stay unbuilt or short until the history reaches it (move \
                     daily_history_from back, with a calendar file that covers it)",
                    derive_grade::RESIDUAL_MIN_SESSIONS
                ));
            }
            if let Some(id) = &benchmark {
                let rows = scan.rows.get(id).copied().unwrap_or(0);
                if rows < derive_grade::RESIDUAL_MIN_SESSIONS {
                    warnings.push(format!(
                        "{market} benchmark {id}: {rows} D1 rows in {from}..={to}; the S04 \
                         grade's residual momentum (COUNTER_TREND_LEADER) needs {} sessions \
                         aligned with it — unbuilt until then",
                        derive_grade::RESIDUAL_MIN_SESSIONS
                    ));
                }
            }
            if operator.paths.analysis_lake.is_none() {
                warnings.push(format!(
                    "{market}: paths.analysis_lake names no analysis lake — the S04 grade has no \
                     sector membership or market cap: the sector RS axis and MCAP_CAP stay \
                     undecided{}",
                    if market == MarketId::Kr {
                        ", and the KR RS / factor pool (market cap ≥ 1,000억) is not built"
                    } else {
                        ""
                    }
                ));
            }
        }
        // The runner's DAT-24 inputs (`composition/runner_inputs.rs`): said,
        // not refused — without them a KR designation is unknown.
        if market == MarketId::Kr && operator.paths.features_lake.is_none() {
            warnings.push(format!(
                "{market}: paths.features_lake names no features lake — every KR designation \
                 (kr_status) is unknown: KR new risk is refused DESIGNATION_UNKNOWN (§5-1 A16), \
                 KR discoveries are left out of the §2 universe NOT_READY, and the screeners' \
                 input tags stay undecided"
            ));
        }
        let plan = MarketPlan {
            market,
            as_of: to,
            decl: decl.clone(),
            scan,
            universe,
            benchmark,
            boards,
        };
        // The prices as the runner reads them (`source::at_market_scale`):
        // only a tradable still off the account's money scale after it is
        // refused by the planner. A context lane in points (the benchmark
        // index) sizes nothing; the summary names it.
        let scales = plan.read_scales();
        if !scales.tradable_off.is_empty() {
            warnings.push(format!(
                "{market}: {} tradable instrument(s) of the universe have D1 prices off the \
                 account's money scale {} after the runner's market-scale normalization (the \
                 {market} price scale is {}); the planner refuses their scenarios \
                 (SCALE_MISMATCH): {}",
                scales.tradable_off.len(),
                decl.money_scale(market),
                market.price_scale(),
                listed(&scales.tradable_off)
            ));
        }
        markets.push(plan);
    }
    markets.sort_by_key(|market| market.market.code());
    let regime_basis = regime_basis(&operator, &markets, &mut warnings)?;
    let setup_priority = setup_priority(&operator, &packages, &mut warnings)?;

    // 5: render every document before writing any.
    let out = &operator.paths.output_dir;
    let boot_path = out.join(BOOT_FILE);
    let shadow_path = out.join(SHADOW_CONFIG_FILE);
    let deployment_path = out.join(DEPLOYMENT_FILE);
    let stockctl_path = out.join(STOCKCTL_FILE);
    let first_boot_path = out.join(FIRST_BOOT_FILE);
    let venues_path = out.join(US_VENUES_FILE);

    let boot = boot_document(&operator, &plan, &markets, &calendars.input)?;
    let boot_bytes = serde_json::to_vec_pretty(&boot).map_err(|e| refuse(e.to_string()))?;
    let boot_sha256 = digest(&boot_bytes);
    let shadow = shadow_config(
        &operator,
        &plan,
        &markets,
        &boot_path,
        &boot_sha256,
        tape_from_ns,
        regime_basis.as_ref(),
        setup_priority.as_ref(),
    )?;
    let shadow_bytes = serde_json::to_vec_pretty(&shadow).map_err(|e| refuse(e.to_string()))?;
    let shadow_sha256 = digest(&shadow_bytes);
    let deployment_bytes = serde_json::to_vec_pretty(&host_deployment(&operator))
        .map_err(|e| refuse(e.to_string()))?;
    let us_venues: BTreeMap<&String, &String> = markets
        .iter()
        .flat_map(|market| market.universe.venues.iter())
        .collect();
    let venues_bytes = (!us_venues.is_empty())
        .then(|| serde_json::to_vec_pretty(&us_venues))
        .transpose()
        .map_err(|e| refuse(e.to_string()))?;
    let stockctl = stockctl_files(
        &operator,
        &deployment_path,
        Some((&shadow_path, &shadow_sha256)),
        &boot_path,
        &markets,
        venues_bytes.as_ref().map(|_| venues_path.as_path()),
    )?;
    let first_boot = stockctl_files(
        &operator,
        &deployment_path,
        None,
        &boot_path,
        &markets,
        None,
    )?;

    // The universes against the shadow config in place, read before it is replaced.
    let universe_diff = universe_diff(&shadow_path, &markets);

    std::fs::create_dir_all(out)
        .map_err(|error| refuse(format!("output_dir {}: {error}", out.display())))?;
    // Staged: the same files to `staged.tmp`, named as in the output directory (module doc,
    // step 4, "Staged").
    let stage_tmp = out.join(STAGE_TMP_DIR);
    let write_dir: &Path = if staged {
        if stage_tmp.exists() {
            std::fs::remove_dir_all(&stage_tmp)
                .map_err(|error| refuse(format!("{}: {error}", stage_tmp.display())))?;
        }
        std::fs::create_dir_all(&stage_tmp)
            .map_err(|error| refuse(format!("{}: {error}", stage_tmp.display())))?;
        &stage_tmp
    } else {
        out
    };
    let at = |path: &Path| -> PathBuf {
        path.file_name()
            .map_or_else(|| path.to_path_buf(), |name| write_dir.join(name))
    };
    let mut files = Vec::new();
    let mut written: Vec<(&Path, &[u8])> = vec![
        (&boot_path, &boot_bytes),
        (&shadow_path, &shadow_bytes),
        (&deployment_path, &deployment_bytes),
    ];
    if let Some(bytes) = &venues_bytes {
        written.push((&venues_path, bytes));
    }
    written.push((&first_boot_path, first_boot.as_bytes()));
    written.push((&stockctl_path, stockctl.as_bytes()));
    // `[[live]]`: the live execd's task definition, for its one registration.
    let live_task_path = out.join(LIVE_EXECD_TASK_FILE);
    let live_task = live_execd_task_xml(&operator);
    if let Some(bytes) = &live_task {
        written.push((&live_task_path, bytes));
    }
    // The isolated paper execd's (owner decision 7), likewise.
    let paper_task_path = out.join(PAPER_EXECD_TASK_FILE);
    let paper_task = paper_execd_task_xml(&operator);
    if let Some(bytes) = &paper_task {
        written.push((&paper_task_path, bytes));
    }
    for (path, bytes) in written {
        let path = at(path);
        write_atomic(&path, bytes)?;
        files.push((path, digest(bytes)));
    }
    // The diff beside them, stamped with the shadow config it describes (not pinned).
    let diff_bytes = serde_json::to_vec_pretty(&json!({
        "schema": UNIVERSE_DIFF_SCHEMA,
        "deployed_at": DateTime::from_timestamp_nanos(now_ns).to_rfc3339(),
        "shadow_config_sha256": shadow_sha256,
        "universe_as_of": markets
            .iter()
            .map(|market| (market.market.code().to_owned(), json!(market.as_of.to_string())))
            .collect::<serde_json::Map<String, Value>>(),
        "previous_shadow_config_sha256": universe_diff.previous_shadow_config_sha256,
        "previous_unreadable": universe_diff.previous_unreadable,
        "added": universe_diff.added,
        "removed": universe_diff.removed,
    }))
    .map_err(|e| refuse(e.to_string()))?;
    write_atomic(&write_dir.join(UNIVERSE_DIFF_FILE), &diff_bytes)?;

    // 5: each document through its own loader.
    BootInputs::load(&boot_bytes, &boot_sha256)
        .map_err(|error| refuse(format!("{BOOT_FILE} refused by BootInputs::load: {error}")))?;
    // The collector reads the same document for its sessions, and the venue map.
    stock_stream::schedule::calendars_from_boot(&boot_bytes).map_err(|error| {
        refuse(format!(
            "{BOOT_FILE} refused by the collector's --calendar reader: {error}"
        ))
    })?;
    if venues_bytes.is_some() {
        stock_stream::collector::load_us_venues(&at(&venues_path)).map_err(|error| {
            refuse(format!(
                "{US_VENUES_FILE} refused by the collector's --us-venues reader: {error}"
            ))
        })?;
    }
    let config = if staged {
        ShadowConfig::load_staged(&at(&shadow_path), &shadow_sha256, &boot_bytes)
    } else {
        ShadowConfig::load(&shadow_path, &shadow_sha256)
    }
    .map_err(|error| {
        refuse(format!(
            "{SHADOW_CONFIG_FILE} refused by ShadowConfig::load: {error}"
        ))
    })?;
    for (name, body) in [(STOCKCTL_FILE, &stockctl), (FIRST_BOOT_FILE, &first_boot)] {
        Config::parse(body).map_err(|error| {
            refuse(format!(
                "{name} refused by the supervisor's config parser: {error}"
            ))
        })?;
    }
    let deployment = Deployment::load(
        &operator.paths.state_dir,
        &operator.paths.authority_root,
        &at(&deployment_path),
        ServiceKind::Runtime,
    )
    .map_err(|error| {
        refuse(format!(
            "{DEPLOYMENT_FILE} refused by Deployment::load: {error}"
        ))
    })?;
    let release_identity = deployment.compatibility().release_identity;

    // 6: the runner boots on it.
    let rehearsal = rehearse(&config, &release_identity, &packages, &markets, now_ns)?;

    let universes = markets
        .iter()
        .map(|market| {
            let scales = market.read_scales();
            (
                market.market,
                market.universe.source.clone(),
                market.universe.instruments.len(),
                market.scan.rows.values().sum(),
                scales.all.into_iter().collect(),
                market.decl.money_scale(market.market),
                scales.context_off,
            )
        })
        .collect();
    let commands = commands(
        &operator,
        &packages,
        &stockctl_path,
        &first_boot_path,
        &shadow_path,
    );
    // Staged, and every loader and the rehearsal took it: the manifest, the diff in the output
    // directory, and the slot replaced whole (module doc, step 4, "Staged").
    if staged {
        files.push((at(Path::new(UNIVERSE_DIFF_FILE)), digest(&diff_bytes)));
        let live_sha = |name: &str| -> Value {
            std::fs::read(out.join(name)).map_or(Value::Null, |bytes| json!(digest(&bytes)))
        };
        let names: Vec<String> = files
            .iter()
            .filter_map(|(path, _)| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        let removes: Vec<&str> = [US_VENUES_FILE]
            .into_iter()
            .filter(|name| !names.iter().any(|staged| staged == name) && out.join(name).exists())
            .collect();
        // The diff in place: a runner on the live set reports the staged config pending.
        write_atomic(&out.join(UNIVERSE_DIFF_FILE), &diff_bytes)?;
        let manifest = serde_json::to_vec_pretty(&json!({
            "schema": STAGE_MANIFEST_SCHEMA,
            "staged_at": DateTime::from_timestamp_nanos(now_ns).to_rfc3339(),
            "release_identity": release_identity,
            "output_dir": out,
            "shadow_config_sha256": shadow_sha256,
            "boot_sha256": boot_sha256,
            "files": files
                .iter()
                .zip(&names)
                .map(|((_, sha256), name)| json!({"name": name, "sha256": sha256}))
                .collect::<Vec<_>>(),
            "base": names
                .iter()
                .map(String::as_str)
                .chain(removes.iter().copied())
                .map(|name| json!({"name": name, "sha256": live_sha(name)}))
                .collect::<Vec<_>>(),
            "removes": removes,
        }))
        .map_err(|e| refuse(e.to_string()))?;
        write_atomic(&stage_tmp.join(STAGE_MANIFEST_FILE), &manifest)?;
        let stage = out.join(STAGE_DIR);
        if stage.exists() {
            std::fs::remove_dir_all(&stage)
                .map_err(|error| refuse(format!("{}: {error}", stage.display())))?;
        }
        std::fs::rename(&stage_tmp, &stage)
            .map_err(|error| refuse(format!("{}: {error}", stage.display())))?;
        files = files
            .into_iter()
            .zip(&names)
            .map(|((_, sha256), name)| (stage.join(name), sha256))
            .collect();
    }
    Ok(Generated {
        files,
        boot_sha256,
        shadow_config_sha256: shadow_sha256,
        universes,
        bound: plan.capabilities.clone(),
        unbound: plan.unbound,
        warnings,
        rehearsal,
        commands,
        regime_basis: regime_basis.map(|pin| (pin.path, pin.version, pin.sha256)),
        setup_priority: setup_priority.map(|pin| (pin.path, pin.as_of, pin.sha256)),
        universe_diff,
    })
}

/// The universes of `markets` against the shadow config at `previous` (module doc, step 4,
/// "The morning refresh"): every instrument added or removed per market, with its cause.
fn universe_diff(previous: &Path, markets: &[MarketPlan]) -> UniverseDiff {
    let mut diff = UniverseDiff::default();
    let mut before: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    match std::fs::read(previous) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => diff.previous_unreadable = Some(format!("{}: {error}", previous.display())),
        Ok(bytes) => {
            diff.previous_shadow_config_sha256 = Some(digest(&bytes));
            match serde_json::from_slice::<Value>(&bytes) {
                Err(error) => {
                    diff.previous_unreadable = Some(format!("{}: {error}", previous.display()));
                }
                Ok(document) => {
                    for instrument in document["instruments"].as_array().into_iter().flatten() {
                        let (Some(id), Some(market)) = (
                            instrument["instrument_id"].as_str(),
                            instrument["venue_symbol"]["market"].as_str(),
                        ) else {
                            continue;
                        };
                        before
                            .entry(market.to_owned())
                            .or_default()
                            .insert(id.to_owned());
                    }
                }
            }
        }
    }
    for plan in markets {
        let code = plan.market.code();
        let now: BTreeSet<&str> = plan
            .universe
            .instruments
            .iter()
            .map(|instrument| instrument.instrument_id.as_str())
            .collect();
        let was = before.remove(code).unwrap_or_default();
        for id in &now {
            if !was.contains(*id) {
                diff.added.push(UniverseChange {
                    market: code.to_owned(),
                    instrument_id: (*id).to_owned(),
                    cause: if plan.universe.kept.iter().any(|kept| kept == id) {
                        "HELD_LOT".to_owned()
                    } else {
                        format!("NEW_IN_SOURCE:{}", plan.universe.source)
                    },
                });
            }
        }
        for id in was.iter().filter(|id| !now.contains(id.as_str())) {
            let lake_d1 = matches!(plan.decl.universe, UniverseDecl::LakeD1 { .. });
            let cause = if let Some(cause) = plan.universe.left_out.get(id) {
                cause.clone()
            } else if plan.benchmark.as_deref() == Some(id.as_str())
                || plan.boards.iter().any(|(_, board)| board == id)
            {
                "BENCHMARK".to_owned()
            } else if !plan.scan.rows.contains_key(id) {
                "NO_D1_ROW_IN_RANGE".to_owned()
            } else if let (true, Some(last)) = (lake_d1, plan.scan.last.get(id)) {
                format!("LAKE_D1_LAST:{last}")
            } else {
                format!("NOT_IN_SOURCE:{}", plan.universe.source)
            };
            diff.removed.push(UniverseChange {
                market: code.to_owned(),
                instrument_id: id.clone(),
                cause,
            });
        }
    }
    // A market the previous deployment traded and this one does not.
    for (market, ids) in before {
        for id in ids {
            diff.removed.push(UniverseChange {
                market: market.clone(),
                instrument_id: id,
                cause: "MARKET_NOT_DEPLOYED".to_owned(),
            });
        }
    }
    diff
}

/// The setup packages' capital priority table a deployment pins
/// (`composition/setup_priority.rs`): the file read, its sha256 and `as_of`,
/// and its content.
struct SetupPriorityPin {
    path: PathBuf,
    sha256: String,
    as_of: String,
    document: Value,
}

/// The capital priority table of the deployment (`paths.setup_priority`,
/// else the repository's), read only when a package requires
/// `STRUCTURE.SETUPS` — and then required: without it the planner would order
/// one tick's setup requests by nothing 정민님 decided (2026-10-11: by
/// measured expectancy, a preregistered order until measured). A deployed
/// setup package the table ranks no pair of, and a row of a deployed package
/// measured under another stop-width cap or PM axis than the package's (read
/// as no row — `priority_row_missing`), are warned.
fn setup_priority(
    operator: &OperatorFile,
    packages: &[Package],
    warnings: &mut Vec<String>,
) -> Result<Option<SetupPriorityPin>> {
    let setups: Vec<&Package> = packages
        .iter()
        .filter(|package| {
            package
                .requirements
                .iter()
                .any(|(capability, _)| capability == derive::SETUPS)
        })
        .collect();
    if setups.is_empty() {
        return Ok(None);
    }
    let path = operator.paths.setup_priority.clone().unwrap_or_else(|| {
        operator
            .paths
            .repo
            .join(crate::composition::setup_priority::SETUP_PRIORITY_FILE)
    });
    if !path.is_file() {
        return Err(refuse(format!(
            "{} require {} but there is no capital priority table ({} does not exist, \
             paths.setup_priority names no other) — the planner orders setup requests by its \
             ranks (plan/impl/STR-31-setups.md §5)",
            listed(
                setups
                    .iter()
                    .map(|package| format!("{}@{}", package.strategy_id, package.version))
            ),
            derive::SETUPS,
            path.display()
        )));
    }
    let bytes = read(&path, "setup priority table")?;
    let table = SetupPriorityTable::parse(&bytes)
        .map_err(|error| refuse(format!("{}: {error}", path.display())))?;
    let document: Value = serde_json::from_slice(&bytes)
        .map_err(|error| refuse(format!("{}: {error}", path.display())))?;
    for package in setups {
        let id = format!("{}@{}", package.strategy_id, package.version);
        let rows: Vec<_> = table
            .rows()
            .iter()
            .filter(|row| row.package == id)
            .collect();
        if rows.is_empty() {
            warnings.push(format!(
                "{id}: the capital priority table ({}) ranks none of its pairs — each ranks after \
                 the listed pairs, in catalog order (priority_row_missing)",
                path.display()
            ));
            continue;
        }
        let off: Vec<String> = rows
            .iter()
            .filter(|row| {
                !package
                    .cap_ppm
                    .is_some_and(|cap| row.matches(cap, &package.pm_axis))
            })
            .map(|row| format!("{} {}", row.setup, row.timing.code()))
            .collect();
        if !off.is_empty() {
            warnings.push(format!(
                "{id}: {} row(s) of the capital priority table ({}) were measured under another \
                 stop-width cap or PM axis than the package's — each is read as no row \
                 (priority_row_missing): {}",
                off.len(),
                path.display(),
                listed(&off)
            ));
        }
    }
    Ok(Some(SetupPriorityPin {
        sha256: table.sha256().to_owned(),
        as_of: table.as_of().to_owned(),
        path,
        document,
    }))
}

/// The regime basis table a deployment pins (`composition/regime_basis.rs`):
/// the file read, its sha256 and version, and its content.
struct RegimeBasisPin {
    path: PathBuf,
    sha256: String,
    version: String,
    document: Value,
}

/// The regime basis table of the deployment (`paths.regime_basis`, else the
/// repository's): `None` when no table is named and the repository holds none
/// (warned — every `vol_mult` and every US `regime_mult` stays 1.0
/// `NOT_READY`). Per market deployed: a KR basis that is not the KR benchmark,
/// or a KR board's basis that is not that board's benchmark (SB-56), refuses
/// (its target would be read against another series), a board the table names
/// no basis for is warned; a basis the
/// lake holds too few `D1` rows of for a label, rows of it the runner's
/// conversion refuses, or a target not measured, are warned.
fn regime_basis(
    operator: &OperatorFile,
    markets: &[MarketPlan],
    warnings: &mut Vec<String>,
) -> Result<Option<RegimeBasisPin>> {
    let named = operator.paths.regime_basis.as_ref();
    let path = named.cloned().unwrap_or_else(|| {
        operator
            .paths
            .repo
            .join(crate::composition::regime_basis::REGIME_BASIS_FILE)
    });
    if named.is_none() && !path.is_file() {
        warnings.push(format!(
            "no regime basis table ({} does not exist and paths.regime_basis names none) — every \
             vol_mult and every US regime_mult stays 1.0 NOT_READY",
            path.display()
        ));
        return Ok(None);
    }
    let bytes = read(&path, "regime basis table")?;
    let table = RegimeBasisTable::parse(&bytes)
        .map_err(|error| refuse(format!("{}: {error}", path.display())))?;
    let document: Value = serde_json::from_slice(&bytes)
        .map_err(|error| refuse(format!("{}: {error}", path.display())))?;
    for market in markets {
        let bases: Vec<&str> = match market.market {
            MarketId::Kr => {
                let basis = table.kr_basis();
                match market.benchmark.as_deref() {
                    Some(benchmark) if benchmark != basis => {
                        return Err(refuse(format!(
                            "{}: markets.KR.basis {basis} is not the KR benchmark {benchmark} \
                             ({}) — the KR vol target would be read against another series",
                            path.display(),
                            operator.paths.benchmarks.display()
                        )));
                    }
                    Some(_) => {}
                    None => warnings.push(format!(
                        "KR regime basis {basis}: no KR benchmark is held — the KR vol_mult is \
                         1.0 NOT_READY"
                    )),
                }
                // SB-56: a board's names read the board's index (`regime_basis.rs`); the
                // table's basis of each board is that board's benchmark.
                let mut bases = vec![basis];
                for (board, id) in &market.boards {
                    match table.kr_board_basis(board) {
                        Some(named) if named == id => {
                            if !bases.contains(&named) {
                                bases.push(named);
                            }
                        }
                        Some(named) => {
                            return Err(refuse(format!(
                                "{}: markets.KR.boards.{board} {named} is not the {board} \
                                 benchmark {id} ({}) — the board's vol target would be read \
                                 against another series",
                                path.display(),
                                operator.paths.benchmarks.display()
                            )));
                        }
                        None => warnings.push(format!(
                            "KR board {board}: {} names no basis for it (markets.KR.boards) — \
                             its names' vol_mult is 1.0 NOT_READY",
                            path.display()
                        )),
                    }
                }
                bases
            }
            MarketId::Us => table.us_bases().into_iter().collect(),
        };
        let code = market.market;
        let from = market.decl.daily_history_from;
        for basis in bases {
            let rows = market.scan.rows.get(basis).copied().unwrap_or(0);
            if rows < stock_data::regime::MIN_TREND_BARS {
                warnings.push(format!(
                    "{code} regime basis {basis}: {rows} D1 rows from {from} — its §3-4 label \
                     needs {} sessions in the 420-day window (the realized volatility {}): \
                     until the lake holds them its instruments' regime_mult is NOT_READY",
                    stock_data::regime::MIN_TREND_BARS,
                    crate::composition::forecast_inputs::REGIME_MIN_BARS
                ));
            }
            if let Some(rows) = market.scan.refused.get(basis) {
                warnings.push(format!(
                    "{code} regime basis {basis}: the lake holds {} D1 row(s) the runner's \
                     conversion refuses — the basis is NOT_READY (regime_basis_refused) for \
                     every window reaching their sessions: {}",
                    rows.len(),
                    listed(rows.iter().map(|(day, reason)| format!("{day} ({reason})")))
                ));
            }
            if table.vol_target_annual_pct(basis).is_none() {
                warnings.push(format!(
                    "{code} regime basis {basis}: vol target not measured (null in {}) — \
                     vol_mult of its instruments is 1.0 NOT_READY",
                    path.display()
                ));
            }
        }
    }
    Ok(Some(RegimeBasisPin {
        sha256: table.sha256().to_owned(),
        version: table.version().to_owned(),
        path,
        document,
    }))
}

fn commands(
    operator: &OperatorFile,
    packages: &[Package],
    stockctl: &Path,
    first_boot: &Path,
    shadow: &Path,
) -> Vec<String> {
    let bin = |name: &str| text(&operator.paths.install_dir.join(name));
    let ctl = bin("stockctl.exe");
    let state = text(&operator.paths.state_dir);
    let ids = &operator.identities;
    // STOP acts on the whole platform; the ledger records it under one served
    // account, the first market's (`generate` refuses an empty `markets`).
    let recorded_under = operator
        .markets
        .values()
        .find_map(|market| market.account_id.as_deref())
        .or_else(|| operator.paper.first().map(|paper| paper.account_id.as_str()))
        .unwrap_or("");
    let stop = |config: &Path| {
        format!(
            "{ctl} stop {state} --namespace {} --runtime-sid {} --account {recorded_under} --config {}",
            ids.pipe_namespace,
            ids.runtime_sid,
            text(config)
        )
    };
    let sources: Vec<String> = packages.iter().map(|p| text(&p.source)).collect();
    let members: Vec<String> = packages
        .iter()
        .map(|p| format!("{}@{}", p.strategy_id, p.version))
        .collect();
    vec![
        format!("{ctl} start {state} --config {}", text(first_boot)),
        format!("{ctl} health {state} --config {}", text(first_boot)),
        stop(first_boot),
        format!("{ctl} packages register {state} {}", sources.join(" ")),
        format!(
            "{ctl} packages activate {state} {} --expected-revision 0",
            members.join(" ")
        ),
        format!("{ctl} start {state} --config {}", text(stockctl)),
        format!("{ctl} health {state} --config {}", text(stockctl)),
        format!(
            "{} serve --repo-root {} --runtime-state {state} --shadow-config {}",
            bin("stock-surface.exe"),
            text(&operator.paths.repo),
            text(shadow)
        ),
        stop(stockctl),
    ]
}

impl Generated {
    /// The operator's summary: digests, what is bound, warnings, the
    /// rehearsal and the ordered commands.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "deploy init: every file loaded through its own loader");
        for (path, sha256) in &self.files {
            let _ = writeln!(out, "  {}  sha256={sha256}", path.display());
        }
        let _ = writeln!(out, "boot sha256          {}", self.boot_sha256);
        let _ = writeln!(out, "shadow config sha256 {}", self.shadow_config_sha256);
        let diff = &self.universe_diff;
        let _ = writeln!(
            out,
            "universe diff        +{} -{} against {}{}",
            diff.added.len(),
            diff.removed.len(),
            diff.previous_shadow_config_sha256
                .as_deref()
                .unwrap_or("no shadow config in place"),
            diff.previous_unreadable
                .as_deref()
                .map(|why| format!(" (unreadable: {why})"))
                .unwrap_or_default()
        );
        for change in diff.added.iter().take(20) {
            let _ = writeln!(
                out,
                "  + {} {} {}",
                change.market, change.instrument_id, change.cause
            );
        }
        for change in diff.removed.iter().take(20) {
            let _ = writeln!(
                out,
                "  - {} {} {}",
                change.market, change.instrument_id, change.cause
            );
        }
        if let Some((path, version, sha256)) = &self.regime_basis {
            let _ = writeln!(
                out,
                "regime basis         {} version {version} sha256={sha256}",
                path.display()
            );
        }
        if let Some((path, as_of, sha256)) = &self.setup_priority {
            let _ = writeln!(
                out,
                "setup priority       {} as of {as_of} sha256={sha256}",
                path.display()
            );
        }
        for (market, source, instruments, rows, scales, scale, context) in &self.universes {
            let lanes = if context.is_empty() {
                String::new()
            } else {
                format!(
                    "; context lanes in points off it (they size nothing): {}",
                    listed(context)
                )
            };
            let _ = writeln!(
                out,
                "{market}: {instruments} instruments ({source}); {rows} D1 rows in range; \
                 price scales {scales:?} as the runner reads them, account scale {scale}{lanes}"
            );
        }
        let _ = writeln!(out, "bound per market: {}", self.bound.join(", "));
        if !self.unbound.is_empty() {
            let _ = writeln!(
                out,
                "declared by a package, produced by nothing (stays DATA_NOT_READY): {}",
                self.unbound.join("; ")
            );
        }
        let _ = writeln!(
            out,
            "rehearsal: Runner::boot passed with {} active; bars held at a first boot (history \
             knowable at the rehearsal instant; a generation committed later is the daily feed's)",
            self.rehearsal.activated.join(", ")
        );
        for (market, universe, rect, momentum) in &self.rehearsal.daily {
            let _ = writeln!(
                out,
                "  {market}: of {universe} instruments, {rect} hold >= {} D1 bars (rectangle), \
                 {momentum} hold >= {} (52-week)",
                stock_data::structure::breakout::RECTANGLE_MIN_BARS,
                stock_data::structure::breakout::MOMENTUM_52W_MIN_BARS
            );
        }
        for (market, id, held) in &self.rehearsal.benchmarks {
            let _ = writeln!(
                out,
                "  {market} benchmark {id}: {held} D1 bars held (the §3-4 trend label needs {} \
                 in its 420-day window, the ACC gate {})",
                stock_data::regime::MIN_TREND_BARS,
                derive_acc::SLOW_WINDOW
            );
        }
        for (market, reading) in &self.rehearsal.regimes {
            let _ = writeln!(
                out,
                "  {market} benchmark regime at the rehearsal instant: {}",
                reading.map_or_else(
                    || "none (too few bars, or stale) — NOT_READY".to_owned(),
                    |reading| format!(
                        "trend {}, realized vol {}",
                        reading
                            .trend
                            .map_or("undecided (fewer than 264 bars)", |state| state.code()),
                        reading
                            .realized_vol_annual_pct
                            .map_or_else(|| "none".to_owned(), |vol| format!("{vol:.1} %"))
                    )
                )
            );
        }
        for (market, instrument, basis) in &self.rehearsal.bases {
            let _ = writeln!(
                out,
                "  {market} {instrument}: vol axis basis {}",
                basis.as_ref().map_or_else(
                    || "none — vol_mult NOT_READY".to_owned(),
                    |basis| format!(
                        "{} ({} bars, as of {}), target {}",
                        basis.basis,
                        basis.bars,
                        basis
                            .as_of
                            .map_or_else(|| "none".to_owned(), |day| day.to_string()),
                        basis.vol_target_annual_pct.map_or_else(
                            || "not measured — vol_mult NOT_READY".to_owned(),
                            |target| format!("{} %", target.0)
                        )
                    )
                )
            );
        }
        for (market, count, why) in &self.rehearsal.without_history {
            let _ = writeln!(
                out,
                "WARNING {market}: {count} instrument(s) the lake holds D1 rows of booted with no D1 \
                 bar: {why}"
            );
        }
        for warning in &self.warnings {
            let _ = writeln!(out, "WARNING {warning}");
        }
        let _ = writeln!(out, "commands, in order:");
        for (step, command) in self.commands.iter().enumerate() {
            let _ = writeln!(out, "  {}. {command}", step + 1);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Step o's decision: the first boot never adopts execd, isolated or not —
    /// it is spawned as the deploy script's user and opens no venue; only the
    /// Shadow file of an isolated deployment adopts it through its task.
    #[test]
    fn the_first_boot_never_adopts_execd() {
        assert!(adopts_execd(true, false), "the isolated Shadow file adopts");
        assert!(!adopts_execd(true, true), "the isolated first boot spawns");
        assert!(
            !adopts_execd(false, false),
            "without the isolation: spawned"
        );
        assert!(!adopts_execd(false, true));
    }

    /// Item A: a reader of the state directory finds execd's files where they
    /// are — its own directory once its execution file is there, else the state
    /// directory (an install not moved yet) — and every execution file still in
    /// the state directory is named, which execd refuses to start beside.
    #[test]
    fn execd_files_are_read_where_they_are_and_unmoved_ones_are_named() {
        let state =
            std::env::temp_dir().join(format!("stockbot-6e-execd-dir-{}", std::process::id()));
        let own = state.join(PAPER_EXECD_STATE_DIR);
        std::fs::create_dir_all(&own).expect("scratch");
        assert_eq!(
            execd_state_dir(&state),
            state,
            "nothing anywhere: the state directory"
        );
        assert!(unmoved_execd_files(&state).is_empty());
        std::fs::write(state.join("execution.sqlite"), b"").expect("legacy file");
        std::fs::write(state.join("execution.sqlite-wal"), b"").expect("legacy wal");
        assert_eq!(execd_state_dir(&state), state, "not moved yet: where it is");
        assert_eq!(
            unmoved_execd_files(&state),
            [
                state.join("execution.sqlite"),
                state.join("execution.sqlite-wal")
            ]
        );
        std::fs::rename(state.join("execution.sqlite"), own.join("execution.sqlite"))
            .expect("move");
        assert_eq!(execd_state_dir(&state), own, "moved: execd's own directory");
        assert_eq!(
            unmoved_execd_files(&state),
            [state.join("execution.sqlite-wal")],
            "a companion left behind still holds execd back"
        );
        std::fs::remove_dir_all(&state).expect("scratch removed");
    }

    /// The KR universe's class rule (lead 46 2026-10-13): a company share is a
    /// member, an ETF or ETN is not; a REIT, infrastructure fund, depositary
    /// receipt, foreign share or investment company is a member recorded by
    /// its class; no class or two is not read — kept as before, with its
    /// reason.
    #[test]
    fn kr_class_rule_keeps_shares_and_leaves_out_products() {
        assert_eq!(
            class_verdict(&[InstrumentClass::Stock]),
            ClassVerdict::Member
        );
        for class in [
            InstrumentClass::Reit,
            InstrumentClass::InfraFund,
            InstrumentClass::DepositaryReceipt,
            InstrumentClass::ForeignShare,
            InstrumentClass::InvestmentCompany,
        ] {
            assert_eq!(class_verdict(&[class]), ClassVerdict::MemberClass(class));
        }
        assert_eq!(
            format!("{MEMBER_CLASS}:{}", InstrumentClass::Reit),
            "MEMBER_CLASS:REIT"
        );
        assert_eq!(
            format!("{MEMBER_CLASS}:{}", InstrumentClass::DepositaryReceipt),
            "MEMBER_CLASS:DR"
        );
        assert_eq!(
            class_verdict(&[InstrumentClass::Reit, InstrumentClass::Stock]),
            ClassVerdict::NotRead("CONTRADICTION")
        );
        for class in [
            InstrumentClass::Etf,
            InstrumentClass::Etn,
            InstrumentClass::Etp,
        ] {
            assert_eq!(class_verdict(&[class]), ClassVerdict::NotCommon(class));
        }
        assert_eq!(class_verdict(&[]), ClassVerdict::NotRead("UNSTATED"));
        assert_eq!(
            class_verdict(&[InstrumentClass::Stock, InstrumentClass::Etf]),
            ClassVerdict::NotRead("CONTRADICTION")
        );
        assert_eq!(
            format!("{NOT_COMMON}:{}", InstrumentClass::Etf),
            "NOT_COMMON:ETF"
        );
        assert_eq!(
            format!("{NOT_COMMON}:{}", InstrumentClass::Etn),
            "NOT_COMMON:ETN"
        );
        for why in [
            "UNSTATED",
            "CONTRADICTION",
            "AMBIGUOUS",
            "UNRESOLVED",
            "NO_D1_ROW",
        ] {
            assert_ne!(
                class_not_read_cause(why),
                class_not_read_cause("MASTER_UNREADABLE"),
                "{why} names its own cause"
            );
        }
    }
}
