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
//! | `intraday_rank` | the instrument's rank on the change-rate list (KR `FLUCT`, US `US_UP`) of its board while the book is `Ready`; not on it = one past the deepest line the book holds of the list (`unlisted_rank`: the collector reads past one page since 2026-10-13, so the depth is the book's, not a fixed 30; `LIST_LENGTH` + 1 when the book holds no line of it — below the lines read is a fact, not an unknown) | `RANK_<state>` (the book's: `RANK_STALE`, `NO_RANK_OBSERVATION`, `RANK_LAKE_UNREADABLE`, `NO_RANK_SOURCE`) · `RANK_NOT_APPLICABLE` (a source without lists) |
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
//! | `sector_hot_count` | the members on a fresh ranking list or `NEAR_LIMIT_PCT` % up and more (outside the session: the latest session's near-limit members) | `SECTOR_UNKNOWN` · `RANK_<state>` (in the session, a book not `Ready`) |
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

use stock_data::bar::{Bar, to_f64};
use stock_data::intraday_levels::session_vwap;
use stock_data::screen::patterns::bases_v2;
use stock_data::screen::pyf::ohlcv_of;
use stock_data::structure::swings::{
    PivotTimeframe, SwingKind, detect_confirmed_swings, pivot_params,
};
use stock_strategy::playbook::score::{
    BASE_VOLUME_DRYUP_RATIO, CAPITULATION_VOLUME_MULTIPLE, PULLBACK_VOLUME_RATIO,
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
}
