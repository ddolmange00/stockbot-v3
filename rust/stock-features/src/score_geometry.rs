//! The playbook score's geometric readings (`plan/impl/STR-32-playbooks.md` §0-2, c2's share of
//! the producers; rule [`SCORE_GEOMETRY_RULE`]) — each a value as of the decision, or the exact
//! cause it has none (정민님 2026-10-13 04:1x), in [`super::score_inputs`]'s shape.
//!
//! Instrument readings (the runner's, beside 02's in `score_readings`):
//!
//! | id | value | none when |
//! |---|---|---|
//! | `base_contractions` | the contractions of the instrument's D1 base (`screen::patterns::bases_v2`, the first that forms of VCP, cup with handle, flat base): VCP its contraction count, cup 2 (cup + handle), flat 1 | `NO_BASE` (each detector's reasons) |
//! | `base_last_contraction_pct` | the last contraction's depth, % of its high | `NO_BASE` |
//! | `breakout_close_location` | `(close − low) / (high − low)` of the latest completed M1 bar — the bar a PB-BRK fires on; 1 for a bar without range | `NO_SESSION_M1` |
//! | `m5_reclaim_strength_atr` | `(close − previous high)` of the latest two completed M5 bars ÷ the M5 ATR14 — negative when the bar closed under the previous high | `M5_HISTORY_SHORT` (fewer than 15 M5 bars) |
//! | `pullback_depth_atr` | (the highest high of the last [`PULLBACK_WINDOW`] D1 bars − the latest D1 close) ÷ the D1 ATR14 | `D1_HISTORY_SHORT` |
//!
//! | `trend_sma50_slope_pct` | the D1 SMA50 now over the SMA50 [`SLOPE_SESSIONS`] sessions ago − 1, % | `D1_HISTORY_SHORT` |
//! | `sma200_extension_pct` | the latest completed D1 close over the SMA200 of the last [`SMA200`] completed D1 closes (it included) − 1, % — how far over its SMA200 a pullback stands (the V3 pullback tables, S2 2026-10-26: the S1 harness's `F01`) | `D1_HISTORY_SHORT` (the bars held) · `D1_NOT_POSITIVE` |
//! | `trend_d1_hh_hl`, `trend_w1_hh_hl` | 1 when `STRUCTURE.CONFLUENCE` `trend_d1` / `trend_w1` (af 1212818c) is `HH_HL`, 0 for another structure | `NO_CONFLUENCE_FACT` · `PIVOTS_SHORT` (the fact's own reason) |
//! | `tiers_alignment_rank` | `STRUCTURE.TIERS` `tiers_alignment` (af d25b15af) ranked: `COUNTER_TREND` 0 · `RANGE` 1 · `PULLBACK_IN_UPTREND` 2 · `ALIGNED_UP` 3; the code itself goes on the link (`tiers_alignment_<code>`) | `NO_TIERS_FACT` · `TIERS_LONG_UNDECIDED` (af `TIERS_NOT_READY`: neither D1 nor W1 has a state) · `TIERS_CODE_UNKNOWN` |
//! | `catalyst_today` | 1 when a filing of the decision day carries a positive severity (`disclosure::catalyst`, af 4ec67ab4; the US 8-Ks by the same table since owner D5 2026-10-14 — no 8-K item is a positive since rule `.5`: 1.01 is recorded, 2026-10-29), 0 when the day's filings carry none, or when there are none and a receipt states the day's list read whole (`disclosure.rs` "Catalyst coverage", lead 6e 2026-10-14: KR the DART day-list receipt — every listed filing kept —, US the instrument's SEC fetch receipt of the day) | `DISCLOSURE_DAY_UNREAD` (no filing held today and no receipt states the day's list read whole: none seen is not none) · `CATALYST_DAY_UNKNOWN` |
//! | `high52w_nearness` | the latest completed D1 close ÷ the highest high of the [`BARS_52W`] completed D1 bars before it (weight priors §4-3: the judged day excluded) — over 1 on a new-high day; the raw value goes on the link (`score_raw_high52w_nearness`, §4-4 tallies 0.90–1.00 and ≥ 1.00 apart) | `D1_HISTORY_SHORT` (the bars held) · `D1_NOT_POSITIVE` |
//! | `no_news_window` | 1 when no material filing (`disclosure::classify` matched a category; its sign not judged) is dated from the pullback's start — the bar of the last [`PULLBACK_WINDOW`] D1 bars' highest high — through the previous closed session in the admissible DART list, and the poll holds none today; 0 when one is (lead 46 decision (b): today's poll silence is outside the definition; the span is stamped `no_news_window_from` / `_through`) | `D1_HISTORY_SHORT` · `US_8K_COVERAGE_UNSTATED` (US, SB-54: the SEC 8-Ks are read — a material one is 0 — but no receipt yet states how far a filer's list was fetched, so none found is not 1) · `NO_DISCLOSURE_SNAPSHOT` · `DISCLOSURE_LIST_SHORT` · `DISCLOSURE_LIST_MISSING` · `DISCLOSURE_SOURCE_UNSUPPORTED` · `CALENDAR_UNKNOWN` |
//!
//! `rs_3m_vs_sector_pp` below is the members' reading; where the deployment's table names the
//! instrument's sector index and the owner approved it (owner decision 12, 2026-10-13), the row
//! reads the index instead (`derive_sector.rs`, rule `.4`), stamped `sector_rows_basis_index`.
//!
//! Candidate readings (the planner's, from the draft's `E` and `H` — `plan.rs` `playbook_card`):
//!
//! | id | value | none when |
//! |---|---|---|
//! | `entry_pivot_distance_pct` | the quote's ask ÷ `E` − 1, % | `NO_QUOTE` |
//! | `zone_hold_at_e` | the hold score of the band `zone_evidence_count` reads (`sup<k>_hold`/`res<k>_hold`); the band holding the price has none published, so its hold is af's `hold_score` of its strength against `hold_pressure_down` — PB-PULL buys it as a support, stamped `zone_hold_at_e_basis_in_band` (else `_side_band`, lead 46) so Shadow tallies them apart; no band is the known state `NO_BAND_AT_E` at f = 0 | the runner's cause for the bands · `HOLD_PRESSURE_UNSTATED` (no pressure term had a window) |
//! | `zone_evidence_count`, `zone_timeframe_count` | the evidence count and the timeframes (`tfs`) of the `STRUCTURE.CONFLUENCE` band holding `E`, else the nearest within half the draft's risk; none there is the known state `NO_BAND_AT_E` at f = 0 | the runner's cause for the bands |
//! | `next_resistance_r` | (the nearest `STRUCTURE.CONFLUENCE` resistance band's low − `E`) ÷ (`E` − `H`); no band above is the known state `NO_BAND_ABOVE` at f = 1 — no raw value is made up for it (lead 46, 정민님 rule) | the runner's cause for the band (`NO_CONFLUENCE_FACT`, `CONFLUENCE_UNREADABLE`) |
//! | `rs_3m_vs_market_pp` | the instrument's [`RS_SESSIONS`]-session return on its adjusted `D1` (`derive_basis`: back-adjusted as knowable at the decision; the last continuous stretch) − the market benchmark's over the same two session ends, %p — the window ends at the latest completed session both hold (an index `D1` is the lake's settled bar) (the runner's `rs_index`: KR the instrument's board index — KOSPI or KOSDAQ, SB-56 `runner.derivations.board_benchmarks`; a market naming no boards, its benchmark) | `D1_HISTORY_SHORT` (the continuous bars held) · `INDEX_UNNAMED` · `INDEX_D1_MISSING` |
//! | `rs_3m_vs_sector_pp` | the same return − the cap-weighted mean return of its atlas sector's other members over the same ends (membership and caps as of the decision, each member on its own adjusted `D1`; the instrument itself left out) | `D1_HISTORY_SHORT` · `SECTOR_UNMAPPED` · `SECTOR_TOO_SMALL` (the members with a return and a cap, fewer than [`RS_SECTOR_MIN_PEERS`]) |
//! | `pullback_holds_breakout_low` | on the runner's last [`BREAKOUT_LOOKBACK`] completed D1 bars: the breakout day = the latest bar closing over `E` whose previous bar closed at or under it; 1 when no bar after it traded under its low, 0 when one did (PB-BRK-PB's and PB-RET's table; weight priors §4-3, Bulkowski ThrowPull) | `NO_BREAKOUT_DAY` (the bars read) · `PULLBACK_NOT_IN_D1` (the breakout day is the latest bar) |
//! | `breakout_volume_multiple` | the same breakout day's volume ÷ the mean volume of the [`BREAKOUT_VOLUME_SESSIONS`] completed D1 bars before it (the breakout day itself left out; the runner's [`BREAKOUT_CONTEXT`] bars) (PB-BRK-PB's and PB-RET's table, lead 46 pre-install review 7) | `NO_BREAKOUT_DAY` · `D1_HISTORY_SHORT` (the bars before the breakout day) · `VOLUME_MEAN_ZERO` |
//!
//! The feature layer's (FEAT-SCORE-READINGS, lead 2026-10-15): moved whole from the host's
//! `composition/score_geometry.rs` — pure over bars, a fact's codes and the draft's values — with
//! the rule and every definition unchanged.

