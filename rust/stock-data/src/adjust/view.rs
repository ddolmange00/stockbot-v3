//! Layer 3 — the strategy price policy: which price basis a consumer reads,
//! and the series that results.
//!
//! A consumer names its basis ([`PriceBasis`]); nothing chooses it implicitly.
//! [`adjust_series`] then puts every bar of one instrument on that basis:
//!
//! * a **raw** bar (an exchange print: KRX/KIS ingest) is the price as traded;
//! * a **migrated** bar ([`BarBasis::AdjustedThrough`]) was already adjusted by
//!   the legacy provider for every action up to its series' last date `M`;
//! * a **total-return** migrated bar ([`BarBasis::AdjustedTotalReturnThrough`] —
//!   yfinance `auto_adjust`, [`TOTAL_RETURN_SOURCES`]) carries Yahoo's cash-dividend
//!   factors through `M` as well; the policy is capital-adjusted only (owner
//!   2026-10-11), so the view undoes those too ("Total-return history", below);
//! * an **unknown** bar cannot be placed on any basis and is cut out.
//!
//! With `L` the view's last bar date, bar `i` (date `d`) is multiplied by
//!
//! ```text
//! m = Π{factor : d < ex ≤ L, knowable at as_of}        (BackAdjusted; 1 for Raw)
//!   / Π{factor : d < ex ≤ M, anywhere in the ledger}   (migrated bars; 1 for raw)
//! ```
//!
//! The numerator applies only what the view could know (**PIT**: a factor
//! counts from its `available_at`, not from its ex-date). The denominator undoes
//! what the provider already baked in; undoing removes information, so it may
//! use every ledger row. A provider adjustment the ledger does not hold cancels
//! out whenever `M ≤ L`; when `M > L` (a view older than the migration) it
//! cannot be undone and the series reports [`AdjustedSeries::lookahead_risk`].
//!
//! Prices are rescaled by [`PricePolicy::extra_scale`] decimals and rounded
//! half to even; volume is divided by the same multiplier (turnover-preserving
//! — the traded value of a session does not change when its price basis does).
//! `turnover` is a money amount stated at the bar's price scale
//! (`stock_domain::arrow_schema::bars_schema`): the basis never multiplies it
//! (the session's traded value is what it was), but it moves to the view's
//! scale with the prices — exactly, `× 10^(scale − stored scale)`, no rounding —
//! so a consumer reading the view's bars reads one scale for every amount, as
//! it does for the stored bars (before `price-policy.2026-10-04.4` it stayed at the stored
//! scale and a `back_adjusted()` view read it 10^4 too small).
//!
//! Every place the basis still changes without a factor is a [`SeriesCut`]:
//! an action whose factor is conflicted, missing or unsupported, an unknown
//! basis, an action whose factor the chain cannot carry back inside the
//! fixed-point range ([`CutReason::FactorOutOfRange`] — the bars before it stay
//! on the basis that traded just before it), and a remaining close ratio no
//! session can produce (the MEA-16 rule, `edge::segments::is_series_break`) in
//! KR, or in US at the ex-date of a ledger action ("Remaining breaks", below).
//! [`AdjustedSeries::segments`] turns those
//! into the segments the edge statistics and RS layers read — a break that a
//! factor explains is no longer a cut.
//!
//! # Total-return history (owner decision 2026-10-11)
//!
//! Yahoo's adjusted close multiplies every close before a cash dividend's ex-date by
//! `1 − D / C`, `C` the raw close of the session before the ex-date (on the basis
//! the dividend `D` is stated on). A bar of a total-return source is divided by the
//! factor of every ledger dividend (`dividends::dividend_events`, every row — undoing
//! removes information, as the capital undo does) whose ex-date lies in `(d, M]`,
//! on top of the capital undo. Each factor is computed exactly from the lane:
//!
//! * the bar before the ex-date is a raw print → `C` = its close (re-based onto the
//!   ex-date's basis by any capital factor between them), `f = (C − D) / C`;
//! * it is a total-return bar adjusted through the ex-date → its stored close is
//!   `raw × capital × f × later`, `later` the factors of the later dividends it
//!   carries (computed first: latest ex-date first), so
//!   `f = adj / (adj + D · capital · later)`;
//! * it is a migrated bar not adjusted through the ex-date → `C = adj / capital`.
//!
//! A dividend the lane cannot price — no bar before it, an amount in another
//! currency or conflicting sources (no amount), a factor that is not positive — is
//! not undone and is listed ([`AdjustedSeries::dividends_not_undone`]); the bars it
//! covers stay that dividend's factor too low (a few percent at most for an
//! ordinary dividend), never cut. Before `price-policy.2026-10-11.7` the factors
//! stayed in the bars: every dividend between a yfinance bar and the receipt day
//! showed as a step at the seam to the raw prints (`docs/research/
//! 2026-10-11-yfinance-seam-audit.md`: median ×1.07 over the dividend payers).
//!
//! # Remaining breaks (owner decision 2026-10-10)
//!
//! A close ratio the factors leave standing is read per market:
//!
//! * **KR** — a cut ([`CutReason::UnexplainedBreak`]), as before. A KRX session
//!   cannot close outside the daily price limit in force (`price_limit`), so a
//!   ratio outside it is not a market move: it is a basis change the ledger
//!   does not hold. The two KR sessions that trade without a limit are not
//!   this rule's to excuse — 정리매매 at a delisting ends the series anyway,
//!   and a new listing's first session has no previous bar to compare.
//! * **US** — never cut by the ratio alone where the ledger names nothing (an
//!   action with a factor whose ex-date lies between the two bars still cuts,
//!   as in KR: on the raw basis, or after a factor that does not fit, the
//!   ratio is that basis change). US equities have no daily limit, so
//!   the ratio (below 0.56 or above 1.79) only says *something may have
//!   happened*; the 2026-10-10 fact-check found 59 of 93 such sessions of the
//!   runner universe to be real moves (trial results, FDA decisions, short
//!   squeezes) that the old rule cut. The break is looked up in the
//!   fact-checked verdicts ([`super::verdict`], point in time):
//!   * no verdict knowable at `as_of` → a [`FlagReason::PendingVerification`]
//!     flag: the series stays continuous and the flag says the session is
//!     waiting for a check;
//!   * `REAL_MOVE` → continuous, no flag (the verdict is listed in
//!     [`AdjustedSeries::verdicts`]);
//!   * `DATA_ERROR` → a cut ([`CutReason::VerifiedDataError`]) — for as long as
//!     the stored ratio still breaks: a corrected bar (a new revision) heals it
//!     without retracting the verdict;
//!   * a corporate action (`SPLIT`, `REVERSE_SPLIT`, `SPINOFF`, `OTHER_ACTION`)
//!     the ledger has no factor for → a [`FlagReason::ActionNotInLedger`] flag:
//!     the check is done, the adjustment belongs to the ledger (a cash
//!     distribution is a price move on this capital-adjusted basis and is never
//!     re-based here).
//!
//! `IDENTITY_CHANGE` is not an answer to a break (5a lane identity survey,
//! lead 2026-10-11): a knowable one cuts the series before its session
//! whatever the close ratio there ([`CutReason::VerifiedIdentityChange`]) —
//! the lane's bars before it are another security's (a reused ticker, the
//! old shares a reorganization cancelled), and a corrected bar does not heal
//! that. ARIS 2026-02-19 (×0.84, no break) and B 2025-05-09 (×0.41) are cut
//! alike. Applied before the break test, so the session's own break is not
//! judged again; US only, as every verdict.
//!
//! Flags never cut: [`AdjustedSeries::segments`] reads only the cuts.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_domain::canonical::CorporateActionKind;
use stock_domain::market::MarketId;
use stock_domain::numeric::{MAX_SCALE, Price};

