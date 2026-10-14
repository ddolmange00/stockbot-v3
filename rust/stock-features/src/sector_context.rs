//! The sector context of an instrument against its sector's index (lead 46 2026-10-13, 정민님
//! "KR·US 같은 깊이"; rule [`SECTOR_CONTEXT_RULE`]) — one engine for every market, switched on by
//! the deployment's table (the host's `regime_basis.rs`, "Sector indexes"): US the Select Sector
//! SPDR of the NASDAQ screener sector, KR the KIS 업종 index of the `kis_sector_master` code (its
//! board's own). Each reading is a value as of the decision, or the exact cause it has none
//! (정민님 2026-10-13 04:1x) — never `0`, never "neutral", and never the members' cap-weighted mean
//! in its place inside a market whose table names an index.
//!
//! The feature layer's (FEAT-SCORE-READINGS ③, lead 2026-10-15): moved from the host's
//! `composition/derive_sector.rs`, the record rows and today's change of `sector_index.rs`, and
//! the runner's glue (`sector_pick`, `last_return_pct`, `sector_stamps`, `today_phase`) with every
//! rule and cause unchanged. What the host's books answer arrives as Sources (shapes agreed with
//! de 2026-10-15): the market's indexes, basis and today's index rows (`set_sector_indexes`, only
//! where the deployment has a table), the instrument's pick (`set_sector_pick`), its adjusted
//! series (`set_rs`), the market's calendar (`set_calendar`).
//!
//! # Score rows (weight priors rule `.6`, no new weight)
//!
//! Where the table names a sector index, the two existing rows read it (lead 46, decision A;
//! weight priors C04 — Moskowitz-Grinblatt's industry momentum is the industry portfolio's
//! return, which the index is and a sample of the runner's universe is not):
//!
//! | id | value | none when |
//! |---|---|---|
//! | `rs_3m_vs_sector_pp` | the instrument's `RS_SESSIONS`-session return − its sector index's over the same two session ends, %p (`score_geometry::rs_vs_market`'s window: the end is the latest of the instrument's last three sessions the index holds) | `D1_HISTORY_SHORT` · the pick's cause (below) · `SECTOR_BASIS_REFUSED` · `SECTOR_BASIS_SHORT` (number = the index bars held) · `SECTOR_BASIS_D1_MISSING` |
//! | `sector_rs_strength` | the rank of the index among the market's sector indexes by its [`SECTOR_RETURN_SESSIONS`]-session return − the market basis's, ending at the basis's latest session, as `1 − 2·(rank − 1)/(n − 1)` ∈ [−1, 1] (rank 1 = strongest; `stock_data::sector_rs::normalize_rank_strength`) | the pick's cause · `SECTOR_BASIS_REFUSED` · `SECTOR_BASIS_SHORT` · `SECTOR_BASIS_D1_MISSING` · `MARKET_BASIS_SHORT` · `MARKET_BASIS_STALE` · `MARKET_BASIS_REFUSED` · `SECTOR_RS_TOO_FEW_SECTORS` (number = the indexes ranked) |
//!
//! The pick's cause: `SECTOR_UNMAPPED` (the instrument has no sector, or KR no sector code),
//! `SECTOR_BASIS_NOT_DECLARED` (the market's table names no index), `SECTOR_BASIS_NOT_APPROVED`
//! (the owner has not approved the table), `SECTOR_BASIS_UNNAMED` (its sector is one the table
//! names no index for — US `Miscellaneous`).
//!
//! # Recorded only (no table row, weight 0)
//!
//! | stamp | value | none (`<stamp>_missing__<CODE>` = its number) |
//! |---|---|---|
//! | `sector_index_<id lower-cased>` | 1 — the index read | the pick's cause on `sector_index_missing__<CODE>` |
//! | `sector_trend_<bull\|sideways\|bear>` | 1 — `compute_trend_state` over the index's window ([`crate::regime_window::basis_regime_of`]: 420 days, the floor, the stale rule) | `SECTOR_BASIS_REFUSED` · `SECTOR_BASIS_SHORT` · `SECTOR_BASIS_STALE` · `SECTOR_TREND_UNDECIDED` (number = the window's bars) |
//! | `sector_index_vs_sma200_pct` | the index's latest close ÷ the mean of its last 200 closes − 1, %, ppm | `SECTOR_BASIS_SHORT` |
//! | `sector_vs_market_pp` | the index's `RS_SESSIONS`-session return − the market basis's over the same ends, %p, ppm | `SECTOR_BASIS_SHORT` · `MARKET_BASIS_D1_MISSING` |
//!
//! # The sector index's record rows (c2's SB-64 shape: `score_rec_<id>`)
//!
//! The instrument's sector index is the context's pick; the market it is read against is its
//! board's composite (KR `0001` KOSPI, `1001` KOSDAQ) or SPY (US) — [`market_index_of`].
//!
//! | id | value | none when |
//! |---|---|---|
//! | `sector_index_intraday_pct` | the index's change from the previous close, % (KIS `bstp_nmix_prdy_ctrt`, verbatim → number) | below |
//! | `sector_index_intraday_vs_market_pp` | the same − the board composite's, %p | below · `MARKET_INDEX_MISSING` · `MARKET_INDEX_STALE` |
//! | `sector_index_intraday_age_s` | the index row's age at the decision, s | `SECTOR_INDEX_MISSING` |
//! | `sector_index_intraday_advance_pct` | advancers ÷ (advancers + decliners + unchanged) of the index's members today, % | below · `SECTOR_INDEX_NO_MEMBERS` |
//! | `sector_index_intraday_limit_up` | the index's members at the upper limit | below |
//!
//! "Below" = the pick's cause, `SECTOR_INDEX_NO_SOURCE` (the runner reads no such dataset),
//! `SECTOR_INDEX_UNREADABLE` (the partition could not be read), `SECTOR_INDEX_MISSING` (no row of
//! the index today), `SECTOR_INDEX_STALE` (number = the row's age, s), `SECTOR_INDEX_VALUELESS`
//! (the answer carried no such value), `SECTOR_INDEX_NO_BREADTH` (an index ETF states no member
//! breadth). Never `0`.

