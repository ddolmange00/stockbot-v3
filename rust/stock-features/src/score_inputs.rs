//! The playbook score's indicator readings this runner produces (`plan/impl/STR-32-playbooks.md`
//! §0-2, `stock_strategy::playbook::score`; rule [`SCORE_INPUTS_RULE`]) — each a value as of the
//! decision instant, or the exact cause it has none (정민님 2026-10-13 04:1x: "모르는 값이 없게
//! 하라 — 없으면 원인을 정확히 적어라"). A reading is never `0` for "not known".
//!
//! Pure: the caller hands the completed bars it holds, the ranking book and the decision instant.
//!
//! The feature layer's (FEAT-SCORE-READINGS, lead 2026-10-15): moved from the host's
//! `composition/score_inputs.rs` with the rule and every definition unchanged — first the
//! readings of bars (this module and [`crate::score_geometry`]); the market readings of the facts,
//! and the rank, book and flow and sector readings with their sources, follow. The assembled
//! inputs are the host's `ScoreInputs` with each reading's cause kept ([`Missing`]), compared
//! row for row in the replay (value or cause per id). `regime_index_vs_sma200_pct` does not move:
//! no table and no record row reads it (weight priors §4-0-2) — the host's produced it only into
//! the card's `unrecognized`.
//!
//! | id | value | none when |
//! |---|---|---|
//! | `pullback_volume_ratio` | mean volume of the D1 bars after the latest confirmed D1 swing high (the pivot table's D1 row) ÷ the mean of the [`MEAN_SESSIONS`] bars ending at that high | `D1_HISTORY_SHORT` · `NO_CONFIRMED_SWING_HIGH` · `NO_PULLBACK_BAR` (the high is the latest bar) · `ZERO_MEAN_VOLUME` |
//! | `base_volume_dryup_ratio` | mean volume of the base's last contraction ÷ the mean of the [`MEAN_SESSIONS`] bars before it — the base of `screen::patterns::bases_v2`, first that forms of VCP (its last `H → L` contraction), cup with handle (the handle, from the right rim), flat base (its last 10 bars) | `D1_HISTORY_SHORT` · `NO_BASE` (with each detector's reasons) · `ZERO_MEAN_VOLUME` |
//! | `capitulation_volume_multiple` | volume of the bar with the lowest low of the last [`CAPITULATION_SESSIONS`] D1 bars ÷ the mean of the [`MEAN_SESSIONS`] bars before it | `D1_HISTORY_SHORT` · `ZERO_MEAN_VOLUME` |
//! | `intraday_rank` | the instrument's rank on the change-rate list (KR `FLUCT`, US `US_UP`) of its board while the book is `Ready`; not on it = one past the deepest line the book holds of the list ([`unlisted_rank`]: the collector reads past one page since 2026-10-13, so the depth is the book's, not a fixed 30; [`LIST_LENGTH`] + 1 when the book holds no line of it — below the lines read is a fact, not an unknown) | `RANK_<state>` (the book's: `RANK_STALE`, `NO_RANK_OBSERVATION`, `RANK_LAKE_UNREADABLE`, `NO_RANK_SOURCE`) · `RANK_NOT_APPLICABLE` (a source without lists) |
//! | `intraday_change_pct` | the listing's own `prdy_ctrt` when listed and readable; else the latest completed M1 close ÷ the previous session's D1 close − 1, % | `NO_SESSION_M1` · `NO_PREVIOUS_CLOSE` |
//! | `vwap_position_sigma` | (the latest completed M1 close − the session VWAP) ÷ its σ, over the session's M1 from the open | `M1_NOT_FROM_OPEN` (with the minutes before the first held bar) · `NO_SESSION_M1` · `ZERO_VWAP_SIGMA` |
//! | `regime_index_vs_sma200_pct` | `REGIME.COMPOSITE`'s `ma200_dist_pct` — the benchmark's close ÷ its SMA200 − 1, %: KR the instrument's board index (KOSPI / KOSDAQ, SB-56 — `derive_regime.rs` "Boards"), US the market benchmark (af `derive_regime.rs`, on the instrument's view) | `NO_REGIME_FACT` · `REGIME_<QUALITY>` (a fact below `DEGRADED`; `REGIME_MISSING` also when the board is unknown or its index unread — the fact's `regime_cause`) · `REGIME_BENCHMARK_SHORT` (number = the benchmark bars held, from the fact's `regime_trend` cause) · `REGIME_UNDECIDED` |
//! | `breadth_above_sma50_pct` | `BREADTH.INTERNALS`'s `above_ma50_pct` — the universe's members closing over their SMA50, % | `NO_BREADTH_FACT` · `BREADTH_TOO_FEW_MEMBERS` (number = the members holding the session's bar, from `breadth_cause`) · `BREADTH_<QUALITY>` · `BREADTH_BLANK` (the kernel's blank reasons) |
//! | `sector_leader_rank` | the instrument's rank within its sector by the [`SECTOR_RETURN_SESSIONS`]-session D1 return, 1 = the leader, among the sector's universe members with that return known | `SECTOR_UNKNOWN` · `D1_HISTORY_SHORT` · `SECTOR_TOO_FEW_MEMBERS` (fewer than [`SECTOR_MIN_MEMBERS`]) |
//!
//! # Sector heat (정민님 2026-10-13 05:3x: limit-up names cluster in a sector)
//!
//! KR and US alike (the US lists `US_UP`/`US_AMOUNT` count as "listed"). The sector is the atlas
//! sector map's (KR the KIS industry axis, US the NASDAQ screener sector —
//! the runner's references, `derive_grade::sector_of`). Members = the runner's universe in that
//! sector. "Today's change" of a member: in the regular session, its ranking line's `prdy_ctrt`,
//! else its HOT M1 lane's latest close ÷ its previous D1 close; outside it, its latest completed
//! session's D1 return. In the session only the members the collector sees have one (the listed
//! and the HOT — the active ones); the reading is of those, and says how many.
//!
//! | id | value | none when |
//! |---|---|---|
//! | `sector_return_today_pct` | the cap-weighted mean of the members' change today, % (`sector_rs::cap_weighted_return`) | `SECTOR_UNKNOWN` · `SECTOR_TOO_FEW_MEMBERS:n` (fewer than [`SECTOR_MIN_MEMBERS`] with a change and a cap) |
//! | `sector_hot_count` | the members on a fresh ranking list or [`NEAR_LIMIT_PCT`] % up and more (outside the session: the latest session's near-limit members) | `SECTOR_UNKNOWN` · `RANK_<state>` (in the session, a book not `Ready`) |
//! | `sector_rs_strength` | `sector_rs`: the sector's rank by its cap-weighted [`SECTOR_RETURN_SESSIONS`]-session return less the market's, as `1 − 2·(rank − 1)/(n − 1)` ∈ [−1, 1] | `SECTOR_UNKNOWN` · `SECTOR_TOO_FEW_MEMBERS:n` (the kernel dropped the sector) · `SECTOR_RS_TOO_FEW_SECTORS:n` |
//!
//! `sector_return_today_pct` likewise reads the sector index where the table names one (rule `.4`,
//! lead 46 2026-10-13: the sector heat on the index in both markets — `sector_index.rs`
//! `sector_today_reading`: in the session the index's intraday row, else its closing value or
//! daily return; a stale or missing index is its cause, never the members).
//!
//! `sector_rs_strength` above is the members' reading; where the deployment's table names the
//! instrument's sector index and the owner approved it (owner decision 12, 2026-10-13), the row
//! ranks the market's sector indexes instead (`derive_sector.rs`, rule `.3`), stamped
//! `sector_rows_basis_index`.
//!
//! Every window and anchor is `[U]`, preregistered with the §0-2 tables; changing one bumps the
//! rule. The intraday sector return is not collected (no KR sector-index poll): the sector leader
//! is read on completed sessions — the stock that has led its sector, the swing reading of
//! "섹터 대장".

use chrono::NaiveDate;
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{local_datetime, market_tz};
use stock_data::intraday_levels::{rvol_time_of_day, session_vwap};
use stock_data::screen::patterns::bases_v2;
use stock_data::screen::pyf::ohlcv_of;
use stock_data::structure::level_engine::hold_score;
use stock_data::structure::swings::{
    PivotTimeframe, SwingKind, detect_confirmed_swings, pivot_params,
};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_strategy::playbook::score::{
    BASE_VOLUME_DRYUP_RATIO, CAPITULATION_VOLUME_MULTIPLE, INTRADAY_CHANGE_PCT, INTRADAY_RANK,
    NEXT_RESISTANCE_R, PULLBACK_VOLUME_RATIO, RS_3M_VS_MARKET_PP, RS_3M_VS_SECTOR_PP,
    SECTOR_HOT_COUNT, SECTOR_RETURN_TODAY_PCT, SECTOR_RS_STRENGTH, TIERS_ALIGNMENT_RANK,
    TREND_D1_HH_HL, TREND_W1_HH_HL, VWAP_POSITION_SIGMA, ZONE_EVIDENCE_COUNT, ZONE_HOLD_AT_E,
    ZONE_TIMEFRAME_COUNT,
};
use stock_strategy::policy_params::PPM;

use crate::regular_sessions::BASELINE_SESSIONS;
use crate::score_geometry::{
    NO_BAND_ABOVE, NO_BAND_AT_E, ZoneBand, hh_hl, next_resistance_r, rs_vs_market, rs_vs_sector,
    rs_window, tiers_alignment_rank, window_return_pct, zone_at,
};
use crate::sources::{
    BookDepth, FactSnapshot, RankState, RankUnknown, RankView, RsInputs, SessionFlow, TodBaseline,
};