use crate::adjust::action::{AsOf, Cash, RawAction};
use crate::adjust::dividends;
use crate::adjust::ratio::Ratio;
use crate::adjust::resolve::{
    CumClose, RESOLVE_RULE, ResolveConfig, ResolvedAction, previous_session, resolve_actions,
};
use crate::adjust::verdict::{BreakVerdict, BreakVerdictKind, verdicts_as_of};
use crate::bar::Bar;
use crate::edge::events::CensorReason;
use crate::edge::segments::{Segment, close_units, is_series_break};
use crate::error::KernelError;

/// Version of the price policy (bump on any change of the rules above).
///
/// `2026-10-04.4` = both 2026-10-03/04 changes under one name (two branches
/// each bumped to `.3` for a different rule): the turnover rebase onto the
/// view's scale (2-G, module note above) and the remaining-break test reading
/// the dated KRX limit table (`price_limit`) on the later bar's basis, with a
/// re-based pair allowed one reference-price tick (HIST).
///
/// `2026-10-04.5`: a chain of factors the fixed-point types cannot carry back
/// is stopped at the nearest action (`CutReason::FactorOutOfRange`) instead of
/// failing the whole series (DAT-13d — JAGX).
///
/// `2026-10-10.6`: a US remaining break is no longer cut by the ratio — it is
/// flagged pending, continuous with a `REAL_MOVE` verdict, cut with a
/// `DATA_ERROR` one (module doc, "Remaining breaks"). KR unchanged. The edge
/// statistics' segments and every grade input read on a reached US lane move
/// with it.
///
/// `2026-10-11.7`: a total-return migrated bar (yfinance `auto_adjust`) has its
/// cash-dividend factors undone too (module doc, "Total-return history"); every
/// other bar is unchanged.
///
/// `2026-10-11.8`: a migrated bar is adjusted through the day **its own** row was
/// received (its receipt batch), no longer the latest receipt of its source in the
/// lane ([`assign_basis_received`], F2 B): a lane holding two receipt batches
/// (the yfinance recent stretch received 2026-08-24, the older history 09-05) no
/// longer takes an action between them as already in the earlier batch's prices.
///
/// `2026-10-11.9`: a knowable `IDENTITY_CHANGE` verdict cuts the lane before its
/// session whatever the close ratio ([`CutReason::VerifiedIdentityChange`]; module
/// doc, "Remaining breaks").
pub const PRICE_POLICY_RULE: &str = "price-policy.2026-10-11.9";

/// Migrated sources whose provider adjusted for cash dividends as well as for
/// capital actions (total return): the yfinance `auto_adjust` history the legacy US
/// scan stored (`scripts/ops/migrate_us_ledgers.py`). Every other migrated source
/// is capital-adjusted ([`BarBasis::AdjustedThrough`]).
pub const TOTAL_RETURN_SOURCES: &[&str] = &["yfinance_adjusted_history"];
/// Decimals a view adds to the bars' own scale.
pub const DEFAULT_EXTRA_SCALE: u8 = 4;

const DAY_NS: i64 = 86_400_000_000_000;

/// The basis a consumer asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PriceBasis {
    /// Prices as traded (migrated bars un-adjusted).
    Raw,
    /// Back-adjusted onto the basis of the view's last bar.
    BackAdjusted,
}

impl PriceBasis {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            PriceBasis::Raw => "RAW",
            PriceBasis::BackAdjusted => "BACK_ADJUSTED",
        }
    }
}

/// Layer 3 — the price policy a consumer pins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PricePolicy {
    /// Basis.
    pub basis: PriceBasis,
    /// Decimals added to the bars' scale.
    pub extra_scale: u8,
}

impl PricePolicy {
    /// Back-adjusted onto the last bar, [`DEFAULT_EXTRA_SCALE`] extra decimals.
    pub const fn back_adjusted() -> PricePolicy {
        PricePolicy {
            basis: PriceBasis::BackAdjusted,
            extra_scale: DEFAULT_EXTRA_SCALE,
        }
    }

    /// As traded.
    pub const fn raw() -> PricePolicy {
        PricePolicy {
            basis: PriceBasis::Raw,
            extra_scale: DEFAULT_EXTRA_SCALE,
        }
    }
}

/// What a stored bar's prices mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BarBasis {
    /// Exchange print.
    Raw,
    /// Adjusted by its provider for every action with ex-date `≤` this date.
    AdjustedThrough(i32),
    /// Adjusted by its provider for every action **and every cash dividend** with
    /// ex-date `≤` this date (total return, [`TOTAL_RETURN_SOURCES`]).
    AdjustedTotalReturnThrough(i32),
    /// Not known — the bar is cut out.
    Unknown,
}

impl BarBasis {
    /// The date its provider adjusted it through (`None` = a raw or unknown bar).
    pub fn adjusted_through(self) -> Option<i32> {
        match self {
            BarBasis::AdjustedThrough(through) | BarBasis::AdjustedTotalReturnThrough(through) => {
                Some(through)
            }
            BarBasis::Raw | BarBasis::Unknown => None,
        }
    }
}

