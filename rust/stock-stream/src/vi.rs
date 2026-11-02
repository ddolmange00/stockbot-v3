//! The KRX volatility-interruption (VI) state of the runner's KR instruments,
//! polled over REST — the `vi_state` dataset (`vi_state.v2`; `vi_state.v1`
//! generations are read as they are).
//!
//! ```text
//!  hot_demand.v1 (runtime) ─▶ collector: vi_targets ── KR OPEN_POSITION · PENDING_ORDER ·
//!                                                       ENTRY_NEAR_CANDIDATE (scenario ready)
//!                                 │ watch
//!                                 ▼
//!  vi::run ── every VI_POLL_PERIOD ── FHKST01010100 inquire-price ─▶ ViRow
//!     │  (a shared KisRest: one pacer; the head in priority turns)    │ TapeEvent::Vi
//!     ▼                                                              ▼  (after the head)
//!  lake/canonical/vi_state/market=KR/tf=S1/date=…/bucket=NN ◀── ViWriter (collector)
//!                                                                    │
//!  runner: stock_host composition `vi.rs` LakeVi ── §5-1 X-3 hold on entries and adds
//! ```
//!
//! # Why a poll
//!
//! `STRATEGY.md` §5-1 X-3 holds an entry while a VI is in force and for 60 s
//! after it ends. The KIS VI status list (`FHPST01390000`, the `kis_vi` job)
//! is collected once a day after the close; the runner's socket feeds
//! (`H0STCNT0`, `H0STASP0`) and REST minute charts carry no VI field this
//! repository has read. The quote answer `inquire-price` does: the legacy
//! feed parsed it (`stockbot/markets/kr/feed/kis_feed.py` `_vi_active`, git
//! `78fb8d84`) and the paper probe of 2026-06-01 read `vi_cls_code = "N"` on
//! every normal instrument it asked (`tests/unit/test_stock_status.py`
//! `test_parse_kis_status_live_full_shape_normal_passes`, the 005930 answer).
//! A non-`N` code was never observed live; reading one as "VI in force" is
//! the legacy rule, kept as it was (2026-10-04 lead decision).
//!
//! # What a row says
//!
//! [`vi_state_of`] reads the two codes of the answer, `output.vi_cls_code`
//! (the regular session's VI) and `output.ovtm_vi_cls_code` (the
//! overtime one), each counted only when it is a non-blank string; none
//! counted = [`ViObserved::Unreadable`] (never "clear": an answer without the
//! field says nothing), any counted code other than `N` (case-insensitive) =
//! [`ViObserved::Active`], else [`ViObserved::Clear`]. **Which** codes count
//! depends on the row's [`ViSessionPhase`] — when the answer was received:
//!
//! | phase | counted | why |
//! |---|---|---|
//! | [`ViSessionPhase::Regular`] — inside the session's `[regular_open, session_complete)` ([`regular_hours`]) | `vi_cls_code` only | an overtime VI is not a call on the regular book, and must not hold a regular-session entry |
//! | [`ViSessionPhase::OutsideRegular`] | both (the legacy `_vi_active`) | nothing outside the regular session reads a VI to trade |
//!
//! `[U]`: the legacy rule counted `ovtm_vi_cls_code` at every hour. Korean
//! equities now trade after the close until 20:00 (the calendar's NXT
//! after-market `KR_NXT_AFTER_*`; a KRX after-market replacing the
//! after-hours single-price session from 2026-09-14 is reported, not
//! verified here; the `kis_vi` job's rows of 2026-09-28..10-02 hold VIs
//! triggered 17:31..19:59 and released up to 20:01), and nothing in this
//! repository says which of
//! the two codes such a VI shows in, or whether a code set there is cleared
//! before the next open. A stale overtime code read at 10:00 would hold every
//! entry all day; the regular session therefore judges on `vi_cls_code`
//! alone. No non-`N` code of either field has been observed live: the first
//! real VI verifies the rule against the row, which keeps **both** codes
//! verbatim (trimmed) whatever the phase, beside the phase and the verdict.
//!
//! The row also keeps `output.stck_prpr` verbatim (the price the answer
//! stated — a field of the 2026-06-01 probe's answer): with it the direction
//! of a VI (up or down from the last clear answer's price) can be read later
//! from the rows alone, without a refetch the source cannot give (the answer
//! is a snapshot). Nothing here reads it.
//!
//! A call that fails writes **no row**: the instrument's last row ages, and
//! the reader treats a row older than [`VI_MAX_AGE_NS`] as no state at all.
//! A failed poll can therefore never read as "clear".
//!
//! # Which instruments, how often, on what budget
//!
//! [`vi_targets`]: the KR claims of the runner's `hot_demand.v1` that can take
//! new risk or hold it — `OPEN_POSITION` (a lot: its ⑥.5 adds and ladder
//! legs), `PENDING_ORDER` (an entry working or about to), and
//! `ENTRY_NEAR_CANDIDATE` whose scenario is ready (`PRIORITY_SCENARIO_READY`:
//! the only candidates with an entry to rest). An observing candidate cannot
//! enter, and a desk or operator claim (`ON_DEMAND_UI`) trades nothing:
//! neither is polled. The US has no VI. Order = the allocator's (rank,
//! urgency, FIFO): the lots and working orders first, then the ready
//! candidates nearest their entry line `E` in ATR first (the urgency's
//! proximity, `crate::hot_demand`) — the socket's own order, beyond its one
//! ATR reach too (FIX-1021 §2-5: 10-21 the sweep took 41 s for 343 targets,
//! so the names near `E` are swept at the head).
//!
//! A sweep starts every [`VI_POLL_PERIOD`] (10 s) and asks at most
//! [`VI_SWEEP_CALLS`] (40: [`VI_CALLS_PER_SEC`] × 10 s) — the VI poll never asks
//! for more than 4 calls a second on average. Up to 40 targets, a sweep polls
//! every one. Past it (lead 46 2026-10-13, C1-3 with HOT proximity A: the
//! period used to stretch to `targets / 4` s, so past 120 targets every reading
//! was older than [`VI_MAX_AGE_NS`] and a first trigger waited a minute), a
//! sweep polls the head — the first [`VI_SWEEP_CALLS`] − [`VI_TAIL_PER_SWEEP`]
//! targets in the allocator's order, the claims nearest their entry line in ATR —
//! and [`VI_TAIL_PER_SWEEP`] of the rest, least recently polled first
//! ([`vi_sweep_targets`]). A tail target is refreshed every `ceil(tail / 8)`
//! sweeps and joins the head as its price nears its line.
//!
//! **Protected names first, and a time budget** (2026-11-02: the shared client
//! answered the poll 0.6–0.8 times a second, a 40-call sweep took about a
//! minute, and a held name's newest row was more than 30 s old at the reader
//! 55–73 % of the session — 138040's take-profit was refused on it 11 times and
//! two ladder adds were held). The lots ([`ViTargets::protected`]:
//! `OPEN_POSITION`) open every sweep and their rows are handed over as soon as they
//! have answered — the working orders (`PENDING_ORDER`) rank right after them and
//! are asked first inside the budget, since the 08:45 KR batch rests many entry
//! limits (safety audit 11-03)
//! ([`ViPoll::sweep_protected`]). Past them a sweep asks only while it is inside
//! [`VI_SWEEP_BUDGET`] (15 s) from its start; the head names it did not reach
//! keep their older `polled_at` and go first next time (the rest of the head is
//! asked least recently polled first, ties in the allocator's order — the
//! allocator's order itself while every sweep completes), as do the tail's. So
//! the next sweep, and with it the protected names, comes within about the
//! budget plus one call, and a protected row is at most that plus the protected
//! names' own asking old when its successor is committed: under 30 s while the
//! protected names take under about 13 s to ask (≈ 9 names at 0.7 answers a
//! second). The budget asks nothing more than before — a sweep still asks at
//! most [`VI_SWEEP_CALLS`], sweeps still start [`VI_POLL_PERIOD`] apart at the
//! soonest — it only stops a slow sweep from delaying the protected names; a
//! sweep the client answers at its share ends well inside it and is unchanged.
//!
//! The calls go through a REST tape's client ([`crate::rest::SharedRest`]; with
//! a second key, the second key's — beside the second tape and the ranking,
//! index and investor polls): one pacer at
//! [`crate::rest::RestConfig::rate_per_sec`] (`DEFAULT_REST_RATE_PER_SEC` =
//! 8/s in the deployment, which passes no `--rest-rate`), its rate-refusal
//! back-off included, bounds them together — no new budget is opened. The
//! head's calls take the client's priority turns
//! ([`QuoteApi::get_priority`]): while both classes wait the turns alternate
//! one to one, so the head is answered at up to half the pacer however many
//! tasks share the rest, and the tail's calls queue with those tasks. (One
//! fair queue gave the poll `1/k` of the turns: 2026-10-30 it was answered
//! 0.6–1.2 times a second, its head names 40 s apart, `VI_STALE` 88–95 % of the
//! session.) Against the one quote app key (20 calls/s in production, summed
//! over every process):
//!
//! | spender | rate |
//! |---|---|
//! | one key's client: a tape, its polls, the VI poll (one pacer) | ≤ 8/s — the VI share ≤ 4/s (40 calls a 10 s period), half the turns while others wait; the tape ≈ targets/60 + the `M15` books + first-contact paging |
//! | the desk's live view (its own pacer, `DEFAULT_LIVE_RATE_PER_SEC`) | ≤ 3/s |
//! | the Python data jobs, when they run (`stockbot_io/providers/kis.py`) | ≈ 14/s each |
//!
//! The last line already overcommits the key when a job runs during the
//! session, and was before this module: `EGW00201` halves this client's pace
//! for 30 s ([`crate::rest::RATE_PENALTY`]). A second quote key (대표님 결정
//! 대기 G) would take the jobs off this budget; nothing here assumes it.
//!
//! When the pacer is saturated the sweeps slow down, a row's age grows, and
//! past [`VI_MAX_AGE_NS`] the reader says unknown — the runner then holds new
//! risk on the instrument (`VI_UNKNOWN`); protective exits never read VI.
//!
//! # Hand-over
//!
//! A row is read once it is committed, so a row's age at the reader is the
//! sweep spacing plus the wait before its commit. The rows used to be handed
//! over when the whole sweep had answered: a head row waited out the rest of
//! the head and the tail (2026-10-30: 33 of 85 `VI_STALE` holds had a row
//! received within 30 s that was not committed yet). Now a sweep with
//! protected names hands over when they have answered
//! ([`ViPoll::sweep_protected`]) — their rows and the previous sweep's tail rows
//! — and again when its **head** has answered ([`ViPoll::sweep_head`]); a sweep
//! without any hands over once, at its head, the previous tail's rows with it.
//! It holds its tail's rows for the next hand-over ([`ViPoll::sweep_tail`]);
//! the window's end and a stop hand over whatever is held
//! ([`ViPoll::take_held`]). At most two hand-overs a sweep: the commits stay at
//! one or two per bucket a sweep (`crate::commit_lane`: the VI lane has no
//! window). A tail row committed a period later never makes the gate less
//! safe: unseen, the instrument reads its older row — stale, a hold.
//! `ViView::head_ms` shows how long the head took, `ViView::unasked` how many
//! chosen names the budget left, and `ViView::ask_ms_avg` against
//! `ViView::rest_latency_ms_avg` whether an answer's time is the round trip or
//! the wait for the shared client's turn.
//!
//! # Layout
//!
//! The quotes' segments ([`crate::quotes::quotes_partition`]):
//! `vi_state/market=KR/tf=S1/date=<D>/bucket=<NN>`, the bucket rule of the
//! bars — an instrument's book, VI state and bars sit in same-named partitions
//! of three datasets. A generation is a snapshot ([`ViWriter`] holds the
//! session's rows and rewrites them all), so a restart continues the day.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason};
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::vi_state_schema_v2;
pub use stock_lake::schema::{VI_STATE_DATASET, VI_STATE_V1, VI_STATE_V2};
use tokio::sync::{mpsc, watch};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::hot_demand::PRIORITY_SCENARIO_READY;
use crate::quotes::quotes_partition;
use crate::tape::{QuoteApi, TAPE_SOURCE_ID, TapeEvent, regular_hours};