use chrono::{NaiveDate, TimeZone};
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::sector_rs::normalize_rank_strength;
use stock_domain::market::MarketId;

use crate::regime_window::{WindowRefusal, basis_regime_of};
use crate::score_geometry::{RS_SESSIONS, rs_vs_market, window_return_pct};
use crate::score_inputs::{Missing, Reading, SECTOR_RETURN_SESSIONS};
use crate::sources::{IndexLane, SectorIndexBook, SectorIndexRow, SectorIndexState, SectorPick};

/// Rule version of this module (bump on any change of a definition or a window).
pub const SECTOR_CONTEXT_RULE: &str = "sector-context.2026-10-13.1";
/// The SMA of `sector_index_vs_sma200_pct`.
pub const SECTOR_SMA: usize = 200;
/// The age past which an index row is stale: two poll periods and a half (`[U]`, the poll is
/// every 60 s — the ranking lists' rule).
pub const SECTOR_INDEX_MAX_AGE_NS: i64 = 150 * 1_000_000_000;
/// The record row ids (c2's SB-64 `RECORD_ROWS`).
pub const SECTOR_INDEX_INTRADAY_PCT: &str = "sector_index_intraday_pct";
/// See [`SECTOR_INDEX_INTRADAY_PCT`].
pub const SECTOR_INDEX_INTRADAY_VS_MARKET_PP: &str = "sector_index_intraday_vs_market_pp";
/// See [`SECTOR_INDEX_INTRADAY_PCT`].
pub const SECTOR_INDEX_INTRADAY_AGE_S: &str = "sector_index_intraday_age_s";
/// See [`SECTOR_INDEX_INTRADAY_PCT`].
pub const SECTOR_INDEX_INTRADAY_ADVANCE_PCT: &str = "sector_index_intraday_advance_pct";
/// See [`SECTOR_INDEX_INTRADAY_PCT`].
pub const SECTOR_INDEX_INTRADAY_LIMIT_UP: &str = "sector_index_intraday_limit_up";
/// Every record row this module states, in order.
pub const SECTOR_INDEX_RECORD_ROWS: [&str; 5] = [
    SECTOR_INDEX_INTRADAY_PCT,
    SECTOR_INDEX_INTRADAY_VS_MARKET_PP,
    SECTOR_INDEX_INTRADAY_AGE_S,
    SECTOR_INDEX_INTRADAY_ADVANCE_PCT,
    SECTOR_INDEX_INTRADAY_LIMIT_UP,
];
/// The KR industry index ids' prefix (`stock_stream::sector_index::SECTOR_INDEX_PREFIX`).
pub const SECTOR_INDEX_PREFIX: &str = "KRIDX";
const NS_PER_S: f64 = 1_000_000_000.0;