use stock_data::bar::{Bar, to_f64};
use stock_data::indicators::wilder_atr;
use stock_data::screen::patterns::bases_v2;
use stock_data::screen::pyf::ohlcv_of;
use stock_data::structure::level_engine::BARS_52W;
use stock_strategy::playbook::score::{
    BASE_CONTRACTIONS, BASE_LAST_CONTRACTION_PCT, BREAKOUT_CLOSE_LOCATION, M5_RECLAIM_STRENGTH_ATR,
    PULLBACK_DEPTH_ATR,
};

use crate::score_inputs::{Missing, Reading};

/// Rule version of this module (bump on any change of a definition or a window).
pub const SCORE_GEOMETRY_RULE: &str = "score-geometry.2026-10-29.5";
/// The window the pullback's high is the highest of `[U]`.
pub const PULLBACK_WINDOW: usize = 10;
/// The relative-strength window: 63 completed sessions, three months (weight priors §4-1,
/// Jegadeesh-Titman) `[U]`.
pub const RS_SESSIONS: usize = 63;
/// The fewest other members a sector return is read over (lead 46).
pub const RS_SECTOR_MIN_PEERS: usize = 3;
/// How many of its latest bars an instrument's window end may step back to meet the index's.
const RS_END_SLACK: usize = 3;
/// The D1 bars `pullback_holds_breakout_low` looks back over for the breakout day `[U]`
/// (the runner's `ScoreContext::d1_recent`).
pub const BREAKOUT_LOOKBACK: usize = 30;
/// The sessions `breakout_volume_multiple`'s mean volume is taken over (`score.rs`
/// `BREAKOUT_VOLUME_MULTIPLE`: "50-session mean volume").
pub const BREAKOUT_VOLUME_SESSIONS: usize = 50;
/// The completed D1 bars the runner hands the planner (`ScoreContext::d1_recent`): the breakout
/// look-back and the volume mean's sessions before its oldest day.
pub const BREAKOUT_CONTEXT: usize = BREAKOUT_LOOKBACK + BREAKOUT_VOLUME_SESSIONS;
/// The ATR period of the M5 and D1 readings.
const ATR_PERIOD: usize = 14;
/// The state of `next_resistance_r` when no resistance band lies above: known, f = 1.
pub const NO_BAND_ABOVE: &str = "NO_BAND_ABOVE";
/// The state of the zone readings when no band lies at `E`: known, f = 0.
pub const NO_BAND_AT_E: &str = "NO_BAND_AT_E";
/// The SMA50 slope's span `[U]` (§0-2: "+5 % over 20 sessions = 1").
pub const SLOPE_SESSIONS: usize = 20;
const SMA: usize = 50;
/// The window of `sma200_extension_pct` (module doc).
pub const SMA200: usize = 200;

