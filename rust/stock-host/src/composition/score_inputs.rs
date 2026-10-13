//! The playbook score's indicator readings this runner produces (`plan/impl/STR-32-playbooks.md`
//! §0-2, `stock_strategy::playbook::score`; rule [`SCORE_INPUTS_RULE`]) — each a value as of the
//! decision instant, or the exact cause it has none (정민님 2026-10-13 04:1x: "모르는 값이 없게
//! 하라 — 없으면 원인을 정확히 적어라"). A reading is never `0` for "not known".
//!
//! Pure: the caller hands the completed bars it holds, the ranking book and the decision instant.
//!
//! | id | value | none when |
//! |---|---|---|
//! | `pullback_volume_ratio` | mean volume of the D1 bars after the latest confirmed D1 swing high (the pivot table's D1 row) ÷ the mean of the [`MEAN_SESSIONS`] bars ending at that high | `D1_HISTORY_SHORT` · `NO_CONFIRMED_SWING_HIGH` · `NO_PULLBACK_BAR` (the high is the latest bar) · `ZERO_MEAN_VOLUME` |
//! | `base_volume_dryup_ratio` | mean volume of the base's last contraction ÷ the mean of the [`MEAN_SESSIONS`] bars before it — the base of `screen::patterns::bases_v2`, first that forms of VCP (its last `H → L` contraction), cup with handle (the handle, from the right rim), flat base (its last 10 bars) | `D1_HISTORY_SHORT` · `NO_BASE` (with each detector's reasons) · `ZERO_MEAN_VOLUME` |
//! | `capitulation_volume_multiple` | volume of the bar with the lowest low of the last [`CAPITULATION_SESSIONS`] D1 bars ÷ the mean of the [`MEAN_SESSIONS`] bars before it | `D1_HISTORY_SHORT` · `ZERO_MEAN_VOLUME` |
//! | `intraday_rank` | the instrument's rank on the change-rate list (KR `FLUCT`, US `US_UP`) of its board while the book is `Ready`; not on it = one past the deepest line the book holds of the list ([`unlisted_rank`]: the collector reads past one page since 2026-10-13, so the depth is the book's, not a fixed 30; [`LIST_LENGTH`] + 1 when the book holds no line of it — below the lines read is a fact, not an unknown) | `RANK_<state>` (the book's: `RANK_STALE`, `NO_RANK_OBSERVATION`, `RANK_LAKE_UNREADABLE`, `NO_RANK_SOURCE`) · `RANK_NOT_APPLICABLE` (a source without lists) |
//! | `intraday_change_pct` | the listing's own `prdy_ctrt` when listed and readable; else the latest completed M1 close ÷ the previous session's D1 close − 1, % | `NO_SESSION_M1` · `NO_PREVIOUS_CLOSE` |
//! | `vwap_position_sigma` | (the latest completed M1 close − the session VWAP) ÷ its σ, over the session's M1 from the open | `M1_NOT_FROM_OPEN` (with the minutes before the first held bar) · `NO_SESSION_M1` · `ZERO_VWAP_SIGMA` |
//! | `regime_index_vs_sma200_pct` | `REGIME.COMPOSITE`'s `ma200_dist_pct` — the market benchmark's close ÷ its SMA200 − 1, % (af `derive_regime.rs`, on the instrument's view) | `NO_REGIME_FACT` · `REGIME_<QUALITY>` (a fact below `DEGRADED`) · `REGIME_BENCHMARK_SHORT` (number = the benchmark bars held, from the fact's `regime_trend` cause) · `REGIME_UNDECIDED` |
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

use stock_data::bar::{Bar, to_f64};
use stock_data::intraday_levels::session_vwap;
use stock_data::screen::patterns::bases_v2;
use stock_data::screen::pyf::ohlcv_of;
use stock_data::structure::swings::{
    PivotTimeframe, SwingKind, detect_confirmed_swings, pivot_params,
};
use stock_domain::quality::Quality;
use stock_strategy::playbook::score::{
    BASE_VOLUME_DRYUP_RATIO, BREADTH_ABOVE_SMA50_PCT, CAPITULATION_VOLUME_MULTIPLE,
    INTRADAY_CHANGE_PCT, INTRADAY_RANK, PULLBACK_VOLUME_RATIO, REGIME_INDEX_VS_SMA200_PCT,
    VWAP_POSITION_SIGMA,
};
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::ranks::RankList;

use super::TruthView;
use super::ranks::{RankBook, RankBookState, RankUnknown};