/// What the sector context reads for one instrument at one decision (module doc).
pub struct SectorInputs<'a> {
    /// The instrument's market.
    pub market: MarketId,
    /// The table's pick for the instrument's sector key; `None` = the instrument has no key
    /// (`SECTOR_UNMAPPED`).
    pub pick: Option<&'a SectorPick>,
    /// The instrument's continuous adjusted `D1`, oldest first.
    pub own: &'a [Bar],
    /// Every sector index of the market and its lane (the picked one among them).
    pub indexes: &'a [(String, IndexLane)],
    /// The market basis's id and lane.
    pub basis: (&'a str, &'a IndexLane),
    /// The decision's local date.
    pub today: NaiveDate,
    /// The market's calendar (the stale rule).
    pub calendar: &'a dyn MarketCalendar,
}

/// The sector context's readings and stamps (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct SectorContext {
    /// The index read; `None` with the pick's cause in the readings.
    pub index: Option<String>,
    /// `rs_3m_vs_sector_pp`.
    pub rs_3m_vs_sector_pp: Reading,
    /// `sector_rs_strength`.
    pub sector_rs_strength: Reading,
    /// The recorded-only stamps: `(label, value, scale)` as the decision link's evidence.
    pub stamps: Vec<(String, i128, u8)>,
}

fn cause(code: &'static str, value: i64, detail: impl Into<String>) -> Missing {
    Missing {
        code,
        value,
        detail: detail.into(),
    }
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The pick as an index id, or its cause.
fn picked(pick: Option<&SectorPick>) -> Result<&str, Missing> {
    match pick {
        None => Err(cause("SECTOR_UNMAPPED", 1, "no sector as of the decision")),
        Some(SectorPick::Index(index)) => Ok(index),
        Some(SectorPick::NotDeclared) => Err(cause(
            "SECTOR_BASIS_NOT_DECLARED",
            1,
            "the market's table names no sector index",
        )),
        Some(SectorPick::NotApproved) => Err(cause(
            "SECTOR_BASIS_NOT_APPROVED",
            1,
            "the sector index table is not approved",
        )),
        Some(SectorPick::Unnamed(sector)) => Err(cause(
            "SECTOR_BASIS_UNNAMED",
            1,
            format!("{sector}: the table names no index"),
        )),
    }
}

/// A lane usable for a window of `need` bars, or why not (`prefix` `SECTOR_BASIS` /
/// `MARKET_BASIS`).
fn usable<'l>(
    lane: &'l IndexLane,
    id: &str,
    need: usize,
    market: bool,
) -> Result<&'l [Bar], Missing> {
    let (refused, short) = if market {
        ("MARKET_BASIS_REFUSED", "MARKET_BASIS_SHORT")
    } else {
        ("SECTOR_BASIS_REFUSED", "SECTOR_BASIS_SHORT")
    };
    if let Some((session, why)) = &lane.refused {
        return Err(cause(refused, 1, format!("{id} {session}: {why}")));
    }
    if lane.bars.len() < need {
        return Err(cause(
            short,
            count(lane.bars.len()),
            format!("{id}: {} D1 bars, {need} needed", lane.bars.len()),
        ));
    }
    Ok(&lane.bars)
}