/// One stored bar of one instrument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesBar {
    /// Session date (market-local, `Date32`).
    pub date: i32,
    /// The stored bar.
    pub bar: Bar,
    /// What its prices mean.
    pub basis: BarBasis,
}

/// Per-bar basis from each bar's source: the generation lineage says which
/// sources are migrated provider history (`Some(true)`), which are raw prints
/// (`Some(false)`), and which it cannot tell (`None` → [`BarBasis::Unknown`]).
/// A migrated source is adjusted through its own last bar date in this series
/// (use [`assign_basis_received`] when the receipt of the rows is known): with
/// no receipt day, a provider's history is taken as fetched whole after its
/// last bar — never as each bar adjusted only through its own date, which would
/// apply again an action the history already carries.
pub fn assign_basis(
    dates: &[i32],
    sources: &[&str],
    migrated: &dyn Fn(&str) -> Option<bool>,
) -> Vec<BarBasis> {
    let mut through: BTreeMap<&str, i32> = BTreeMap::new();
    for (date, source) in dates.iter().zip(sources) {
        if migrated(source) == Some(true) {
            let slot = through.entry(source).or_insert(*date);
            *slot = (*slot).max(*date);
        }
    }
    sources
        .iter()
        .map(|source| match migrated(source) {
            Some(true) if TOTAL_RETURN_SOURCES.contains(source) => {
                BarBasis::AdjustedTotalReturnThrough(through[source])
            }
            Some(true) => BarBasis::AdjustedThrough(through[source]),
            Some(false) => BarBasis::Raw,
            None => BarBasis::Unknown,
        })
        .collect()
}

/// [`assign_basis`] with `received` = the market date each bar's row was
/// received on. A provider's adjusted history carries every action effective
/// by the day it was fetched, which can be later than its last bar: a halted
/// stock's history fetched on its re-listing day already holds the split
/// (2026-10-03 KR lake: 214680 fetched 2026-09-10 11:30 KST, last bar 09-09,
/// 1:5 consolidation effective 09-10 — the flat halted closes are 5× the raw
/// ones). So a migrated bar is adjusted through the later of its date and the
/// day **its own** row was received — its receipt batch (one file, one receipt
/// day; `price-policy.2026-10-11.8`). A lane can hold several batches of one
/// source (the yfinance recent stretch received 2026-08-24 beside the older
/// history received 09-05): an action between two receipts is in the later
/// batch's prices, never in the earlier one's.
pub fn assign_basis_received(
    dates: &[i32],
    sources: &[&str],
    received: &[i32],
    migrated: &dyn Fn(&str) -> Option<bool>,
) -> Vec<BarBasis> {
    dates
        .iter()
        .zip(sources)
        .zip(received)
        .map(|((date, source), day)| {
            let through = (*date).max(*day);
            match migrated(source) {
                Some(true) if TOTAL_RETURN_SOURCES.contains(source) => {
                    BarBasis::AdjustedTotalReturnThrough(through)
                }
                Some(true) => BarBasis::AdjustedThrough(through),
                Some(false) => BarBasis::Raw,
                None => BarBasis::Unknown,
            }
        })
        .collect()
}

/// One bar of the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdjustedBar {
    /// Session date.
    pub date: i32,
    /// Prices at [`AdjustedSeries::scale`].
    pub bar: Bar,
    /// The multiplier applied to the stored prices.
    pub multiplier: Ratio,
}

/// Why a series is cut between bar `index − 1` and bar `index`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CutReason {
    /// A bar on either side has no known price basis.
    UnknownBasis,
    /// An action changes the basis here and has no usable factor.
    ActionWithoutFactor {
        /// Its kind.
        kind: CorporateActionKind,
        /// Its ex-date.
        ex_date: i32,
        /// Resolution status code.
        status: String,
    },
    /// A close ratio no session can produce remains after adjustment — KR,
    /// or US at the ex-date of a ledger action with a factor (module doc,
    /// "Remaining breaks").
    UnexplainedBreak,
    /// A US close ratio the factors leave standing, where a knowable
    /// fact-checked verdict says a stored bar is wrong (module doc, "Remaining
    /// breaks").
    VerifiedDataError {
        /// The verdict's row id.
        verdict_id: String,
    },
    /// A knowable fact-checked `IDENTITY_CHANGE` names this session as the
    /// first of the security the lane now carries: the bars before it are
    /// another security's (module doc, "Remaining breaks"). Whatever the ratio.
    VerifiedIdentityChange {
        /// The verdict's row id.
        verdict_id: String,
    },
    /// The action has a factor, but the chain of factors from the view's last
    /// bar back past its ex-date leaves the fixed-point range
    /// (`KernelError::FactorOutOfRange` — a decade of reverse splits): the bars
    /// before it are put on the basis that traded just before its ex-date
    /// instead, and the series is cut there. Never a clamped factor.
    FactorOutOfRange {
        /// Its kind.
        kind: CorporateActionKind,
        /// Its ex-date.
        ex_date: i32,
    },
}

/// One cut.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesCut {
    /// The first bar after the cut.
    pub index: usize,
    /// Why.
    pub reason: CutReason,
}

/// Why a US remaining break is flagged (module doc, "Remaining breaks").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlagReason {
    /// No fact-checked verdict is knowable at the view's instant: the session
    /// waits for a check (`검증 대기`).
    PendingVerification,
    /// A knowable verdict says a corporate action happened here that the
    /// ledger has no factor for.
    ActionNotInLedger {
        /// The verdict's row id.
        verdict_id: String,
        /// The verdict.
        kind: BreakVerdictKind,
    },
}

impl FlagReason {
    /// Stable code.
    pub const fn code(&self) -> &'static str {
        match self {
            FlagReason::PendingVerification => "PENDING_VERIFICATION",
            FlagReason::ActionNotInLedger { .. } => "ACTION_NOT_IN_LEDGER",
        }
    }
}

/// One non-cutting marker: the series stays continuous between bar
/// `index − 1` and bar `index`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesFlag {
    /// The bar after the break.
    pub index: usize,
    /// Why.
    pub reason: FlagReason,
}

/// A knowable verdict the view applied at a remaining break.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedVerdict {
    /// The bar after the break.
    pub index: usize,
    /// The verdict's row id.
    pub verdict_id: String,
    /// The verdict.
    pub kind: BreakVerdictKind,
}