/// Rule version of this module (bump on any change of a definition or a window).
pub const SCORE_INPUTS_RULE: &str = "score-inputs.2026-10-13.4";
/// The volume mean every D1 ratio divides by: the 50-session mean (§0-2 "50-session mean").
pub const MEAN_SESSIONS: usize = 50;
/// The window the capitulation bar is the lowest low of `[U]`.
pub const CAPITULATION_SESSIONS: usize = 20;
/// The flat base's dry-up window (its last bars, `bases_v2` flat base's own rule).
pub const FLAT_DRYUP_BARS: usize = 10;
/// The sector leader's return window `[U]`.
pub const SECTOR_RETURN_SESSIONS: usize = 20;
/// The fewest sector members a rank is read among `[U]`.
pub const SECTOR_MIN_MEMBERS: usize = 3;
/// One M1 bar, ns.
const M1_NS: i64 = 60_000_000_000;
/// Why a reading has no value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    /// Stable cause code.
    pub code: &'static str,
    /// The cause's one number, stated on the decision row
    /// (`score_missing_<id>__<CODE>` = it): the minutes missing, the bars or
    /// sessions held, the members known, the book's age in s; `1` when the
    /// cause has none.
    pub value: i64,
    /// What was read, in words.
    pub detail: String,
}

/// A reading: the value, or why there is none.
pub type Reading = Result<f64, Missing>;

fn missing(code: &'static str, detail: impl Into<String>) -> Reading {
    counted(code, 1, detail)
}

