//! What an intraday bar's volume counts, the one price-quality rule of a KIS
//! minute, and the session a minute belongs to.
//!
//! # Volume basis (measured 2026-10-05, lead 73, current lake generations)
//!
//! Against the KIS US daily bar (`kis_overseas_dailyprice`, the consolidated
//! tape), per symbol-day medians:
//!
//! * KIS US minute history (`kis_overseas_minute`): Σ regular-session minute
//!   volume / daily volume = 0.49 (p10 0.38, p90 0.68), 4,977 symbol-days;
//! * FINRA Reg SHO CNMS off-exchange total / daily = 0.40, and the two
//!   together = 0.92 — the remaining ≈ 8 % is the 16:00:00 closing cross,
//!   which the minute filters cut until 2026-10-05;
//! * minute by minute, the KIS websocket prints summed per minute (`kis-ws`
//!   `S1`) = the KIS REST tape (`kis-rest` `M1`) = the minute history:
//!   ratio exactly 1.0 (US 2026-09-29, 2,340 minutes).
//!
//! So every KIS US intraday source carries **exchange prints only**: the
//! off-exchange (FINRA TRF) volume is in none of them, while the daily bar is
//! consolidated. That is a property of the *volume*, not of the prices — the
//! prices are the exchange's and correct. [`volume_basis`] states it once per
//! `(market, source_id)`; a pair it does not name has **no stated basis**
//! (`None`), never an assumed one.
//!
//! The KR sources count **KRX's prints only** (lead 73, 2026-10-05): the KIS
//! websocket `H0STCNT0` (`kis-ws`), the REST tape (`kis-rest`) and the minute
//! history (`kis_domestic_minute_history`) read division `J`, which leaves out
//! the Nextrade (NXT) prints of the same names — division `UN` = `J` + `NX`
//! minute by minute (measured 2026-09-28). KIS answers no KR pre-market minute
//! (probe 2026-10-02: the first row is 09:00, the opening auction's 511,542
//! shares); the KRX after-market minutes go to `bars_ext`. The KRX daily bar
//! (`krx_openapi`) is the KRX official day — the regular session, its auctions
//! and, since 2026-09-14, the after-market — with no NXT print either. What
//! is missing there is NXT, not the off-exchange tape, so it is a basis of its
//! own ([`VolumeBasis::KrxOnly`]); the integrated division the live view
//! fetches the KR extended sessions from is [`VolumeBasis::KrxAndNxt`]
//! ([`kis_kr_division_basis`]).
//!
//! # One quality rule for the three KIS US intraday sources
//!
//! Until 2026-10-05 the REST tape and the minute history wrote every US row
//! `DEGRADED` ("not the consolidated tape") while the websocket's identical
//! prints were `HEALTHY` — one datum, two labels. The rule is now the volume
//! basis above plus the row's own check, the same one KR rows have always
//! had: a row is `HEALTHY` when its turnover is present and its average price
//! `turnover / volume` lies within the bar's `low..=high`
//! ([`turnover_within_bar`]); otherwise its turnover is not trusted and it is
//! `DEGRADED`.
//!
//! One source states its turnover coarser than its prices: KIS's US minute
//! history (`kis_overseas_minute`) gives `eamt` in whole dollars (2026-10-08:
//! all 694,416 kept turnovers of 2026-10-06 are whole dollars at price scale
//! 4), so a flat minute (`low == high`, a quiet name's usual minute) passes
//! the exact check only when price × volume happens to be a whole dollar —
//! 96 % of that day's 300,067 `DEGRADED` rows were flat bars with intact
//! prices. That source's check tolerates one dollar of turnover either way
//! ([`turnover_tolerance`]: the source does not say whether it rounds or
//! truncates, so one dollar, not half). The US REST tape (`kis-rest`) reads
//! the same `eamt` of the same chart answer and carries the same whole
//! dollars (2026-10-12 session: 36 % of the runner's US `M1` facts
//! `DEGRADED`, 96.6 % of them flat bars — lead 46's `us-gap` investigation),
//! so it tolerates the same dollar (lead 46 2026-10-13). Every other source,
//! KR's cumulative chain included, keeps the exact check.
//!
//! # The prices and the traded value apart (lead 46 2026-10-13)
//!
//! A re-derived row's quality is its **prices'** ([`effective_bar_quality`]):
//! a turnover inside the bar (by the tolerance) or **no turnover at all** is
//! `HEALTHY` — the runner's bars carry the turnover as an `Option` and every
//! consumer of it takes `None` as unknown (`intraday.rs` session totals,
//! `resample.rs`), and the VWAP reads volume only — while a turnover **outside**
//! the bar is `DEGRADED`: it contradicts the prices, the cross-check the
//! turnover gives is kept. What the turnover is, beside the price quality, is
//! [`turnover_state`] (`OK` · `MISSING` · `OUT_OF_TOLERANCE`): the REST tape
//! writes the answer's turnover even outside the tolerance (so a reader tells
//! a missing value from a contradicting one) and counts both per sweep
//! (`stock_stream::tape::TapeView`); a reader takes the turnover only when it
//! is `OK` ([`trusted_turnover`]). `kis-ws` labels are unchanged.
//!
//! KR's minute history (`kis_domestic_minute_history`) and KR's REST tape (`kis-rest`) are
//! re-derived too (2026-10-26): their writers drop a turnover whose cumulative difference falls
//! outside the bar and label the row `DEGRADED` — above all the 09:00 minute, whose cumulative
//! carries the opening auction (history 10-22: 136 of 145 `DEGRADED` minutes of one name set
//! were 09:00; the REST tape 10-26: 30 of 31, 7.6 % of that minute's rows). The prices of
//! that minute are the chart's; the label folded into every `M15`/`H1` window holding it and made
//! the whole `STRUCTURE.CONFLUENCE` / `STRUCTURE.TIERS` fact `DEGRADED`, which the score's
//! structure rows read only `HEALTHY` — five rows unknown on 17 of 57 KR cards (10-26). Read by
//! its values the row is `HEALTHY` prices with the turnover `MISSING`, as a US row is; the exact
//! check (no tolerance) stays.
//!
//! Rows published before the change keep their `DEGRADED` label — a published
//! revision is never rewritten. A reader does not trust the label of a
//! `kis-rest` / `kis_overseas_minute` US row; it re-derives the quality from
//! the row's values with [`effective_bar_quality`], so an old row and a new
//! row of the same values read the same. `kis-ws` labels are passed through:
//! a `DEGRADED` `S1` bar there is the stream aggregator's feed-outage mark,
//! not this rule.
//!
//! # The session of a minute
//!
//! [`minute_session`] places a minute bar by its **start** label in local
//! exchange time:
//!
//! | session | KR (KST) | US (ET) |
//! |---|---|---|
//! | `PRE` | 08:00 ≤ start < 09:00 | 04:00 ≤ start < 09:30 |
//! | `REGULAR` | 09:00 ≤ start ≤ close (15:30) | 09:30 ≤ start ≤ close (16:00, 13:00 early) |
//! | `AFTER` | close < start < 20:00 | close < start < 20:00 |
//!
//! The close minute is **in** the regular session: KR's 15:30 row is the
//! closing single-price auction, and the US 16:00:00 row (13:00:00 on an early
//! close) holds the closing cross printed at 16:00:00 plus whatever traded
//! 16:00:00–16:00:59 (KIS stamps the cross on that minute; raw probe AAPL
//! 2026-10-02: 15:59 501,129 · **16:00 7,981,514** · 16:01 1,313). A
//! regular-session policy downstream (`SessionPolicy::RegularOnly`) still
//! excludes both, by its own documented contract — this classifies *rows*, it
//! does not change what a resampled bar admits.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use stock_domain::market::MarketId;
use stock_domain::quality::Quality;

use crate::bars_ingest::merge::MIGRATED_SOURCES;
use crate::calendar::session::{
    KR_CONTINUOUS_OPEN, KR_NXT_AFTER_CLOSE, KR_NXT_PRE_OPEN, KR_SESSION_COMPLETE, LocalMinute,
    US_AFTER_CLOSE, US_EARLY_CLOSE, US_PRE_OPEN, US_REGULAR_CLOSE, US_REGULAR_OPEN,
};

// ── sources ──────────────────────────────────────────────────────────────────