fn missing(code: &'static str, detail: impl Into<String>) -> Reading {
    Err(Missing {
        code,
        value: 1,
        detail: detail.into(),
    })
}

/// The instrument readings (module doc) of its completed D1, M5 and M1 bars, oldest first.
pub fn geometry_readings(d1: &[Bar], m5: &[Bar], m1: &[Bar]) -> Vec<(&'static str, Reading)> {
    let (contractions, last) = base_readings(d1);
    vec![
        (BASE_CONTRACTIONS, contractions),
        (BASE_LAST_CONTRACTION_PCT, last),
        (BREAKOUT_CLOSE_LOCATION, close_location(m1)),
        (M5_RECLAIM_STRENGTH_ATR, reclaim_strength(m5)),
        (PULLBACK_DEPTH_ATR, pullback_depth(d1)),
    ]
}

fn base_readings(d1: &[Bar]) -> (Reading, Reading) {
    let structure = ohlcv_of(d1);
    let depths = match bases_v2::vcp(&structure) {
        Ok(base) => base.depths,
        Err(vcp) => match bases_v2::cup_with_handle(&structure) {
            Ok(base) => base.depths,
            Err(cup) => match bases_v2::flat_base(&structure) {
                Ok(base) => base.depths,
                Err(flat) => {
                    let detail = format!("vcp {vcp:?} · cup {cup:?} · flat {flat:?}");
                    return (
                        missing("NO_BASE", detail.clone()),
                        missing("NO_BASE", detail),
                    );
                }
            },
        },
    };
    let Some(last) = depths.last().copied() else {
        return (
            missing("NO_BASE", "a base without a contraction"),
            missing("NO_BASE", "a base without a contraction"),
        );
    };
    (Ok(depths.len() as f64), Ok(last * 100.0))
}

fn close_location(m1: &[Bar]) -> Reading {
    let Some(bar) = m1.last() else {
        return missing("NO_SESSION_M1", "no completed M1 bar held");
    };
    let (high, low, close) = (to_f64(bar.high()), to_f64(bar.low()), to_f64(bar.close()));
    if high <= low {
        return Ok(1.0);
    }
    Ok((close - low) / (high - low))
}

fn reclaim_strength(m5: &[Bar]) -> Reading {
    if m5.len() <= ATR_PERIOD {
        return missing(
            "M5_HISTORY_SHORT",
            format!("{} M5 bars held, {} needed", m5.len(), ATR_PERIOD + 1),
        );
    }
    let atr = match wilder_atr(m5, ATR_PERIOD) {
        Ok(Some(atr)) if atr.stat() > 0.0 => atr.stat(),
        Ok(_) => return missing("M5_ATR_ZERO", "the M5 ATR14 is not positive"),
        Err(error) => return missing("M5_UNREADABLE", error.to_string()),
    };
    let (previous, latest) = (&m5[m5.len() - 2], &m5[m5.len() - 1]);
    Ok((to_f64(latest.close()) - to_f64(previous.high())) / atr)
}