fn dated(bars: &[Bar], market: MarketId) -> Vec<(NaiveDate, Bar)> {
    let tz = market_tz(market);
    bars.iter()
        .map(|bar| (local_datetime(bar.ts_ns(), tz).date_naive(), *bar))
        .collect()
}

/// `value` as a ppm evidence row (`None` for a value the link cannot carry).
fn ppm(value: f64) -> Option<i128> {
    let scaled = (value * 1_000_000.0).round();
    if !(scaled.is_finite() && scaled.abs() < 9.0e15) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let out = scaled as i128;
    Some(out)
}

/// The sector context of one instrument (module doc).
pub fn sector_context(inputs: &SectorInputs<'_>) -> SectorContext {
    let mut stamps = Vec::new();
    let index = match picked(inputs.pick) {
        Ok(index) => index.to_owned(),
        Err(missing) => {
            stamps.push((
                format!("sector_index_missing__{}", missing.code),
                i128::from(missing.value),
                0,
            ));
            return SectorContext {
                index: None,
                rs_3m_vs_sector_pp: Err(missing.clone()),
                sector_rs_strength: Err(missing),
                stamps,
            };
        }
    };
    stamps.push((format!("sector_index_{}", index.to_ascii_lowercase()), 1, 0));
    let empty = IndexLane::default();
    let lane = inputs
        .indexes
        .iter()
        .find(|(id, _)| *id == index)
        .map_or(&empty, |(_, lane)| lane);
    let (basis_id, basis) = inputs.basis;

    let rs_3m_vs_sector_pp = usable(lane, &index, RS_SESSIONS + 1, false).and_then(|bars| {
        if inputs.own.len() <= RS_SESSIONS {
            return Err(cause(
                "D1_HISTORY_SHORT",
                count(inputs.own.len()),
                format!(
                    "{} continuous D1 bars, {} needed",
                    inputs.own.len(),
                    RS_SESSIONS + 1
                ),
            ));
        }
        rs_vs_market(inputs.own, bars, &index).map_err(|missing| match missing.code {
            "INDEX_D1_MISSING" => cause("SECTOR_BASIS_D1_MISSING", 1, missing.detail),
            _ => missing,
        })
    });

    let sector_rs_strength = sector_strength(inputs, &index, (basis_id, basis));

    // Recorded only: the sector's regime.
    match usable(lane, &index, 1, false) {
        Err(missing) => stamps.push((
            format!("sector_trend_missing__{}", missing.code),
            i128::from(missing.value),
            0,
        )),
        Ok(bars) => {
            match basis_regime_of(&dated(bars, inputs.market), inputs.today, inputs.calendar) {
                Ok(reading) => match reading.trend {
                    Some(trend) => stamps.push((format!("sector_trend_{}", trend.code()), 1, 0)),
                    None => stamps.push((
                        "sector_trend_missing__SECTOR_TREND_UNDECIDED".to_owned(),
                        i128::from(count(reading.bars)),
                        0,
                    )),
                },
                Err(WindowRefusal::Insufficient { bars }) => stamps.push((
                    "sector_trend_missing__SECTOR_BASIS_SHORT".to_owned(),
                    i128::from(count(bars)),
                    0,
                )),
                Err(WindowRefusal::Stale { bars, .. }) => stamps.push((
                    "sector_trend_missing__SECTOR_BASIS_STALE".to_owned(),
                    i128::from(count(bars)),
                    0,
                )),
                Err(WindowRefusal::Refused { bars, .. }) => stamps.push((
                    "sector_trend_missing__SECTOR_BASIS_REFUSED".to_owned(),
                    i128::from(count(bars)),
                    0,
                )),
            }
        }
    }
    match usable(lane, &index, SECTOR_SMA, false) {
        Ok(bars) => {
            let window = &bars[bars.len() - SECTOR_SMA..];
            #[allow(clippy::cast_precision_loss)]
            let mean =
                window.iter().map(|bar| to_f64(bar.close())).sum::<f64>() / SECTOR_SMA as f64;
            let last = to_f64(bars[bars.len() - 1].close());
            match (mean > 0.0)
                .then(|| (last / mean - 1.0) * 100.0)
                .and_then(ppm)
            {
                Some(value) => stamps.push(("sector_index_vs_sma200_pct".to_owned(), value, 6)),
                None => stamps.push((
                    "sector_index_vs_sma200_pct_missing__SECTOR_BASIS_NOT_POSITIVE".to_owned(),
                    1,
                    0,
                )),
            }
        }
        Err(missing) => stamps.push((
            format!("sector_index_vs_sma200_pct_missing__{}", missing.code),
            i128::from(missing.value),
            0,
        )),
    }
    let vs_market = usable(lane, &index, RS_SESSIONS + 1, false).and_then(|bars| {
        rs_vs_market(bars, &basis.bars, basis_id).map_err(|missing| match missing.code {
            "INDEX_D1_MISSING" => cause("MARKET_BASIS_D1_MISSING", 1, missing.detail),
            _ => missing,
        })
    });
    match vs_market.map(ppm) {
        Ok(Some(value)) => stamps.push(("sector_vs_market_pp".to_owned(), value, 6)),
        Ok(None) => stamps.push(("sector_vs_market_pp_missing__NON_FINITE".to_owned(), 1, 0)),
        Err(missing) => stamps.push((
            format!("sector_vs_market_pp_missing__{}", missing.code),
            i128::from(missing.value),
            0,
        )),
    }

    SectorContext {
        index: Some(index),
        rs_3m_vs_sector_pp,
        sector_rs_strength,
        stamps,
    }
}

