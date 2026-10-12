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
//! Candidate readings (the planner's, from the draft's `E` and `H` — `plan.rs` `playbook_card`):
//!
//! | id | value | none when |
//! |---|---|---|
//! | `entry_pivot_distance_pct` | the quote's ask ÷ `E` − 1, % | `NO_QUOTE` |
//! | `next_resistance_r` | (the nearest `STRUCTURE.CONFLUENCE` resistance band's low − `E`) ÷ (`E` − `H`); no band above is the known state `NO_BAND_ABOVE` at f = 1 — no raw value is made up for it (lead 46, 정민님 rule) | the runner's cause for the band (`NO_CONFLUENCE_FACT`, `CONFLUENCE_UNREADABLE`) |

use stock_data::bar::{Bar, to_f64};
use stock_data::indicators::wilder_atr;
use stock_data::screen::patterns::bases_v2;
use stock_data::screen::pyf::ohlcv_of;
use stock_strategy::playbook::score::{
    BASE_CONTRACTIONS, BASE_LAST_CONTRACTION_PCT, BREAKOUT_CLOSE_LOCATION, M5_RECLAIM_STRENGTH_ATR,
    PULLBACK_DEPTH_ATR,
};

use super::score_inputs::{Missing, Reading};

/// Rule version of this module (bump on any change of a definition or a window).
pub const SCORE_GEOMETRY_RULE: &str = "score-geometry.2026-10-13.1";
/// The window the pullback's high is the highest of `[U]`.
pub const PULLBACK_WINDOW: usize = 10;
/// The ATR period of the M5 and D1 readings.
const ATR_PERIOD: usize = 14;
/// The state of `next_resistance_r` when no resistance band lies above: known, f = 1.
pub const NO_BAND_ABOVE: &str = "NO_BAND_ABOVE";

fn missing(code: &'static str, detail: impl Into<String>) -> Reading {
    Err(Missing {
        code,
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
            detail: "the draft's E is not above its H".to_owned(),
        });
    }
    match resistance {
        Ok(Some(low)) => Ok(Some((low - entry) / risk)),
        Ok(None) => Ok(None),
        Err(cause) => Err(Missing {
            code: cause,
            detail: "the level engine's bands".to_owned(),
        }),
    }
}