fn counted(code: &'static str, value: i64, detail: impl Into<String>) -> Reading {
    Err(Missing {
        code,
        value,
        detail: detail.into(),
    })
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The mean volume of `bars`; `None` for none.
fn mean_volume(bars: &[Bar]) -> Option<f64> {
    (!bars.is_empty())
        .then(|| bars.iter().map(|bar| bar.volume() as f64).sum::<f64>() / bars.len() as f64)
}

/// `numerator ÷` the mean of the [`MEAN_SESSIONS`] bars of `d1` ending before `end` (exclusive).
fn over_mean(numerator: f64, d1: &[Bar], end: usize) -> Reading {
    if end < MEAN_SESSIONS {
        return counted(
            "D1_HISTORY_SHORT",
            count(end),
            format!("{end} D1 bars before the window, {MEAN_SESSIONS} needed"),
        );
    }
    match mean_volume(&d1[end - MEAN_SESSIONS..end]) {
        Some(mean) if mean > 0.0 => Ok(numerator / mean),
        _ => missing("ZERO_MEAN_VOLUME", "the 50-session mean volume is 0"),
    }
}

/// The three D1 volume readings of `d1` (completed daily bars, oldest first; module doc).
pub fn d1_volume_readings(d1: &[Bar]) -> Vec<(&'static str, Reading)> {
    vec![
        (PULLBACK_VOLUME_RATIO, pullback_volume_ratio(d1)),
        (BASE_VOLUME_DRYUP_RATIO, base_volume_dryup_ratio(d1)),
        (
            CAPITULATION_VOLUME_MULTIPLE,
            capitulation_volume_multiple(d1),
        ),
    ]
}

/// `pullback_volume_ratio` (module doc): the mean volume of the D1 bars after the latest confirmed
/// D1 swing high over the [`MEAN_SESSIONS`] bars ending at it.
pub fn pullback_volume_ratio(d1: &[Bar]) -> Reading {
    let swings = match detect_confirmed_swings(d1, &pivot_params(PivotTimeframe::D1), None) {
        Ok(swings) => swings,
        Err(error) => return missing("D1_UNREADABLE", error.to_string()),
    };
    let Some(high) = swings
        .iter()
        .filter(|confirmed| confirmed.swing.kind == SwingKind::High)
        .max_by_key(|confirmed| confirmed.swing.idx)
    else {
        return counted(
            "NO_CONFIRMED_SWING_HIGH",
            count(d1.len()),
            format!("{} D1 bars held", d1.len()),
        );
    };
    let pullback = &d1[high.swing.idx + 1..];
    let Some(mean) = mean_volume(pullback) else {
        return missing("NO_PULLBACK_BAR", "the swing high is the latest bar");
    };
    over_mean(mean, d1, high.swing.idx + 1)
}

fn base_volume_dryup_ratio(d1: &[Bar]) -> Reading {
    let structure = ohlcv_of(d1);
    let window = match bases_v2::vcp(&structure) {
        Ok(base) => Some((base.pivot_at, base.invalidation_at.max(base.pivot_at))),
        Err(vcp) => match bases_v2::cup_with_handle(&structure) {
            Ok(base) => Some((base.pivot_at, d1.len().saturating_sub(1))),
            Err(cup) => match bases_v2::flat_base(&structure) {
                Ok(_) => Some((
                    d1.len().saturating_sub(FLAT_DRYUP_BARS),
                    d1.len().saturating_sub(1),
                )),
                Err(flat) => {
                    return missing(
                        "NO_BASE",
                        format!("vcp {vcp:?} · cup {cup:?} · flat {flat:?}"),
                    );
                }
            },
        },
    };
    let Some((start, end)) = window.filter(|(start, end)| start <= end && *end < d1.len()) else {
        return missing("NO_BASE", "the base's window is outside the bars");
    };
    let Some(mean) = mean_volume(&d1[start..=end]) else {
        return missing("NO_BASE", "an empty contraction");
    };
    over_mean(mean, d1, start)
}

fn capitulation_volume_multiple(d1: &[Bar]) -> Reading {
    let from = d1.len().saturating_sub(CAPITULATION_SESSIONS);
    let Some((at, bar)) = d1
        .iter()
        .enumerate()
        .skip(from)
        .min_by_key(|(at, bar)| (bar.low().raw(), std::cmp::Reverse(*at)))
    else {
        return missing("D1_HISTORY_SHORT", "no D1 bar held");
    };
    over_mean(bar.volume() as f64, d1, at)
}

/// `vwap_position_sigma` (module doc): the latest completed M1 close of `session` (the session's
/// M1 bars from `open_ns`) less the session VWAP, over its σ, at `now_ns`.
pub fn vwap_position(session: &[Bar], open_ns: i64, now_ns: i64) -> Reading {
    let Some(first) = session.first() else {
        return counted(
            "NO_SESSION_M1",
            now_ns.saturating_sub(open_ns) / M1_NS,
            "no completed M1 bar since the open (number = minutes in)",
        );
    };
    if first.ts_ns() != open_ns {
        return counted(
            "M1_NOT_FROM_OPEN",
            (first.ts_ns() - open_ns) / M1_NS,
            "the first held bar is after the open (number = minutes missing)",
        );
    }
    let bands = match session_vwap(session, open_ns) {
        Ok(Some(bands)) => bands,
        Ok(None) => return missing("NO_SESSION_M1", "no volume since the open"),
        Err(error) => return missing("M1_UNREADABLE", error.to_string()),
    };
    if bands.sigma <= 0.0 || !bands.sigma.is_finite() {
        return missing(
            "ZERO_VWAP_SIGMA",
            format!("σ {} over {} bars", bands.sigma, bands.bars),
        );
    }
    let Some(last) = session.last() else {
        return missing("NO_SESSION_M1", "no completed M1 bar");
    };
    Ok((to_f64(last.close()) - bands.vwap) / bands.sigma)
}

/// The [`SECTOR_RETURN_SESSIONS`]-session return of `d1`; `None` when too short.
pub fn sector_return(d1: &[Bar]) -> Option<f64> {
    let last = d1.last()?;
    let base = d1.get(d1.len().checked_sub(SECTOR_RETURN_SESSIONS + 1)?)?;
    let base = to_f64(base.close());
    (base > 0.0).then(|| to_f64(last.close()) / base - 1.0)
}

/// `sector_leader_rank` (module doc): `own` the instrument's return, `peers` the returns of the
/// sector's other universe members (`None` = not known); `sector` `None` = the instrument's sector
/// is not known.
pub fn sector_leader_rank(
    sector: Option<&str>,
    own: Option<f64>,
    peers: &[Option<f64>],
) -> Reading {
    let Some(sector) = sector else {
        return missing("SECTOR_UNKNOWN", "no sector reference row");
    };
    let Some(own) = own else {
        return missing(
            "D1_HISTORY_SHORT",
            format!("fewer than {} D1 bars", SECTOR_RETURN_SESSIONS + 1),
        );
    };
    let known: Vec<f64> = peers.iter().flatten().copied().collect();
    if known.len() + 1 < SECTOR_MIN_MEMBERS {
        return counted(
            "SECTOR_TOO_FEW_MEMBERS",
            count(known.len() + 1),
            format!("{sector}: {} members with a known return", known.len() + 1),
        );
    }
    Ok((1 + known.iter().filter(|peer| **peer > own).count()) as f64)
}

// ── the lists, the book and flow, the sector heat (FEAT-SCORE-READINGS ③) ────────────────────

/// The KRX lists' length one KIS page holds (the legacy client's measured 30 lines): the rank of a
/// name off a book that holds no line of the list ([`unlisted_rank`]).
pub const LIST_LENGTH: u32 = 30;

/// The rank of a name the change-rate list does not name: one past the deepest line `book` holds
/// of it (the collector reads it past one page by price bands, `stock_stream::ranks`), so a name
/// off the list never ranks above one on it; [`LIST_LENGTH`] + 1 when the book holds none.
pub fn unlisted_rank(book: &RankView) -> u32 {
    book.listings
        .values()
        .flatten()
        .filter(|listing| listing.change_list)
        .map(|listing| listing.rank)
        .max()
        .unwrap_or(LIST_LENGTH)
        .saturating_add(1)
}
/// A change today at or over this is "near the limit" (`[U]`; the KRX band is ±30 %). The US has no
/// daily limit: there the same cut counts a big mover (`[U]`, one value for both, lead 46 2026-10-13
/// "섹터 열기를 US 에도").
pub const NEAR_LIMIT_PCT: f64 = 25.0;

/// One universe member as sector heat reads it (module doc, "Sector heat").
#[derive(Clone, Debug, PartialEq)]
pub struct SectorMember {
    /// The instrument.
    pub instrument: String,
    /// Its atlas sector; `None` = unknown.
    pub sector: Option<String>,
    /// Its market cap.
    pub cap: Option<f64>,
    /// Its change today, % (module doc).
    pub today_pct: Option<f64>,
    /// Its [`SECTOR_RETURN_SESSIONS`]-session D1 return, %.
    pub return_pct: Option<f64>,
    /// On a fresh ranking list (in the session).
    pub listed: bool,
}

/// SB-64 record rows (weight 0, `score::RECORD_ROWS`) of the book's depth and the session's
/// flow at `now_ns` (af's `quotes.rs` `BookDepth` / `SessionFlow`): each value, or why there is
/// none — the reader's error (`BOOK_UNREADABLE` / `FLOW_UNREADABLE`), no row by then
/// (`BOOK_NOT_COLLECTED` / `FLOW_NOT_COLLECTED`), the book's own cause (`BOOK_NO_LADDER`,
/// `BOOK_NOT_TWO_SIDED`) or a value the row does not state (`BOOK_VALUE_UNSTATED`,
/// `FLOW_VALUE_UNSTATED`). `book_pivot_sell_depth` is the planner's (it reads the draft's `E`).
pub fn book_flow_readings(
    book: &Result<Option<BookDepth>, String>,
    flow: &Result<Option<SessionFlow>, String>,
    now_ns: i64,
) -> Vec<(&'static str, Reading)> {
    const BOOK_IDS: [&str; 4] = [
        "book_imbalance5",
        "book_imbalance10",
        "book_spread_ticks",
        "book_age_ms",
    ];
    const FLOW_IDS: [&str; 7] = [
        "flow_cttr_last",
        "flow_cttr_m1_mean",
        "flow_buy_vol_m1",
        "flow_sell_vol_m1",
        "flow_buy_ratio_session",
        "flow_age_ms",
        "flow_side_from_delta",
    ];
    let age_ms = |as_of_ns: i64| (now_ns.saturating_sub(as_of_ns) / 1_000_000) as f64;
    let mut out = Vec::with_capacity(BOOK_IDS.len() + FLOW_IDS.len());
    match book {
        Err(error) => {
            out.extend(BOOK_IDS.map(|id| (id, missing("BOOK_UNREADABLE", error.clone()))))
        }
        Ok(None) => out.extend(BOOK_IDS.map(|id| {
            (
                id,
                missing("BOOK_NOT_COLLECTED", "no book of the instrument by then"),
            )
        })),
        Ok(Some(depth)) => {
            let unstated = || depth.cause.unwrap_or("BOOK_VALUE_UNSTATED");
            let value = |value: Option<f64>| match value {
                Some(value) => Ok(value),
                None => missing(unstated(), "the book does not state it"),
            };
            out.push(("book_imbalance5", value(depth.imbalance5.map(to_f64))));
            out.push(("book_imbalance10", value(depth.imbalance10.map(to_f64))));
            out.push((
                "book_spread_ticks",
                value(depth.spread_ticks.map(|t| t as f64)),
            ));
            out.push(("book_age_ms", Ok(age_ms(depth.as_of_ns))));
        }
    }
    match flow {
        Err(error) => {
            out.extend(FLOW_IDS.map(|id| (id, missing("FLOW_UNREADABLE", error.clone()))))
        }
        Ok(None) => out.extend(FLOW_IDS.map(|id| {
            (
                id,
                missing(
                    "FLOW_NOT_COLLECTED",
                    "no flow row of the instrument and day by then",
                ),
            )
        })),
        Ok(Some(flow)) => {
            let value = |value: Option<f64>| match value {
                Some(value) => Ok(value),
                None => missing("FLOW_VALUE_UNSTATED", "the flow rows do not state it"),
            };
            out.push(("flow_cttr_last", value(flow.cttr_last.map(to_f64))));
            out.push(("flow_cttr_m1_mean", value(flow.cttr_m1_mean.map(to_f64))));
            out.push(("flow_buy_vol_m1", Ok(flow.buy_vol_m1 as f64)));
            out.push(("flow_sell_vol_m1", Ok(flow.sell_vol_m1 as f64)));
            out.push((
                "flow_buy_ratio_session",
                value(flow.buy_ratio_session.map(to_f64)),
            ));
            out.push(("flow_age_ms", Ok(age_ms(flow.as_of_ns))));
            out.push((
                "flow_side_from_delta",
                match flow.side_source {
                    "BIVL_ASVL_DELTA" => Ok(1.0),
                    "CCLD_DVSN" => Ok(0.0),
                    _ => missing("FLOW_SIDE_SOURCE_UNKNOWN", flow.side_source),
                },
            ));
        }
    }
    out
}

/// PB-BRK's sell depth over its pivot (SB-64, a record row): Σ the book's ask sizes priced at
/// or under `E + 0.5 D1 ATR` (the breakout band's top), best ask first, stopping at the first
/// level the book does not state. A ladder that ends under that price would understate it:
/// `BOOK_LADDER_SHORT_OF_PIVOT` with the levels read, never a silent partial (af).
pub fn pivot_sell_depth(book: Option<&BookDepth>, entry: f64, d1_atr: Option<f64>) -> Reading {
    let Some(depth) = book else {
        return missing("BOOK_NOT_COLLECTED", "no book of the instrument by then");
    };
    if let Some(cause) = depth.cause {
        return missing(cause, "the book's own cause");
    }
    let Some(atr) = d1_atr.filter(|atr| atr.is_finite() && *atr > 0.0) else {
        return missing("D1_ATR_UNKNOWN", "no D1 ATR14 of the instrument");
    };
    let top = entry + 0.5 * atr;
    let mut sum: i64 = 0;
    let mut levels = 0_i64;
    for level in &depth.asks {
        let Some((price, qty)) = level else {
            return counted(
                "BOOK_LADDER_SHORT_OF_PIVOT",
                levels,
                format!("the ladder ends under {top}"),
            );
        };
        if to_f64(*price) > top {
            return Ok(sum as f64);
        }
        sum = sum.saturating_add(*qty);
        levels += 1;
    }
    counted(
        "BOOK_LADDER_SHORT_OF_PIVOT",
        levels,
        format!("every ladder level is at or under {top}"),
    )
}

/// The intraday readings of a KR instrument (module doc): `m1` its completed M1 bars (any
/// sessions), `open_ns` / `now_ns` the session's open and the decision, `previous_close` the last
/// D1 close before the session, `book` the tick's ranking lists (the runner's KR universe).
pub fn intraday_readings(
    instrument: &str,
    m1: &[Bar],
    open_ns: i64,
    now_ns: i64,
    previous_close: Option<f64>,
    book: &RankView,
) -> Vec<(&'static str, Reading)> {
    let session = &m1[m1.partition_point(|bar| bar.ts_ns() < open_ns)..];
    let listing = book
        .listings
        .get(instrument)
        .and_then(|listings| listings.iter().find(|listing| listing.change_list));
    let rank = match book.state {
        RankState::Ready => Ok(f64::from(
            listing.map_or_else(|| unlisted_rank(book), |listing| listing.rank),
        )),
        RankState::NotApplicable => missing("RANK_NOT_APPLICABLE", "the market has no lists"),
        RankState::Unknown(why) => counted(
            rank_code(why),
            book.snapshot_ns.map_or(-1, |snapshot| {
                now_ns.saturating_sub(snapshot) / 1_000_000_000
            }),
            "number = the newest snapshot's age in s, -1 without one",
        ),
    };
    let listed_change = book
        .listings
        .get(instrument)
        .into_iter()
        .flatten()
        .find_map(|listing| listing.change_rate.as_deref()?.parse::<f64>().ok())
        .filter(|change| change.is_finite());
    let last = session.last();
    let change = match (listed_change, last, previous_close) {
        (Some(change), _, _) => Ok(change),
        (None, None, _) => missing("NO_SESSION_M1", "no completed M1 bar of the session"),
        (None, Some(_), None) => missing("NO_PREVIOUS_CLOSE", "no D1 close before the session"),
        (None, Some(last), Some(close)) if close > 0.0 => {
            Ok((to_f64(last.close()) / close - 1.0) * 100.0)
        }
        (None, Some(_), Some(close)) => missing("NO_PREVIOUS_CLOSE", format!("close {close}")),
    };
    let vwap = vwap_position(session, open_ns, now_ns);
    vec![
        (INTRADAY_RANK, rank),
        (INTRADAY_CHANGE_PCT, change),
        (VWAP_POSITION_SIGMA, vwap),
    ]
}

const fn rank_code(why: RankUnknown) -> &'static str {
    match why {
        RankUnknown::NoSource => "NO_RANK_SOURCE",
        RankUnknown::NoObservation => "NO_RANK_OBSERVATION",
        RankUnknown::Stale => "RANK_STALE",
        RankUnknown::LakeUnreadable => "RANK_LAKE_UNREADABLE",
    }
}