/// The sector-heat ids, the score tables' own (c2 0baba3ab).
pub use stock_strategy::playbook::score::{
    SECTOR_HOT_COUNT, SECTOR_RETURN_TODAY_PCT, SECTOR_RS_STRENGTH,
};

/// Rule version of this module (bump on any change of a definition or a window).
pub const SCORE_INPUTS_RULE: &str = "score-inputs.2026-10-13.4";
/// The volume mean every D1 ratio divides by: the 50-session mean (§0-2 "50-session mean").
pub const MEAN_SESSIONS: usize = 50;
/// The window the capitulation bar is the lowest low of `[U]`.
pub const CAPITULATION_SESSIONS: usize = 20;
/// The flat base's dry-up window (its last bars, `bases_v2` flat base's own rule).
pub const FLAT_DRYUP_BARS: usize = 10;
/// The KRX lists' length one KIS page holds (the legacy client's measured 30 lines): the rank of a
/// name off a book that holds no line of the list ([`unlisted_rank`]).
pub const LIST_LENGTH: u32 = 30;

/// The rank of a name the change-rate list does not name: one past the deepest line `book` holds
/// of it (the collector reads it past one page by price bands, `stock_stream::ranks`), so a name
/// off the list never ranks above one on it; [`LIST_LENGTH`] + 1 when the book holds none.
pub fn unlisted_rank(book: &RankBook) -> u32 {
    book.members
        .values()
        .flatten()
        .filter(|listing| matches!(listing.list, RankList::Fluct | RankList::UsUp))
        .map(|listing| listing.rank)
        .max()
        .unwrap_or(LIST_LENGTH)
        .saturating_add(1)
}
/// The sector leader's return window `[U]`.
pub const SECTOR_RETURN_SESSIONS: usize = 20;
/// The fewest sector members a rank is read among `[U]`.
pub const SECTOR_MIN_MEMBERS: usize = 3;
/// One M1 bar, ns.
const M1_NS: i64 = 60_000_000_000;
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