/// One instrument's series on one price basis, as of one instant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdjustedSeries {
    /// [`PRICE_POLICY_RULE`].
    pub rule: String,
    /// [`RESOLVE_RULE`].
    pub resolve_rule: String,
    /// The policy applied.
    pub policy: PricePolicy,
    /// Market (the break rule is per market).
    pub market: MarketId,
    /// Price scale of every bar.
    pub scale: u8,
    /// Bars, oldest first.
    pub bars: Vec<AdjustedBar>,
    /// Actions resolved as of the view.
    pub actions: Vec<ResolvedAction>,
    /// Indices into `actions` whose factor moved at least one bar.
    pub applied: Vec<usize>,
    /// Indices into `actions` with a factor the view could not carry onto the
    /// bars before them ([`CutReason::FactorOutOfRange`]).
    pub out_of_range: Vec<usize>,
    /// Cuts, ascending, one per index.
    pub cuts: Vec<SeriesCut>,
    /// Non-cutting markers at US remaining breaks, ascending (module doc,
    /// "Remaining breaks").
    pub flags: Vec<SeriesFlag>,
    /// Every knowable verdict applied — at a remaining break, or an
    /// `IDENTITY_CHANGE` at its session — ascending by index.
    pub verdicts: Vec<AppliedVerdict>,
    /// Indices into `actions` with no effective date to place them by whose
    /// anchor (record date) lies in the bars' range or up to the match window
    /// past it — the view cannot say whether they re-base it.
    pub unplaced: Vec<usize>,
    /// Some bar is migrated history adjusted past the view's last date: a
    /// provider adjustment for an action the ledger does not hold would still
    /// be in it.
    pub lookahead_risk: bool,
    /// Migrated bars' volumes are assumed to share their prices' basis (the
    /// legacy chart's volume adjustment is not verified).
    pub migrated_volume_unverified: bool,
    /// Ex-dates of the ledger cash dividends a total-return bar carries that the
    /// view could not undo (module doc, "Total-return history"), ascending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dividends_not_undone: Vec<i32>,
    /// Digest of the policy, the rules and every factor the view used — the
    /// lineage a feature or decision built on this series records.
    pub factor_revision: String,
}

impl AdjustedSeries {
    /// The bars as kernel bars.
    pub fn kernel_bars(&self) -> Vec<Bar> {
        self.bars.iter().map(|bar| bar.bar).collect()
    }

    /// Segments of the view: cut at every [`SeriesCut`] (as a price break) and
    /// at calendar gaps longer than `gap_days` — the same segmentation as
    /// `edge::segments::series_segments`, with factor-explained breaks no
    /// longer cutting.
    pub fn segments(&self, gap_days: i64) -> Vec<Segment> {
        let mut out = Vec::new();
        if self.bars.is_empty() {
            return out;
        }
        let mut cut_at = self.cuts.iter().map(|cut| cut.index).peekable();
        let mut start = 0usize;
        for i in 1..self.bars.len() {
            while cut_at.peek().is_some_and(|index| *index < i) {
                cut_at.next();
            }
            let reason = if cut_at.peek() == Some(&i) {
                Some(CensorReason::PriceBreak)
            } else if self.bars[i]
                .bar
                .ts_ns()
                .saturating_sub(self.bars[i - 1].bar.ts_ns())
                > gap_days.saturating_mul(DAY_NS)
            {
                Some(CensorReason::CalendarGap)
            } else {
                None
            };
            if let Some(tail) = reason {
                out.push(Segment {
                    start,
                    end: i,
                    tail,
                });
                start = i;
            }
        }
        out.push(Segment {
            start,
            end: self.bars.len(),
            tail: CensorReason::SeriesEnd,
        });
        out
    }
}