/// The sector heat readings of `own`'s sector among `members` (module doc): `in_session` = the
/// regular session is open, `book` its ranking lists.
pub fn sector_heat_readings(
    own: &str,
    members: &[SectorMember],
    in_session: bool,
    book: &RankView,
) -> Vec<(&'static str, Reading)> {
    let sector = members
        .iter()
        .find(|member| member.instrument == own)
        .and_then(|member| member.sector.clone());
    let Some(sector) = sector else {
        return [
            SECTOR_RETURN_TODAY_PCT,
            SECTOR_HOT_COUNT,
            SECTOR_RS_STRENGTH,
        ]
        .into_iter()
        .map(|id| {
            (
                id,
                missing("SECTOR_UNKNOWN", format!("{own}: no atlas sector")),
            )
        })
        .collect();
    };
    let peers: Vec<&SectorMember> = members
        .iter()
        .filter(|member| member.sector.as_deref() == Some(sector.as_str()))
        .collect();
    let today: Vec<stock_data::sector_rs::SectorMemberReturn> = peers
        .iter()
        .filter_map(|member| {
            Some(stock_data::sector_rs::SectorMemberReturn::new(
                &member.instrument,
                &sector,
                member.cap?,
                member.today_pct?,
            ))
        })
        .collect();
    let today_reading = if today.len() < SECTOR_MIN_MEMBERS {
        counted(
            "SECTOR_TOO_FEW_MEMBERS",
            count(today.len()),
            format!(
                "{sector}: {} of {} members with a change today",
                today.len(),
                peers.len()
            ),
        )
    } else {
        match stock_data::sector_rs::cap_weighted_return(&today) {
            Some((mean, _)) => Ok(mean),
            None => counted(
                "SECTOR_TOO_FEW_MEMBERS",
                0,
                format!("{sector}: no positive cap"),
            ),
        }
    };
    let hot = |member: &&SectorMember| {
        (in_session && member.listed)
            || member
                .today_pct
                .is_some_and(|change| change >= NEAR_LIMIT_PCT)
    };
    let hot_reading = match (in_session, book.state) {
        (true, RankState::Unknown(why)) => counted(
            rank_code(why),
            1,
            format!("{sector}: the lists are not known"),
        ),
        _ => Ok(peers.iter().filter(|member| hot(member)).count() as f64),
    };
    let ranked: Vec<stock_data::sector_rs::SectorMemberReturn> = members
        .iter()
        .filter_map(|member| {
            Some(stock_data::sector_rs::SectorMemberReturn::new(
                &member.instrument,
                member.sector.as_deref()?,
                member.cap?,
                member.return_pct?,
            ))
        })
        .collect();
    let map = stock_data::sector_rs::compute_sector_rs_map(&ranked, Default::default());
    let rs_reading = match map.get(&sector) {
        None => {
            let held = ranked
                .iter()
                .filter(|member| member.sector == sector)
                .count();
            counted(
                "SECTOR_TOO_FEW_MEMBERS",
                count(held),
                format!("{sector}: {held} members with a return, the kernel dropped the sector"),
            )
        }
        Some(signal) => match stock_data::sector_rs::normalize_sector_strength(Some(signal)) {
            Some(strength) => Ok(strength),
            None => counted(
                "SECTOR_RS_TOO_FEW_SECTORS",
                count(signal.n_sectors),
                format!("{} ranked sectors", signal.n_sectors),
            ),
        },
    };
    vec![
        (SECTOR_RETURN_TODAY_PCT, today_reading),
        (SECTOR_HOT_COUNT, hot_reading),
        (SECTOR_RS_STRENGTH, rs_reading),
    ]
}

// ── the facts: the market axis, the structure, the bands at E (FEAT-SCORE-READINGS ②) ────────

/// The market regime fact (af `derive_regime.rs` `REGIME`).
pub const REGIME_FACT: &str = "REGIME.COMPOSITE";

/// The market regime's bucket the score tables are chosen by (정민님 2026-10-13, lead 46): four,
/// from `REGIME.COMPOSITE`'s labels (`stock_data::regime`) — volatility `elevated` or `panic` is
/// [`REGIME_HIGH_VOL`] whatever the trend; else the trend `bull` [`REGIME_UPTREND`], `sideways`
/// [`REGIME_RANGE`], `bear` [`REGIME_DOWNTREND`].
pub const REGIME_UPTREND: &str = "UPTREND";
/// See [`REGIME_UPTREND`].
pub const REGIME_RANGE: &str = "RANGE";
/// See [`REGIME_UPTREND`].
pub const REGIME_DOWNTREND: &str = "DOWNTREND";
/// See [`REGIME_UPTREND`].
pub const REGIME_HIGH_VOL: &str = "HIGH_VOL";

/// The market breadth fact (af `derive_regime.rs` `BREADTH`).
pub const BREADTH_FACT: &str = "BREADTH.INTERNALS";
/// The structure tiers fact (the host's `derive::TIERS`).
pub const TIERS_FACT: &str = "STRUCTURE.TIERS";
/// `STRUCTURE.CONFLUENCE`'s D1 trend code (the host's `derive::TREND_D1`).
pub const TREND_D1: &str = "trend_d1";
/// `STRUCTURE.CONFLUENCE`'s W1 trend code (the host's `derive::TREND_W1`).
pub const TREND_W1: &str = "trend_w1";
/// `STRUCTURE.TIERS`' alignment code (the host's `derive_tiers::TIERS_ALIGNMENT`).
pub const TIERS_ALIGNMENT: &str = "tiers_alignment";
/// `STRUCTURE.CONFLUENCE`'s pressure down (the host's `derive::HOLD_PRESSURE_DOWN`): the hold of
/// the band holding the price is the kernel's over it.
pub const HOLD_PRESSURE_DOWN: &str = "hold_pressure_down";

/// The regime bucket of the instrument's market at the view (module doc's market axis), `regime`
/// its `REGIME.COMPOSITE` fact as the view holds it: `Err` = `(cause, number)` — `NO_REGIME_FACT`,
/// `REGIME_STALE` / `REGIME_MISSING` / `REGIME_NOT_USABLE`, `REGIME_BENCHMARK_SHORT` (number = the
/// benchmark bars held), `REGIME_UNDECIDED` (a label the kernel left without a cause the bucket
/// can read). Volatility undecided is no bucket: a high volatility market would be read as its
/// trend.
///
/// # Errors
///
/// No bucket, and why (above).
pub fn regime_bucket(
    instrument: &str,
    regime: Option<&FactSnapshot>,
) -> Result<&'static str, (&'static str, i64)> {
    let fact = usable_fact(
        instrument,
        regime,
        REGIME_FACT,
        "NO_REGIME_FACT",
        ["REGIME_STALE", "REGIME_MISSING", "REGIME_NOT_USABLE"],
    )
    .map_err(|missing| (missing.code, missing.value))?;
    let code = |key: &str| fact.codes.get(key).map(String::as_str).unwrap_or_default();
    let undecided = |label: &str| {
        if label.contains('/') {
            ("REGIME_BENCHMARK_SHORT", first_number(label))
        } else {
            ("REGIME_UNDECIDED", 1)
        }
    };
    let volatility = code("regime_volatility");
    match volatility {
        "elevated" | "panic" => return Ok(REGIME_HIGH_VOL),
        "calm" | "normal" => {}
        other => return Err(undecided(other)),
    }
    match code("regime_trend") {
        "bull" => Ok(REGIME_UPTREND),
        "sideways" => Ok(REGIME_RANGE),
        "bear" => Ok(REGIME_DOWNTREND),
        other => Err(undecided(other)),
    }
}

/// `breadth_above_sma50_pct` (module doc's market axis) of the instrument's `BREADTH.INTERNALS`
/// fact as the view holds it: the kernel's `breadth_cause` first (the members it held), then the
/// fact's usability, then `above_ma50_pct` or the kernel's blank reasons.
pub fn breadth_reading(instrument: &str, breadth: Option<&FactSnapshot>) -> Reading {
    if let Some(cause) = breadth.and_then(|fact| fact.codes.get("breadth_cause")) {
        // "표본 부족: <session> 등락 집계 종목 20개 미만 (봉 보유 <n>)": the members held.
        let held = cause.rsplit("봉 보유").next().map_or(1, first_number);
        return counted("BREADTH_TOO_FEW_MEMBERS", held, cause.clone());
    }
    let fact = usable_fact(
        instrument,
        breadth,
        BREADTH_FACT,
        "NO_BREADTH_FACT",
        ["BREADTH_STALE", "BREADTH_MISSING", "BREADTH_NOT_USABLE"],
    )?;
    match fact.values.get("above_ma50_pct") {
        Some(value) => Ok(to_f64(*value)),
        None => missing(
            "BREADTH_BLANK",
            fact.codes
                .get("breadth_blank_reasons")
                .cloned()
                .unwrap_or_default(),
        ),
    }
}

/// `fact` (of `capability`) when its capability is `HEALTHY` or `DEGRADED`, else the cause. The
/// view's quality is the snapshot's `capability_quality` (the host's fill states `MISSING` for a
/// fact without a capability state, where its own reader said `NOT_USABLE` — a case the truth
/// view does not produce).
fn usable_fact<'f>(
    instrument: &str,
    fact: Option<&'f FactSnapshot>,
    capability: &str,
    absent: &'static str,
    below: [&'static str; 3],
) -> Result<&'f FactSnapshot, Missing> {
    let Some(fact) = fact else {
        return Err(Missing {
            code: absent,
            value: 1,
            detail: format!("{instrument} has no {capability} fact"),
        });
    };
    match fact.capability_quality {
        Quality::Healthy | Quality::Degraded => Ok(fact),
        Quality::Stale => Err(Missing {
            code: below[0],
            value: 1,
            detail: format!("{capability} stale"),
        }),
        Quality::Missing => Err(Missing {
            code: below[1],
            value: 1,
            detail: format!("{capability} missing"),
        }),
        other => Err(Missing {
            code: below[2],
            value: 1,
            detail: format!("{capability} {:?}", Some(other)),
        }),
    }
}