fn pullback_depth(d1: &[Bar]) -> Reading {
    if d1.len() <= ATR_PERIOD.max(PULLBACK_WINDOW) {
        return missing(
            "D1_HISTORY_SHORT",
            format!(
                "{} D1 bars held, {} needed",
                d1.len(),
                ATR_PERIOD.max(PULLBACK_WINDOW) + 1
            ),
        );
    }
    let atr = match wilder_atr(d1, ATR_PERIOD) {
        Ok(Some(atr)) if atr.stat() > 0.0 => atr.stat(),
        Ok(_) => return missing("D1_ATR_ZERO", "the D1 ATR14 is not positive"),
        Err(error) => return missing("D1_UNREADABLE", error.to_string()),
    };
    let high = d1[d1.len() - PULLBACK_WINDOW..]
        .iter()
        .map(|bar| to_f64(bar.high()))
        .fold(f64::NEG_INFINITY, f64::max);
    let close = to_f64(d1[d1.len() - 1].close());
    Ok((high - close) / atr)
}

/// `trend_sma50_slope_pct` of the instrument's completed D1 bars (module doc).
pub fn sma50_slope(d1: &[Bar]) -> Reading {
    if d1.len() < SMA + SLOPE_SESSIONS {
        return missing(
            "D1_HISTORY_SHORT",
            format!("{} D1 bars held, {} needed", d1.len(), SMA + SLOPE_SESSIONS),
        );
    }
    let mean = |bars: &[Bar]| bars.iter().map(|bar| to_f64(bar.close())).sum::<f64>() / SMA as f64;
    let now = mean(&d1[d1.len() - SMA..]);
    let then = mean(&d1[d1.len() - SMA - SLOPE_SESSIONS..d1.len() - SLOPE_SESSIONS]);
    if then <= 0.0 {
        return missing("D1_NOT_POSITIVE", "the earlier SMA50 is not positive");
    }
    Ok((now / then - 1.0) * 100.0)
}

/// `sma200_extension_pct` of the instrument's completed D1 bars (module doc).
pub fn sma200_extension(d1: &[Bar]) -> Reading {
    if d1.len() < SMA200 {
        return Err(Missing {
            code: "D1_HISTORY_SHORT",
            value: i64::try_from(d1.len()).unwrap_or(i64::MAX),
            detail: format!("{} D1 bars held, {} needed", d1.len(), SMA200),
        });
    }
    let mean = d1[d1.len() - SMA200..]
        .iter()
        .map(|bar| to_f64(bar.close()))
        .sum::<f64>()
        / SMA200 as f64;
    if mean <= 0.0 {
        return missing("D1_NOT_POSITIVE", "the SMA200 is not positive");
    }
    Ok((to_f64(d1[d1.len() - 1].close()) / mean - 1.0) * 100.0)
}

/// `trend_d1_hh_hl` / `trend_w1_hh_hl` from a `STRUCTURE.CONFLUENCE` structure code (module doc):
/// `Ok(None)` for a code that is no structure (the fact's "pivots short" reason).
pub fn hh_hl(code: Option<&str>) -> Reading {
    match code {
        None => missing("NO_CONFLUENCE_FACT", "no trend code"),
        Some("HH_HL") => Ok(1.0),
        Some("HH_LL" | "LH_HL" | "LH_LL") => Ok(0.0),
        Some(reason) => missing("PIVOTS_SHORT", reason),
    }
}

/// The [`TIERS_ALIGNMENT_RANK`](stock_strategy::playbook::score::TIERS_ALIGNMENT_RANK) of a
/// `STRUCTURE.TIERS` fact's `tiers_alignment` (module doc): `None` = no healthy fact,
/// `Some(None)` = a fact without the code.
pub fn tiers_alignment_rank(code: Option<Option<&str>>) -> Reading {
    match code {
        None => missing("NO_TIERS_FACT", "no healthy STRUCTURE.TIERS fact"),
        Some(None) => missing("TIERS_CODE_UNKNOWN", "the fact has no tiers_alignment"),
        Some(Some(TIERS_NOT_READY)) => missing("TIERS_LONG_UNDECIDED", TIERS_NOT_READY),
        Some(Some(code)) => TIERS_CODES
            .iter()
            .position(|known| *known == code)
            .map_or_else(
                || missing("TIERS_CODE_UNKNOWN", code),
                |rank| Ok(rank as f64),
            ),
    }
}

/// `STRUCTURE.TIERS`: the one value of `tiers_alignment` that is not an alignment code — neither
/// D1 nor W1 has a state (too few pivots); the producer's spelling (the host's
/// `derive_tiers::TIERS_NOT_READY`, which writes the fact).
pub const TIERS_NOT_READY: &str = "장기 구조 미판정: D1·W1 모두 피벗 부족";

/// `tiers_alignment` codes by rank ([`tiers_alignment_rank`]).
pub const TIERS_CODES: [&str; 4] = [
    "COUNTER_TREND",
    "RANGE",
    "PULLBACK_IN_UPTREND",
    "ALIGNED_UP",
];

/// The code of a rank [`tiers_alignment_rank`] gave, for the link.
pub fn tiers_alignment_code(rank: f64) -> Option<&'static str> {
    TIERS_CODES
        .iter()
        .enumerate()
        .find(|(position, _)| *position as f64 == rank)
        .map(|(_, code)| *code)
}