/// The view of one instrument's `bars` (oldest first, strictly ascending
/// dates, already limited to what `as_of` may read) on `policy`'s basis,
/// using the layer-1 `rows` and the break `verdicts` of that instrument (both
/// read as of `as_of`; rows and verdicts of other instruments are ignored).
///
/// `sessions` = the market's sorted session dates **from the exchange
/// calendar**, reaching past the record dates in play (the KR ex-rights day is
/// the session before the record date; on the ex-day itself the record date is
/// still in the future, so the bar dates alone cannot place it — the factor
/// would be `MISSING` exactly on the day it matters). The calendar is a
/// published schedule, not a lookahead. Rows of other instruments are ignored.
#[allow(clippy::too_many_arguments)]
pub fn adjust_series(
    instrument_id: &str,
    market: MarketId,
    bars: &[SeriesBar],
    rows: &[RawAction],
    verdicts: &[BreakVerdict],
    as_of: &AsOf,
    sessions: &[i32],
    policy: &PricePolicy,
    config: &ResolveConfig,
) -> Result<AdjustedSeries, KernelError> {
    for i in 1..bars.len() {
        if bars[i].date <= bars[i - 1].date {
            return Err(KernelError::UnorderedBars(i));
        }
    }
    let rows: Vec<RawAction> = rows
        .iter()
        .filter(|row| row.instrument_id == instrument_id)
        .cloned()
        .collect();
    // The rights factor's cum close = the raw close of the session before the
    // ex-date on the exchange calendar (the KRX 권리락 기준가 input). A bar
    // missing on that session (a halt or a data gap) or a migrated bar (its
    // stored close is a provider-adjusted number) gives none.
    let cum_close = |_: &str, ex: i32| -> Option<CumClose> {
        let cum_session = previous_session(sessions, ex)?;
        let index = bars.partition_point(|bar| bar.date < ex).checked_sub(1)?;
        let bar = bars[index];
        (bar.date == cum_session && bar.basis == BarBasis::Raw).then(|| CumClose {
            date: bar.date,
            raw: bar.bar.close().raw(),
            scale: bar.bar.price_scale(),
        })
    };
    let actions = resolve_actions(&rows, as_of, sessions, &cum_close, config)?;
    let ledger = resolve_actions(&rows, &AsOf::LEDGER, sessions, &cum_close, config)?;

    let mut series = AdjustedSeries {
        rule: PRICE_POLICY_RULE.to_string(),
        resolve_rule: RESOLVE_RULE.to_string(),
        policy: *policy,
        market,
        scale: 0,
        bars: Vec::with_capacity(bars.len()),
        actions,
        applied: Vec::new(),
        out_of_range: Vec::new(),
        cuts: Vec::new(),
        flags: Vec::new(),
        verdicts: Vec::new(),
        unplaced: Vec::new(),
        lookahead_risk: false,
        migrated_volume_unverified: false,
        dividends_not_undone: Vec::new(),
        factor_revision: String::new(),
    };
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        series.factor_revision = factor_revision(&series, &[]);
        return Ok(series);
    };
    let (first_date, last_date) = (first.date, last.date);

    let top = bars
        .iter()
        .map(|bar| bar.bar.price_scale())
        .max()
        .unwrap_or(0);
    let scale = top
        .checked_add(policy.extra_scale)
        .filter(|scale| *scale <= MAX_SCALE)
        .ok_or_else(|| KernelError::InvalidParameter {
            name: "extra_scale",
            reason: format!(
                "scale {top} + {} exceeds the fixed-point limit {MAX_SCALE}",
                policy.extra_scale
            ),
        })?;
    series.scale = scale;

    let mut cuts: BTreeMap<usize, CutReason> = BTreeMap::new();
    for (i, stored) in bars.iter().enumerate() {
        match stored.basis {
            BarBasis::AdjustedThrough(through) | BarBasis::AdjustedTotalReturnThrough(through) => {
                series.migrated_volume_unverified = true;
                if through > last_date {
                    series.lookahead_risk = true;
                }
            }
            BarBasis::Raw => {}
            BarBasis::Unknown => {
                if i > 0 {
                    cuts.entry(i).or_insert(CutReason::UnknownBasis);
                }
                if i + 1 < bars.len() {
                    cuts.entry(i + 1).or_insert(CutReason::UnknownBasis);
                }
            }
        }
    }

    // Every bar on the view's basis, and the ex-dates where the chain of
    // factors stops being representable (`rebase_all`, below): each is a cut.
    let (undo, not_undone) = dividend_undo(bars, &rows, market, &ledger, sessions)?;
    series.dividends_not_undone = not_undone;
    let (rebased, breaks) = rebase_all(
        bars,
        (&series.actions, &ledger, &undo),
        policy.basis,
        last_date,
        scale,
    )?;
    series.bars = rebased;
    for ex in &breaks {
        let index = bars.partition_point(|bar| bar.date < *ex);
        for (position, action) in series.actions.iter().enumerate() {
            if action.ex_date == Some(*ex) && action.status.has_factor() {
                series.out_of_range.push(position);
                if index > 0 && index < bars.len() {
                    cuts.entry(index).or_insert(CutReason::FactorOutOfRange {
                        kind: action.kind,
                        ex_date: *ex,
                    });
                }
            }
        }
    }

    // Actions that change the basis without a factor, where the view spans
    // them: the as-of ones, and ledger ones a migrated bar would need undone.
    // Without a factor nothing moves a bar across the action, so the series is
    // cut wherever a bar on the action's new basis and one that is not are
    // neighbours: a bar on or after the ex-date is on it, and so is an earlier
    // migrated bar adjusted through the ex-date (its provider already re-based
    // it — every factored ledger action is undone from it on that premise, and
    // the 2026-10-03 KR lake bears it out for rights issues: the stored ex-day
    // close ratio of migrated history has median 1.013 against a theoretical
    // factor of median 0.924 over 97 issues, raw prints 0.932 against 0.877).
    // For a run of raw bars before the ex-date that is the ex-date itself;
    // for migrated history before it the cut moves to where the raw bars
    // before that history end, or disappears.
    let index_of = |ex: i32| bars.partition_point(|bar| bar.date < ex);
    let mut needs_cut = |action: &ResolvedAction| {
        if let Some(ex) = action.ex_date
            && action.status.breaks_basis()
            && first_date < ex
            && ex <= last_date
        {
            let on_new_basis = |bar: &SeriesBar| {
                bar.date >= ex
                    || bar
                        .basis
                        .adjusted_through()
                        .is_some_and(|through| through >= ex)
            };
            for i in 1..=index_of(ex) {
                if on_new_basis(&bars[i]) != on_new_basis(&bars[i - 1]) {
                    cuts.entry(i).or_insert(CutReason::ActionWithoutFactor {
                        kind: action.kind,
                        ex_date: ex,
                        status: action.status.code().to_string(),
                    });
                }
            }
        }
    };
    for action in &series.actions {
        needs_cut(action);
    }
    // Only the ledger actions a migrated bar actually spans enter the view (and
    // its lineage): a ledger row that touches no stored bar must not change an
    // as-of view's revision when it arrives.
    let mut ledger_used: Vec<ResolvedAction> = Vec::new();
    for action in &ledger {
        let undone_by_a_migrated_bar = action.ex_date.is_some_and(|ex| {
            bars.iter().any(|bar| {
                bar.basis
                    .adjusted_through()
                    .is_some_and(|through| bar.date < ex && ex <= through)
            })
        });
        if undone_by_a_migrated_bar {
            needs_cut(action);
            if action.status.breaks_basis() && action.ex_date.is_some_and(|ex| ex > last_date) {
                series.lookahead_risk = true;
            }
            ledger_used.push(action.clone());
        }
    }

    // An action without an effective date is placed by its record date, which
    // can trail the ex-date it implies: one anchored up to a match window past
    // the last bar may still re-base bars inside the view.
    let reach = last_date.saturating_add(config.match_window_days);
    for (index, action) in series.actions.iter().enumerate() {
        match action.ex_date {
            Some(ex)
                if action.status.has_factor()
                    && first_date < ex
                    && ex <= last_date
                    && !series.out_of_range.contains(&index) =>
            {
                series.applied.push(index);
            }
            None if action.status.breaks_basis()
                && action
                    .anchor()
                    .is_none_or(|anchor| first_date <= anchor && anchor <= reach) =>
            {
                series.unplaced.push(index);
            }
            _ => {}
        }
    }

    // The remaining-break test reads the stored close ratio times the exact
    // ratio of the two bars' multipliers — not the ratio of the rounded view
    // prices: a limit-up close of exactly +30 % (stored 1.3000) re-based by one
    // multiplier on both bars must stay 1.3000, where the half-even rounding of
    // the two view prices at the view scale can put it a few 1e-8 over the
    // limit and invent a break (2026-10-03 KR lake: 15 such cuts).
    //
    // The limit test is stated in won on the later bar's own basis (the KRX
    // reference price is the previous close re-based by the factor), so the
    // previous stored close is carried over by the exact multiplier ratio and
    // the pair is flagged `rebased` when a factor sits between the two bars.
    let kr = market == MarketId::Kr;
    let known = if kr {
        BTreeMap::new()
    } else {
        verdicts_as_of(verdicts, instrument_id, as_of)
    };
    // IDENTITY_CHANGE (module doc, "Remaining breaks"): the lane's bars before the
    // session are another security's — a cut at the first bar on or after it,
    // whatever the ratio, before the break test (which then skips that index).
    for (session, verdict) in &known {
        if verdict.kind != BreakVerdictKind::IdentityChange {
            continue;
        }
        let Some(i) = bars.iter().position(|bar| bar.date >= *session) else {
            continue; // the lane ends before the new security's first session
        };
        if i == 0 {
            continue; // nothing of another security before it on this lane
        }
        cuts.insert(
            i,
            CutReason::VerifiedIdentityChange {
                verdict_id: verdict.verdict_id.clone(),
            },
        );
        series.verdicts.push(AppliedVerdict {
            index: i,
            verdict_id: verdict.verdict_id.clone(),
            kind: verdict.kind,
        });
    }
    for i in 1..series.bars.len() {
        if cuts.contains_key(&i) {
            // Already cut: the test cannot add anything (the first reason stays).
            continue;
        }
        let prev = close_units(&bars[i - 1].bar);
        let (now, before) = (series.bars[i].multiplier, series.bars[i - 1].multiplier);
        let rebased = now != before;
        let prev_on_basis = if rebased {
            match now.checked_div(before) {
                Ok(step) => prev / step.to_f64(),
                Err(error) => {
                    // The factors of this one step do not fit together: cut at
                    // the (first) action between the two bars, never compare
                    // against a clamped step.
                    let action = series
                        .actions
                        .iter()
                        .find(|action| {
                            action.status.has_factor()
                                && action
                                    .ex_date
                                    .is_some_and(|ex| bars[i - 1].date < ex && ex <= bars[i].date)
                        })
                        .ok_or(error)?;
                    cuts.insert(
                        i,
                        CutReason::FactorOutOfRange {
                            kind: action.kind,
                            ex_date: action.ex_date.unwrap_or(bars[i].date),
                        },
                    );
                    continue;
                }
            }
        } else {
            prev
        };
        if !is_series_break(
            kr,
            bars[i].bar.ts_ns(),
            prev_on_basis,
            close_units(&bars[i].bar),
            rebased,
        ) {
            continue;
        }
        // A ledger action with a factor between the two bars names the basis
        // change there: a ratio still outside the band (on the raw basis, or
        // after a factor that does not fit) is that change — a cut in either
        // market, as before.
        let at_action = series.actions.iter().any(|action| {
            action.status.has_factor()
                && action
                    .ex_date
                    .is_some_and(|ex| bars[i - 1].date < ex && ex <= bars[i].date)
        });
        if kr || at_action {
            cuts.entry(i).or_insert(CutReason::UnexplainedBreak);
            continue;
        }
        // US, nothing in the ledger (module doc, "Remaining breaks").
        let Some(verdict) = known.get(&bars[i].date) else {
            series.flags.push(SeriesFlag {
                index: i,
                reason: FlagReason::PendingVerification,
            });
            continue;
        };
        series.verdicts.push(AppliedVerdict {
            index: i,
            verdict_id: verdict.verdict_id.clone(),
            kind: verdict.kind,
        });
        match verdict.kind {
            BreakVerdictKind::RealMove => {}
            BreakVerdictKind::DataError => {
                cuts.insert(
                    i,
                    CutReason::VerifiedDataError {
                        verdict_id: verdict.verdict_id.clone(),
                    },
                );
            }
            kind => series.flags.push(SeriesFlag {
                index: i,
                reason: FlagReason::ActionNotInLedger {
                    verdict_id: verdict.verdict_id.clone(),
                    kind,
                },
            }),
        }
    }
    series.verdicts.sort_by_key(|verdict| verdict.index);
    series.cuts = cuts
        .into_iter()
        .filter(|(index, _)| *index > 0)
        .map(|(index, reason)| SeriesCut { index, reason })
        .collect();
    series.factor_revision = factor_revision(&series, &ledger_used);
    Ok(series)
}