/// `source_id` of the collector's websocket `S1` prints (`stock_stream::pipeline`).
pub const KIS_WS_SOURCE_ID: &str = "kis-ws";
/// `source_id` of the collector's REST minute tape (`stock_stream::tape`, `bars_rest`).
pub const KIS_REST_SOURCE_ID: &str = "kis-rest";
/// `source_id` of the REST minute tape's NXT minutes (KIS division `NX`, `stock_stream::tape`,
/// `bars_nxt`).
pub const KIS_REST_NX_SOURCE_ID: &str = "kis-rest-nx";
/// `source_id` of the KIS US minute history (`stockbot_io` `kis_minute.py`, `bars`/`bars_ext`).
pub const KIS_US_MINUTE_HISTORY_SOURCE_ID: &str = "kis_overseas_minute";
/// `source_id` of the KIS KR minute history (`kis_minute.py`).
pub const KIS_KR_MINUTE_HISTORY_SOURCE_ID: &str = "kis_domestic_minute_history";
/// `source_id` of the KIS US daily bars (`stockbot_io` `providers/us/kis_daily.py`).
pub const KIS_US_DAILY_SOURCE_ID: &str = "kis_overseas_dailyprice";
/// `source_id` of the KRX daily bars (`stockbot_io` `providers/kr/krx_daily.py`).
pub const KRX_DAILY_SOURCE_ID: &str = "krx_openapi";
/// Source family of the KIS KR daily bars the migrated chart series carry
/// (`kis_daily@membership=<date>_daily_history`, `stock-migrate` `bars.rs`).
pub const KIS_KR_DAILY_SOURCE_FAMILY: &str = "kis_daily";
/// `source_id` of the migrated KRX daily chart series (`stock-migrate` `bars.rs`).
pub const KRX_DAILY_HISTORY_SOURCE_ID: &str = "krx_daily_history";

/// What a bar's `volume` (and `turnover`) counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VolumeBasis {
    /// Prints of the exchanges only — no off-exchange (FINRA TRF) volume.
    ExchangePrintsOnly,
    /// The consolidated tape: every reported trade, on and off exchange.
    Consolidated,
    /// KRX's prints only — the Nextrade (NXT) prints of the same names are
    /// not in it.
    KrxOnly,
    /// KRX's and Nextrade's prints together (the KIS integrated division `UN`).
    KrxAndNxt,
    /// Nextrade's (NXT) prints only — the KIS division `NX`; KRX's prints are not in it.
    NxtOnly,
}

impl VolumeBasis {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            VolumeBasis::ExchangePrintsOnly => "EXCHANGE_PRINTS_ONLY",
            VolumeBasis::Consolidated => "CONSOLIDATED",
            VolumeBasis::KrxOnly => "KRX_ONLY",
            VolumeBasis::KrxAndNxt => "KRX_AND_NXT",
            VolumeBasis::NxtOnly => "NXT_ONLY",
        }
    }
}

/// One stated `(market, source_id)` → basis, and where the statement comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceVolumeBasis {
    /// Market of the rows.
    pub market: MarketId,
    /// Their `source_id`.
    pub source_id: &'static str,
    /// What their volume counts.
    pub basis: VolumeBasis,
    /// The measurement behind the statement.
    pub evidence: &'static str,
}

/// Every stated basis (module doc). A pair not listed has none; a `source_id` is matched by its
/// family — the text before an `@` (a membership or variant suffix), the whole id when it has none.
///
/// The two migrated KR daily series below were measured against the minutes the way
/// `krx_openapi` itself measures (2026-10-19, f1 for lead 10-19, read-only, lake `bars` KR D1
/// highest revision per source × the same ticker-day's `bars_minute_volume`; no ticker-day holds
/// two sources, so no direct pairing with `krx_openapi`). Share of rows within ±0.5 %:
///
/// | source | before 2026-09-14 vs Σ regular | from it vs Σ regular + after |
/// |---|---|---|
/// | `krx_openapi` (stated) | 0.720 (2,730) | 0.880 (5,032) |
/// | `kis_daily@membership=…` | 0.690 (5,512) | 0.912 (4,136) |
/// | `krx_daily_history` | 0.748 (151) | — |
/// | `krx_kis_fallback_daily_history` | 0.653 (360), p95 +47 % | — |
/// | `kis_daily_history` | 0.977 (44) | 0.857 (14), p95 +13,299 % |
///
/// `kis_daily` and `krx_daily_history` count what `krx_openapi` counts (regular session before
/// the KRX after-market, regular + after-market from it, deviations alike) — `KRX_ONLY`. The
/// fallback series' tail (+47 % at p95, likely another division's prints in some rows) and the
/// `kis_daily_history` sample (58 rows, two far off) are not one basis: not stated.
pub const VOLUME_BASES: [SourceVolumeBasis; 11] = [
    SourceVolumeBasis {
        market: MarketId::Us,
        source_id: KIS_WS_SOURCE_ID,
        basis: VolumeBasis::ExchangePrintsOnly,
        evidence: "2026-10-05: S1 summed per minute = kis-rest M1, ratio 1.0 (US 2026-09-29)",
    },
    SourceVolumeBasis {
        market: MarketId::Us,
        source_id: KIS_REST_SOURCE_ID,
        basis: VolumeBasis::ExchangePrintsOnly,
        evidence: "2026-10-05: = the minute history minute by minute, ratio 1.0",
    },
    SourceVolumeBasis {
        market: MarketId::Us,
        source_id: KIS_US_MINUTE_HISTORY_SOURCE_ID,
        basis: VolumeBasis::ExchangePrintsOnly,
        evidence: "2026-10-05: sum/daily 0.49, + FINRA off-exchange 0.40 = 0.92 (+ closing cross)",
    },
    SourceVolumeBasis {
        market: MarketId::Us,
        source_id: KIS_US_DAILY_SOURCE_ID,
        basis: VolumeBasis::Consolidated,
        evidence: "2026-10-05: the denominator the three intraday sources fall short of",
    },
    SourceVolumeBasis {
        market: MarketId::Kr,
        source_id: KIS_WS_SOURCE_ID,
        basis: VolumeBasis::KrxOnly,
        evidence: "2026-10-05 (lead): H0STCNT0 = the KRX (J) prints; NXT apart",
    },
    SourceVolumeBasis {
        market: MarketId::Kr,
        source_id: KIS_REST_SOURCE_ID,
        basis: VolumeBasis::KrxOnly,
        evidence: "2026-10-05 (lead): division J; UN = J + NX minute by minute (2026-09-28)",
    },
    SourceVolumeBasis {
        market: MarketId::Kr,
        source_id: KIS_REST_NX_SOURCE_ID,
        basis: VolumeBasis::NxtOnly,
        evidence: "2026-09-28 (live view): UN volume = J + NX minute by minute, so NX is the NXT \
                   prints alone; bars_nxt keeps them apart from every KRX bar (de 2026-10-14)",
    },
    SourceVolumeBasis {
        market: MarketId::Kr,
        source_id: KIS_KR_MINUTE_HISTORY_SOURCE_ID,
        basis: VolumeBasis::KrxOnly,
        evidence: "2026-10-05 (lead): division J; no pre-market minute (2026-10-02: first row \
                   09:00, the opening auction's 511,542 shares); after-market rows in bars_ext",
    },
    SourceVolumeBasis {
        market: MarketId::Kr,
        source_id: KRX_DAILY_SOURCE_ID,
        basis: VolumeBasis::KrxOnly,
        evidence: "2026-10-05 (lead): the KRX official day — regular session, auctions and, \
                   since 2026-09-14, the after-market; no NXT print",
    },
    SourceVolumeBasis {
        market: MarketId::Kr,
        source_id: KIS_KR_DAILY_SOURCE_FAMILY,
        basis: VolumeBasis::KrxOnly,
        evidence: "2026-10-19 (f1): vs the minutes as krx_openapi, ±0.5 % 0.690 / 0.912 (doc table)",
    },
    SourceVolumeBasis {
        market: MarketId::Kr,
        source_id: KRX_DAILY_HISTORY_SOURCE_ID,
        basis: VolumeBasis::KrxOnly,
        evidence: "2026-10-19 (f1): vs the regular minutes ±0.5 % 0.748 (krx_openapi 0.720)",
    },
];

/// The stated volume basis of `source_id` rows of `market` (matched by family — [`VOLUME_BASES`]);
/// `None` = not stated.
pub fn volume_basis(market: MarketId, source_id: &str) -> Option<VolumeBasis> {
    let family = source_id
        .split_once('@')
        .map_or(source_id, |(family, _)| family);
    VOLUME_BASES
        .iter()
        .find(|entry| entry.market == market && entry.source_id == family)
        .map(|entry| entry.basis)
}

/// The volume basis of a KIS KR minute fetched from market division
/// `division` (`FID_COND_MRKT_DIV_CODE`, as the live view picks it:
/// `stock_stream::live::session::kr_division`): `J` = KRX only, `UN` = KRX and
/// NXT, `NX` = NXT only (measured 2026-09-28: `UN` volume = `J` + `NX` minute by
/// minute); another division has no stated basis.
pub fn kis_kr_division_basis(division: &str) -> Option<VolumeBasis> {
    match division {
        "J" => Some(VolumeBasis::KrxOnly),
        "UN" => Some(VolumeBasis::KrxAndNxt),
        "NX" => Some(VolumeBasis::NxtOnly),
        _ => None,
    }
}

// ── quality ──────────────────────────────────────────────────────────────────

/// Is `turnover` (ticks at the bar's price scale) a plausible traded value of
/// `volume` shares in a bar of `low..=high` (ticks at the same scale)? Its
/// average price must lie in the bar: `low × volume ≤ turnover ≤ high ×
/// volume`, exactly. `false` for a non-positive volume or a negative turnover.
pub fn turnover_within_bar(low: i64, high: i64, volume: i64, turnover: i64) -> bool {
    turnover_within_bar_tolerating(low, high, volume, turnover, 0)
}