/// `sector_rs_strength` from the indexes (module doc).
fn sector_strength(inputs: &SectorInputs<'_>, index: &str, basis: (&str, &IndexLane)) -> Reading {
    let (basis_id, basis) = basis;
    let need = SECTOR_RETURN_SESSIONS + 1;
    let basis_bars = usable(basis, basis_id, need, true)?;
    if let Err(WindowRefusal::Stale { newest, .. }) = basis_regime_of(
        &dated(basis_bars, inputs.market),
        inputs.today,
        inputs.calendar,
    ) {
        return Err(cause(
            "MARKET_BASIS_STALE",
            1,
            format!("{basis_id}: newest D1 {newest}"),
        ));
    }
    let end = basis_bars[basis_bars.len() - 1].ts_ns();
    let start = basis_bars[basis_bars.len() - need].ts_ns();
    let Some(market) = window_return_pct(basis_bars, start, end) else {
        return Err(cause(
            "MARKET_BASIS_SHORT",
            count(basis_bars.len()),
            format!("{basis_id}: the window's start close is not positive"),
        ));
    };
    let relative = |lane: &IndexLane| -> Option<f64> {
        if lane.refused.is_some() {
            return None;
        }
        window_return_pct(&lane.bars, start, end).map(|ret| ret - market)
    };
    let own_lane = inputs
        .indexes
        .iter()
        .find(|(id, _)| *id == index)
        .map(|(_, lane)| lane);
    let own = match own_lane {
        None => {
            return Err(cause(
                "SECTOR_BASIS_SHORT",
                0,
                format!("{index}: no lane read"),
            ));
        }
        Some(lane) => {
            usable(lane, index, need, false)?;
            relative(lane).ok_or_else(|| {
                cause(
                    "SECTOR_BASIS_D1_MISSING",
                    1,
                    format!("{index}: no D1 at the basis's window ends"),
                )
            })?
        }
    };
    let others: Vec<f64> = inputs
        .indexes
        .iter()
        .filter(|(id, _)| *id != index)
        .filter_map(|(_, lane)| relative(lane))
        .collect();
    let n = others.len() + 1;
    let rank = 1 + others.iter().filter(|other| **other > own).count();
    normalize_rank_strength(rank, n).ok_or_else(|| {
        cause(
            "SECTOR_RS_TOO_FEW_SECTORS",
            count(n),
            format!("{n} sector indexes with a return over the window"),
        )
    })
}