/// The cash-dividend factors each total-return bar of `bars` carries (module doc,
/// "Total-return history"): per bar, `Π f` over the ledger dividends with ex-date in
/// `(date, through]` (one for every other bar), and the ex-dates of the dividends
/// the lane cannot price.
fn dividend_undo(
    bars: &[SeriesBar],
    rows: &[RawAction],
    market: MarketId,
    ledger: &[ResolvedAction],
    sessions: &[i32],
) -> Result<(Vec<Ratio>, Vec<i32>), KernelError> {
    let ones = vec![Ratio::ONE; bars.len()];
    let horizon = bars
        .iter()
        .filter_map(|bar| match bar.basis {
            BarBasis::AdjustedTotalReturnThrough(through) => Some(through),
            _ => None,
        })
        .max();
    let (Some(horizon), Some(first)) = (horizon, bars.first()) else {
        return Ok((ones, Vec::new()));
    };
    let open =
        |date: chrono::NaiveDate| Some(sessions.binary_search(&dividends::day_of(date)).is_ok());
    let read = dividends::dividend_events(rows, market, &AsOf::LEDGER, &open);
    let currency = match market {
        MarketId::Kr => "KRW",
        MarketId::Us => "USD",
    };
    let mut not_undone: Vec<i32> = Vec::new();
    let mut events: Vec<(i32, &Cash)> = Vec::new();
    for event in &read.events {
        let Some(ex) = event.ex_date else { continue };
        if ex <= first.date || ex > horizon {
            continue;
        }
        match &event.cash {
            Some(cash) if cash.currency == currency && cash.raw > 0 => events.push((ex, cash)),
            _ => not_undone.push(ex),
        }
    }
    events.sort_by_key(|(ex, _)| *ex);
    // Latest ex-date first: a total-return close carries the later factors.
    let mut factors: BTreeMap<i32, Ratio> = BTreeMap::new();
    for (ex, cash) in events.iter().rev() {
        let Some(before) = bars.partition_point(|bar| bar.date < *ex).checked_sub(1) else {
            not_undone.push(*ex);
            continue;
        };
        let bar = &bars[before];
        let scale = bar.bar.price_scale().max(cash.scale);
        let lift = |raw: i128, from: u8| raw.checked_mul(10_i128.pow(u32::from(scale - from)));
        let (Some(close), Some(amount)) = (
            lift(i128::from(bar.bar.close().raw()), bar.bar.price_scale()),
            lift(i128::from(cash.raw), cash.scale),
        ) else {
            not_undone.push(*ex);
            continue;
        };
        // f = num / den, every term on one integer scale.
        let terms = match bar.basis {
            BarBasis::Raw => product(ledger, bar.date, ex - 1).ok().and_then(|capital| {
                // C = close × capital: f = (close·c.num − D·c.den) / (close·c.num).
                let c = close.checked_mul(capital.num())?;
                Some((c.checked_sub(amount.checked_mul(capital.den())?)?, c))
            }),
            BarBasis::AdjustedTotalReturnThrough(through) if through >= *ex => {
                let later = between(&factors, *ex, through)
                    .try_fold(Ratio::ONE, |acc, (_, f)| acc.checked_mul(*f));
                product(ledger, bar.date, through)
                    .and_then(|capital| capital.checked_mul(later?))
                    .ok()
                    .and_then(|k| {
                        // f = adj / (adj + D·k) = adj·k.den / (adj·k.den + D·k.num).
                        let a = close.checked_mul(k.den())?;
                        Some((a, a.checked_add(amount.checked_mul(k.num())?)?))
                    })
            }
            BarBasis::AdjustedThrough(through) | BarBasis::AdjustedTotalReturnThrough(through) => {
                product(ledger, bar.date, through).ok().and_then(|capital| {
                    // C = adj / capital: f = (adj·c.den − D·c.num) / (adj·c.den).
                    let a = close.checked_mul(capital.den())?;
                    Some((a.checked_sub(amount.checked_mul(capital.num())?)?, a))
                })
            }
            BarBasis::Unknown => None,
        };
        match terms.and_then(|(num, den)| Ratio::new(num, den).ok()) {
            Some(factor) => {
                factors.insert(*ex, factor);
            }
            None => not_undone.push(*ex),
        }
    }
    let mut undo = ones;
    for (bar, slot) in bars.iter().zip(undo.iter_mut()) {
        if let BarBasis::AdjustedTotalReturnThrough(through) = bar.basis {
            for (ex, factor) in between(&factors, bar.date, through) {
                // A product past the fixed-point range leaves that dividend in the
                // bar (listed), never fails the view.
                match slot.checked_mul(*factor) {
                    Ok(product) => *slot = product,
                    Err(_) => not_undone.push(*ex),
                }
            }
        }
    }
    not_undone.sort_unstable();
    not_undone.dedup();
    Ok((undo, not_undone))
}