/// [`turnover_within_bar`] with `tolerance` raw units of turnover either way:
/// the average price `turnover / volume` within
/// `low − tolerance / volume ..= high + tolerance / volume`.
pub fn turnover_within_bar_tolerating(
    low: i64,
    high: i64,
    volume: i64,
    turnover: i64,
    tolerance: i64,
) -> bool {
    if volume <= 0 || turnover < 0 {
        return false;
    }
    let (low, high, volume, turnover, tolerance) = (
        i128::from(low),
        i128::from(high),
        i128::from(volume),
        i128::from(turnover),
        i128::from(tolerance.max(0)),
    );
    low * volume - tolerance <= turnover && turnover <= high * volume + tolerance
}

/// The turnover tolerance of `(market, source_id)` rows in raw units at the
/// market's price scale (module doc): one dollar for KIS's US minute history
/// (`kis_overseas_minute`) and the US REST tape (`kis-rest`), whose `eamt` is
/// whole dollars; zero — the exact check — for every other source.
pub fn turnover_tolerance(market: MarketId, source_id: &str) -> i64 {
    if market == MarketId::Us
        && (source_id == KIS_US_MINUTE_HISTORY_SOURCE_ID || source_id == KIS_REST_SOURCE_ID)
    {
        10_i64.pow(u32::from(market.price_scale()))
    } else {
        0
    }
}

/// What a bar row's turnover is beside its prices (module doc, "The prices and the traded
/// value apart").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TurnoverState {
    /// Present, its average price within the bar (by [`turnover_tolerance`]).
    Ok,
    /// Absent.
    Missing,
    /// Present, its average price outside the bar beyond the tolerance.
    OutOfTolerance,
}

impl TurnoverState {
    /// The contract code.
    pub const fn code(self) -> &'static str {
        match self {
            TurnoverState::Ok => "OK",
            TurnoverState::Missing => "MISSING",
            TurnoverState::OutOfTolerance => "OUT_OF_TOLERANCE",
        }
    }
}

/// The [`TurnoverState`] of a `(market, source_id)` row's turnover against its bar.
pub fn turnover_state(
    market: MarketId,
    source_id: &str,
    low: i64,
    high: i64,
    volume: i64,
    turnover: Option<i64>,
) -> TurnoverState {
    match turnover {
        None => TurnoverState::Missing,
        Some(turnover)
            if turnover_within_bar_tolerating(
                low,
                high,
                volume,
                turnover,
                turnover_tolerance(market, source_id),
            ) =>
        {
            TurnoverState::Ok
        }
        Some(_) => TurnoverState::OutOfTolerance,
    }
}

/// The turnover a reader takes of a row (module doc): a [`quality_rederived`] source's only when
/// its [`turnover_state`] is `OK`; every other source's as written.
pub fn trusted_turnover(
    market: MarketId,
    source_id: &str,
    low: i64,
    high: i64,
    volume: i64,
    turnover: Option<i64>,
) -> Option<i64> {
    if quality_rederived(market, source_id)
        && turnover_state(market, source_id, low, high, volume, turnover) != TurnoverState::Ok
    {
        None
    } else {
        turnover
    }
}

/// The quality of a KIS minute row from its values (module doc): `HEALTHY`
/// when its turnover is present and [`turnover_within_bar`], else `DEGRADED`.
pub fn kis_minute_quality(low: i64, high: i64, volume: i64, turnover: Option<i64>) -> Quality {
    match turnover {
        Some(turnover) if turnover_within_bar(low, high, volume, turnover) => Quality::Healthy,
        _ => Quality::Degraded,
    }
}

/// Is a `(market, source_id)` row's label re-derived by readers (module doc)?
/// The US REST tape and the US minute history, whose rows before 2026-10-05
/// carry the old blanket `DEGRADED`, and KR's minute history and REST tape,
/// whose writers label a minute without a turnover `DEGRADED` (module doc,
/// 2026-10-26).
pub fn quality_rederived(market: MarketId, source_id: &str) -> bool {
    match market {
        MarketId::Us => {
            source_id == KIS_REST_SOURCE_ID || source_id == KIS_US_MINUTE_HISTORY_SOURCE_ID
        }
        MarketId::Kr => {
            source_id == KIS_KR_MINUTE_HISTORY_SOURCE_ID || source_id == KIS_REST_SOURCE_ID
        }
    }
}

/// The quality a reader takes a bar row at: for a [`quality_rederived`] source
/// with a `HEALTHY`/`DEGRADED` label, its **prices'** quality from its values
/// (module doc, "The prices and the traded value apart") — `DEGRADED` only for
/// a turnover that contradicts the bar ([`TurnoverState::OutOfTolerance`]), an
/// absent one being the traded value's gap, not the prices' — whatever the
/// label says, so a row published under the old rule and one published under
/// the new read alike. Every other row keeps its label.
pub fn effective_bar_quality(
    market: MarketId,
    source_id: &str,
    label: Quality,
    low: i64,
    high: i64,
    volume: i64,
    turnover: Option<i64>,
) -> Quality {
    if quality_rederived(market, source_id) && matches!(label, Quality::Healthy | Quality::Degraded)
    {
        match turnover_state(market, source_id, low, high, volume, turnover) {
            TurnoverState::Ok | TurnoverState::Missing => Quality::Healthy,
            TurnoverState::OutOfTolerance => Quality::Degraded,
        }
    } else {
        label
    }
}

// ── daily rows without a traded value ───────────────────────────────────────

/// Which revisions of a source's rows a [`TURNOVER_ABSENT_DAILY`] reason holds for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnoverAbsentHolds {
    /// Every revision.
    Every,
    /// The source's first statement of a bar: revision 0, or a revision over a
    /// migrated provider row ([`MIGRATED_SOURCES`] — C0's raw print, SB-9).
    FirstStatement,
}

/// The daily sources whose `DEGRADED` label states only that the row carries no traded
/// value (F2, lead 2026-10-11) — `(source_id, reason code, the revisions it holds for)`:
///
/// * `yfinance_adjusted_history`: the migrated US history (`scripts/ops/migrate_us_ledgers.py`
///   — "`turnover` = None, `quality` = `DEGRADED` (no traded value)"), every row revision 0
///   and written by nothing else;
/// * `tiingo_eod`: the US history backfill's first statement of a bar
///   (`scripts/ops/backfill_us_history.py` — "거래대금 없음 = `DEGRADED`"): revision 0, or the
///   revision it writes over a migrated provider row (C0's `--replace-migrated`, SB-9 — the
///   print's first statement of that bar, told apart by the source of the bar's previous
///   revision). A later revision over a `tiingo_eod` row may be a
///   `restate_tiingo_float32 --round-row` restatement, whose `DEGRADED` says its prices are
///   rounded — another reason, kept;
/// * the migrated chart series (`stock-migrate` `bars.rs`; SB-32, lead 2026-10-12) — KR
///   `krx_daily_history`, `krx_kis_fallback_daily_history`,
///   `kis_daily@membership=<date>_daily_history` (one `*` in an entry stands for any text), `kis_daily_history` and US
///   `kis_us_daily_history`: one label per series file, `HEALTHY` only when the legacy file
///   stated `gap_count == 0`, so `DEGRADED` says the series misses sessions (or did not say)
///   and carries no traded value — every row of it, never a doubt about the prices a row
///   states. A missing session is no bar (coverage reads it), not a row's quality; before
///   SB-32 one such row in a lane's window kept every daily fact discovery reads
///   (`healthy_fact`: breakout, setups, ATR) off — KR 179 lanes, measured 2026-10-12.
///
/// A source or reason not listed keeps its label (a rounded restatement, a print whose
/// traded value is present).
pub const TURNOVER_ABSENT_DAILY: [(&str, &str, TurnoverAbsentHolds); 7] = [
    (
        "yfinance_adjusted_history",
        "TURNOVER_ABSENT",
        TurnoverAbsentHolds::Every,
    ),
    (
        "tiingo_eod",
        "TURNOVER_ABSENT",
        TurnoverAbsentHolds::FirstStatement,
    ),
    (
        "krx_daily_history",
        "SERIES_GAP_LABEL",
        TurnoverAbsentHolds::Every,
    ),
    (
        "krx_kis_fallback_daily_history",
        "SERIES_GAP_LABEL",
        TurnoverAbsentHolds::Every,
    ),
    (
        "kis_daily@membership=*_daily_history",
        "SERIES_GAP_LABEL",
        TurnoverAbsentHolds::Every,
    ),
    (
        "kis_daily_history",
        "SERIES_GAP_LABEL",
        TurnoverAbsentHolds::Every,
    ),
    (
        "kis_us_daily_history",
        "SERIES_GAP_LABEL",
        TurnoverAbsentHolds::Every,
    ),
];