/// The index the record rows read (the host's runner `sector_pick`): the context's index, or the
/// pick's cause every context reading carries; no context (the deployment names no sector index
/// table) is `SECTOR_BASIS_NOT_DECLARED`.
///
/// # Errors
///
/// No index, and why.
pub fn sector_pick(context: Option<&SectorContext>) -> Result<&str, Missing> {
    let undeclared = |detail: &str| Missing {
        code: "SECTOR_BASIS_NOT_DECLARED",
        value: 1,
        detail: detail.to_owned(),
    };
    match context {
        Some(context) => match (&context.index, &context.sector_rs_strength) {
            (Some(index), _) => Ok(index.as_str()),
            // No index: the pick's cause, which every sector context reading carries.
            (None, Err(cause)) => Err(cause.clone()),
            (None, Ok(_)) => Err(undeclared("no sector index picked")),
        },
        None => Err(undeclared("the deployment names no sector index table")),
    }
}

/// The change of a daily lane's last close over the one before, %; `None` without two positive
/// closes (the host's runner `last_return_pct`).
pub fn last_return_pct(lane: &IndexLane) -> Option<f64> {
    match lane.bars.as_slice() {
        [.., before, last] if to_f64(before.close()) > 0.0 => {
            Some((to_f64(last.close()) / to_f64(before.close()) - 1.0) * 100.0)
        }
        _ => None,
    }
}

/// The decision link's sector stamps (recorded only; the host's runner `sector_stamps`): what the
/// two sector rows read — `sector_rows_basis_index` with the context's own stamps, or
/// `sector_rows_basis_members` when they read the members (no approval, no index for the sector)
/// beside the context's cause. No sector context (no basis table): nothing is stamped.
pub fn sector_stamps(context: Option<&SectorContext>) -> Vec<(String, i128, u8)> {
    let Some(context) = context else {
        return Vec::new();
    };
    let basis = if context.index.is_some() {
        "sector_rows_basis_index"
    } else {
        "sector_rows_basis_members"
    };
    let mut stamps = vec![(basis.to_owned(), 1, 0)];
    stamps.extend(context.stamps.iter().cloned());
    stamps
}

/// Today's regular session `[open, completion)` of `market` on `calendar` at `now_ns`'s local
/// date, when it is a session (the host's runner `sector_heat` / `today_phase` bounds).
pub fn today_bounds(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    now_ns: i64,
) -> Option<(i64, i64)> {
    let tz = market_tz(market);
    let date = local_datetime(now_ns, tz).date_naive();
    calendar.session_hours(date).ok().and_then(|hours| {
        let midnight = tz
            .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
            .single()?
            .timestamp_nanos_opt()?;
        let at = |minute: u16| midnight.checked_add(i64::from(minute).checked_mul(60_000_000_000)?);
        Some((
            at(hours.regular_open.minutes_since_midnight())?,
            at(hours.session_complete.minutes_since_midnight())?,
        ))
    })
}

/// Where the decision stands to today's regular session ([`sector_today_reading`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodayPhase {
    /// Inside the regular session.
    InSession,
    /// After today's regular session completed.
    AfterClose,
    /// Before it opened, or a day without one.
    BeforeOpen,
}

/// Where `now_ns` stands to `market`'s regular session of its local date (the host's runner
/// `today_phase`): the session's `[open, completion)` ([`today_bounds`]); a day without a session
/// is before the open.
pub fn today_phase(calendar: &dyn MarketCalendar, market: MarketId, now_ns: i64) -> TodayPhase {
    match today_bounds(calendar, market, now_ns) {
        Some((open, close)) if open <= now_ns && now_ns < close => TodayPhase::InSession,
        Some((_, close)) if now_ns >= close => TodayPhase::AfterClose,
        _ => TodayPhase::BeforeOpen,
    }
}