/// `catalyst_today` of `disclosure::catalyst`'s reading (module doc): `positive` = some filing of
/// the decision day has a positive severity, `today` = how many filings of the day were seen,
/// `covered_through` = the instant a receipt states the day's list read whole through.
pub fn catalyst_today(read: Option<(usize, bool)>, covered_through: Option<i64>) -> Reading {
    match (read, covered_through) {
        (None, _) => missing("CATALYST_DAY_UNKNOWN", "the calendar cannot place the day"),
        (Some((0, _)), Some(_)) => Ok(0.0),
        (Some((0, _)), None) => missing(
            "DISCLOSURE_DAY_UNREAD",
            "no filing held today and no receipt states the day's filing list read whole",
        ),
        (Some((_, positive)), _) => Ok(if positive { 1.0 } else { 0.0 }),
    }
}

/// The zone at `E` (module doc): of `bands` (`(lo, hi, evidence_n, timeframes)`), the one holding
/// `entry`, else the nearest within `reach`; `None` = none there.
pub fn zone_at(bands: &[ZoneBand], entry: f64, reach: f64) -> Option<(u32, u32, ZoneHold, bool)> {
    bands
        .iter()
        .map(|&(lo, hi, evidence, tfs, hold, inside)| {
            let distance = if entry < lo {
                lo - entry
            } else if entry > hi {
                entry - hi
            } else {
                0.0
            };
            (distance, evidence, tfs, hold, inside)
        })
        .filter(|(distance, ..)| *distance <= reach)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
        .map(|(_, evidence, tfs, hold, inside)| (evidence, tfs, hold, inside))
}

/// A band's hold score (`zone_hold_at_e`, `leg<n>_hold`), or why it has none.
pub type ZoneHold = Result<f64, &'static str>;
/// `(lo, hi, evidence_n, timeframes, hold, inside)` of a `STRUCTURE.CONFLUENCE` band — `inside` =
/// the band holding the price (`in_*`), its hold the runner's (`zone_hold_at_e_basis_in_band`).
pub type ZoneBand = (f64, f64, u32, u32, ZoneHold, bool);

/// `entry_pivot_distance_pct` of a draft (module doc): the ask over `E`, %.
pub fn entry_pivot_distance_pct(ask: Option<f64>, entry: f64) -> Reading {
    match ask {
        Some(ask) if entry > 0.0 => Ok((ask / entry - 1.0) * 100.0),
        Some(_) => missing("ENTRY_NOT_POSITIVE", "the draft's E is not positive"),
        None => missing("NO_QUOTE", "no top of book at the decision"),
    }
}

/// `next_resistance_r` of a draft (module doc): `resistance` = the runner's nearest band low
/// above (`Ok(None)` = none above), `entry` and `stop` the draft's `E` and `H`. `Ok(None)` =
/// the known state [`NO_BAND_ABOVE`] (the caller states it at f = 1).
pub fn next_resistance_r(
    resistance: &Result<Option<f64>, &'static str>,
    entry: f64,
    stop: f64,
) -> Result<Option<f64>, Missing> {
    let risk = entry - stop;
    if risk <= 0.0 {
        return Err(Missing {
            code: "NO_RISK",
            value: 1,
            detail: "the draft's E is not above its H".to_owned(),
        });
    }
    match resistance {
        Ok(Some(low)) => Ok(Some((low - entry) / risk)),
        Ok(None) => Ok(None),
        Err(cause) => Err(Missing {
            code: cause,
            value: 1,
            detail: "the level engine's bands".to_owned(),
        }),
    }
}

/// `high52w_nearness` of the instrument's completed D1 bars (module doc).
pub fn high52w_nearness(d1: &[Bar]) -> Reading {
    if d1.len() <= BARS_52W {
        return Err(Missing {
            code: "D1_HISTORY_SHORT",
            value: i64::try_from(d1.len()).unwrap_or(i64::MAX),
            detail: format!("{} D1 bars held, {} needed", d1.len(), BARS_52W + 1),
        });
    }
    let high = d1[d1.len() - 1 - BARS_52W..d1.len() - 1]
        .iter()
        .map(|bar| to_f64(bar.high()))
        .fold(f64::NEG_INFINITY, f64::max);
    if high <= 0.0 {
        return missing("D1_NOT_POSITIVE", "the 52-week high is not positive");
    }
    Ok(to_f64(d1[d1.len() - 1].close()) / high)
}

/// The start of the pullback `no_news_window` reads (module doc): the instant of the bar holding
/// the highest high of the last [`PULLBACK_WINDOW`] completed D1 bars (the earliest of equal
/// highs — the wider window).
pub fn pullback_start_ns(d1: &[Bar]) -> Result<i64, Missing> {
    if d1.len() < PULLBACK_WINDOW {
        return Err(Missing {
            code: "D1_HISTORY_SHORT",
            value: i64::try_from(d1.len()).unwrap_or(i64::MAX),
            detail: format!("{} D1 bars held, {PULLBACK_WINDOW} needed", d1.len()),
        });
    }
    let window = &d1[d1.len() - PULLBACK_WINDOW..];
    let mut best = &window[0];
    for bar in window {
        if bar.high().raw() > best.high().raw() {
            best = bar;
        }
    }
    Ok(best.ts_ns())
}