/// Whether a [`TURNOVER_ABSENT_DAILY`] entry names `source_id`: equal, or — an entry with one
/// `*` — the text before it a prefix and the text after it a suffix (a membership date).
fn source_matches(entry: &str, source_id: &str) -> bool {
    match entry.split_once('*') {
        None => entry == source_id,
        Some((prefix, suffix)) => {
            source_id.len() >= prefix.len() + suffix.len()
                && source_id.starts_with(prefix)
                && source_id.ends_with(suffix)
        }
    }
}

/// The quality of a daily row's prices and volume — what a fact computed from them alone
/// reads (ATR, the mean volume, the breakout detectors, the key levels and zones): a row
/// whose `DEGRADED` is [`TURNOVER_ABSENT_DAILY`]'s, its traded value indeed absent, is
/// `HEALTHY` for them. Its traded value stays absent — never invented — so a fact that
/// needs one still has none (unknown, as before). Every other row keeps its label.
///
/// `superseded_source` = the source of the bar's previous revision in the generation read
/// (`None` = no previous revision known: a later revision is then read as a possible
/// restatement and keeps its label).
pub fn daily_price_quality(
    source_id: &str,
    revision: u32,
    label: Quality,
    turnover: Option<i64>,
    superseded_source: Option<&str>,
) -> Quality {
    let first_statement =
        revision == 0 || superseded_source.is_some_and(|source| MIGRATED_SOURCES.contains(&source));
    let turnover_absent_only = label == Quality::Degraded
        && turnover.is_none()
        && TURNOVER_ABSENT_DAILY.iter().any(|(source, _, holds)| {
            source_matches(source, source_id)
                && match holds {
                    TurnoverAbsentHolds::Every => true,
                    TurnoverAbsentHolds::FirstStatement => first_statement,
                }
        });
    if turnover_absent_only {
        Quality::Healthy
    } else {
        label
    }
}

/// How long after a session's regular close a daily bar of a [`PROVISIONAL_DAILY`] source is
/// final: 15 hours — a US close at 16:00 ET is final from 07:00 ET the next day.
///
/// Measured 2026-10-21..26 (KIS `HHDFS76240000`, `kis_overseas_dailyprice`): a bar fetched at
/// 18:00–18:30 ET (07:00 / 07:15 KST, mid after-hours) still counts extended-session prints —
/// 8,759 of 14,866 symbol-days differed from the 07:20 ET fetch (20:20 KST under EDT), 3,487
/// of them by more than 100 bp; on 10-26 the early high exceeded the final in 539 names and
/// the early low was below it in 626 — while the 07:20 ET fetch is the regular-session bar: the
/// next evening's 18:15 ET fetch re-observed it unchanged for all but one name a session
/// (10-19..10-23, ~5,600 names each; lake generation 645). The earliest fetch proven final is
/// 07:20 ET; 07:00 ET (close + 15 h) is the rule, before every scheduled final fetch and after
/// every provisional one.
pub const DAILY_FINAL_AFTER_CLOSE_NS: i64 = 15 * 3_600_000_000_000;

/// The daily sources whose bar fetched before the session's close + [`DAILY_FINAL_AFTER_CLOSE_NS`]
/// is provisional, by market: the ingest writes such a row `DEGRADED`
/// (`python/stockbot_io/normalize/bars.py` `daily_quality`), never `HEALTHY`. KR is not here —
/// its D1 rule is the source's own (the KRX board is published the next morning; the KIS index
/// day is not collected before 18:30 KST, SB-66).
pub const PROVISIONAL_DAILY: [(&str, MarketId); 1] = [("kis_overseas_dailyprice", MarketId::Us)];

/// Whether a daily row is a provisional statement of its session's bar: a
/// [`PROVISIONAL_DAILY`] source of `market`, labelled `DEGRADED` by its ingest and received
/// (`pit_available_at_ns`) before `session_end_ns` + [`DAILY_FINAL_AFTER_CLOSE_NS`].
///
/// The label is what the ingest decided; the clock tells that `DEGRADED` apart from the
/// source's other one (`tamt` absent), which a fetch after the final instant still carries. A
/// row `HEALTHY` before the rule existed (2026-10-27) stays a row: history is not re-read. The
/// final fetch of a provisional bar always lands as the next revision — its `HEALTHY` differs
/// from the provisional `DEGRADED` even when the prices are the same
/// (`bars_ingest::merge`: quality is a value).
pub fn daily_provisional(
    source_id: &str,
    market: MarketId,
    label: Quality,
    pit_available_at_ns: i64,
    session_end_ns: i64,
) -> bool {
    label == Quality::Degraded
        && PROVISIONAL_DAILY
            .iter()
            .any(|(source, of)| *of == market && *source == source_id)
        && pit_available_at_ns < session_end_ns.saturating_add(DAILY_FINAL_AFTER_CLOSE_NS)
}

// ── sessions ─────────────────────────────────────────────────────────────────

/// The trading session a minute row belongs to (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MinuteSession {
    /// Before the regular open.
    Pre,
    /// Regular open to the close minute, the close minute included.
    Regular,
    /// After the close minute, before 20:00.
    After,
}

impl MinuteSession {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            MinuteSession::Pre => "PRE",
            MinuteSession::Regular => "REGULAR",
            MinuteSession::After => "AFTER",
        }
    }

    /// Is it outside the regular session?
    pub const fn is_extended(self) -> bool {
        !matches!(self, MinuteSession::Regular)
    }
}

/// `(pre-open, regular open, after close)` of `market` (module doc table).
const fn bounds(market: MarketId) -> (LocalMinute, LocalMinute, LocalMinute) {
    match market {
        MarketId::Kr => (KR_NXT_PRE_OPEN, KR_CONTINUOUS_OPEN, KR_NXT_AFTER_CLOSE),
        MarketId::Us => (US_PRE_OPEN, US_REGULAR_OPEN, US_AFTER_CLOSE),
    }
}

/// The standard close of `market` (`early_close`: US 13:00).
pub const fn standard_close(market: MarketId, early_close: bool) -> LocalMinute {
    match (market, early_close) {
        (MarketId::Kr, _) => KR_SESSION_COMPLETE,
        (MarketId::Us, false) => US_REGULAR_CLOSE,
        (MarketId::Us, true) => US_EARLY_CLOSE,
    }
}

/// The session of a minute starting `start_s` seconds after local midnight,
/// on a day whose regular session closes at `close` (the calendar's — US
/// 16:00 or 13:00, KR 15:30 or a dated exception). `None` outside every
/// session (before the pre-open, from 20:00).
pub fn minute_session(market: MarketId, start_s: u32, close: LocalMinute) -> Option<MinuteSession> {
    let (pre, open, after_close) = bounds(market);
    let at = |minute: LocalMinute| u32::from(minute.minutes_since_midnight()) * 60;
    if start_s < at(pre) || start_s >= at(after_close) {
        None
    } else if start_s < at(open) {
        Some(MinuteSession::Pre)
    } else if start_s <= at(close) {
        Some(MinuteSession::Regular)
    } else {
        Some(MinuteSession::After)
    }
}

/// [`minute_session`] of an extended-session row whose day's close is not at
/// hand: `PRE` before the regular open (which no early close moves), `AFTER`
/// from it. Only for rows already known to be outside the regular session —
/// the `bars_ext` dataset holds nothing else.
pub fn extended_session_of(market: MarketId, start_s: u32) -> MinuteSession {
    let (_, open, _) = bounds(market);
    if start_s < u32::from(open.minutes_since_midnight()) * 60 {
        MinuteSession::Pre
    } else {
        MinuteSession::After
    }
}

// ── day volume by session ────────────────────────────────────────────────────

/// Which part of an instrument-day's minute volume to sum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VolumeScope {
    /// The regular-session minutes (`bars/…/tf=M1`), the close minute included.
    Regular,
    /// The pre- and after-market minutes (`bars_ext/…/tf=M1`).
    Extended,
    /// Both.
    FullDay,
}

impl VolumeScope {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            VolumeScope::Regular => "REGULAR",
            VolumeScope::Extended => "EXTENDED",
            VolumeScope::FullDay => "FULL_DAY",
        }
    }

    /// Parses [`VolumeScope::code`].
    pub fn from_code(code: &str) -> Option<VolumeScope> {
        match code {
            "REGULAR" => Some(VolumeScope::Regular),
            "EXTENDED" => Some(VolumeScope::Extended),
            "FULL_DAY" => Some(VolumeScope::FullDay),
            _ => None,
        }
    }
}

/// The columns the day volume reads from one minute row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinuteVolumeRow<'a> {
    /// `instrument_id`.
    pub instrument_id: &'a str,
    /// `ts_ns` — the minute's start.
    pub ts_ns: i64,
    /// `volume`.
    pub volume: i64,
    /// `revision`.
    pub revision: i64,
}

/// One partition's rows and what it states about the instruments without one.
#[derive(Clone, Copy, Debug)]
pub struct VolumePartition<'a> {
    /// Its committed rows (every revision).
    pub rows: &'a [MinuteVolumeRow<'a>],
    /// Instruments the writer fetched whole for the day and found no print for
    /// (`bar-status:M1:<date>:NO_TRADE:<id>`): known zero, not unknown.
    pub no_trade: &'a BTreeSet<String>,
}