pub(crate) fn pullback_volume_ratio(d1: &[Bar]) -> Reading {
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

/// The intraday readings of a KR instrument (module doc): `m1` its completed M1 bars (any
/// sessions), `open_ns` / `now_ns` the session's open and the decision, `previous_close` the last
/// D1 close before the session, `book` the tick's ranking lists (the runner's KR universe).
pub fn intraday_readings(
    instrument: &str,
    m1: &[Bar],
    open_ns: i64,
    now_ns: i64,
    previous_close: Option<f64>,
    book: &RankBook,
) -> Vec<(&'static str, Reading)> {
    let session = &m1[m1.partition_point(|bar| bar.ts_ns() < open_ns)..];
    let listing = book.members.get(instrument).and_then(|listings| {
        listings
            .iter()
            .find(|listing| matches!(listing.list, RankList::Fluct | RankList::UsUp))
    });
    let rank = match book.state {
        RankBookState::Ready => Ok(f64::from(
            listing.map_or_else(|| unlisted_rank(book), |listing| listing.rank),
        )),
        RankBookState::NotApplicable => missing("RANK_NOT_APPLICABLE", "the market has no lists"),
        RankBookState::Unknown(why) => counted(
            rank_code(why),
            book.snapshot_ns.map_or(-1, |snapshot| {
                now_ns.saturating_sub(snapshot) / 1_000_000_000
            }),
            "number = the newest snapshot's age in s, -1 without one",
        ),
    };
    let listed_change = book
        .members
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

fn vwap_position(session: &[Bar], open_ns: i64, now_ns: i64) -> Reading {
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

/// The regime bucket of the instrument's market at the view (module doc's market axis): `Err` =
/// `(cause, number)` — `NO_REGIME_FACT`, `REGIME_STALE` / `REGIME_MISSING` / `REGIME_NOT_USABLE`,
/// `REGIME_BENCHMARK_SHORT` (number = the benchmark bars held), `REGIME_UNDECIDED` (a label the
/// kernel left without a cause the bucket can read). Volatility undecided is no bucket: a high
/// volatility market would be read as its trend.
pub fn regime_bucket(view: &TruthView) -> Result<&'static str, (&'static str, i64)> {
    let fact = usable_fact(
        view,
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
/// The market breadth fact (af `derive_regime.rs` `BREADTH`).
pub const BREADTH_FACT: &str = "BREADTH.INTERNALS";

/// The market axis of the score (module doc): the regime and the breadth the instrument's view
/// carries.
pub fn market_readings(view: &TruthView) -> Vec<(&'static str, Reading)> {
    vec![
        (REGIME_INDEX_VS_SMA200_PCT, regime_reading(view)),
        (BREADTH_ABOVE_SMA50_PCT, breadth_reading(view)),
    ]
}

/// The fact `capability` of `view` when it is `HEALTHY` or `DEGRADED`, else the cause.
fn usable_fact<'v>(
    view: &'v TruthView,
    capability: &str,
    absent: &'static str,
    below: [&'static str; 3],
) -> Result<&'v stock_stream::facts::NormalizedFact, Missing> {
    let id = CapabilityId(capability.to_owned());
    let Some(fact) = view.facts.get(&id) else {
        return Err(Missing {
            code: absent,
            value: 1,
            detail: format!("{} has no {capability} fact", view.instrument),
        });
    };
    let quality = view.capabilities.get(&id).map(|state| state.quality);
    match quality {
        Some(Quality::Healthy | Quality::Degraded) => Ok(fact),
        Some(Quality::Stale) => Err(Missing {
            code: below[0],
            value: 1,
            detail: format!("{capability} stale"),
        }),
        Some(Quality::Missing) => Err(Missing {
            code: below[1],
            value: 1,
            detail: format!("{capability} missing"),
        }),
        other => Err(Missing {
            code: below[2],
            value: 1,
            detail: format!("{capability} {other:?}"),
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

fn regime_reading(view: &TruthView) -> Reading {
    let fact = usable_fact(
        view,
        REGIME_FACT,
        "NO_REGIME_FACT",
        ["REGIME_STALE", "REGIME_MISSING", "REGIME_NOT_USABLE"],
    )?;
    if let Some(value) = fact.values.get("ma200_dist_pct") {
        return Ok(to_f64(*value));
    }
    let cause = fact.codes.get("regime_trend").cloned().unwrap_or_default();
    if cause.contains('/') {
        return counted("REGIME_BENCHMARK_SHORT", first_number(&cause), cause);
    }
    missing("REGIME_UNDECIDED", cause)
}

fn breadth_reading(view: &TruthView) -> Reading {
    let id = CapabilityId(BREADTH_FACT.to_owned());
    if let Some(cause) = view
        .facts
        .get(&id)
        .and_then(|fact| fact.codes.get("breadth_cause"))
    {
        // "표본 부족: <session> 등락 집계 종목 20개 미만 (봉 보유 <n>)": the members held.
        let held = cause.rsplit("봉 보유").next().map_or(1, first_number);
        return counted("BREADTH_TOO_FEW_MEMBERS", held, cause.clone());
    }
    let fact = usable_fact(
        view,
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

/// The sector heat readings of `own`'s sector among `members` (module doc): `in_session` = the
/// regular session is open, `book` its ranking lists.
pub fn sector_heat_readings(
    own: &str,
    members: &[SectorMember],
    in_session: bool,
    book: &RankBook,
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
        (true, RankBookState::Unknown(why)) => counted(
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
        let book = RankBook::empty(RankBookState::Ready);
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
        let book = RankBook::empty(RankBookState::Ready);
        let readings = intraday_readings("005930", &[], 0, M1_NS, Some(100.0), &book);
        assert_eq!(readings[0], (INTRADAY_RANK, Ok(31.0)));
        assert_eq!(readings[1].1.as_ref().unwrap_err().code, "NO_SESSION_M1");
        let stale = RankBook::empty(RankBookState::Unknown(RankUnknown::Stale));
        let readings = intraday_readings("005930", &[], 0, M1_NS, None, &stale);
        assert_eq!(readings[0].1.as_ref().unwrap_err().code, "RANK_STALE");
    }

    /// The lists are read past one page (2026-10-13): a name off a book that lists 120 lines
    /// ranks 121, never above a listed one.
    #[test]
    fn a_name_off_a_deep_list_ranks_past_its_deepest_line() {
        use super::super::ranks::RankListing;
        let mut book = RankBook::empty(RankBookState::Ready);
        book.members.insert(
            "000660".to_owned(),
            vec![RankListing {
                list: RankList::Fluct,
                board: "0000".to_owned(),
                rank: 120,
                ts_ns: 0,
                available_at_ns: 0,
                ingested_at_ns: 0,
                change_rate: None,
                cum_volume: None,
                cum_turnover: None,
                strength: None,
            }],
        );
        assert_eq!(unlisted_rank(&book), 121);
        let readings = intraday_readings("005930", &[], 0, M1_NS, Some(100.0), &book);
        assert_eq!(readings[0], (INTRADAY_RANK, Ok(121.0)));
    }
}