/// `no_news_window` of the material filings counted in its span (module doc): none = 1.
pub fn no_news_window(material: usize) -> Reading {
    Ok(if material == 0 { 1.0 } else { 0.0 })
}

/// The breakout day of `entry` in the last [`BREAKOUT_LOOKBACK`] bars of `d1` (module doc), as
/// an index of `d1`; `NO_BREAKOUT_DAY` with the bars read when none.
fn breakout_day(d1: &[Bar], entry: f64) -> Result<usize, Missing> {
    let close = |bar: &Bar| to_f64(bar.close());
    let from = d1.len().saturating_sub(BREAKOUT_LOOKBACK);
    let read = d1.len() - from;
    (from.max(1)..d1.len())
        .rev()
        .find(|&i| close(&d1[i]) > entry && close(&d1[i - 1]) <= entry)
        .ok_or_else(|| Missing {
            code: "NO_BREAKOUT_DAY",
            value: i64::try_from(read).unwrap_or(i64::MAX),
            detail: format!("no D1 close crossed E in the {read} bars read"),
        })
}

/// `breakout_volume_multiple` of a draft at `entry` over `d1` (module doc), oldest first.
pub fn breakout_volume_multiple(d1: &[Bar], entry: f64) -> Reading {
    let day = breakout_day(d1, entry)?;
    if day < BREAKOUT_VOLUME_SESSIONS {
        return Err(Missing {
            code: "D1_HISTORY_SHORT",
            value: i64::try_from(day).unwrap_or(i64::MAX),
            detail: format!(
                "{day} completed D1 bars before the breakout day, {BREAKOUT_VOLUME_SESSIONS} needed"
            ),
        });
    }
    let before = &d1[day - BREAKOUT_VOLUME_SESSIONS..day];
    let mean =
        before.iter().map(|bar| bar.volume() as f64).sum::<f64>() / BREAKOUT_VOLUME_SESSIONS as f64;
    if mean <= 0.0 {
        return missing(
            "VOLUME_MEAN_ZERO",
            "no volume in the sessions before the breakout day",
        );
    }
    Ok(d1[day].volume() as f64 / mean)
}

/// `pullback_holds_breakout_low` of a draft at `entry` over `d1` (module doc), oldest first.
pub fn pullback_holds_breakout_low(d1: &[Bar], entry: f64) -> Reading {
    let day = breakout_day(d1, entry)?;
    let after = &d1[day + 1..];
    if after.is_empty() {
        return missing(
            "PULLBACK_NOT_IN_D1",
            "the breakout day is the latest completed D1 bar",
        );
    }
    let low = to_f64(d1[day].low());
    let pullback_low = after
        .iter()
        .map(|bar| to_f64(bar.low()))
        .fold(f64::INFINITY, f64::min);
    Ok(if pullback_low >= low { 1.0 } else { 0.0 })
}

/// The return of `bars` from the close of the bar starting at `start_ns` to the close of the one
/// starting at `end_ns`, %; `None` when either is not held or the start close is not positive.
pub fn window_return_pct(bars: &[Bar], start_ns: i64, end_ns: i64) -> Option<f64> {
    let close = |at: i64| {
        bars.binary_search_by_key(&at, Bar::ts_ns)
            .ok()
            .map(|index| to_f64(bars[index].close()))
    };
    let (start, end) = (close(start_ns)?, close(end_ns)?);
    (start > 0.0).then(|| (end / start - 1.0) * 100.0)
}

/// The `[start, end]` bar instants of an `rs_3m_*` window on an instrument's continuous adjusted
/// bars (oldest first) whose end bar `accept`s: the latest such of its last [`RS_END_SLACK`]
/// bars, and the bar [`RS_SESSIONS`] sessions before it. `D1_HISTORY_SHORT` (the bars held) when
/// the stretch is shorter; `None` inside when no end is accepted.
pub fn rs_window(
    bars: &[Bar],
    accept: impl Fn(i64) -> bool,
) -> Result<Option<(i64, i64)>, Missing> {
    if bars.len() <= RS_SESSIONS {
        return Err(Missing {
            code: "D1_HISTORY_SHORT",
            value: i64::try_from(bars.len()).unwrap_or(i64::MAX),
            detail: format!(
                "{} continuous D1 bars, {} needed",
                bars.len(),
                RS_SESSIONS + 1
            ),
        });
    }
    let last = bars.len() - 1;
    Ok((0..RS_END_SLACK.min(last + 1 - RS_SESSIONS))
        .map(|back| last - back)
        .find(|&end| accept(bars[end].ts_ns()))
        .map(|end| (bars[end - RS_SESSIONS].ts_ns(), bars[end].ts_ns())))
}