/// One instrument-day's minute volume, by session. `None` = not known (no
/// committed partition holds it), never `0`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DayVolume {
    /// Σ regular-session minute volume.
    pub regular: Option<i64>,
    /// Σ pre-market minute volume.
    pub pre: Option<i64>,
    /// Σ after-market minute volume.
    pub after: Option<i64>,
    /// Regular-session minutes with a row.
    pub regular_minutes: u32,
    /// Extended-session minutes with a row.
    pub extended_minutes: u32,
}

impl DayVolume {
    /// The volume of `scope`; `None` when a part it needs is unknown or the
    /// sum leaves `i64`.
    pub fn volume(&self, scope: VolumeScope) -> Option<i64> {
        match scope {
            VolumeScope::Regular => self.regular,
            VolumeScope::Extended => self.pre?.checked_add(self.after?),
            VolumeScope::FullDay => self
                .regular?
                .checked_add(self.pre?)?
                .checked_add(self.after?),
        }
    }
}

/// The latest revision of every `(instrument, ts_ns)` of `rows`, by instrument
/// then start (the highest revision; of equal revisions the first read, the
/// lake's read-order rule).
fn latest<'a>(rows: &[MinuteVolumeRow<'a>]) -> BTreeMap<&'a str, BTreeMap<i64, (i64, i64)>> {
    let mut out: BTreeMap<&str, BTreeMap<i64, (i64, i64)>> = BTreeMap::new();
    for row in rows {
        let slot = out.entry(row.instrument_id).or_default();
        match slot.get(&row.ts_ns) {
            Some((revision, _)) if *revision >= row.revision => {}
            _ => {
                slot.insert(row.ts_ns, (row.revision, row.volume));
            }
        }
    }
    out
}

/// Per instrument, the minute volume of one market-day by session, from the
/// regular partition (`bars/…/tf=M1`, `None` = not committed) and the
/// extended one (`bars_ext/…/tf=M1`, `None` = not committed). `day_start_ns`
/// is the market-local midnight of the day (the session of an extended row is
/// [`extended_session_of`] its local start).
///
/// Known parts: the regular volume of an instrument with a regular row; both
/// extended volumes of an instrument with an extended row or a `NO_TRADE`
/// status in a committed extended partition (a writer stores an
/// instrument-day's extended minutes only once every extended session of it
/// was received whole). Everything else is `None`. Instruments = every one
/// any input names.
pub fn day_volumes(
    market: MarketId,
    day_start_ns: i64,
    regular: Option<VolumePartition<'_>>,
    extended: Option<VolumePartition<'_>>,
) -> BTreeMap<String, DayVolume> {
    let mut out: HashMap<String, DayVolume> = HashMap::new();
    if let Some(part) = regular {
        for (instrument, minutes) in latest(part.rows) {
            let day = out.entry(instrument.to_string()).or_default();
            day.regular = minutes
                .values()
                .try_fold(0i64, |sum, (_, volume)| sum.checked_add(*volume));
            day.regular_minutes = u32::try_from(minutes.len()).unwrap_or(u32::MAX);
        }
    }
    if let Some(part) = extended {
        for instrument in part.no_trade {
            let day = out.entry(instrument.clone()).or_default();
            day.pre = Some(0);
            day.after = Some(0);
        }
        for (instrument, minutes) in latest(part.rows) {
            let day = out.entry(instrument.to_string()).or_default();
            let (mut pre, mut after) = (Some(0i64), Some(0i64));
            for (ts_ns, (_, volume)) in &minutes {
                let start_s = u32::try_from((ts_ns - day_start_ns).div_euclid(1_000_000_000))
                    .unwrap_or(u32::MAX);
                let slot = match extended_session_of(market, start_s) {
                    MinuteSession::Pre => &mut pre,
                    _ => &mut after,
                };
                *slot = slot.and_then(|sum| sum.checked_add(*volume));
            }
            day.pre = pre;
            day.after = after;
            day.extended_minutes = u32::try_from(minutes.len()).unwrap_or(u32::MAX);
        }
    }
    out.into_iter().collect()
}

// ── the kernels' regular-session day (KR) ────────────────────────────────────

/// The KR daily volume the setup and screen kernels read, and its rule version (bump on any
/// change of a source, an order or a date).
///
/// Since 2026-09-14 the KRX daily bar (`krx_openapi`, and KIS's `kis_daily` with it) counts the
/// KRX after-market — 16:00–20:00 continuous matching, which replaced the 16:00–18:00
/// single-price market (KRX press release 2026-09-09, `calendar::session` `KR_NXT_AFTER_CLOSE`).
/// Measured 2026-10-12 (33, lake 2026-08-20..10-08, per instrument-day, daily ÷ Σ regular
/// minutes): before it median 1.0007 · p90 1.015 · p99 1.27; from it 1.034 · 1.137 · 1.79, the
/// excess equal to the `bars_ext` after-market minutes (median ratio 1.000–1.007). Owner
/// decision 2026-10-12 15:1x: the kernels read the regular session only — one basis with the
/// intraday RVOL and with the history before the change, and no same-day close verdict reads the
/// evening's prints.
///
/// **Regular** here is the `bars/…/tf=M1` rows, 09:00–15:30 with both auctions
/// ([`VolumeScope::Regular`]) — the definition the daily bar had before the change. It is not
/// the RVOL baseline's continuous-matching total (`stock-host` `regular_sessions`,
/// `stock_data::intraday::regular_session_totals`, auctions excluded).
pub const KR_KERNEL_DAY_RULE: &str = "kr-kernel-day.2026-10-12.1";

/// The first KR session whose KRX daily bar counts the KRX after-market
/// (`stock_domain::canonical::KRX_AFTER_MARKET_FIRST_SESSION`).
pub fn krx_after_market_first_session() -> chrono::NaiveDate {
    chrono::NaiveDate::parse_from_str(
        stock_domain::canonical::KRX_AFTER_MARKET_FIRST_SESSION,
        "%Y-%m-%d",
    )
    .expect("an ISO date")
}

/// Where a kernel day's volume came from ([`kr_kernel_day`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KernelDaySource {
    /// A session before [`krx_after_market_first_session`]: the daily bar's own volume, as every
    /// reading before the change had it (it counts the old after-hours markets, 15:40–16:00
    /// closing price and 16:00–18:00 single price — median 0.07 % of the day, more in the tail).
    PreAfterMarket,
    /// Σ the regular-session minutes.
    RegularMinutes,
    /// The daily bar less Σ the after-close minutes (`bars_ext`): only where no regular minute is
    /// committed. An upper bound of the regular session — a missing after-market minute, or a
    /// print the minutes do not carry (the 15:40–16:00 closing-price market), stays in it.
    DailyLessAfter,
}

impl KernelDaySource {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            KernelDaySource::PreAfterMarket => "PRE_AFTER_MARKET",
            KernelDaySource::RegularMinutes => "REGULAR_MINUTES",
            KernelDaySource::DailyLessAfter => "DAILY_LESS_AFTER",
        }
    }

    /// Parses [`KernelDaySource::code`].
    pub fn from_code(code: &str) -> Option<KernelDaySource> {
        match code {
            "PRE_AFTER_MARKET" => Some(KernelDaySource::PreAfterMarket),
            "REGULAR_MINUTES" => Some(KernelDaySource::RegularMinutes),
            "DAILY_LESS_AFTER" => Some(KernelDaySource::DailyLessAfter),
            _ => None,
        }
    }
}

/// One KR instrument-day's volume as the kernels read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelDay {
    /// Shares.
    pub volume: i64,
    pub source: KernelDaySource,
    /// Σ regular + Σ after-close minutes − the daily volume, when the minutes of both parts are
    /// known: how far the parts miss the daily bar (0 = exact; measured 2026-10-12: exact 39 %,
    /// within 0.1 % 64 %, within 1 % 82 %). Negative = minutes the day has that are not
    /// committed, or a print the minutes never carry. A statement beside the volume, not a
    /// correction of it.
    pub gap: Option<i64>,
}