/// The parsed number of a verbatim value.
fn number(value: Option<&String>) -> Option<f64> {
    value
        .and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|number| number.is_finite())
}

/// The row of `index_id` usable at `at_ns`, or why not (`stale` / `absent` the codes to say).
fn usable_row<'b>(
    book: &'b SectorIndexBook,
    index_id: &str,
    at_ns: i64,
    absent: &'static str,
    stale: &'static str,
) -> Result<&'b SectorIndexRow, Missing> {
    match book.state {
        SectorIndexState::NoSource => {
            return Err(cause(
                "SECTOR_INDEX_NO_SOURCE",
                1,
                "the runner reads no sector_index_snap",
            ));
        }
        SectorIndexState::Unreadable => {
            return Err(cause(
                "SECTOR_INDEX_UNREADABLE",
                1,
                "today's sector_index_snap partition could not be read",
            ));
        }
        SectorIndexState::Read => {}
    }
    let row = book
        .rows
        .get(index_id)
        .ok_or_else(|| cause(absent, 1, format!("{index_id}: no row today")))?;
    let age = at_ns.saturating_sub(row.ts_ns);
    if age > SECTOR_INDEX_MAX_AGE_NS {
        return Err(cause(
            stale,
            age / 1_000_000_000,
            format!(
                "{index_id}: the newest row is {} s old",
                age / 1_000_000_000
            ),
        ));
    }
    Ok(row)
}

/// The board composite (KR) or market basis (US) an index is read against: `KRIDX0xxx` →
/// `KRIDX0001` (KOSPI), `KRIDX1xxx` → `KRIDX1001` (KOSDAQ), a US index ETF → `SPY`.
pub fn market_index_of(index_id: &str) -> String {
    match index_id.strip_prefix(SECTOR_INDEX_PREFIX) {
        Some(code) if code.starts_with('1') => format!("{SECTOR_INDEX_PREFIX}1001"),
        Some(_) => format!("{SECTOR_INDEX_PREFIX}0001"),
        None => "SPY".to_owned(),
    }
}