/// Domestic current price — the answer that carries the VI codes.
pub const KR_PRICE_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-price";
/// Its TR (`stockbot/shared/kis/config.py` `tr_ids.price`).
pub const KR_PRICE_TR: &str = "FHKST01010100";
/// Commit key: one row per instrument per answer, `+1` per appended correction.
pub const VI_COMMIT_KEY: [&str; 3] = ["instrument_id", "ts_ns", "revision"];
/// `source_id` of every row: the collector's REST client.
pub const VI_SOURCE_ID: &str = TAPE_SOURCE_ID;

const SECOND_NS: i64 = 1_000_000_000;

/// The base interval between two sweeps. `[U]` prior: a VI single-price call
/// lasts minutes and the hold after it 60 s (`STRATEGY.md` §5-1 X-3), so a
/// 10 s poll sees each within a sixth of the hold.
pub const VI_POLL_PERIOD: Duration = Duration::from_secs(10);

/// The VI poll's average share of the shared pacer, calls per second: half of
/// the deployment's 8/s, the other half the tape's (module doc, "budget").
pub const VI_CALLS_PER_SEC: u32 = 4;

/// The calls one sweep may ask: [`VI_CALLS_PER_SEC`] over one [`VI_POLL_PERIOD`].
pub const VI_SWEEP_CALLS: usize = 40;

/// Of [`VI_SWEEP_CALLS`], the calls a sweep gives the targets past the head,
/// least recently polled first (module doc). `[U]`: a fifth — a tail of 80 is
/// refreshed every 100 s.
pub const VI_TAIL_PER_SWEEP: usize = 8;

/// How long from its start a sweep keeps asking past its protected names (module
/// doc, "Protected names first"): half of [`VI_MAX_AGE_NS`], so the next sweep — and
/// the protected names again — comes inside the reader's age cap with the protected
/// names' own asking to spare. A sweep answered at its share (40 calls at 4 a second)
/// ends inside it. `[U]`: 15 s also leaves a sweep answered at about 2.7 a second
/// its whole tail.
pub const VI_SWEEP_BUDGET: Duration = Duration::from_secs(15);

/// The oldest row the reader takes as the instrument's state, in ns: three
/// base periods. `[U]` prior — two sweeps may be lost or delayed by the
/// shared pacer before the state is called unknown; beyond it, 40 targets
/// fit up to 120 targets' stretched period ([`vi_period`]) and no more.
pub const VI_MAX_AGE_NS: i64 = 30 * SECOND_NS;

/// What one answer says of the instrument's VI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ViObserved {
    /// A VI single-price call is in force: a counted code is not `N`.
    Active,
    /// No VI in force: every counted code is `N`.
    Clear,
    /// The answer carries neither code: nothing is known from it.
    Unreadable,
}