/// `rs_3m_vs_market_pp` (module doc): `own` the instrument's continuous adjusted bars, `index`
/// the benchmark's `D1` (`index_id`), both oldest first.
pub fn rs_vs_market(own: &[Bar], index: &[Bar], index_id: &str) -> Reading {
    let held = |at: i64| index.binary_search_by_key(&at, Bar::ts_ns).is_ok();
    let Some((start, end)) = rs_window(own, held)? else {
        return Err(Missing {
            code: "INDEX_D1_MISSING",
            value: 1,
            detail: format!("{index_id}: no settled D1 at the instrument's latest sessions"),
        });
    };
    let (Some(stock), Some(market)) = (
        window_return_pct(own, start, end),
        window_return_pct(index, start, end),
    ) else {
        return Err(Missing {
            code: "INDEX_D1_MISSING",
            value: 1,
            detail: format!("{index_id}: no D1 at the window's start or a close not positive"),
        });
    };
    Ok(stock - market)
}

/// `rs_3m_vs_sector_pp` (module doc): `own_pct` the instrument's window return, `peers` the other
/// members' `(cap, return %)` over the same ends.
pub fn rs_vs_sector(own_pct: f64, peers: &[(f64, f64)]) -> Reading {
    let usable: Vec<(f64, f64)> = peers
        .iter()
        .copied()
        .filter(|(cap, ret)| *cap > 0.0 && cap.is_finite() && ret.is_finite())
        .collect();
    if usable.len() < RS_SECTOR_MIN_PEERS {
        return Err(Missing {
            code: "SECTOR_TOO_SMALL",
            value: i64::try_from(usable.len()).unwrap_or(i64::MAX),
            detail: format!(
                "{} other members with a return and a cap, {RS_SECTOR_MIN_PEERS} needed",
                usable.len()
            ),
        });
    }
    let weight: f64 = usable.iter().map(|(cap, _)| cap).sum();
    let sector = usable.iter().map(|(cap, ret)| cap * ret).sum::<f64>() / weight;
    Ok(own_pct - sector)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::numeric::Price;

    const DAY: i64 = 86_400_000_000_000;

    fn bars(closes: &[i64]) -> Vec<Bar> {
        closes
            .iter()
            .enumerate()
            .map(|(i, close)| {
                let p = Price::new(*close, 0).expect("price");
                Bar::new(i as i64 * DAY, p, p, p, p, 1).expect("bar")
            })
            .collect()
    }

    /// 64 bars: the stock 100 → 120 (+20 %), the index 100 → 110 (+10 %): +10 %p; the
    /// sector's other members (caps 1, 3, 2 at +10, +30, +20 %) average +23.33 %, so −3.33 %p —
    /// the instrument itself is not among them (the caller leaves it out); two members are
    /// too few.
    #[test]
    fn rs_is_the_window_return_over_the_market_and_the_sector_without_itself() {
        let mut own = vec![100; RS_SESSIONS];
        own.push(120);
        let mut index = vec![100; RS_SESSIONS];
        index.push(110);
        let rs = rs_vs_market(&bars(&own), &bars(&index), "KRX:KOSPI").expect("rs");
        assert!((rs - 10.0).abs() < 1e-9, "{rs}");
        let sector = rs_vs_sector(20.0, &[(1.0, 10.0), (3.0, 30.0), (2.0, 20.0)]).expect("rs");
        assert!((sector + 10.0 / 3.0).abs() < 1e-9, "{sector}");
        assert_eq!(
            rs_vs_sector(20.0, &[(1.0, 10.0), (3.0, 30.0)])
                .unwrap_err()
                .code,
            "SECTOR_TOO_SMALL"
        );
        assert_eq!(
            rs_vs_market(&bars(&own[1..]), &bars(&index), "KRX:KOSPI")
                .unwrap_err()
                .code,
            "D1_HISTORY_SHORT"
        );
    }

    /// `catalyst_today` (lead 6e 2026-10-14): a positive filing of the day is 1 and a filing
    /// without one 0, covered or not; no filing is 0 only where a receipt states the day's list
    /// read whole, else unread — never a zero; no day is unknown.
    #[test]
    fn no_filing_today_is_a_zero_only_where_a_receipt_covers_the_day() {
        let bits = |reading: Reading| reading.map(f64::to_bits);
        assert_eq!(
            bits(catalyst_today(Some((2, true)), None)),
            Ok(1.0_f64.to_bits())
        );
        assert_eq!(
            bits(catalyst_today(Some((1, false)), None)),
            Ok(0.0_f64.to_bits())
        );
        assert_eq!(
            bits(catalyst_today(Some((0, false)), Some(1))),
            Ok(0.0_f64.to_bits())
        );
        assert_eq!(
            catalyst_today(Some((0, false)), None).unwrap_err().code,
            "DISCLOSURE_DAY_UNREAD"
        );
        assert_eq!(
            catalyst_today(None, Some(1)).unwrap_err().code,
            "CATALYST_DAY_UNKNOWN"
        );
    }

    /// `breakout_volume_multiple`: 55 sessions at 90 on 100 shares, the breakout day at 110 on
    /// 300, one pullback day: 300 ÷ the 50 sessions before it (100) = 3.0. Ten sessions before
    /// it are too few (`D1_HISTORY_SHORT` 10); no cross is `NO_BREAKOUT_DAY`.
    #[test]
    fn the_breakout_volume_is_read_against_the_fifty_sessions_before_it() {
        let day = |i: usize, close: i64, volume: i64| {
            let p = Price::new(close, 0).expect("price");
            Bar::new(i as i64 * DAY, p, p, p, p, volume).expect("bar")
        };
        let series = |before: usize| {
            let mut out: Vec<Bar> = (0..before).map(|i| day(i, 90, 100)).collect();
            out.push(day(before, 110, 300));
            out.push(day(before + 1, 105, 150));
            out
        };
        let multiple = breakout_volume_multiple(&series(55), 100.0).expect("read");
        assert!((multiple - 3.0).abs() < 1e-9, "{multiple}");
        let short = breakout_volume_multiple(&series(10), 100.0).unwrap_err();
        assert_eq!((short.code, short.value), ("D1_HISTORY_SHORT", 10));
        let flat: Vec<Bar> = (0..60).map(|i| day(i, 90, 100)).collect();
        assert_eq!(
            breakout_volume_multiple(&flat, 100.0).unwrap_err().code,
            "NO_BREAKOUT_DAY"
        );
    }

    /// Lead 6e 2026-10-14 (the setup packages' D1 warmup 60 = the setups kernel's
    /// `JUDGE_MIN_BARS`): on a 60-bar lane — a new listing, a fresh mover — the long-window rows
    /// are unknown with their cause, never a 0 or a pass: the 52-week nearness, the 3-month RS
    /// window and the SMA50 slope ([`SLOPE_SESSIONS`] after the SMA's 50 bars: 70) say
    /// `D1_HISTORY_SHORT` with the bars held; at 70 bars the slope reads.
    #[test]
    fn a_sixty_bar_lane_leaves_the_long_rows_unknown_with_their_cause() {
        let day = |i: usize, close: i64| {
            let p = Price::new(close, 0).expect("price");
            Bar::new(i as i64 * DAY, p, p, p, p, 100).expect("bar")
        };
        assert_eq!(stock_data::screen::setups::JUDGE_MIN_BARS, 60);
        let lane: Vec<Bar> = (0..60).map(|i| day(i, 1_000 + i as i64)).collect();
        let high = high52w_nearness(&lane).unwrap_err();
        assert_eq!((high.code, high.value), ("D1_HISTORY_SHORT", 60));
        let rs = rs_window(&lane, |_| true).unwrap_err();
        assert_eq!((rs.code, rs.value), ("D1_HISTORY_SHORT", 60));
        let slope = sma50_slope(&lane).unwrap_err();
        assert_eq!(slope.code, "D1_HISTORY_SHORT");
        let longer: Vec<Bar> = (0..SMA + SLOPE_SESSIONS)
            .map(|i| day(i, 1_000 + i as i64))
            .collect();
        assert!(sma50_slope(&longer).is_ok(), "70 bars suffice");
        let ext = sma200_extension(&lane).unwrap_err();
        assert_eq!((ext.code, ext.value), ("D1_HISTORY_SHORT", 60));
    }

    /// The SMA200 extension (V3 pullback tables): 200 closes 1,000 then the last at 1,100 read
    /// the mean 1,000.5, so 1,100 ÷ 1,000.5 − 1 ≈ +9.945 %; 199 bars are short.
    #[test]
    fn the_sma200_extension_reads_the_close_over_its_sma200() {
        let day = |i: usize, close: i64| {
            let p = Price::new(close, 0).expect("price");
            Bar::new(i as i64 * DAY, p, p, p, p, 100).expect("bar")
        };
        let mut lane: Vec<Bar> = (0..SMA200 - 1).map(|i| day(i, 1_000)).collect();
        let short = sma200_extension(&lane).unwrap_err();
        assert_eq!((short.code, short.value), ("D1_HISTORY_SHORT", 199));
        lane.push(day(SMA200 - 1, 1_100));
        let ext = sma200_extension(&lane).expect("200 bars");
        assert!(
            (ext - (1_100.0 / 1_000.5 - 1.0) * 100.0).abs() < 1e-9,
            "{ext}"
        );
    }

    /// Rule .7: the tiers' four codes rank 0..3 and come back as themselves; af's not-ready
    /// reason and a missing fact say why, never a rank.
    #[test]
    fn the_tiers_alignment_ranks_its_codes() {
        for (rank, code) in TIERS_CODES.iter().enumerate() {
            let read = tiers_alignment_rank(Some(Some(code))).expect("a code");
            assert_eq!(read, rank as f64);
            assert_eq!(tiers_alignment_code(read), Some(*code));
        }
        let cause = |code| tiers_alignment_rank(code).expect_err("no rank").code;
        assert_eq!(cause(None), "NO_TIERS_FACT");
        assert_eq!(cause(Some(None)), "TIERS_CODE_UNKNOWN");
        assert_eq!(cause(Some(Some(TIERS_NOT_READY))), "TIERS_LONG_UNDECIDED");
        assert_eq!(tiers_alignment_code(1.5), None);
    }
}
