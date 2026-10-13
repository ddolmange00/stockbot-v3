//! The sector context of an instrument against its sector's index (lead 46 2026-10-13, 정민님
//! "KR·US 같은 깊이"; rule [`SECTOR_CONTEXT_RULE`]) — one engine for every market, switched on by
//! the deployment's table (`regime_basis.rs`, "Sector indexes"): US the Select Sector SPDR of the
//! NASDAQ screener sector, KR the KIS 업종 index of the `kis_sector_master` code (its board's
//! own). Each reading is a value as of the decision, or the exact cause it has none (정민님
//! 2026-10-13 04:1x) — never `0`, never "neutral", and never the members' cap-weighted mean in
//! its place inside a market whose table names an index.
//!
//! Pure: the caller hands the instrument's continuous adjusted `D1` (`derive_basis`, the
//! `rs_3m_*` stretch), the lanes the basis book reads (`RegimeBasisBook::lane`: sessions before
//! the decision's date, each read 15 min after its commit — in the session the previous settled
//! close) and the decision's date.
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
//! The sector's regime, stamped on the decision link as `regime_index_vs_sma200_pct` is read
//! (no literature row: a sector regime row would need one, weight priors §4-0):
//!
//! | stamp | value | none (`<stamp>_missing__<CODE>` = its number) |
//! |---|---|---|
//! | `sector_index_<id lower-cased>` | 1 — the index read | the pick's cause on `sector_index_missing__<CODE>` |
//! | `sector_trend_<bull\|sideways\|bear>` | 1 — `compute_trend_state` over the index's window (`forecast_inputs::basis_regime_of`: 420 days, the floor, the stale rule) | `SECTOR_BASIS_REFUSED` · `SECTOR_BASIS_SHORT` · `SECTOR_BASIS_STALE` · `SECTOR_TREND_UNDECIDED` (number = the window's bars) |
//! | `sector_index_vs_sma200_pct` | the index's latest close ÷ the mean of its last 200 closes − 1, %, ppm | `SECTOR_BASIS_SHORT` |
//! | `sector_vs_market_pp` | the index's `RS_SESSIONS`-session return − the market basis's over the same ends, %p, ppm | `SECTOR_BASIS_SHORT` · `MARKET_BASIS_D1_MISSING` |

use chrono::NaiveDate;
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::sector_rs::normalize_rank_strength;
use stock_domain::market::MarketId;

use super::forecast_inputs::{WindowRefusal, basis_regime_of};
use super::regime_basis::{LaneRead, SectorIndexPick};
use super::score_geometry::{RS_SESSIONS, rs_vs_market, window_return_pct};
use super::score_inputs::{Missing, Reading, SECTOR_RETURN_SESSIONS};

/// Rule version of this module (bump on any change of a definition or a window).
pub const SECTOR_CONTEXT_RULE: &str = "sector-context.2026-10-13.1";
/// The SMA of `sector_index_vs_sma200_pct`.
pub const SECTOR_SMA: usize = 200;

/// What the sector context reads for one instrument at one decision (module doc).
pub struct SectorInputs<'a> {
    /// The instrument's market.
    pub market: MarketId,
    /// The table's pick for the instrument's sector key; `None` = the instrument has no key
    /// (`SECTOR_UNMAPPED`).
    pub pick: Option<SectorIndexPick>,
    /// The instrument's continuous adjusted `D1`, oldest first.
    pub own: &'a [Bar],
    /// Every sector index of the market and its lane (the picked one among them), borrowed
    /// from the basis book's lanes (`RegimeBasisBook::sector_lanes`).
    pub indexes: Vec<(&'a str, &'a LaneRead)>,
    /// The market basis's id and lane.
    pub basis: (&'a str, &'a LaneRead),
    /// The decision's local date.
    pub today: NaiveDate,
    /// The market's boot calendar (the stale rule).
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
fn picked(pick: Option<&SectorIndexPick>) -> Result<&str, Missing> {
    match pick {
        None => Err(cause("SECTOR_UNMAPPED", 1, "no sector as of the decision")),
        Some(SectorIndexPick::Index(index)) => Ok(index),
        Some(SectorIndexPick::NotDeclared) => Err(cause(
            "SECTOR_BASIS_NOT_DECLARED",
            1,
            "the market's table names no sector index",
        )),
        Some(SectorIndexPick::NotApproved) => Err(cause(
            "SECTOR_BASIS_NOT_APPROVED",
            1,
            "the sector index table is not approved",
        )),
        Some(SectorIndexPick::Unnamed(sector)) => Err(cause(
            "SECTOR_BASIS_UNNAMED",
            1,
            format!("{sector}: the table names no index"),
        )),
    }
}

/// A lane usable for a window of `need` bars, or why not (`prefix` `SECTOR_BASIS` /
/// `MARKET_BASIS`).
fn usable<'l>(
    lane: &'l LaneRead,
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
    let index = match picked(inputs.pick.as_ref()) {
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
    let empty = LaneRead::default();
    let lane = inputs
        .indexes
        .iter()
        .find(|(id, _)| *id == index)
        .map_or(&empty, |(_, lane)| *lane);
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
fn sector_strength(inputs: &SectorInputs<'_>, index: &str, basis: (&str, &LaneRead)) -> Reading {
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
    let relative = |lane: &LaneRead| -> Option<f64> {
        if lane.refused.is_some() {
            return None;
        }
        window_return_pct(&lane.bars, start, end).map(|ret| ret - market)
    };
    let own_lane = inputs
        .indexes
        .iter()
        .find(|(id, _)| *id == index)
        .map(|(_, lane)| *lane);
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
        .filter_map(|(_, lane)| relative(*lane))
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