/// The record rows of an instrument whose sector index is `index` (its id, or why it has none —
/// [`sector_pick`]) at `at_ns` (module doc, "The sector index's record rows").
#[allow(clippy::cast_precision_loss)]
pub fn intraday_readings(
    index: Result<&str, Missing>,
    book: &SectorIndexBook,
    at_ns: i64,
) -> Vec<(&'static str, Reading)> {
    let all = |why: Missing| -> Vec<(&'static str, Reading)> {
        SECTOR_INDEX_RECORD_ROWS
            .iter()
            .map(|id| (*id, Err(why.clone())))
            .collect()
    };
    let index_id = match index {
        Ok(index_id) => index_id.to_owned(),
        Err(why) => return all(why),
    };
    let row = match usable_row(
        book,
        &index_id,
        at_ns,
        "SECTOR_INDEX_MISSING",
        "SECTOR_INDEX_STALE",
    ) {
        Ok(row) => row,
        Err(why) => {
            let mut readings = all(why.clone());
            // A row that is there but old still has an age.
            if why.code == "SECTOR_INDEX_STALE"
                && let Some(row) = book.rows.get(&index_id)
            {
                readings[2] = (
                    SECTOR_INDEX_INTRADAY_AGE_S,
                    Ok(at_ns.saturating_sub(row.ts_ns) as f64 / NS_PER_S),
                );
            }
            return readings;
        }
    };
    let valueless = |what: &str| {
        cause(
            "SECTOR_INDEX_VALUELESS",
            1,
            format!("{index_id}: the answer carried no {what}"),
        )
    };
    // An index ETF states no member breadth: a fact of the source, never a 0.
    let breadth_less = row.board == "US";
    let no_breadth = || {
        cause(
            "SECTOR_INDEX_NO_BREADTH",
            1,
            format!("{index_id}: an index ETF states no member breadth"),
        )
    };
    let pct = number(row.day_change_pct.as_ref()).ok_or_else(|| valueless("change"));
    let market_id = market_index_of(&index_id);
    let vs_market = pct.clone().and_then(|own| {
        let market_row = usable_row(
            book,
            &market_id,
            at_ns,
            "MARKET_INDEX_MISSING",
            "MARKET_INDEX_STALE",
        )?;
        let market_pct = number(market_row.day_change_pct.as_ref()).ok_or_else(|| {
            cause(
                "MARKET_INDEX_MISSING",
                1,
                format!("{market_id}: the answer carried no change"),
            )
        })?;
        Ok(own - market_pct)
    });
    let advance = if breadth_less {
        Err(no_breadth())
    } else {
        (|| {
            let up = number(row.advancers.as_ref()).ok_or_else(|| valueless("advancers"))?;
            let down = number(row.decliners.as_ref()).ok_or_else(|| valueless("decliners"))?;
            let flat = number(row.unchanged.as_ref()).ok_or_else(|| valueless("unchanged"))?;
            let members = up + down + flat;
            if members <= 0.0 {
                return Err(cause(
                    "SECTOR_INDEX_NO_MEMBERS",
                    0,
                    format!("{index_id}: no member traded today"),
                ));
            }
            Ok(up / members * 100.0)
        })()
    };
    let limit_up = if breadth_less {
        Err(no_breadth())
    } else {
        number(row.limit_up.as_ref()).ok_or_else(|| valueless("limit-up count"))
    };
    vec![
        (SECTOR_INDEX_INTRADAY_PCT, pct),
        (SECTOR_INDEX_INTRADAY_VS_MARKET_PP, vs_market),
        (
            SECTOR_INDEX_INTRADAY_AGE_S,
            Ok(at_ns.saturating_sub(row.ts_ns) as f64 / NS_PER_S),
        ),
        (SECTOR_INDEX_INTRADAY_ADVANCE_PCT, advance),
        (SECTOR_INDEX_INTRADAY_LIMIT_UP, limit_up),
    ]
}

/// `sector_return_today_pct` on the sector index (lead 46 2026-10-13: the sector heat on the
/// index, as the RS rows) — the index's change from the previous close, %:
///
/// * in the session, its intraday row (`SECTOR_INDEX_MISSING` · `SECTOR_INDEX_STALE` ·
///   `SECTOR_INDEX_VALUELESS` · the book's state);
/// * after the close, today's last row whatever its age (the closing value), else the latest
///   session's `D1` return;
/// * before the open, the latest completed session's `D1` return (`d1_return_pct`, the daily
///   lane's last two closes) — `SECTOR_BASIS_SHORT` without it.
///
/// Never the members' cap-weighted mean in its place.
pub fn sector_today_reading(
    index_id: &str,
    book: &SectorIndexBook,
    phase: TodayPhase,
    d1_return_pct: Option<f64>,
    at_ns: i64,
) -> Reading {
    let from_d1 = || {
        d1_return_pct.ok_or_else(|| {
            cause(
                "SECTOR_BASIS_SHORT",
                0,
                format!("{index_id}: no two settled daily closes"),
            )
        })
    };
    match phase {
        TodayPhase::InSession => {
            let row = usable_row(
                book,
                index_id,
                at_ns,
                "SECTOR_INDEX_MISSING",
                "SECTOR_INDEX_STALE",
            )?;
            number(row.day_change_pct.as_ref()).ok_or_else(|| {
                cause(
                    "SECTOR_INDEX_VALUELESS",
                    1,
                    format!("{index_id}: the answer carried no change"),
                )
            })
        }
        TodayPhase::AfterClose => match book
            .rows
            .get(index_id)
            .and_then(|row| number(row.day_change_pct.as_ref()))
        {
            Some(pct) => Ok(pct),
            None => from_d1(),
        },
        TodayPhase::BeforeOpen => from_d1(),
    }
}