impl ViObserved {
    /// The stored spelling.
    pub const fn code(self) -> &'static str {
        match self {
            ViObserved::Active => "ACTIVE",
            ViObserved::Clear => "CLEAR",
            ViObserved::Unreadable => "UNREADABLE",
        }
    }

    /// Parses [`ViObserved::code`].
    ///
    /// # Errors
    ///
    /// [`StreamError::ViRow`] for another spelling.
    pub fn from_code(code: &str) -> Result<ViObserved, StreamError> {
        match code {
            "ACTIVE" => Ok(ViObserved::Active),
            "CLEAR" => Ok(ViObserved::Clear),
            "UNREADABLE" => Ok(ViObserved::Unreadable),
            other => Err(StreamError::ViRow {
                reason: format!("{other:?} is not a VI state"),
            }),
        }
    }
}

/// When an answer was received, relative to the KRX regular session (module
/// doc, "What a row says"): it decides which VI codes count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ViSessionPhase {
    /// Inside the session's `[regular_open, session_complete)`
    /// ([`regular_hours`]): only `vi_cls_code` counts.
    Regular,
    /// Outside it (or not a trading day): both codes count.
    OutsideRegular,
}

impl ViSessionPhase {
    /// The stored spelling.
    pub const fn code(self) -> &'static str {
        match self {
            ViSessionPhase::Regular => "REGULAR",
            ViSessionPhase::OutsideRegular => "OUTSIDE_REGULAR",
        }
    }

    /// Parses [`ViSessionPhase::code`].
    ///
    /// # Errors
    ///
    /// [`StreamError::ViRow`] for another spelling.
    pub fn from_code(code: &str) -> Result<ViSessionPhase, StreamError> {
        match code {
            "REGULAR" => Ok(ViSessionPhase::Regular),
            "OUTSIDE_REGULAR" => Ok(ViSessionPhase::OutsideRegular),
            other => Err(StreamError::ViRow {
                reason: format!("{other:?} is not a VI session phase"),
            }),
        }
    }
}

/// The phase of `at_ns` in `session`: [`ViSessionPhase::Regular`] inside its
/// [`regular_hours`] on a trading day, else [`ViSessionPhase::OutsideRegular`].
pub fn vi_session_phase(session: &SessionSpec, at_ns: i64) -> ViSessionPhase {
    let (open_ns, close_ns) = regular_hours(session);
    if session.is_trading_day() && (open_ns..close_ns).contains(&at_ns) {
        ViSessionPhase::Regular
    } else {
        ViSessionPhase::OutsideRegular
    }
}

/// The phase of `at_ns` on the KR standard session of its Seoul date — for a
/// caller that holds no [`SessionSpec`] ([`parse_kr_vi`]). A dated special
/// session (a late open) is the poll's to state: [`ViPoll`] uses its own.
///
/// # Errors
///
/// A date [`SessionSpec::resolve`] refuses.
pub fn kr_standard_phase(at_ns: i64) -> Result<ViSessionPhase, StreamError> {
    let date = local_datetime(at_ns, market_tz(MarketId::Kr))
        .date_naive()
        .to_string();
    let session = SessionSpec::resolve(MarketId::Kr, &date, true, false)?;
    Ok(vi_session_phase(&session, at_ns))
}

/// The VI rule (module doc, "What a row says") over the two codes as the
/// answer gave them, at an answer received in `phase`: the regular session
/// counts `vi_cls_code` only, outside it both codes count (the legacy
/// `_vi_active`).
pub fn vi_state_of(
    vi_cls_code: Option<&str>,
    ovtm_vi_cls_code: Option<&str>,
    phase: ViSessionPhase,
) -> ViObserved {
    let overtime = match phase {
        ViSessionPhase::Regular => None,
        ViSessionPhase::OutsideRegular => ovtm_vi_cls_code,
    };
    let present: Vec<&str> = [vi_cls_code, overtime]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .collect();
    if present.is_empty() {
        ViObserved::Unreadable
    } else if present.iter().any(|code| !code.eq_ignore_ascii_case("N")) {
        ViObserved::Active
    } else {
        ViObserved::Clear
    }
}

/// One committed VI row, in the exact column order of `vi_state.v2`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViRow {
    /// The KRX short code.
    pub instrument_id: String,
    /// Market code (`KR`).
    pub market: String,
    /// The answer's receipt: the instant the state was known.
    pub ts_ns: i64,
    /// Where `ts_ns` falls in the KRX day: which codes `state` counts.
    pub session_phase: ViSessionPhase,
    /// `output.vi_cls_code`, trimmed; `None` when absent or blank.
    pub vi_cls_code: Option<String>,
    /// `output.ovtm_vi_cls_code`, trimmed; `None` when absent or blank. Kept
    /// in every phase, counted only outside the regular session.
    pub ovtm_vi_cls_code: Option<String>,
    /// `output.stck_prpr` (the price the answer stated), verbatim but
    /// trimmed; `None` when absent, blank or not a string. Read by nothing
    /// here — kept so a VI's direction can be read from the rows later.
    pub stck_prpr: Option<String>,
    /// `output.stck_sdpr` (the day's 기준가), verbatim but trimmed; `None`
    /// when absent, blank, not a string, or a `vi_state.v1` row
    /// (D-5-BAND-VI: the broker's own daily limits, evidence only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stck_sdpr: Option<String>,
    /// `output.stck_mxpr` (the day's 상한가), as `stck_sdpr`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stck_mxpr: Option<String>,
    /// `output.stck_llam` (the day's 하한가), as `stck_sdpr`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stck_llam: Option<String>,
    /// What the codes say in `session_phase` ([`vi_state_of`]).
    pub state: ViObserved,
    /// When the state became knowable: the receipt.
    pub pit_available_at_ns: i64,
    /// When this process received the answer.
    pub ingested_at_ns: i64,
    /// Always [`VI_SOURCE_ID`] here.
    pub source_id: String,
    /// `0` on first commit, `+1` per correction appended over a published row.
    pub revision: u32,
}

impl ViRow {
    /// The commit key: `(instrument_id, ts_ns, revision)`.
    pub fn key(&self) -> (String, i64, u32) {
        (self.instrument_id.clone(), self.ts_ns, self.revision)
    }

    /// The `vi_state.v2` row contract: a named KR instrument and source; the
    /// PIT order `ts <= available <= ingested`; each code absent or a
    /// non-blank trimmed string; and the state the codes say.
    ///
    /// # Errors
    ///
    /// [`StreamError::ViRow`] naming the broken rule.
    pub fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: String| -> Result<(), StreamError> {
            Err(StreamError::ViRow {
                reason: format!(
                    "{} at {} revision {}: {reason}",
                    self.instrument_id, self.ts_ns, self.revision
                ),
            })
        };
        if self.instrument_id.trim().is_empty() || self.source_id.trim().is_empty() {
            return refuse("instrument and source must be named".to_string());
        }
        if MarketId::from_code(&self.market).ok() != Some(MarketId::Kr) {
            return refuse(format!(
                "{:?}: VI is a KRX state, the market is KR",
                self.market
            ));
        }
        if self.ts_ns > self.pit_available_at_ns || self.pit_available_at_ns > self.ingested_at_ns {
            return refuse(format!(
                "clocks {} / {} / {} break ts <= available <= ingested",
                self.ts_ns, self.pit_available_at_ns, self.ingested_at_ns
            ));
        }
        for code in [
            &self.vi_cls_code,
            &self.ovtm_vi_cls_code,
            &self.stck_prpr,
            &self.stck_sdpr,
            &self.stck_mxpr,
            &self.stck_llam,
        ]
        .into_iter()
        .flatten()
        {
            if code.trim() != code || code.is_empty() {
                return refuse(format!("field {code:?} is not trimmed and non-blank"));
            }
        }
        let said = vi_state_of(
            self.vi_cls_code.as_deref(),
            self.ovtm_vi_cls_code.as_deref(),
            self.session_phase,
        );
        if said != self.state {
            return refuse(format!(
                "the codes say {} in the {} phase and the row says {}",
                said.code(),
                self.session_phase.code(),
                self.state.code()
            ));
        }
        Ok(())
    }

    /// Whether two rows state the same answer: everything but the delivery
    /// clocks (a restart re-committing a held row is not a contradiction).
    /// Destructured so that a column added later fails to compile here.
    pub fn same_observation(&self, other: &ViRow) -> bool {
        let Self {
            instrument_id,
            market,
            ts_ns,
            session_phase,
            vi_cls_code,
            ovtm_vi_cls_code,
            stck_prpr,
            stck_sdpr,
            stck_mxpr,
            stck_llam,
            state,
            pit_available_at_ns: _,
            ingested_at_ns: _,
            source_id,
            revision,
        } = self;
        instrument_id == &other.instrument_id
            && market == &other.market
            && ts_ns == &other.ts_ns
            && session_phase == &other.session_phase
            && vi_cls_code == &other.vi_cls_code
            && ovtm_vi_cls_code == &other.ovtm_vi_cls_code
            && stck_prpr == &other.stck_prpr
            && stck_sdpr == &other.stck_sdpr
            && stck_mxpr == &other.stck_mxpr
            && stck_llam == &other.stck_llam
            && state == &other.state
            && source_id == &other.source_id
            && revision == &other.revision
    }
}