/// The first number of `text` (`"벤치마크 일봉 180/264"` → 180); `1` without one.
fn first_number(text: &str) -> i64 {
    text.split(|c: char| !c.is_ascii_digit())
        .find(|part| !part.is_empty())
        .and_then(|part| part.parse().ok())
        .unwrap_or(1)
}

/// The fact when its capability is `HEALTHY` — the structure rows' gate (the host's
/// `view_readings` and `confluence_zones`).
fn healthy(fact: Option<&FactSnapshot>) -> Option<&FactSnapshot> {
    fact.filter(|fact| fact.capability_quality == Quality::Healthy)
}

/// The structure rows (the host's runner `view_readings`, c2 STR-32 §0-2): `trend_d1_hh_hl` /
/// `trend_w1_hh_hl` of `STRUCTURE.CONFLUENCE` and `tiers_alignment_rank` of `STRUCTURE.TIERS`,
/// each fact read only when its capability is `HEALTHY`.
pub fn structure_readings(
    confluence: Option<&FactSnapshot>,
    tiers: Option<&FactSnapshot>,
) -> Vec<(&'static str, Reading)> {
    let confluence = healthy(confluence);
    let code = |key: &str| confluence.and_then(|fact| fact.codes.get(key).map(String::as_str));
    let tiers = healthy(tiers).map(|fact| fact.codes.get(TIERS_ALIGNMENT).map(String::as_str));
    let trend = |key: &str| -> Reading {
        match confluence {
            None => Err(Missing {
                code: "NO_CONFLUENCE_FACT",
                value: 1,
                detail: String::new(),
            }),
            Some(_) => hh_hl(code(key)),
        }
    };
    vec![
        (TREND_D1_HH_HL, trend(TREND_D1)),
        (TREND_W1_HH_HL, trend(TREND_W1)),
        (TIERS_ALIGNMENT_RANK, tiers_alignment_rank(tiers)),
    ]
}

/// The nearest `STRUCTURE.CONFLUENCE` resistance band's low (`res1_lo`, af 221b3f23) for the
/// draft's `next_resistance_r` (the host's runner `resistance_above`): `Ok(None)` = the fact
/// states no band above.
///
/// # Errors
///
/// `NO_CONFLUENCE_FACT`: no healthy fact.
pub fn resistance_above(confluence: Option<&FactSnapshot>) -> Result<Option<Price>, &'static str> {
    let Some(fact) = healthy(confluence) else {
        return Err("NO_CONFLUENCE_FACT");
    };
    Ok(fact.values.get("res1_lo").copied())
}

/// One `STRUCTURE.CONFLUENCE` band: `(lo, hi, evidence_n, timeframes, hold, inside)` — the hold
/// score (rule `.7`, [`crate::score_geometry::ZoneHold`]) or why it has none; `inside` = the band
/// holding the price (`in_*`), whose hold is the kernel's over the pressure down (the host's
/// `plan::Zone`).
pub type Zone = (Price, Price, u32, u32, Result<f64, &'static str>, bool);

/// Every `STRUCTURE.CONFLUENCE` band (`in_*`, `sup<k>_*`, `res<k>_*`, k = 1..5) as [`Zone`]s —
/// the timeframes counted from its `*_tfs` code (`W1+D1+H1` = 3); a band missing a key is left
/// out (the host's runner `confluence_zones`).
///
/// # Errors
///
/// `NO_CONFLUENCE_FACT`: no healthy fact.
pub fn confluence_zones(confluence: Option<&FactSnapshot>) -> Result<Vec<Zone>, &'static str> {
    let Some(fact) = healthy(confluence) else {
        return Err("NO_CONFLUENCE_FACT");
    };
    let mut prefixes = vec!["in".to_owned()];
    for k in 1..=5 {
        prefixes.push(format!("sup{k}"));
        prefixes.push(format!("res{k}"));
    }
    Ok(prefixes
        .iter()
        .filter_map(|prefix| {
            let value = |field: &str| fact.values.get(&format!("{prefix}_{field}")).copied();
            let (lo, hi, evidence) = (value("lo")?, value("hi")?, value("evidence_n")?);
            let tfs = fact
                .codes
                .get(&format!("{prefix}_tfs"))
                .map_or(0, |tfs| tfs.split('+').filter(|tf| !tf.is_empty()).count());
            // af publishes no hold for the band holding the price (it has no side): PB-PULL
            // buys it as a support, so its hold is the kernel's over the pressure down.
            let hold = if prefix == "in" {
                value("strength").and_then(|strength| {
                    hold_score(
                        to_f64(strength),
                        fact.values
                            .get(HOLD_PRESSURE_DOWN)
                            .map(|pressure| to_f64(*pressure)),
                    )
                })
            } else {
                value("hold").map(to_f64)
            };
            Some((
                lo,
                hi,
                u32::try_from(evidence.raw()).ok()?,
                u32::try_from(tfs).ok()?,
                hold.ok_or("HOLD_PRESSURE_UNSTATED"),
                prefix == "in",
            ))
        })
        .collect())
}

/// The draft's rows of the bands around its `E` ([`draft_bands`]).
#[derive(Clone, Debug, PartialEq)]
pub struct DraftBands {
    /// `next_resistance_r` when a band is above, and the zone at `E`'s three rows — values or
    /// causes.
    pub readings: Vec<(&'static str, Reading)>,
    /// The known states `(id, code, f_ppm)`: [`NO_BAND_ABOVE`] (f = 1), [`NO_BAND_AT_E`] (f = 0).
    pub states: Vec<(&'static str, &'static str, u32)>,
    /// Which band `zone_hold_at_e` read: `in_band` · `side_band` (the card records it, rule .7).
    pub hold_basis: Option<&'static str>,
}

/// The draft's rows of the bands around its `E` (the host's `plan::score_supply`), `h` its `H`
/// (`E` when it has none): `next_resistance_r` — the room to `resistance` in R, or the known
/// state that no band is above (f = 1), never a made-up R — and the zone at `E` within
/// `(E − H)/2` of `zones`: its evidence, its timeframes and (rule .7, PB-PULL's) its hold, or the
/// known state that no band lies there (f = 0) for each. The host's guard against a second
/// producer of these ids goes: the runner never stated them, and the layer is the one producer.
pub fn draft_bands(
    e: f64,
    h: f64,
    resistance: Result<Option<Price>, &'static str>,
    zones: &Result<Vec<Zone>, &'static str>,
) -> DraftBands {
    let resistance = next_resistance_r(&resistance.map(|band| band.map(to_f64)), e, h);
    let mut states: Vec<(&'static str, &'static str, u32)> = match &resistance {
        Ok(None) => vec![(NEXT_RESISTANCE_R, NO_BAND_ABOVE, PPM)],
        _ => Vec::new(),
    };
    let mut readings: Vec<(&'static str, Reading)> = match resistance {
        Ok(Some(r)) => vec![(NEXT_RESISTANCE_R, Ok(r))],
        Ok(None) => Vec::new(),
        Err(missing) => vec![(NEXT_RESISTANCE_R, Err(missing))],
    };
    let zone_ids = [ZONE_EVIDENCE_COUNT, ZONE_TIMEFRAME_COUNT, ZONE_HOLD_AT_E];
    let mut hold_basis = None;
    match zones {
        Err(cause) => {
            for &id in &zone_ids {
                readings.push((
                    id,
                    Err(Missing {
                        code: cause,
                        value: 1,
                        detail: "the level engine's bands".to_owned(),
                    }),
                ));
            }
        }
        Ok(bands) => {
            let bands: Vec<ZoneBand> = bands
                .iter()
                .map(|(lo, hi, evidence, tfs, hold, inside)| {
                    (to_f64(*lo), to_f64(*hi), *evidence, *tfs, *hold, *inside)
                })
                .collect();
            match zone_at(&bands, e, (e - h).max(0.0) / 2.0) {
                Some((evidence, tfs, hold, inside)) => {
                    readings.push((ZONE_EVIDENCE_COUNT, Ok(f64::from(evidence))));
                    readings.push((ZONE_TIMEFRAME_COUNT, Ok(f64::from(tfs))));
                    hold_basis = Some(if inside { "in_band" } else { "side_band" });
                    readings.push((
                        ZONE_HOLD_AT_E,
                        hold.map_err(|code| Missing {
                            code,
                            value: 1,
                            detail: "the band at E".to_owned(),
                        }),
                    ));
                }
                None => {
                    for &id in &zone_ids {
                        states.push((id, NO_BAND_AT_E, 0));
                    }
                }
            }
        }
    }
    DraftBands {
        readings,
        states,
        hold_basis,
    }
}

// ── the time-of-day RVOL (FEAT-SCORE-READINGS ③) ─────────────────────────────────────────────

/// The session's accumulation fact (the host's `derive::SESSION_ACTIVITY`).
pub const SESSION_ACTIVITY_FACT: &str = "SESSION.ACTIVITY";
/// `SESSION.ACTIVITY`'s regular volume so far (the host's `derive::SESSION_VOLUME`).
pub const SESSION_VOLUME: &str = "session_volume";
/// `SESSION.ACTIVITY`'s session start (the host's `derive::SESSION_START_NS`).
pub const SESSION_START_NS: &str = "session_start_ns";
/// The opening minutes in which the time-of-day RVOL states nothing: the opening range's five
/// minutes (`[U]`, STR-32 §2 ORB width; the host's runner `RVOL_TOD_OPENING_FLOOR_NS`).
pub const RVOL_TOD_OPENING_FLOOR_NS: i64 = 5 * 60 * 1_000_000_000;

/// `rvol_tod` (STR-32 §0-2; the host's runner `rvol_tod`): the session's regular volume so far —
/// the instrument's `SESSION.ACTIVITY` fact, read only when its capability is `HEALTHY` and of
/// the decision's local date — over the mean cumulative regular volume at the same offset of its
/// newest [`BASELINE_SESSIONS`] known sessions as knowable at the session's regular open
/// (`session_open` of its date; the host's book answer, [`TodBaseline`], read only when it was
/// asked at this session, cutoff and offset); `stock_data::intraday_levels::rvol_time_of_day`,
/// nothing stated in the first [`RVOL_TOD_OPENING_FLOOR_NS`]. A baseline the host did not hand
/// is `RVOL_TOD_BASELINE_NOT_SUPPLIED`, one asked at another instant
/// `RVOL_TOD_BASELINE_NOT_AT_INSTANT` — the layer's own causes for its fill.
pub fn rvol_tod(
    market: MarketId,
    instrument: &str,
    activity: Option<&FactSnapshot>,
    session_open: impl Fn(NaiveDate) -> Option<i64>,
    baseline: Option<&TodBaseline>,
    now_ns: i64,
) -> Reading {
    let missing = |code: &'static str, detail: String| -> Reading {
        Err(Missing {
            code,
            value: 1,
            detail,
        })
    };
    let Some(fact) = activity else {
        return missing("NO_SESSION_ACTIVITY", format!("{instrument}: no fact"));
    };
    if fact.capability_quality != Quality::Healthy {
        return missing(
            "SESSION_ACTIVITY_NOT_HEALTHY",
            format!("{instrument}: {:?}", Some(fact.capability_quality)),
        );
    }
    let (Some(volume), Some(start)) = (
        fact.values.get(SESSION_VOLUME).copied(),
        fact.values.get(SESSION_START_NS).copied(),
    ) else {
        return missing(
            "NO_SESSION_ACTIVITY",
            format!("{instrument}: no {SESSION_VOLUME} / {SESSION_START_NS}"),
        );
    };
    let tz = market_tz(market);
    let date = local_datetime(start.raw(), tz).date_naive();
    if date != local_datetime(now_ns, tz).date_naive() {
        return missing(
            "NO_SESSION_ACTIVITY",
            format!("{instrument}: the activity is of {date}"),
        );
    }
    let Some(cutoff) = session_open(date) else {
        return missing("CALENDAR_UNKNOWN", format!("{date}"));
    };
    let elapsed = now_ns.saturating_sub(start.raw());
    let Some(baseline) = baseline else {
        return missing(
            "RVOL_TOD_BASELINE_NOT_SUPPLIED",
            format!("{instrument}: no baseline of {date} handed"),
        );
    };
    if (baseline.session, baseline.cutoff_ns, baseline.elapsed_ns) != (date, cutoff, elapsed) {
        return missing(
            "RVOL_TOD_BASELINE_NOT_AT_INSTANT",
            format!(
                "{instrument}: the baseline is of {} as of {} at {} ns, the reading of {date} as \
                 of {cutoff} at {elapsed} ns",
                baseline.session, baseline.cutoff_ns, baseline.elapsed_ns
            ),
        );
    }
    let past = match &baseline.past {
        Ok(past) => past,
        Err((code, value, why)) => {
            return Err(Missing {
                code: *code,
                value: *value,
                detail: why.clone(),
            });
        }
    };
    match rvol_time_of_day(
        volume.raw(),
        past,
        elapsed,
        RVOL_TOD_OPENING_FLOOR_NS,
        BASELINE_SESSIONS,
    ) {
        Ok(Some(rvol)) => Ok(to_f64(rvol)),
        Ok(None) if elapsed < RVOL_TOD_OPENING_FLOOR_NS => missing(
            "RVOL_TOD_OPENING_FLOOR",
            format!("{} s into the session", elapsed / 1_000_000_000),
        ),
        Ok(None) => missing(
            "RVOL_TOD_ZERO_BASELINE",
            format!("no volume at this offset in the {BASELINE_SESSIONS} past sessions"),
        ),
        Err(error) => missing("RVOL_TOD_UNREADABLE", error.to_string()),
    }
}