/// The entries of `factors` with `after < ex ≤ through` (none when `through ≤ after` — a bar
/// adjusted only through its own date, a dividend on the last day a bar carries).
fn between(
    factors: &BTreeMap<i32, Ratio>,
    after: i32,
    through: i32,
) -> impl Iterator<Item = (&i32, &Ratio)> {
    (after < through)
        .then(|| factors.range(after + 1..=through))
        .into_iter()
        .flatten()
}

/// `Π factor` over the actions of `set` with a factor and `after < ex ≤ through`.
fn product(set: &[ResolvedAction], after: i32, through: i32) -> Result<Ratio, KernelError> {
    let mut acc = Ratio::ONE;
    for action in set {
        if let (Some(factor), Some(ex)) = (action.price_factor, action.ex_date)
            && action.status.has_factor()
            && after < ex
            && ex <= through
        {
            acc = acc.checked_mul(factor)?;
        }
    }
    Ok(acc)
}

/// The first chain break after `day` (`i32::MAX` = none).
fn horizon(breaks: &[i32], day: i32) -> i32 {
    breaks
        .iter()
        .copied()
        .filter(|ex| *ex > day)
        .min()
        .unwrap_or(i32::MAX)
}

/// Every bar of `bars` on the view's basis, with the chain breaks it needed
/// (ex-dates, ascending).
///
/// Bar `i` (date `d`) is multiplied by the as-of factors with
/// `d < ex ≤ min(L, h − 1)` — `h` = the first chain break after `d` — over the
/// ledger factors its provider already applied (module doc). With no break
/// that is the view's last basis. When a bar's multiplier or its rebased
/// prices/volume leave the fixed-point range, the factor nearest after it in
/// its chain becomes a break: the bars before that ex-date stop at the basis
/// that traded just before it (the caller cuts the series there). Repeated
/// until every bar fits; a bar that does not fit even with no as-of factor
/// (its own price at the view's scale, or its provider's undo) is an error.
fn rebase_all(
    bars: &[SeriesBar],
    (actions, ledger, undo): (&[ResolvedAction], &[ResolvedAction], &[Ratio]),
    basis: PriceBasis,
    last_date: i32,
    scale: u8,
) -> Result<(Vec<AdjustedBar>, Vec<i32>), KernelError> {
    let mut breaks: Vec<i32> = Vec::new();
    loop {
        let attempt = bars
            .iter()
            .enumerate()
            .map(|(i, stored)| {
                let target = match basis {
                    PriceBasis::BackAdjusted => {
                        let through =
                            last_date.min(horizon(&breaks, stored.date).saturating_sub(1));
                        product(actions, stored.date, through)
                    }
                    PriceBasis::Raw => Ok(Ratio::ONE),
                };
                let baked = match stored.basis {
                    BarBasis::AdjustedThrough(through) => product(ledger, stored.date, through),
                    BarBasis::AdjustedTotalReturnThrough(through) => {
                        product(ledger, stored.date, through)
                            .and_then(|capital| capital.checked_mul(undo[i]))
                    }
                    BarBasis::Raw | BarBasis::Unknown => Ok(Ratio::ONE),
                };
                target
                    .and_then(|target| target.checked_div(baked?))
                    .and_then(|multiplier| {
                        Ok(AdjustedBar {
                            date: stored.date,
                            bar: rebase(&stored.bar, multiplier, scale)?,
                            multiplier,
                        })
                    })
                    .map_err(|error| (i, error))
            })
            .collect::<Result<Vec<AdjustedBar>, (usize, KernelError)>>();
        let (index, error) = match attempt {
            Ok(rebased) => {
                breaks.sort_unstable();
                return Ok((rebased, breaks));
            }
            Err(failure) => failure,
        };
        if !matches!(
            error,
            KernelError::Overflow | KernelError::FactorOutOfRange(_)
        ) {
            return Err(error);
        }
        let day = bars[index].date;
        let nearest = (basis == PriceBasis::BackAdjusted)
            .then(|| {
                let until = horizon(&breaks, day);
                actions
                    .iter()
                    .filter(|action| action.status.has_factor() && action.price_factor.is_some())
                    .filter_map(|action| action.ex_date)
                    .filter(|ex| day < *ex && *ex < until && *ex <= last_date)
                    .min()
            })
            .flatten();
        match nearest {
            Some(ex) => breaks.push(ex),
            None => {
                return Err(KernelError::FactorOutOfRange(format!(
                    "bar {day}: {error} (no as-of factor left to stop the chain at)"
                )));
            }
        }
    }
}