fn code_of(output: Option<&Value>, key: &str) -> Option<String> {
    match output?.get(key)? {
        Value::String(text) => {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        }
        _ => None,
    }
}

/// The VI row of one `FHKST01010100` answer of `instrument`, received at
/// `received_ns` on the KR standard session of that date
/// ([`kr_standard_phase`]); [`parse_kr_vi_in`] with the phase.
///
/// # Errors
///
/// As [`parse_kr_vi_in`], and a date the session cannot resolve.
pub fn parse_kr_vi(body: &Value, instrument: &str, received_ns: i64) -> Result<ViRow, StreamError> {
    parse_kr_vi_in(
        body,
        instrument,
        received_ns,
        kr_standard_phase(received_ns)?,
    )
}

/// The VI row of one `FHKST01010100` answer of `instrument`, received at
/// `received_ns` in `phase` (module doc, "What a row says"). An answer
/// without `output` or without a counted code is an
/// [`ViObserved::Unreadable`] row — written, so the reader sees the
/// instrument answered and said nothing.
///
/// # Errors
///
/// [`StreamError::ViRow`] for a row that breaks the row contract.
pub fn parse_kr_vi_in(
    body: &Value,
    instrument: &str,
    received_ns: i64,
    phase: ViSessionPhase,
) -> Result<ViRow, StreamError> {
    let output = body.get("output").filter(|output| output.is_object());
    let vi_cls_code = code_of(output, "vi_cls_code");
    let ovtm_vi_cls_code = code_of(output, "ovtm_vi_cls_code");
    let row = ViRow {
        instrument_id: instrument.to_string(),
        market: MarketId::Kr.code().to_string(),
        ts_ns: received_ns,
        session_phase: phase,
        state: vi_state_of(vi_cls_code.as_deref(), ovtm_vi_cls_code.as_deref(), phase),
        vi_cls_code,
        ovtm_vi_cls_code,
        stck_prpr: code_of(output, "stck_prpr"),
        stck_sdpr: code_of(output, "stck_sdpr"),
        stck_mxpr: code_of(output, "stck_mxpr"),
        stck_llam: code_of(output, "stck_llam"),
        pit_available_at_ns: received_ns,
        ingested_at_ns: received_ns,
        source_id: VI_SOURCE_ID.to_string(),
        revision: 0,
    };
    row.check()?;
    Ok(row)
}

/// The partition of `instrument_id`'s VI rows on `market` for `date_iso`,
/// below the `vi_state` dataset: the quotes' segments (module doc, "Layout").
///
/// # Errors
///
/// As [`quotes_partition`].
pub fn vi_partition(
    market: MarketId,
    date_iso: &str,
    instrument_id: &str,
    buckets: u16,
) -> Result<String, StreamError> {
    quotes_partition(market, date_iso, instrument_id, buckets)
}

/// The VI poll's targets ([`vi_targets`]): the instruments in the allocator's
/// order, each once, the protected ones in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViTargets {
    /// Every target, in the allocator's order, each once.
    pub instruments: Vec<String>,
    /// How many of [`ViTargets::instruments`], from the front, hold a lot
    /// (`OPEN_POSITION`): asked first in every sweep, whatever its budget (module doc,
    /// "Protected names first"). The working orders (`PENDING_ORDER`) come right after
    /// them and are asked first inside the budget.
    pub protected: usize,
}

impl ViTargets {
    /// `instruments` in their order, none of them protected.
    pub fn unprotected(instruments: Vec<String>) -> ViTargets {
        ViTargets {
            instruments,
            protected: 0,
        }
    }

    /// How many targets.
    pub fn len(&self) -> usize {
        self.instruments.len()
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.instruments.is_empty()
    }
}

/// The instruments to poll (module doc, "Which instruments"), in the
/// allocator's order, each once — the lots and working orders, the protected
/// names, in front. `desk` indexes the desk's claims in `demands`; `market` is
/// the session's — only KR has a VI.
pub fn vi_targets(market: MarketId, demands: &[Demand], desk: &[usize]) -> ViTargets {
    if market != MarketId::Kr {
        return ViTargets::default();
    }
    let mut order: Vec<(u8, u64, i64, &str, bool)> = demands
        .iter()
        .enumerate()
        .filter(|(index, _)| !desk.contains(index))
        .map(|(_, demand)| demand)
        .filter(|demand| match demand.reason {
            DemandReason::OpenPosition | DemandReason::PendingOrder => true,
            // `HotDemandEntry::urgency`: the readiness tier is the top byte
            // (`hot_demand::urgency_tier`; the `>> 32` read here since
            // 2026-10-12 decision c moved it found no ready candidate).
            DemandReason::EntryNearCandidate => {
                crate::hot_demand::urgency_tier(demand.urgency) == Some(PRIORITY_SCENARIO_READY)
            }
            DemandReason::OnDemandUi | DemandReason::SetupWatch => false,
        })
        .map(|demand| {
            (
                demand.reason.rank(),
                demand.urgency,
                demand.requested_at_ns,
                demand.instrument_id.as_str(),
                // Only a lot is asked whatever the budget (safety audit 11-03: the 08:45 KR
                // batch rests many entry limits as `PENDING_ORDER`, which would lengthen the
                // unbudgeted part past the reader's age cap); a working order ranks next and is
                // asked first inside the budget.
                demand.reason == DemandReason::OpenPosition,
            )
        })
        .collect();
    order.sort_unstable();
    let mut seen = BTreeSet::new();
    let mut protected = 0;
    // The rank leads the sort and `OPEN_POSITION` ranks first, so an instrument's first claim is
    // its most protective one and the lots are a prefix (`PENDING_ORDER`, rank 2, right after).
    let instruments = order
        .into_iter()
        .filter(|(_, _, _, ticker, _)| seen.insert(*ticker))
        .map(|(_, _, _, ticker, protective)| {
            protected += usize::from(protective);
            ticker.to_string()
        })
        .collect();
    ViTargets {
        instruments,
        protected,
    }
}