// ── the 3-month relative strength (FEAT-SCORE-READINGS ③) ────────────────────────────────────

/// `rs_3m_vs_market_pp` and `rs_3m_vs_sector_pp` (the host's runner `rs_readings`; lead 46: the
/// producers the weight priors' strongest axis lacked) over the host's answers ([`RsInputs`]): the
/// instrument's adjusted window return less its index's (`score_geometry::rs_vs_market`), and less
/// its sector peers' cap-weighted one over the same window (`rs_vs_sector`) — the window its own
/// (`rs_window`), its own return first (`D1_HISTORY_SHORT`, `D1_NOT_POSITIVE`), then the peers.
/// Peers read over another window are `RS_PEERS_NOT_AT_WINDOW`, and inputs not handed
/// `RS_NOT_SUPPLIED` — the layer's causes for its fill.
pub fn rs_readings(rs: Option<&RsInputs>) -> Vec<(&'static str, Reading)> {
    let Some(rs) = rs else {
        let why = Missing {
            code: "RS_NOT_SUPPLIED",
            value: 1,
            detail: "no RS inputs handed".to_owned(),
        };
        return vec![
            (RS_3M_VS_MARKET_PP, Err(why.clone())),
            (RS_3M_VS_SECTOR_PP, Err(why)),
        ];
    };
    let own = rs.own_adjusted_d1.as_slice();
    let vs_market = rs
        .index
        .clone()
        .and_then(|(index, lane)| rs_vs_market(own, &lane, &index));
    let vs_sector = (|| {
        let (start, end) = rs_window(own, |_| true)?.ok_or_else(|| Missing {
            code: "D1_HISTORY_SHORT",
            value: 0,
            detail: "no window end".to_owned(),
        })?;
        let own_pct = window_return_pct(own, start, end).ok_or_else(|| Missing {
            code: "D1_NOT_POSITIVE",
            value: 1,
            detail: "the window's start close is not positive".to_owned(),
        })?;
        let peers = rs.sector_peers.clone()?;
        if peers.window != (start, end) {
            return Err(Missing {
                code: "RS_PEERS_NOT_AT_WINDOW",
                value: 1,
                detail: format!(
                    "the peers are over {:?}, the instrument's window is {:?}",
                    peers.window,
                    (start, end)
                ),
            });
        }
        rs_vs_sector(own_pct, &peers.peers)
    })();
    vec![
        (RS_3M_VS_MARKET_PP, vs_market),
        (RS_3M_VS_SECTOR_PP, vs_sector),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::numeric::Price;

    fn d1(volumes: &[i64], closes: &[i64]) -> Vec<Bar> {
        volumes
            .iter()
            .zip(closes)
            .enumerate()
            .map(|(i, (v, c))| {
                let p = |x: i64| Price::new(x, 0).unwrap();
                Bar::new(
                    i as i64 * 86_400_000_000_000,
                    p(*c),
                    p(c + 1),
                    p(c - 1),
                    p(*c),
                    *v,
                )
                .unwrap()
            })
            .collect()
    }

    #[test]
    fn the_capitulation_bar_is_the_lowest_low_over_the_fifty_before_it() {
        let mut volumes = vec![100; 60];
        let mut closes = vec![1000; 60];
        volumes[55] = 400;
        closes[55] = 900;
        let bars = d1(&volumes, &closes);
        assert_eq!(capitulation_volume_multiple(&bars), Ok(4.0));
        let short = d1(&volumes[..30], &closes[..30]);
        assert_eq!(
            capitulation_volume_multiple(&short).unwrap_err().code,
            "D1_HISTORY_SHORT"
        );
    }

    #[test]
    fn the_sector_rank_counts_the_peers_ahead() {
        assert_eq!(
            sector_leader_rank(Some("S"), Some(0.10), &[Some(0.2), Some(0.05), None]),
            Ok(2.0)
        );
        assert_eq!(
            sector_leader_rank(Some("S"), Some(0.10), &[None])
                .unwrap_err()
                .code,
            "SECTOR_TOO_FEW_MEMBERS"
        );
        assert_eq!(
            sector_leader_rank(None, Some(0.1), &[]).unwrap_err().code,
            "SECTOR_UNKNOWN"
        );
    }

    fn snapshot(
        quality: Quality,
        values: &[(&str, i64, u8)],
        codes: &[(&str, &str)],
    ) -> FactSnapshot {
        FactSnapshot {
            capability_quality: quality,
            occurred_ns: 1,
            available_ns: 1,
            values: values
                .iter()
                .map(|(key, raw, scale)| {
                    ((*key).to_owned(), Price::new(*raw, *scale).expect("value"))
                })
                .collect(),
            codes: codes
                .iter()
                .map(|(key, code)| ((*key).to_owned(), (*code).to_owned()))
                .collect(),
            flags: std::collections::BTreeMap::new(),
        }
    }

    /// The bucket is volatility first, then the trend; an undecided label says why — the
    /// benchmark bars held when it counts them — and a fact below `DEGRADED` names its state.
    #[test]
    fn the_regime_bucket_reads_volatility_then_the_trend() {
        let bucket = |quality, volatility, trend| {
            let fact = snapshot(
                quality,
                &[],
                &[("regime_volatility", volatility), ("regime_trend", trend)],
            );
            regime_bucket("KRX:005930", Some(&fact))
        };
        assert_eq!(
            bucket(Quality::Healthy, "panic", "bull"),
            Ok(REGIME_HIGH_VOL)
        );
        assert_eq!(
            bucket(Quality::Degraded, "calm", "bull"),
            Ok(REGIME_UPTREND)
        );
        assert_eq!(
            bucket(Quality::Healthy, "normal", "sideways"),
            Ok(REGIME_RANGE)
        );
        assert_eq!(
            bucket(Quality::Healthy, "normal", "bear"),
            Ok(REGIME_DOWNTREND)
        );
        assert_eq!(
            bucket(Quality::Healthy, "normal", "벤치마크 일봉 180/264"),
            Err(("REGIME_BENCHMARK_SHORT", 180))
        );
        assert_eq!(
            bucket(Quality::Healthy, "unknown", "bull"),
            Err(("REGIME_UNDECIDED", 1))
        );
        assert_eq!(
            bucket(Quality::Stale, "calm", "bull"),
            Err(("REGIME_STALE", 1))
        );
        assert_eq!(
            bucket(Quality::Conflicted, "calm", "bull"),
            Err(("REGIME_NOT_USABLE", 1))
        );
        assert_eq!(
            regime_bucket("KRX:005930", None),
            Err(("NO_REGIME_FACT", 1))
        );
    }

    /// The kernel's own cause comes first (the members it held); then the value, or the blank
    /// reasons.
    #[test]
    fn breadth_reads_the_kernels_cause_first() {
        let short = snapshot(
            Quality::Healthy,
            &[("above_ma50_pct", 61_500, 3)],
            &[(
                "breadth_cause",
                "표본 부족: 2026-10-14 등락 집계 종목 20개 미만 (봉 보유 12)",
            )],
        );
        let cause = breadth_reading("KRX:005930", Some(&short)).expect_err("too few");
        assert_eq!((cause.code, cause.value), ("BREADTH_TOO_FEW_MEMBERS", 12));
        let read = snapshot(Quality::Degraded, &[("above_ma50_pct", 61_500, 3)], &[]);
        assert_eq!(breadth_reading("KRX:005930", Some(&read)), Ok(61.5));
        let blank = snapshot(
            Quality::Healthy,
            &[],
            &[("breadth_blank_reasons", "no members")],
        );
        assert_eq!(
            breadth_reading("KRX:005930", Some(&blank))
                .expect_err("blank")
                .code,
            "BREADTH_BLANK"
        );
        assert_eq!(
            breadth_reading("KRX:005930", None).expect_err("none").code,
            "NO_BREADTH_FACT"
        );
    }

    /// The structure rows read a `HEALTHY` fact only: a degraded confluence is no fact.
    #[test]
    fn the_structure_rows_read_healthy_facts_only() {
        let confluence = snapshot(
            Quality::Healthy,
            &[],
            &[(TREND_D1, "HH_HL"), (TREND_W1, "LH_LL")],
        );
        let tiers = snapshot(Quality::Healthy, &[], &[(TIERS_ALIGNMENT, "ALIGNED_UP")]);
        let rows = structure_readings(Some(&confluence), Some(&tiers));
        assert_eq!(
            rows,
            vec![
                (TREND_D1_HH_HL, Ok(1.0)),
                (TREND_W1_HH_HL, Ok(0.0)),
                (TIERS_ALIGNMENT_RANK, Ok(3.0)),
            ]
        );
        let degraded = snapshot(Quality::Degraded, &[], &[(TREND_D1, "HH_HL")]);
        let rows = structure_readings(Some(&degraded), None);
        assert_eq!(
            rows[0].1.as_ref().expect_err("no fact").code,
            "NO_CONFLUENCE_FACT"
        );
        assert_eq!(
            rows[2].1.as_ref().expect_err("no fact").code,
            "NO_TIERS_FACT"
        );
    }

    /// The bands around E: a support band within (E − H)/2 is the zone at E with its own hold;
    /// none there is the known state for each zone row; no band above is the known state of the
    /// room, a band above its R.
    #[test]
    fn the_draft_reads_the_bands_around_its_entry() {
        let confluence = snapshot(
            Quality::Healthy,
            &[
                ("sup1_lo", 9_800, 0),
                ("sup1_hi", 9_900, 0),
                ("sup1_evidence_n", 4, 0),
                ("sup1_hold", 700, 3),
                ("res1_lo", 10_600, 0),
                ("res1_hi", 10_700, 0),
                ("res1_evidence_n", 2, 0),
                ("res1_hold", 400, 3),
            ],
            &[("sup1_tfs", "W1+D1+H1"), ("res1_tfs", "D1")],
        );
        let zones = confluence_zones(Some(&confluence));
        assert_eq!(zones.as_ref().map(Vec::len), Ok(2));
        // E 10,000, H 9,800: risk 200, reach 100 — sup1's top 9,900 is 100 away.
        let bands = draft_bands(
            10_000.0,
            9_800.0,
            resistance_above(Some(&confluence)),
            &zones,
        );
        assert_eq!(
            bands.readings,
            vec![
                (NEXT_RESISTANCE_R, Ok(3.0)),
                (ZONE_EVIDENCE_COUNT, Ok(4.0)),
                (ZONE_TIMEFRAME_COUNT, Ok(3.0)),
                (ZONE_HOLD_AT_E, Ok(0.7)),
            ]
        );
        assert!(bands.states.is_empty());
        assert_eq!(bands.hold_basis, Some("side_band"));
        // E 10,300: no band within 100, none above the room's band missing — the states.
        let none_above = snapshot(
            Quality::Healthy,
            &[
                ("sup1_lo", 9_800, 0),
                ("sup1_hi", 9_900, 0),
                ("sup1_evidence_n", 4, 0),
            ],
            &[],
        );
        let zones = confluence_zones(Some(&none_above));
        let bands = draft_bands(
            10_300.0,
            10_100.0,
            resistance_above(Some(&none_above)),
            &zones,
        );
        assert!(bands.readings.is_empty(), "{:?}", bands.readings);
        assert_eq!(
            bands.states,
            vec![
                (NEXT_RESISTANCE_R, NO_BAND_ABOVE, PPM),
                (ZONE_EVIDENCE_COUNT, NO_BAND_AT_E, 0),
                (ZONE_TIMEFRAME_COUNT, NO_BAND_AT_E, 0),
                (ZONE_HOLD_AT_E, NO_BAND_AT_E, 0),
            ]
        );
        // No healthy fact: every row's cause.
        let bands = draft_bands(
            10_000.0,
            9_800.0,
            resistance_above(None),
            &confluence_zones(None),
        );
        assert!(bands.states.is_empty());
        assert!(bands.readings.iter().all(
            |(_, reading)| reading.as_ref().expect_err("no fact").code == "NO_CONFLUENCE_FACT"
        ));
        assert_eq!(bands.readings.len(), 4);
    }

    fn depth(asks: &[(i64, i64)]) -> BookDepth {
        let mut ladder = [None; 10];
        for (k, &(price, qty)) in asks.iter().enumerate() {
            ladder[k] = Some((Price::new(price, 0).expect("price"), qty));
        }
        BookDepth {
            bid_sum5: None,
            ask_sum5: None,
            bid_sum10: None,
            ask_sum10: None,
            imbalance5: Some(Price::new(250_000, 6).expect("imbalance")),
            imbalance10: None,
            spread_ticks: Some(1),
            bids: [None; 10],
            asks: ladder,
            as_of_ns: 1_000_000_000,
            event_at_ns: 1_000_000_000,
            cause: None,
        }
    }

    /// SB-64 PB-BRK pivot sell depth: E 10,000 with D1 ATR 200 → the band's top 10,100; asks
    /// 10,050 × 300 and 10,100 × 200 count, 10,150 does not: 500. A ladder that ends under the
    /// top says so with the levels read.
    #[test]
    fn the_pivot_sell_depth_sums_the_asks_under_the_band_top() {
        let book = depth(&[(10_050, 300), (10_100, 200), (10_150, 900)]);
        assert_eq!(
            pivot_sell_depth(Some(&book), 10_000.0, Some(200.0)),
            Ok(500.0)
        );
        let short = depth(&[(10_050, 300)]);
        let Err(missing) = pivot_sell_depth(Some(&short), 10_000.0, Some(200.0)) else {
            panic!("a short ladder");
        };
        assert_eq!(
            (missing.code, missing.value),
            ("BOOK_LADDER_SHORT_OF_PIVOT", 1)
        );
        let Err(missing) = pivot_sell_depth(None, 10_000.0, Some(200.0)) else {
            panic!("no book");
        };
        assert_eq!(missing.code, "BOOK_NOT_COLLECTED");
    }

    /// SB-64 book and flow rows: a stated value, an unstated one by the book's cause, the age
    /// from the freshness clock; no flow row → every flow id `FLOW_NOT_COLLECTED`.
    #[test]
    fn book_and_flow_rows_say_why_a_value_is_missing() {
        let mut book = depth(&[(10_050, 300)]);
        book.cause = None;
        let rows = book_flow_readings(&Ok(Some(book)), &Ok(None), 3_000_000_000);
        let get = |id: &str| {
            rows.iter()
                .find(|(row, _)| *row == id)
                .map(|(_, r)| r.clone())
        };
        assert_eq!(get("book_imbalance5"), Some(Ok(0.25)));
        assert_eq!(get("book_age_ms"), Some(Ok(2_000.0)));
        let Some(Err(missing)) = get("book_imbalance10") else {
            panic!("unstated");
        };
        assert_eq!(missing.code, "BOOK_VALUE_UNSTATED");
        let Some(Err(missing)) = get("flow_cttr_last") else {
            panic!("no flow");
        };
        assert_eq!(missing.code, "FLOW_NOT_COLLECTED");
        assert_eq!(rows.len(), 11);
    }

    fn member(id: &str, sector: &str, today: f64, ret: f64, listed: bool) -> SectorMember {
        SectorMember {
            instrument: id.to_owned(),
            sector: Some(sector.to_owned()),
            cap: Some(1e11),
            today_pct: Some(today),
            return_pct: Some(ret),
            listed,
        }
    }

    /// 정민님 05:3x: a sector of limit-up names is hot — its return today, how many of it are
    /// listed or near the limit, its RS rank; an unknown sector says so.
    #[test]
    fn a_sector_of_limit_up_names_reads_hot() {
        let mut members = vec![
            member("A", "건설", 29.9, 10.0, true),
            member("B", "건설", 26.0, 8.0, false),
            member("C", "건설", 3.0, 6.0, false),
        ];
        for (k, sector) in ["반도체", "은행", "화학", "유통"].iter().enumerate() {
            for j in 0..3 {
                members.push(member(&format!("{k}{j}"), sector, 0.0, -(k as f64), false));
            }
        }
        let book = RankView::empty(RankState::Ready);
        let readings = sector_heat_readings("A", &members, true, &book);
        let value = |id: &str| readings.iter().find(|(r, _)| *r == id).unwrap().1.clone();
        let today = value(SECTOR_RETURN_TODAY_PCT).unwrap();
        assert!((today - (29.9 + 26.0 + 3.0) / 3.0).abs() < 1e-9);
        assert_eq!(
            value(SECTOR_HOT_COUNT),
            Ok(2.0),
            "A listed, B near the limit"
        );
        assert_eq!(
            value(SECTOR_RS_STRENGTH),
            Ok(1.0),
            "the strongest of five sectors"
        );
        let unknown = sector_heat_readings("Z", &members, true, &book);
        assert!(
            unknown
                .iter()
                .all(|(_, r)| r.as_ref().unwrap_err().code == "SECTOR_UNKNOWN")
        );
    }

    #[test]
    fn a_name_off_the_list_of_a_fresh_book_ranks_past_it() {
        let book = RankView::empty(RankState::Ready);
        let readings = intraday_readings("005930", &[], 0, M1_NS, Some(100.0), &book);
        assert_eq!(readings[0], (INTRADAY_RANK, Ok(31.0)));
        assert_eq!(readings[1].1.as_ref().unwrap_err().code, "NO_SESSION_M1");
        let stale = RankView::empty(RankState::Unknown(RankUnknown::Stale));
        let readings = intraday_readings("005930", &[], 0, M1_NS, None, &stale);
        assert_eq!(readings[0].1.as_ref().unwrap_err().code, "RANK_STALE");
    }

    /// The lists are read past one page (2026-10-13): a name off a book that lists 120 lines
    /// ranks 121, never above a listed one.
    #[test]
    fn a_name_off_a_deep_list_ranks_past_its_deepest_line() {
        let mut book = RankView::empty(RankState::Ready);
        book.listings.insert(
            "000660".to_owned(),
            vec![crate::sources::RankLine {
                change_list: true,
                rank: 120,
                change_rate: None,
            }],
        );
        assert_eq!(unlisted_rank(&book), 121);
        let readings = intraday_readings("005930", &[], 0, M1_NS, Some(100.0), &book);
        assert_eq!(readings[0], (INTRADAY_RANK, Ok(121.0)));
    }

    /// `rvol_tod` (the host had no golden): the session's volume over the book's baseline at the
    /// same offset — 3,000 over twenty sessions of 1,000 is 3.0 — and each cause: a fact below
    /// `HEALTHY`, an activity of another day, no session that day, the opening five minutes, the
    /// book's own refusal with its number, and a baseline not handed or asked at another offset.
    #[test]
    fn the_time_of_day_rvol_reads_the_books_baseline_at_its_own_offset() {
        let day = NaiveDate::from_ymd_opt(2026, 10, 5).expect("a date");
        // 09:00 KST.
        let open = day
            .and_hms_opt(0, 0, 0)
            .expect("midnight UTC")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("ns");
        let minute = 60 * 1_000_000_000;
        let activity = |quality, start: i64| {
            snapshot(
                quality,
                &[(SESSION_VOLUME, 3_000, 0), (SESSION_START_NS, start, 0)],
                &[],
            )
        };
        let healthy = activity(Quality::Healthy, open);
        let baseline = |elapsed: i64, past| TodBaseline {
            session: day,
            cutoff_ns: open,
            elapsed_ns: elapsed,
            past,
        };
        let at = |fact: &FactSnapshot, baseline: Option<&TodBaseline>, now: i64| {
            rvol_tod(
                MarketId::Kr,
                "KRX:005930",
                Some(fact),
                |date| (date == day).then_some(open),
                baseline,
                now,
            )
        };
        let twenty = baseline(30 * minute, Ok(vec![1_000; 20]));
        assert_eq!(at(&healthy, Some(&twenty), open + 30 * minute), Ok(3.0));
        let code = |reading: Reading| reading.expect_err("no reading").code;
        assert_eq!(
            code(at(
                &activity(Quality::Degraded, open),
                Some(&twenty),
                open + 30 * minute
            )),
            "SESSION_ACTIVITY_NOT_HEALTHY"
        );
        assert_eq!(
            code(at(
                &activity(Quality::Healthy, open - 24 * 60 * minute),
                Some(&twenty),
                open + 30 * minute
            )),
            "NO_SESSION_ACTIVITY"
        );
        let early = baseline(2 * minute, Ok(vec![1_000; 20]));
        assert_eq!(
            code(at(&healthy, Some(&early), open + 2 * minute)),
            "RVOL_TOD_OPENING_FLOOR"
        );
        let short = baseline(
            30 * minute,
            Err((
                "RVOL_TOD_BASELINE_SHORT",
                12,
                "12 known sessions".to_owned(),
            )),
        );
        let refused = at(&healthy, Some(&short), open + 30 * minute).expect_err("short");
        assert_eq!(
            (refused.code, refused.value),
            ("RVOL_TOD_BASELINE_SHORT", 12)
        );
        assert_eq!(
            code(at(&healthy, None, open + 30 * minute)),
            "RVOL_TOD_BASELINE_NOT_SUPPLIED"
        );
        assert_eq!(
            code(at(&healthy, Some(&twenty), open + 31 * minute)),
            "RVOL_TOD_BASELINE_NOT_AT_INSTANT"
        );
        assert_eq!(
            code(rvol_tod(
                MarketId::Kr,
                "KRX:005930",
                Some(&healthy),
                |_| None,
                Some(&twenty),
                open + 30 * minute
            )),
            "CALENDAR_UNKNOWN"
        );
        assert_eq!(
            code(rvol_tod(
                MarketId::Kr,
                "KRX:005930",
                None,
                |_| Some(open),
                None,
                open
            )),
            "NO_SESSION_ACTIVITY"
        );
    }

    /// The RS rows over the host's answers (the kernels' golden is `score_geometry`'s): 64 bars,
    /// the stock +20 %, its index +10 % → +10 %p; peers at +10/+30/+20 % with caps 1/3/2 → −3.33 %p
    /// — read only over the instrument's own window; the host's index cause; nothing handed.
    #[test]
    fn the_rs_rows_read_the_hosts_answers_over_the_instruments_own_window() {
        use crate::score_geometry::RS_SESSIONS;
        use crate::sources::SectorPeers;
        const DAY: i64 = 86_400_000_000_000;
        let bars = |closes: &[i64]| -> Vec<Bar> {
            closes
                .iter()
                .enumerate()
                .map(|(i, close)| {
                    let p = Price::new(*close, 0).expect("price");
                    Bar::new(i64::try_from(i).expect("index") * DAY, p, p, p, p, 1).expect("bar")
                })
                .collect()
        };
        let mut own = vec![100; RS_SESSIONS];
        own.push(120);
        let mut index = vec![100; RS_SESSIONS];
        index.push(110);
        let own = bars(&own);
        let window = rs_window(&own, |_| true)
            .expect("a window")
            .expect("an end");
        let inputs = |window: (i64, i64), index_answer| RsInputs {
            own_adjusted_d1: own.clone(),
            index: index_answer,
            sector_peers: Ok(SectorPeers {
                window,
                peers: vec![(1.0, 10.0), (3.0, 30.0), (2.0, 20.0)],
            }),
        };
        let kospi = || Ok(("KRX:KOSPI".to_owned(), bars(&index)));
        let rows = rs_readings(Some(&inputs(window, kospi())));
        let market = rows[0].1.clone().expect("vs market");
        let sector = rows[1].1.clone().expect("vs sector");
        assert!((market - 10.0).abs() < 1e-9, "{market}");
        assert!((sector + 10.0 / 3.0).abs() < 1e-9, "{sector}");
        let shifted = rs_readings(Some(&inputs((window.0 + DAY, window.1), kospi())));
        assert_eq!(
            shifted[1].1.as_ref().expect_err("another window").code,
            "RS_PEERS_NOT_AT_WINDOW"
        );
        let unboarded = rs_readings(Some(&inputs(
            window,
            Err(Missing {
                code: "BOARD_UNKNOWN",
                value: 1,
                detail: String::new(),
            }),
        )));
        assert_eq!(
            unboarded[0].1.as_ref().expect_err("no index").code,
            "BOARD_UNKNOWN"
        );
        assert!(
            rs_readings(None)
                .iter()
                .all(|(_, reading)| reading.as_ref().expect_err("none").code == "RS_NOT_SUPPLIED")
        );
    }
}