/// `bar` × `multiplier` at `scale`; volume ÷ `multiplier`; the turnover (a
/// money amount at the bar's price scale, never multiplied — module doc) at
/// `scale`, exactly.
fn rebase(bar: &Bar, multiplier: Ratio, scale: u8) -> Result<Bar, KernelError> {
    let from = bar.price_scale();
    let price = |p: Price| -> Result<Price, KernelError> {
        Ok(Price::new(multiplier.apply(p.raw(), from, scale)?, scale)?)
    };
    let volume = multiplier.recip().apply(bar.volume(), 0, 0)?;
    let turnover = bar
        .turnover()
        .map(|amount| Ratio::ONE.apply(amount, from, scale))
        .transpose()?;
    Bar::with_turnover(
        bar.ts_ns(),
        price(bar.open())?,
        price(bar.high())?,
        price(bar.low())?,
        price(bar.close())?,
        volume,
        turnover,
    )
}

fn factor_revision(series: &AdjustedSeries, ledger: &[ResolvedAction]) -> String {
    let mut hasher = Sha256::new();
    let mut line = |text: String| {
        hasher.update(text.len().to_le_bytes());
        hasher.update(text.as_bytes());
    };
    line(PRICE_POLICY_RULE.to_string());
    line(RESOLVE_RULE.to_string());
    line(format!(
        "{}:{}:{}",
        series.policy.basis.code(),
        series.policy.extra_scale,
        series.market.code()
    ));
    for (tag, set) in [("asof", series.actions.as_slice()), ("ledger", ledger)] {
        for action in set {
            line(format!(
                "{tag}|{}|{}|{:?}|{}|{}|{:?}",
                action.instrument_id,
                action.kind.code(),
                action.ex_date,
                action
                    .price_factor
                    .map_or_else(|| "-".to_string(), |factor| factor.to_string()),
                action.status.code(),
                action.rows,
            ));
            // Rows a fact-check set aside: input, though they move no factor
            // (only an action that holds one carries this line).
            if !action.held.is_empty() {
                line(format!("{tag}|held|{:?}", action.held));
            }
        }
    }
    // Dividends a total-return bar carries that the view could not undo.
    if !series.dividends_not_undone.is_empty() {
        line(format!(
            "dividends_not_undone|{:?}",
            series.dividends_not_undone
        ));
    }
    // Only a view that had to stop a chain carries this line (every other
    // view's revision is what it was before the range guard).
    for cut in &series.cuts {
        if let CutReason::FactorOutOfRange { kind, ex_date } = &cut.reason {
            line(format!("range|{}|{}|{ex_date}", cut.index, kind.code()));
        }
    }
    // Only a view that applied a verdict carries these lines.
    for verdict in &series.verdicts {
        line(format!(
            "verdict|{}|{}|{}",
            verdict.index,
            verdict.kind.code(),
            verdict.verdict_id
        ));
    }
    format!("adj1:{}", &hex::encode(hasher.finalize())[..32])
}

/// Where a stored series breaks and what the view made of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakReport {
    /// Indices `i` whose stored close ratio to `i − 1` no session can produce.
    pub stored_breaks: Vec<usize>,
    /// Stored breaks that the view no longer cuts and does not flag (a factor
    /// explains them, or a knowable `REAL_MOVE` verdict does).
    pub explained: Vec<usize>,
    /// Stored breaks the view does not cut but flags (US, module doc
    /// "Remaining breaks"), with the flag.
    pub flagged: Vec<(usize, FlagReason)>,
    /// Stored breaks the view still cuts, with its reason.
    pub remaining: Vec<(usize, CutReason)>,
    /// View cuts at indices the stored series did not break at (a wrong factor
    /// would show up here first).
    pub introduced: Vec<(usize, CutReason)>,
    /// Indices where the stored basis changes (migrated ↔ raw).
    pub seams: Vec<usize>,
}

/// Compares the stored series with its view.
pub fn explain_breaks(bars: &[SeriesBar], view: &AdjustedSeries) -> BreakReport {
    let kr = view.market == MarketId::Kr;
    let mut report = BreakReport::default();
    let cut_at: BTreeMap<usize, &CutReason> = view
        .cuts
        .iter()
        .map(|cut| (cut.index, &cut.reason))
        .collect();
    let flag_at: BTreeMap<usize, &FlagReason> = view
        .flags
        .iter()
        .map(|flag| (flag.index, &flag.reason))
        .collect();
    for i in 1..bars.len() {
        // The stored series has no factor between its bars: the reference
        // price is the previous stored close.
        let stored_break = is_series_break(
            kr,
            bars[i].bar.ts_ns(),
            close_units(&bars[i - 1].bar),
            close_units(&bars[i].bar),
            false,
        );
        let kind = |basis: BarBasis| match basis {
            BarBasis::Raw => 0,
            BarBasis::AdjustedThrough(_) | BarBasis::AdjustedTotalReturnThrough(_) => 1,
            BarBasis::Unknown => 2,
        };
        if kind(bars[i].basis) != kind(bars[i - 1].basis) {
            report.seams.push(i);
        }
        match (stored_break, cut_at.get(&i)) {
            (true, None) => {
                report.stored_breaks.push(i);
                match flag_at.get(&i) {
                    Some(flag) => report.flagged.push((i, (*flag).clone())),
                    None => report.explained.push(i),
                }
            }
            (true, Some(reason)) => {
                report.stored_breaks.push(i);
                report.remaining.push((i, (*reason).clone()));
            }
            (false, Some(reason)) => report.introduced.push((i, (*reason).clone())),
            (false, None) => {}
        }
    }
    report
}