/// The interval between two sweep starts over `targets` instruments (module
/// doc, "budget"): [`VI_POLL_PERIOD`], or `ceil(targets / VI_CALLS_PER_SEC)`
/// seconds when that is longer.
pub fn vi_period(targets: usize) -> Duration {
    let rate = u64::from(VI_CALLS_PER_SEC.max(1));
    let polled = u64::try_from(targets.min(VI_SWEEP_CALLS)).unwrap_or(u64::MAX);
    VI_POLL_PERIOD.max(Duration::from_secs(polled.div_ceil(rate)))
}

/// What one sweep may ask ([`vi_sweep_targets`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViSweepPlan {
    /// The instruments, in the order the sweep asks them: its protected names, the
    /// rest of its head, then its share of the tail.
    pub chosen: Vec<String>,
    /// Of [`ViSweepPlan::chosen`], the protected names in front — asked whatever the
    /// sweep's budget ([`VI_SWEEP_BUDGET`]).
    pub protected: usize,
    /// Of [`ViSweepPlan::chosen`], the head, the protected names included — asked in
    /// the shared client's priority turns and handed over once answered.
    pub head: usize,
    /// The targets past the head, of which [`ViSweepPlan::chosen`] holds
    /// `chosen.len() − head`.
    pub tail: usize,
}

/// The targets one sweep may ask (module doc), at most [`VI_SWEEP_CALLS`]: the
/// protected names first ([`ViTargets::protected`]); then the rest of the head —
/// every target up to [`VI_SWEEP_CALLS`] targets, else up to the first
/// [`VI_SWEEP_CALLS`] − [`VI_TAIL_PER_SWEEP`] (or past them, when the protected
/// names are more); then of the tail as many as the calls leave —
/// [`VI_TAIL_PER_SWEEP`] while the protected names fit the head. Each of the three
/// parts is asked least recently polled first (`polled_at`; never polled first, ties
/// in the allocator's order): the allocator's order while every sweep reaches every
/// name it chose, the names a budget-cut sweep left first once one did.
pub fn vi_sweep_targets(targets: &ViTargets, polled_at: &BTreeMap<String, i64>) -> ViSweepPlan {
    let all = targets.instruments.as_slice();
    let protected_end = targets.protected.min(all.len());
    let head_end = if all.len() <= VI_SWEEP_CALLS {
        all.len()
    } else {
        (VI_SWEEP_CALLS - VI_TAIL_PER_SWEEP).max(protected_end.min(VI_SWEEP_CALLS))
    };
    let protected = least_recent(&all[..protected_end], VI_SWEEP_CALLS, polled_at);
    let rest = least_recent(
        &all[protected_end.min(head_end)..head_end],
        VI_SWEEP_CALLS,
        polled_at,
    );
    let head = protected.len() + rest.len();
    let tail_from = head_end.max(protected_end);
    let tail = least_recent(
        &all[tail_from..],
        VI_SWEEP_CALLS.saturating_sub(head),
        polled_at,
    );
    ViSweepPlan {
        protected: protected.len(),
        head,
        tail: all.len() - tail_from,
        chosen: protected
            .into_iter()
            .chain(rest)
            .chain(tail)
            .cloned()
            .collect(),
    }
}

/// Up to `take` of `targets`, least recently polled first (never polled first, ties
/// in their order).
fn least_recent<'a>(
    targets: &'a [String],
    take: usize,
    polled_at: &BTreeMap<String, i64>,
) -> Vec<&'a String> {
    let mut order: Vec<(Option<i64>, usize, &String)> = targets
        .iter()
        .enumerate()
        .map(|(index, instrument)| (polled_at.get(instrument).copied(), index, instrument))
        .collect();
    order.sort_by_key(|(polled, index, _)| (*polled, *index));
    order
        .into_iter()
        .take(take)
        .map(|(_, _, instrument)| instrument)
        .collect()
}

// ── commit units, batches and the writer ─────────────────────────────────────

/// One partition's worth of rows, ready for [`ViWriter::commit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViCommitUnit {
    /// Partition relative to the dataset ([`vi_partition`]).
    pub partition: String,
    /// New rows, sorted by `(instrument_id, ts_ns, revision)`.
    pub rows: Vec<ViRow>,
    /// Upstream provenance: the TR, the session date and the id spelling.
    pub source_revisions: Vec<String>,
}

/// Groups rows into one unit per partition of `session`, each sorted by the
/// commit key.
///
/// # Errors
///
/// A row that cannot be placed in a partition.
pub fn vi_commit_units(
    rows: Vec<ViRow>,
    session: &SessionSpec,
    buckets: u16,
) -> Result<Vec<ViCommitUnit>, StreamError> {
    let date = session.date_iso();
    let mut groups: BTreeMap<String, Vec<ViRow>> = BTreeMap::new();
    for row in rows {
        let partition = vi_partition(session.market(), date, &row.instrument_id, buckets)?;
        groups.entry(partition).or_default().push(row);
    }
    let mut source_revisions = vec![
        format!("{VI_SOURCE_ID}:{KR_PRICE_TR}:{date}"),
        stock_symbol::id_scheme_marker(stock_feed::IdScheme::Raw.code()),
    ];
    source_revisions.sort();
    Ok(groups
        .into_iter()
        .map(|(partition, mut rows)| {
            rows.sort_by_key(ViRow::key);
            ViCommitUnit {
                partition,
                rows,
                source_revisions: source_revisions.clone(),
            }
        })
        .collect())
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a ViRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut instrument = Vec::with_capacity(count);
    let mut market = Vec::with_capacity(count);
    let mut ts = Vec::with_capacity(count);
    let mut phase = Vec::with_capacity(count);
    let mut vi = Vec::with_capacity(count);
    let mut ovtm = Vec::with_capacity(count);
    let mut price = Vec::with_capacity(count);
    let mut reference = Vec::with_capacity(count);
    let mut upper = Vec::with_capacity(count);
    let mut lower = Vec::with_capacity(count);
    let mut state = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        instrument.push(row.instrument_id.clone());
        market.push(row.market.clone());
        ts.push(row.ts_ns);
        phase.push(row.session_phase.code());
        vi.push(row.vi_cls_code.clone());
        ovtm.push(row.ovtm_vi_cls_code.clone());
        price.push(row.stck_prpr.clone());
        reference.push(row.stck_sdpr.clone());
        upper.push(row.stck_mxpr.clone());
        lower.push(row.stck_llam.clone());
        state.push(row.state.code());
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source.push(row.source_id.clone());
        revision.push(row.revision);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(instrument)),
        Arc::new(StringArray::from(market)),
        Arc::new(Int64Array::from(ts)),
        Arc::new(StringArray::from(phase)),
        Arc::new(StringArray::from(vi)),
        Arc::new(StringArray::from(ovtm)),
        Arc::new(StringArray::from(price)),
        Arc::new(StringArray::from(state)),
        Arc::new(Int64Array::from(available)),
        Arc::new(Int64Array::from(ingested)),
        Arc::new(StringArray::from(source)),
        Arc::new(UInt32Array::from(revision)),
        Arc::new(StringArray::from(reference)),
        Arc::new(StringArray::from(upper)),
        Arc::new(StringArray::from(lower)),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(vi_state_schema_v2()),
        columns,
    )?)
}

fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<ViRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
        kind: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::ViRow {
                reason: format!("committed batch has no {kind} column {name:?}"),
            })
    }
    let text = |array: &StringArray, index: usize| {
        (!array.is_null(index)).then(|| array.value(index).to_string())
    };
    let instrument = column::<StringArray>(batch, "instrument_id", "Utf8")?;
    let market = column::<StringArray>(batch, "market", "Utf8")?;
    let ts = column::<Int64Array>(batch, "ts_ns", "Int64")?;
    let phase = column::<StringArray>(batch, "session_phase", "Utf8")?;
    let vi = column::<StringArray>(batch, "vi_cls_code", "Utf8")?;
    let ovtm = column::<StringArray>(batch, "ovtm_vi_cls_code", "Utf8")?;
    let price = column::<StringArray>(batch, "stck_prpr", "Utf8")?;
    let state = column::<StringArray>(batch, "state", "Utf8")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns", "Int64")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns", "Int64")?;
    let source = column::<StringArray>(batch, "source_id", "Utf8")?;
    let revision = column::<UInt32Array>(batch, "revision", "UInt32")?;
    // `vi_state.v2`'s three limit columns; a `v1` batch has none (`None`).
    fn optional<'a>(
        batch: &'a RecordBatch,
        name: &str,
    ) -> Result<Option<&'a StringArray>, StreamError> {
        batch
            .column_by_name(name)
            .map(|_| column::<StringArray>(batch, name, "Utf8"))
            .transpose()
    }
    let (reference, upper, lower) = (
        optional(batch, "stck_sdpr")?,
        optional(batch, "stck_mxpr")?,
        optional(batch, "stck_llam")?,
    );
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let row = ViRow {
            instrument_id: instrument.value(index).to_string(),
            market: market.value(index).to_string(),
            ts_ns: ts.value(index),
            session_phase: ViSessionPhase::from_code(phase.value(index))?,
            vi_cls_code: text(vi, index),
            ovtm_vi_cls_code: text(ovtm, index),
            stck_prpr: text(price, index),
            stck_sdpr: reference.and_then(|array| text(array, index)),
            stck_mxpr: upper.and_then(|array| text(array, index)),
            stck_llam: lower.and_then(|array| text(array, index)),
            state: ViObserved::from_code(state.value(index))?,
            pit_available_at_ns: available.value(index),
            ingested_at_ns: ingested.value(index),
            source_id: source.value(index).to_string(),
            revision: revision.value(index),
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// One committed generation of a `vi_state` partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedVi {
    /// Generation that was read.
    pub generation: u64,
    /// Instant the generation manifest was committed.
    pub committed_at_ns: i64,
    /// Upstream provenance recorded in the manifest.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified, in manifest order.
    pub rows: Vec<ViRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of a `vi_state` partition. `Ok(None)` =
/// nothing committed there (no `CURRENT`). A `vi_state.v1` generation reads
/// with no daily limits; any other schema is refused, and every row is
/// checked against the row contract.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract.
pub fn read_committed_vi(root: &Path, partition: &str) -> Result<Option<CommittedVi>, StreamError> {
    let partition_dir = layout::partition_dir(root, VI_STATE_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, VI_STATE_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(root, VI_STATE_DATASET, partition, outcome.generation)?;
    if ![VI_STATE_V1, VI_STATE_V2].contains(&manifest.schema_version()) {
        return Err(StreamError::ViRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads {VI_STATE_V1} \
                 and {VI_STATE_V2}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedVi {
        generation: outcome.generation,
        committed_at_ns: manifest.committed_at_ns(),
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

#[derive(Debug, Default)]
struct ViPartition {
    generation: u64,
    rows: BTreeMap<(String, i64, u32), ViRow>,
    source_revisions: BTreeSet<String>,
}

/// Commits [`ViCommitUnit`]s, holding each partition's whole day (the
/// `LakeWriter` rules: a generation is a snapshot, seeded from the committed
/// one on first touch; a published revision is never overwritten — the same
/// row again is a no-op, a different one under its key is appended as the
/// next revision). Synchronous `std::fs`: the caller keeps it off the
/// reactor thread.
#[derive(Debug)]
pub struct ViWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, ViPartition>,
    promotions: u64,
}

impl ViWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> ViWriter {
        ViWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            partitions: BTreeMap::new(),
            promotions: 0,
        }
    }

    /// Rows appended as a new revision instead of overwriting a published one.
    pub const fn promotions(&self) -> u64 {
        self.promotions
    }

    /// Merges a unit into its partition and commits the whole partition.
    ///
    /// # Errors
    ///
    /// A row that breaks the contract, a partially readable committed
    /// generation, a lake failure.
    pub fn commit(&mut self, unit: &ViCommitUnit) -> Result<GenerationManifest, StreamError> {
        self.load(&unit.partition)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::ViRow {
                reason: format!("partition {} vanished after load", unit.partition),
            });
        };
        for row in &unit.rows {
            row.check()?;
            match state.rows.get(&row.key()) {
                None => {
                    state.rows.insert(row.key(), row.clone());
                }
                Some(existing) if existing.same_observation(row) => {}
                Some(_) => {
                    let next = state
                        .rows
                        .range(
                            (row.instrument_id.clone(), row.ts_ns, 0)
                                ..=(row.instrument_id.clone(), row.ts_ns, u32::MAX),
                        )
                        .map(|((_, _, revision), _)| *revision)
                        .next_back()
                        .map_or(row.revision, |top| top.saturating_add(1));
                    let promoted = ViRow {
                        revision: next,
                        ..row.clone()
                    };
                    self.promotions = self.promotions.saturating_add(1);
                    state.rows.insert(promoted.key(), promoted);
                }
            }
        }
        for revision in &unit.source_revisions {
            state.source_revisions.insert(revision.clone());
        }
        let batches = [rows_to_batch(state.rows.values())?];
        let revisions: Vec<String> = state.source_revisions.iter().cloned().collect();
        let manifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: VI_STATE_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: VI_STATE_V2,
            key_columns: &VI_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        Ok(manifest)
    }

    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = ViPartition::default();
        if let Some(committed) = read_committed_vi(&self.root, partition)? {
            if !committed.quarantined.is_empty() {
                return Err(StreamError::ViRow {
                    reason: format!(
                        "partition {partition} generation {} has {} unreadable file(s); recover \
                         it before polling into it",
                        committed.generation,
                        committed.quarantined.len()
                    ),
                });
            }
            state.generation = committed.generation;
            state
                .source_revisions
                .extend(committed.source_revisions.iter().cloned());
            for row in committed.rows {
                state.rows.insert(row.key(), row);
            }
        }
        self.partitions.insert(partition.to_string(), state);
        Ok(())
    }
}

// ── the poll ─────────────────────────────────────────────────────────────────

/// The VI poll's health, as the collector publishes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ViView {
    /// Instruments the last sweep was asked for.
    pub targets: usize,
    /// Of them, the protected names every sweep asks first (module doc,
    /// "Protected names first").
    pub protected: usize,
    /// Of them, the head every sweep chooses, the protected names included
    /// (module doc).
    pub head: usize,
    /// The tail past the head (module doc).
    pub tail: usize,
    /// Calls the last sweep asked.
    pub polled: usize,
    /// Names the last sweep chose and did not ask: it was past
    /// [`VI_SWEEP_BUDGET`] first. They go first next time.
    pub unasked: usize,
    /// The interval between sweep starts for that many, ms ([`vi_period`]).
    pub period_ms: u64,
    /// Sweeps run.
    pub sweeps: u64,
    /// Calls answered, this session.
    pub polls: u64,
    /// Calls that failed (no row written), this session.
    pub failed: u64,
    /// Answers without either code, this session.
    pub unreadable: u64,
    /// Instruments whose last answer said a VI is in force.
    pub active: usize,
    /// Duration of the last sweep, ms.
    pub last_sweep_ms: u64,
    /// Of it, the head's: from the sweep's start to the head's last answer,
    /// when its rows are handed over (module doc, "Hand-over"), ms.
    pub head_ms: u64,
    /// Mean time from asking to the answer or the failure, over this session's
    /// calls, ms: the wait for the shared client's turn, its pacer and the
    /// round trip.
    pub ask_ms_avg: u64,
    /// Mean round trip of the shared client's calls — every caller's, retries
    /// included ([`crate::rest::RestStats`]), ms. Against `ask_ms_avg`: how much
    /// of an answer's time was the wait for a turn.
    pub rest_latency_ms_avg: u64,
    /// Rate refusals (`EGW00201`) the shared client received; each halves its
    /// pace for [`crate::rest::RATE_PENALTY`].
    pub rest_rate_limited: u64,
    /// Up to five instruments whose last call failed, with the error.
    pub errors: Vec<String>,
}