/// The kernels' volume of one KR instrument-day (module doc at [`KR_KERNEL_DAY_RULE`]):
/// before [`krx_after_market_first_session`] the daily volume as it is; from it Σ the regular
/// minutes when committed, else the daily volume less Σ the after-close minutes when those are
/// known, else `None` — unknown, never the daily volume and never `0`. `minutes` = the day's
/// [`day_volumes`] entry of the instrument (`None` = no minute partition names it).
/// `daily_volume` = `None` before the daily bar is committed (the evening write): only the regular
/// minutes can state the day then. A negative daily volume, or one the after-close minutes
/// exceed, is `None`.
pub fn kr_kernel_day(
    session: chrono::NaiveDate,
    daily_volume: Option<i64>,
    minutes: Option<&DayVolume>,
) -> Option<KernelDay> {
    if daily_volume.is_some_and(|volume| volume < 0) {
        return None;
    }
    if session < krx_after_market_first_session() {
        return daily_volume.map(|volume| KernelDay {
            volume,
            source: KernelDaySource::PreAfterMarket,
            gap: None,
        });
    }
    let regular = minutes.and_then(|day| day.regular);
    let after = minutes.and_then(|day| day.after);
    if let Some(volume) = regular {
        let gap = after
            .and_then(|after| volume.checked_add(after))
            .zip(daily_volume)
            .and_then(|(parts, daily)| parts.checked_sub(daily));
        return Some(KernelDay {
            volume,
            source: KernelDaySource::RegularMinutes,
            gap,
        });
    }
    let volume = daily_volume?.checked_sub(after?)?;
    (volume >= 0).then_some(KernelDay {
        volume,
        source: KernelDaySource::DailyLessAfter,
        gap: None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_daily_row_degraded_only_for_its_absent_traded_value_is_healthy_for_its_prices() {
        use super::daily_price_quality as q;
        // The migrated yfinance history, any revision; the Tiingo backfill's first statement.
        assert_eq!(
            q(
                "yfinance_adjusted_history",
                0,
                Quality::Degraded,
                None,
                None
            ),
            Quality::Healthy
        );
        assert_eq!(
            q("tiingo_eod", 0, Quality::Degraded, None, None),
            Quality::Healthy
        );
        // A Tiingo restatement may be a rounded one: kept — over its own row, or when the
        // previous revision is not known.
        assert_eq!(
            q("tiingo_eod", 1, Quality::Degraded, None, Some("tiingo_eod")),
            Quality::Degraded
        );
        assert_eq!(
            q("tiingo_eod", 1, Quality::Degraded, None, None),
            Quality::Degraded
        );
        // SB-9: C0's print over a migrated provider row is the print's first statement.
        assert_eq!(
            q(
                "tiingo_eod",
                1,
                Quality::Degraded,
                None,
                Some("yfinance_adjusted_history")
            ),
            Quality::Healthy
        );
        assert_eq!(
            q(
                "tiingo_eod",
                1,
                Quality::Degraded,
                None,
                Some("kis_us_daily_history")
            ),
            Quality::Healthy
        );
        // A rounded restatement of that print stays a restatement.
        assert_eq!(
            q("tiingo_eod", 2, Quality::Degraded, None, Some("tiingo_eod")),
            Quality::Degraded
        );
        // A traded value present: the label says something else — kept.
        assert_eq!(
            q(
                "yfinance_adjusted_history",
                0,
                Quality::Degraded,
                Some(1),
                None
            ),
            Quality::Degraded
        );
        assert_eq!(
            q(
                "tiingo_eod",
                1,
                Quality::Degraded,
                Some(1),
                Some("yfinance_adjusted_history")
            ),
            Quality::Degraded
        );
        // SB-32: a migrated chart series' gap label, every revision — healthy prices; with a
        // traded value present the label says something else and is kept.
        for source in [
            "krx_daily_history",
            "krx_kis_fallback_daily_history",
            "kis_daily@membership=20260904_daily_history",
            "kis_daily_history",
            "kis_us_daily_history",
        ] {
            assert_eq!(
                q(source, 0, Quality::Degraded, None, None),
                Quality::Healthy,
                "{source}"
            );
            assert_eq!(
                q(source, 0, Quality::Degraded, Some(1), None),
                Quality::Degraded,
                "{source}"
            );
        }
        // Any membership date of the KIS chart series; not another source sharing a prefix.
        assert_eq!(
            q(
                "kis_daily@membership=20261001_daily_history",
                0,
                Quality::Degraded,
                None,
                None
            ),
            Quality::Healthy
        );
        assert_eq!(
            q(
                "kis_daily@membership=20261001_minute",
                0,
                Quality::Degraded,
                None,
                None
            ),
            Quality::Degraded
        );
        // Another source, another label: kept.
        assert_eq!(
            q("legacy_kis_adjusted", 0, Quality::Degraded, None, None),
            Quality::Degraded
        );
        assert_eq!(
            q("krx_openapi", 0, Quality::Degraded, None, None),
            Quality::Degraded
        );
        assert_eq!(
            q("yfinance_adjusted_history", 0, Quality::Stale, None, None),
            Quality::Stale
        );
        assert_eq!(
            q(
                "kis_overseas_dailyprice",
                0,
                Quality::Healthy,
                Some(5),
                None
            ),
            Quality::Healthy
        );
    }

    use super::*;

    fn day(y: i32, m: u32, d: u32) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn minutes(regular: Option<i64>, after: Option<i64>) -> DayVolume {
        DayVolume {
            regular,
            pre: after.map(|_| 0),
            after,
            regular_minutes: regular.map_or(0, |_| 381),
            extended_minutes: after.map_or(0, |_| 12),
        }
    }

    /// Before 2026-09-14 the daily bar is the kernels' day, whatever the minutes say — the
    /// history the kernels read before the change stays exactly as it was.
    #[test]
    fn a_session_before_the_after_market_keeps_the_daily_volume() {
        assert_eq!(krx_after_market_first_session(), day(2026, 9, 14));
        let kept = KernelDay {
            volume: 1_000,
            source: KernelDaySource::PreAfterMarket,
            gap: None,
        };
        assert_eq!(
            kr_kernel_day(day(2026, 9, 11), Some(1_000), None),
            Some(kept)
        );
        assert_eq!(
            kr_kernel_day(
                day(2026, 9, 11),
                Some(1_000),
                Some(&minutes(Some(900), Some(50)))
            ),
            Some(kept)
        );
        assert_eq!(
            kr_kernel_day(day(2021, 1, 4), Some(0), None).map(|d| d.volume),
            Some(0)
        );
    }

    /// From 2026-09-14: the regular minutes first, with the parts' gap beside them; the daily
    /// less the after-close minutes only without a regular minute; unknown otherwise.
    #[test]
    fn from_the_after_market_the_regular_minutes_then_the_daily_less_after() {
        let on = day(2026, 9, 14);
        // 1,034 daily = 1,000 regular + 34 after-market: the measured median day, exact.
        assert_eq!(
            kr_kernel_day(on, Some(1_034), Some(&minutes(Some(1_000), Some(34)))),
            Some(KernelDay {
                volume: 1_000,
                source: KernelDaySource::RegularMinutes,
                gap: Some(0),
            })
        );
        // A block trade in the daily the minutes never carry: the gap says so, the volume stays.
        assert_eq!(
            kr_kernel_day(on, Some(5_000), Some(&minutes(Some(1_000), Some(34)))),
            Some(KernelDay {
                volume: 1_000,
                source: KernelDaySource::RegularMinutes,
                gap: Some(-3_966),
            })
        );
        // Regular minutes without a committed extended part: no gap.
        assert_eq!(
            kr_kernel_day(on, Some(1_034), Some(&minutes(Some(1_000), None))).map(|d| d.gap),
            Some(None)
        );
        // No regular minute: the daily less the after-close minutes.
        assert_eq!(
            kr_kernel_day(on, Some(1_034), Some(&minutes(None, Some(34)))),
            Some(KernelDay {
                volume: 1_000,
                source: KernelDaySource::DailyLessAfter,
                gap: None,
            })
        );
        // Neither part, no minutes at all, after-close over the daily, a negative daily: unknown.
        assert_eq!(
            kr_kernel_day(on, Some(1_034), Some(&minutes(None, None))),
            None
        );
        assert_eq!(kr_kernel_day(on, Some(1_034), None), None);
        assert_eq!(
            kr_kernel_day(on, Some(10), Some(&minutes(None, Some(34)))),
            None
        );
        assert_eq!(kr_kernel_day(on, Some(-1), None), None);
    }

    /// The evening write, before the daily bar is committed: the regular minutes alone state the
    /// day (no gap to state); nothing else can — the daily less the after-close minutes needs the
    /// daily, and a session before the change is the daily itself.
    #[test]
    fn without_the_daily_bar_only_the_regular_minutes_state_the_day() {
        let on = day(2026, 10, 12);
        assert_eq!(
            kr_kernel_day(on, None, Some(&minutes(Some(1_000), Some(34)))),
            Some(KernelDay {
                volume: 1_000,
                source: KernelDaySource::RegularMinutes,
                gap: None,
            })
        );
        assert_eq!(
            kr_kernel_day(on, None, Some(&minutes(None, Some(34)))),
            None
        );
        assert_eq!(kr_kernel_day(day(2026, 9, 11), None, None), None);
    }

    /// The derivation codes are the dataset's (`regular_session_values.v1`).
    #[test]
    fn the_kernel_day_sources_are_the_datasets_derivations() {
        let all = [
            KernelDaySource::PreAfterMarket,
            KernelDaySource::RegularMinutes,
            KernelDaySource::DailyLessAfter,
        ];
        assert_eq!(
            all.map(KernelDaySource::code),
            stock_domain::canonical::REGULAR_SESSION_DERIVATIONS
        );
        for source in all {
            assert_eq!(KernelDaySource::from_code(source.code()), Some(source));
        }
        assert_eq!(KernelDaySource::from_code("DAILY"), None);
    }

    fn hms(h: u32, m: u32, s: u32) -> u32 {
        h * 3600 + m * 60 + s
    }

    #[test]
    fn the_us_close_minute_is_regular_and_the_next_is_after() {
        let close = standard_close(MarketId::Us, false);
        let at = |h, m, s| minute_session(MarketId::Us, hms(h, m, s), close);
        assert_eq!(at(3, 59, 0), None);
        assert_eq!(at(4, 0, 0), Some(MinuteSession::Pre));
        assert_eq!(at(9, 29, 0), Some(MinuteSession::Pre));
        assert_eq!(at(9, 30, 0), Some(MinuteSession::Regular));
        assert_eq!(at(15, 59, 0), Some(MinuteSession::Regular));
        assert_eq!(at(16, 0, 0), Some(MinuteSession::Regular));
        assert_eq!(at(16, 1, 0), Some(MinuteSession::After));
        assert_eq!(at(19, 59, 0), Some(MinuteSession::After));
        assert_eq!(at(20, 0, 0), None);
    }

    #[test]
    fn an_early_close_moves_only_the_close_minute() {
        let close = standard_close(MarketId::Us, true);
        let at = |h, m| minute_session(MarketId::Us, hms(h, m, 0), close);
        assert_eq!(at(12, 59), Some(MinuteSession::Regular));
        assert_eq!(at(13, 0), Some(MinuteSession::Regular));
        assert_eq!(at(13, 1), Some(MinuteSession::After));
        assert_eq!(at(15, 59), Some(MinuteSession::After));
        assert_eq!(at(16, 0), Some(MinuteSession::After));
        assert_eq!(at(9, 29), Some(MinuteSession::Pre));
    }

    #[test]
    fn kr_closing_auction_is_regular_and_the_after_market_is_after() {
        let close = standard_close(MarketId::Kr, false);
        let at = |h, m| minute_session(MarketId::Kr, hms(h, m, 0), close);
        assert_eq!(at(7, 59), None);
        assert_eq!(at(8, 30), Some(MinuteSession::Pre));
        assert_eq!(at(9, 0), Some(MinuteSession::Regular));
        assert_eq!(at(15, 30), Some(MinuteSession::Regular));
        assert_eq!(at(15, 31), Some(MinuteSession::After));
        assert_eq!(at(18, 0), Some(MinuteSession::After));
        assert_eq!(at(19, 59), Some(MinuteSession::After));
        assert_eq!(at(20, 0), None);
    }

    #[test]
    fn the_quality_rule_reads_the_values_not_the_label() {
        // 100 shares in a bar of 10.0000..10.5000 (scale 4): turnover 1,020.0000.
        let (low, high) = (100_000, 105_000);
        assert_eq!(
            kis_minute_quality(low, high, 100, Some(10_200_000)),
            Quality::Healthy
        );
        assert_eq!(kis_minute_quality(low, high, 100, None), Quality::Degraded);
        // Average 10.6 > high.
        assert_eq!(
            kis_minute_quality(low, high, 100, Some(10_600_000)),
            Quality::Degraded
        );
        // Bounds inclusive.
        assert_eq!(
            kis_minute_quality(low, high, 100, Some(10_000_000)),
            Quality::Healthy
        );
        assert_eq!(
            kis_minute_quality(low, high, 100, Some(10_500_000)),
            Quality::Healthy
        );
        for source in [KIS_REST_SOURCE_ID, KIS_US_MINUTE_HISTORY_SOURCE_ID] {
            // An old blanket-DEGRADED row with a valid turnover reads HEALTHY …
            assert_eq!(
                effective_bar_quality(
                    MarketId::Us,
                    source,
                    Quality::Degraded,
                    low,
                    high,
                    100,
                    Some(10_200_000)
                ),
                Quality::Healthy
            );
            // … one without is the traded value's gap, not the prices' (lead 46 2026-10-13):
            // HEALTHY prices, the turnover MISSING and none taken; a new label changes nothing.
            assert_eq!(
                effective_bar_quality(
                    MarketId::Us,
                    source,
                    Quality::Degraded,
                    low,
                    high,
                    100,
                    None
                ),
                Quality::Healthy
            );
            assert_eq!(
                turnover_state(MarketId::Us, source, low, high, 100, None),
                TurnoverState::Missing
            );
            // A turnover that contradicts the bar keeps the cross-check: DEGRADED, and a reader
            // takes no turnover of it.
            assert_eq!(
                effective_bar_quality(
                    MarketId::Us,
                    source,
                    Quality::Healthy,
                    low,
                    high,
                    100,
                    Some(20_000_000)
                ),
                Quality::Degraded
            );
            assert_eq!(
                turnover_state(MarketId::Us, source, low, high, 100, Some(20_000_000)),
                TurnoverState::OutOfTolerance
            );
            assert_eq!(
                trusted_turnover(MarketId::Us, source, low, high, 100, Some(20_000_000)),
                None
            );
            assert_eq!(
                trusted_turnover(MarketId::Us, source, low, high, 100, Some(10_200_000)),
                Some(10_200_000)
            );
            assert_eq!(
                effective_bar_quality(MarketId::Us, source, Quality::Healthy, low, high, 100, None),
                Quality::Healthy
            );
            // A label outside the pair is not touched.
            assert_eq!(
                effective_bar_quality(
                    MarketId::Us,
                    source,
                    Quality::Stale,
                    low,
                    high,
                    100,
                    Some(10_200_000)
                ),
                Quality::Stale
            );
        }
        // KR's minute history and REST tape (2026-10-26): a minute their writers left without a
        // turnover (`DEGRADED`, the 09:00 opening-auction minute) reads HEALTHY prices with the
        // turnover MISSING; a turnover that contradicts the bar still reads DEGRADED — the exact
        // check.
        for kr in [KIS_KR_MINUTE_HISTORY_SOURCE_ID, KIS_REST_SOURCE_ID] {
            assert_eq!(
                effective_bar_quality(MarketId::Kr, kr, Quality::Degraded, low, high, 100, None),
                Quality::Healthy
            );
            assert_eq!(
                turnover_state(MarketId::Kr, kr, low, high, 100, None),
                TurnoverState::Missing
            );
            assert_eq!(
                effective_bar_quality(
                    MarketId::Kr,
                    kr,
                    Quality::Healthy,
                    low,
                    high,
                    100,
                    Some(20_000_000)
                ),
                Quality::Degraded
            );
            assert_eq!(turnover_tolerance(MarketId::Kr, kr), 0);
        }
        // The websocket's labels and KR's NXT tape's pass through.
        for (market, source) in [
            (MarketId::Us, KIS_WS_SOURCE_ID),
            (MarketId::Kr, KIS_WS_SOURCE_ID),
            (MarketId::Kr, KIS_REST_NX_SOURCE_ID),
        ] {
            assert_eq!(
                effective_bar_quality(
                    market,
                    source,
                    Quality::Degraded,
                    low,
                    high,
                    100,
                    Some(10_200_000)
                ),
                Quality::Degraded
            );
        }
    }

    #[test]
    fn the_basis_is_stated_per_market_and_source() {
        for source in [
            KIS_WS_SOURCE_ID,
            KIS_REST_SOURCE_ID,
            KIS_US_MINUTE_HISTORY_SOURCE_ID,
        ] {
            assert_eq!(
                volume_basis(MarketId::Us, source),
                Some(VolumeBasis::ExchangePrintsOnly)
            );
        }
        assert_eq!(
            volume_basis(MarketId::Us, KIS_US_DAILY_SOURCE_ID),
            Some(VolumeBasis::Consolidated)
        );
        // KR: KRX's prints only, NXT apart — a basis of its own, not the US one.
        for source in [
            KIS_WS_SOURCE_ID,
            KIS_REST_SOURCE_ID,
            KIS_KR_MINUTE_HISTORY_SOURCE_ID,
            KRX_DAILY_SOURCE_ID,
        ] {
            assert_eq!(
                volume_basis(MarketId::Kr, source),
                Some(VolumeBasis::KrxOnly)
            );
        }
        assert_eq!(
            volume_basis(MarketId::Kr, KIS_US_MINUTE_HISTORY_SOURCE_ID),
            None
        );
        assert_eq!(volume_basis(MarketId::Us, KRX_DAILY_SOURCE_ID), None);
        assert_eq!(volume_basis(MarketId::Us, "finra_cnms"), None);
        // The migrated KR daily series measured as krx_openapi (VOLUME_BASES doc), by family.
        assert_eq!(
            volume_basis(MarketId::Kr, "kis_daily@membership=20260918_daily_history"),
            Some(VolumeBasis::KrxOnly)
        );
        assert_eq!(
            volume_basis(MarketId::Kr, KRX_DAILY_HISTORY_SOURCE_ID),
            Some(VolumeBasis::KrxOnly)
        );
        assert_eq!(
            volume_basis(MarketId::Kr, "krx_kis_fallback_daily_history"),
            None
        );
        assert_eq!(volume_basis(MarketId::Kr, "kis_daily_history"), None);
        assert_eq!(volume_basis(MarketId::Us, "kis_daily@membership=x"), None);
        assert_eq!(kis_kr_division_basis("J"), Some(VolumeBasis::KrxOnly));
        assert_eq!(kis_kr_division_basis("UN"), Some(VolumeBasis::KrxAndNxt));
        assert_eq!(kis_kr_division_basis("NX"), Some(VolumeBasis::NxtOnly));
        assert_eq!(
            volume_basis(MarketId::Kr, KIS_REST_NX_SOURCE_ID),
            Some(VolumeBasis::NxtOnly)
        );
        assert_eq!(kis_kr_division_basis("ZZ"), None);
        assert_eq!(VolumeBasis::NxtOnly.code(), "NXT_ONLY");
        assert_eq!(VolumeBasis::KrxOnly.code(), "KRX_ONLY");
        assert_eq!(VolumeBasis::KrxAndNxt.code(), "KRX_AND_NXT");
    }

    #[test]
    fn the_three_scopes_sum_consistently() {
        const S: i64 = 1_000_000_000;
        let midnight = 1_000 * 86_400 * S;
        let at = |h: i64, m: i64| midnight + (h * 3600 + m * 60) * S;
        let regular = [
            MinuteVolumeRow {
                instrument_id: "AAPL",
                ts_ns: at(15, 59),
                volume: 500,
                revision: 0,
            },
            // A correction: revision 1 replaces 0.
            MinuteVolumeRow {
                instrument_id: "AAPL",
                ts_ns: at(16, 0),
                volume: 8_000,
                revision: 0,
            },
            MinuteVolumeRow {
                instrument_id: "AAPL",
                ts_ns: at(16, 0),
                volume: 7_981,
                revision: 1,
            },
            MinuteVolumeRow {
                instrument_id: "MSFT",
                ts_ns: at(10, 0),
                volume: 10,
                revision: 0,
            },
            MinuteVolumeRow {
                instrument_id: "QUIET",
                ts_ns: at(10, 0),
                volume: 3,
                revision: 0,
            },
        ];
        let extended = [
            MinuteVolumeRow {
                instrument_id: "AAPL",
                ts_ns: at(4, 0),
                volume: 7,
                revision: 0,
            },
            MinuteVolumeRow {
                instrument_id: "AAPL",
                ts_ns: at(16, 1),
                volume: 13,
                revision: 0,
            },
            MinuteVolumeRow {
                instrument_id: "AAPL",
                ts_ns: at(19, 59),
                volume: 2,
                revision: 0,
            },
        ];
        let empty = BTreeSet::new();
        let quiet = BTreeSet::from(["QUIET".to_string()]);
        let days = day_volumes(
            MarketId::Us,
            midnight,
            Some(VolumePartition {
                rows: &regular,
                no_trade: &empty,
            }),
            Some(VolumePartition {
                rows: &extended,
                no_trade: &quiet,
            }),
        );
        let aapl = days["AAPL"];
        assert_eq!(aapl.regular, Some(8_481));
        assert_eq!((aapl.pre, aapl.after), (Some(7), Some(15)));
        assert_eq!(aapl.volume(VolumeScope::Extended), Some(22));
        assert_eq!(aapl.volume(VolumeScope::FullDay), Some(8_503));
        assert_eq!(
            aapl.volume(VolumeScope::FullDay),
            aapl.volume(VolumeScope::Regular)
                .zip(aapl.volume(VolumeScope::Extended))
                .map(|(r, e)| r + e)
        );
        // No extended row, no status: unknown, never 0.
        let msft = days["MSFT"];
        assert_eq!(msft.volume(VolumeScope::Regular), Some(10));
        assert_eq!(msft.volume(VolumeScope::Extended), None);
        assert_eq!(msft.volume(VolumeScope::FullDay), None);
        // Fetched whole, no extended print: a known zero.
        let quiet_day = days["QUIET"];
        assert_eq!(quiet_day.volume(VolumeScope::Extended), Some(0));
        assert_eq!(quiet_day.volume(VolumeScope::FullDay), Some(3));
        // Without the extended partition, nothing extended is known.
        let regular_only = day_volumes(
            MarketId::Us,
            midnight,
            Some(VolumePartition {
                rows: &regular,
                no_trade: &empty,
            }),
            None,
        );
        assert_eq!(regular_only["AAPL"].volume(VolumeScope::Extended), None);
        assert_eq!(
            regular_only["AAPL"].volume(VolumeScope::Regular),
            Some(8_481)
        );
    }

    /// 2026-10-08: the US minute history's whole-dollar turnover — one dollar either way for
    /// `kis_overseas_minute`, and (2026-10-13, lead 46) for the US REST tape reading the same
    /// `eamt`; KR keeps the exact check.
    #[test]
    fn the_us_minute_sources_tolerate_one_dollar_of_turnover_and_kr_does_not() {
        // A flat thin-name minute: 12.3456 (scale 4) × 7 shares = 86.4192 USD, stated as 86.
        let (price, volume) = (123_456, 7);
        let quality = |source: &str, turnover: i64| {
            effective_bar_quality(
                MarketId::Us,
                source,
                Quality::Degraded,
                price,
                price,
                volume,
                Some(turnover),
            )
        };
        let history = KIS_US_MINUTE_HISTORY_SOURCE_ID;
        assert_eq!(
            turnover_tolerance(MarketId::Us, history),
            10_000,
            "one dollar at scale 4"
        );
        assert_eq!(
            quality(history, 860_000),
            Quality::Healthy,
            "86 USD for 86.4192"
        );
        // Bounds: exactly a dollar either way is inside, one tick more is not.
        assert_eq!(quality(history, 854_192), Quality::Healthy);
        assert_eq!(quality(history, 854_191), Quality::Degraded);
        assert_eq!(quality(history, 874_192), Quality::Healthy);
        assert_eq!(quality(history, 874_193), Quality::Degraded);
        assert_eq!(
            quality(history, 840_000),
            Quality::Degraded,
            "2.42 USD off: not rounding"
        );
        // The US REST tape: the same dollar, the same bounds.
        assert_eq!(turnover_tolerance(MarketId::Us, KIS_REST_SOURCE_ID), 10_000);
        assert_eq!(quality(KIS_REST_SOURCE_ID, 860_000), Quality::Healthy);
        assert_eq!(quality(KIS_REST_SOURCE_ID, 854_191), Quality::Degraded);
        assert_eq!(quality(KIS_REST_SOURCE_ID, 840_000), Quality::Degraded);
        // KR keeps the exact check (not re-derived at all).
        assert_eq!(turnover_tolerance(MarketId::Kr, KIS_REST_SOURCE_ID), 0);
        assert_eq!(
            turnover_tolerance(MarketId::Kr, "kis_domestic_minute_history"),
            0
        );
        assert!(
            !turnover_within_bar(price, price, volume, 860_000),
            "the exact check is unchanged"
        );
    }
    #[test]
    fn a_us_daily_row_received_before_close_plus_fifteen_hours_is_provisional() {
        use super::{DAILY_FINAL_AFTER_CLOSE_NS, daily_provisional as provisional};
        use stock_domain::market::MarketId;
        use stock_domain::quality::Quality;
        // 2026-10-26 (EDT): close 16:00 ET = 20:00 UTC; final from 07:00 ET 10-27 = 11:00 UTC.
        let close = 1_793_044_800_000_000_000_i64;
        let final_at = close + DAILY_FINAL_AFTER_CLOSE_NS;
        assert_eq!(final_at, 1_793_098_800_000_000_000, "07:00 ET the next day");
        let kis = "kis_overseas_dailyprice";
        // 07:15 KST = 18:15 ET (mid after-hours): provisional.
        let early = close + 2 * 3_600_000_000_000 + 15 * 60_000_000_000;
        assert!(provisional(
            kis,
            MarketId::Us,
            Quality::Degraded,
            early,
            close
        ));
        // One nanosecond before the rule's instant still is; at it and the 20:20 KST pass not.
        assert!(provisional(
            kis,
            MarketId::Us,
            Quality::Degraded,
            final_at - 1,
            close
        ));
        assert!(!provisional(
            kis,
            MarketId::Us,
            Quality::Degraded,
            final_at,
            close
        ));
        let final_pass = final_at + 20 * 60_000_000_000;
        assert!(!provisional(
            kis,
            MarketId::Us,
            Quality::Degraded,
            final_pass,
            close
        ));
        // A HEALTHY label (history before the rule) is read as it was; KR and other sources
        // keep their own rules.
        assert!(!provisional(
            kis,
            MarketId::Us,
            Quality::Healthy,
            early,
            close
        ));
        assert!(!provisional(
            kis,
            MarketId::Kr,
            Quality::Degraded,
            early,
            close
        ));
        assert!(!provisional(
            "tiingo_eod",
            MarketId::Us,
            Quality::Degraded,
            early,
            close
        ));
    }
}