/// A sweep under way: what it chose and how far it has asked.
#[derive(Debug)]
struct Sweep {
    started: i64,
    targets: Vec<String>,
    plan: ViSweepPlan,
    /// Of `plan.chosen`, the next to ask.
    next: usize,
    /// Whether its head has been asked ([`ViPoll::sweep_head`]).
    head_asked: bool,
}

/// One market session's VI poll (module doc).
#[derive(Debug)]
pub struct ViPoll {
    session: SessionSpec,
    buckets: u16,
    view: ViView,
    /// Per instrument, the last answer's state or the last call's error.
    last: BTreeMap<String, Result<ViObserved, String>>,
    /// Per instrument, when the sweep that last asked it started (the order of
    /// each part of a sweep, [`vi_sweep_targets`]).
    polled_at: BTreeMap<String, i64>,
    /// Rows answered and not yet handed over (module doc, "Hand-over").
    held: Vec<ViRow>,
    /// The sweep begun and not yet finished.
    pending: Option<Sweep>,
    /// This session's calls and their summed time from asking, ms
    /// (`ViView::ask_ms_avg`).
    asks: u64,
    ask_ms_total: u64,
}

impl ViPoll {
    /// A poll of `session` writing into `buckets` bucket partitions.
    pub fn new(session: SessionSpec, buckets: u16) -> ViPoll {
        ViPoll {
            session,
            buckets,
            view: ViView::default(),
            last: BTreeMap::new(),
            polled_at: BTreeMap::new(),
            held: Vec::new(),
            pending: None,
            asks: 0,
            ask_ms_total: 0,
        }
    }

    /// The session.
    pub const fn session(&self) -> &SessionSpec {
        &self.session
    }

    /// Health so far.
    pub fn view(&self) -> &ViView {
        &self.view
    }

    /// One whole sweep: [`ViPoll::sweep_head`], [`ViPoll::sweep_tail`], and
    /// every row held after it ([`ViPoll::take_held`]) — the head's, the
    /// tail's, and a tail an earlier split sweep left held.
    ///
    /// # Errors
    ///
    /// A clock that cannot be read or a row that cannot be placed.
    pub async fn sweep<A: QuoteApi>(
        &mut self,
        api: &mut A,
        targets: &ViTargets,
    ) -> Result<Vec<ViCommitUnit>, StreamError> {
        self.ask_head(api, targets).await?;
        self.sweep_tail(api).await?;
        self.take_held()
    }

    /// A sweep's start (module doc, "Protected names first"): the targets
    /// [`vi_sweep_targets`] chooses are fixed and the protected names asked,
    /// each once in order in the shared client's priority turns
    /// ([`QuoteApi::get_priority`]), whatever the budget. When there were any,
    /// every row held is returned for the hand-over — theirs and the previous
    /// sweep's tail; else nothing, and those rows wait for the head's. A failed
    /// call is the instrument's — counted, no row — and the sweep goes on.
    ///
    /// # Errors
    ///
    /// A clock that cannot be read or a row that cannot be placed.
    pub async fn sweep_protected<A: QuoteApi>(
        &mut self,
        api: &mut A,
        targets: &ViTargets,
    ) -> Result<Vec<ViCommitUnit>, StreamError> {
        self.begin(api, targets)?;
        let protected = self
            .pending
            .as_ref()
            .map_or(0, |sweep| sweep.plan.protected);
        self.ask(api, protected).await?;
        if protected == 0 {
            return Ok(Vec::new());
        }
        self.take_held()
    }

    /// A sweep's head (module doc, "Hand-over"): the head of the sweep
    /// [`ViPoll::sweep_protected`] began, or of one begun here (its protected
    /// names asked first), asked in order in the shared client's priority turns
    /// — past the protected names only while the sweep is inside
    /// [`VI_SWEEP_BUDGET`] — and every row held is returned for the hand-over:
    /// the head's and whatever earlier steps left held. A failed call is the
    /// instrument's — counted, no row — and the sweep goes on.
    ///
    /// # Errors
    ///
    /// A clock that cannot be read or a row that cannot be placed.
    pub async fn sweep_head<A: QuoteApi>(
        &mut self,
        api: &mut A,
        targets: &ViTargets,
    ) -> Result<Vec<ViCommitUnit>, StreamError> {
        self.ask_head(api, targets).await?;
        self.take_held()
    }

    /// The tail of the sweep [`ViPoll::sweep_head`] began, asked in normal
    /// turns while the sweep is inside [`VI_SWEEP_BUDGET`]; its rows are held
    /// for the next hand-over. Ends the sweep's health. Nothing when no sweep
    /// is begun.
    ///
    /// # Errors
    ///
    /// A clock that cannot be read or a row that cannot be placed.
    pub async fn sweep_tail<A: QuoteApi>(&mut self, api: &mut A) -> Result<(), StreamError> {
        let Some(chosen) = self.pending.as_ref().map(|sweep| sweep.plan.chosen.len()) else {
            return Ok(());
        };
        self.ask(api, chosen).await?;
        let ended = api.now_ns()?;
        if let Some(sweep) = self.pending.take() {
            self.finish(&sweep, ended, api.stats());
        }
        Ok(())
    }

    /// Every row held, grouped for the commit — the flush at the window's end
    /// or a stop (module doc, "Hand-over").
    ///
    /// # Errors
    ///
    /// A row that cannot be placed.
    pub fn take_held(&mut self) -> Result<Vec<ViCommitUnit>, StreamError> {
        let rows = std::mem::take(&mut self.held);
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        vi_commit_units(rows, &self.session, self.buckets)
    }

    /// Begins a sweep over `targets`, its choice fixed now.
    fn begin<A: QuoteApi>(&mut self, api: &A, targets: &ViTargets) -> Result<(), StreamError> {
        self.pending = Some(Sweep {
            started: api.now_ns()?,
            targets: targets.instruments.clone(),
            plan: vi_sweep_targets(targets, &self.polled_at),
            next: 0,
            head_asked: false,
        });
        Ok(())
    }

    /// Asks the head of the sweep [`ViPoll::sweep_protected`] began, or of one
    /// begun here ([`ViPoll::sweep_head`]); its rows stay held.
    async fn ask_head<A: QuoteApi>(
        &mut self,
        api: &mut A,
        targets: &ViTargets,
    ) -> Result<(), StreamError> {
        if self.pending.as_ref().is_none_or(|sweep| sweep.head_asked) {
            self.begin(api, targets)?;
        }
        let head = self.pending.as_ref().map_or(0, |sweep| sweep.plan.head);
        self.ask(api, head).await?;
        let head_done = api.now_ns()?;
        if let Some(sweep) = self.pending.as_mut() {
            sweep.head_asked = true;
            self.view.head_ms = u64::try_from(head_done.saturating_sub(sweep.started) / 1_000_000)
                .unwrap_or(u64::MAX);
        }
        Ok(())
    }

    /// Asks the pending sweep's chosen names, in order, up to `end`: a head
    /// name in a priority turn, a tail name in a normal one. Past the protected
    /// names a name is asked only while the sweep is inside
    /// [`VI_SWEEP_BUDGET`]; the first one outside it ends the asking, and it and
    /// the rest stay unasked (module doc, "Protected names first").
    async fn ask<A: QuoteApi>(&mut self, api: &mut A, end: usize) -> Result<(), StreamError> {
        let budget = i64::try_from(VI_SWEEP_BUDGET.as_nanos()).unwrap_or(i64::MAX);
        loop {
            let Some(sweep) = self.pending.as_ref() else {
                return Ok(());
            };
            let index = sweep.next;
            if index >= end.min(sweep.plan.chosen.len()) {
                return Ok(());
            }
            if index >= sweep.plan.protected
                && api.now_ns()?.saturating_sub(sweep.started) >= budget
            {
                return Ok(());
            }
            let instrument = sweep.plan.chosen[index].clone();
            let (started, priority) = (sweep.started, index < sweep.plan.head);
            self.poll_one(api, &instrument, started, priority).await?;
            if let Some(sweep) = self.pending.as_mut() {
                sweep.next = index + 1;
            }
        }
    }

    /// One call: the answer's row held, or the failure counted.
    async fn poll_one<A: QuoteApi>(
        &mut self,
        api: &mut A,
        instrument: &str,
        started: i64,
        priority: bool,
    ) -> Result<(), StreamError> {
        self.polled_at.insert(instrument.to_string(), started);
        let params = [
            ("FID_COND_MRKT_DIV_CODE", "J"),
            ("FID_INPUT_ISCD", instrument),
        ];
        let asked = api.now_ns()?;
        let answer = if priority {
            api.get_priority(KR_PRICE_PATH, KR_PRICE_TR, &params).await
        } else {
            api.get(KR_PRICE_PATH, KR_PRICE_TR, &params).await
        };
        let answered = api.now_ns()?;
        self.asks += 1;
        self.ask_ms_total = self
            .ask_ms_total
            .saturating_add(u64::try_from(answered.saturating_sub(asked) / 1_000_000).unwrap_or(0));
        match answer {
            Ok(body) => {
                let phase = vi_session_phase(&self.session, answered);
                let row = parse_kr_vi_in(&body, instrument, answered, phase)?;
                self.view.polls += 1;
                if row.state == ViObserved::Unreadable {
                    self.view.unreadable += 1;
                }
                self.last.insert(instrument.to_string(), Ok(row.state));
                self.held.push(row);
            }
            Err(error) => {
                self.view.failed += 1;
                self.last
                    .insert(instrument.to_string(), Err(error.to_string()));
            }
        }
        Ok(())
    }

    /// The sweep's health once its tail is asked; `rest`, the shared client's
    /// counters then.
    fn finish(&mut self, sweep: &Sweep, ended: i64, rest: crate::rest::RestStats) {
        let wanted: BTreeSet<&str> = sweep.targets.iter().map(String::as_str).collect();
        self.last
            .retain(|instrument, _| wanted.contains(instrument.as_str()));
        self.polled_at
            .retain(|instrument, _| wanted.contains(instrument.as_str()));
        self.view.sweeps += 1;
        self.view.targets = sweep.targets.len();
        self.view.protected = sweep.plan.protected;
        self.view.head = sweep.plan.head;
        self.view.tail = sweep.plan.tail;
        self.view.polled = sweep.next;
        self.view.unasked = sweep.plan.chosen.len().saturating_sub(sweep.next);
        self.view.period_ms =
            u64::try_from(vi_period(sweep.targets.len()).as_millis()).unwrap_or(u64::MAX);
        self.view.last_sweep_ms =
            u64::try_from(ended.saturating_sub(sweep.started) / 1_000_000).unwrap_or(u64::MAX);
        self.view.ask_ms_avg = self.ask_ms_total.checked_div(self.asks).unwrap_or(0);
        self.view.rest_latency_ms_avg = rest.latency_ms_total.checked_div(rest.calls).unwrap_or(0);
        self.view.rest_rate_limited = rest.rate_limited;
        self.view.active = self
            .last
            .values()
            .filter(|last| matches!(last, Ok(ViObserved::Active)))
            .count();
        self.view.errors = self
            .last
            .iter()
            .filter_map(|(instrument, last)| {
                last.as_ref()
                    .err()
                    .map(|error| format!("{instrument}: {error}"))
            })
            .take(5)
            .collect();
    }
}

/// Sends `units` on `events` as one [`TapeEvent::Vi`]; nothing when empty.
async fn hand_over(
    events: &mpsc::Sender<TapeEvent>,
    units: Vec<ViCommitUnit>,
) -> Result<(), StreamError> {
    if units.is_empty() {
        return Ok(());
    }
    events
        .send(TapeEvent::Vi(units))
        .await
        .map_err(|_| StreamError::EventChannelClosed)
}

/// `step` under the stop: `None` when a stop came first — the call in flight
/// is dropped, every row answered before it stays held. A change that is no
/// stop lets the step finish.
async fn unless_stopped<T>(
    step: impl std::future::Future<Output = Result<T, StreamError>>,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<Option<T>, StreamError> {
    tokio::pin!(step);
    tokio::select! {
        done = &mut step => done.map(Some),
        changed = shutdown.changed() => {
            if changed.is_err() || *shutdown.borrow() {
                Ok(None)
            } else {
                step.await.map(Some)
            }
        }
    }
}

/// Runs the VI poll of `poll`'s session until `shutdown` turns true or the
/// regular session is over: a sweep over the targets `plan` holds every
/// [`vi_period`] from the open on, or as soon as the last one ends — its
/// protected names' rows handed over on `events` when they have answered, its
/// head's when the head has, its tail's with the next sweep's first hand-over
/// (module doc, "Hand-over"), its health after the tail — and every row still
/// held handed over when it ends.
///
/// # Errors
///
/// A clock that cannot be read, a row that cannot be placed, or the
/// collector gone; a failed call is never fatal.
pub async fn run<A: QuoteApi + Send>(
    mut api: A,
    mut poll: ViPoll,
    plan: watch::Receiver<ViTargets>,
    events: mpsc::Sender<TapeEvent>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let (open_ns, close_ns) = regular_hours(poll.session());
    loop {
        let now = api.now_ns()?;
        if now >= close_ns {
            return hand_over(&events, poll.take_held()?).await;
        }
        let targets = plan.borrow().clone();
        let started = tokio::time::Instant::now();
        if now >= open_ns && !targets.is_empty() {
            // Each step under the stop: a stop mid-call drops that call, and
            // every row answered before it is still held and handed over.
            let Some(protected) =
                unless_stopped(poll.sweep_protected(&mut api, &targets), &mut shutdown).await?
            else {
                return hand_over(&events, poll.take_held()?).await;
            };
            hand_over(&events, protected).await?;
            let Some(head) =
                unless_stopped(poll.sweep_head(&mut api, &targets), &mut shutdown).await?
            else {
                return hand_over(&events, poll.take_held()?).await;
            };
            hand_over(&events, head).await?;
            if unless_stopped(poll.sweep_tail(&mut api), &mut shutdown)
                .await?
                .is_none()
            {
                return hand_over(&events, poll.take_held()?).await;
            }
            events
                .send(TapeEvent::ViView(poll.view().clone()))
                .await
                .map_err(|_| StreamError::EventChannelClosed)?;
        }
        let wait = if now < open_ns {
            Duration::from_nanos(u64::try_from(open_ns - now).unwrap_or(0))
        } else {
            vi_period(targets.len()).saturating_sub(started.elapsed())
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return hand_over(&events, poll.take_held()?).await;
                }
            }
        }
    }
}
