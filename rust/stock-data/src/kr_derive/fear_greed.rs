//! KOSPI fear & greed — a 0 (fear) … 100 (greed) score from the lake's market-scope features
//! (`MKT:KR`) (`plan/DAT.md` DAT-22; the Rust port of
//! `python/stockbot_io/derive/kr_fear_greed.py`, derivation version [`DERIVED_VERSION`]).
//!
//! | component | raw input (our feature) | score |
//! |---|---|---|
//! | momentum | KOSPI ÷ its 125-session mean − 1 | percentile in its 250-session window |
//! | strength | KOSPI (52w highs − lows) ÷ (highs + lows) (0 when both are 0) | 50 × (1 + value) |
//! | breadth | KOSPI (advancing − declining) ÷ (advancing + declining) volume | 50 × (1 + value) |
//! | put_call | 5-session mean of KOSPI200 option put ÷ call volume | 100 − percentile |
//! | volatility | VKOSPI ÷ its 50-session mean − 1 | 100 − percentile |
//! | junk_bond | corporate BBB- 3y − AA- 3y yield (ECOS), rounded to 6 places | 100 − percentile |
//! | safe_haven | KOSPI 20-session return − KTB10y ETF 20-session return | percentile |
//!
//! The percentile is the mid-rank in the window (the point and the 249 sessions before it):
//! `(below + equal / 2) ÷ n × 100`. Live scoring needs 120 window points; a daily row needs the raw
//! history to cover the window (250 sessions) and 225 window points.
//!
//! Inputs are read the lake's way: for the same instant, the committed value (read first) wins
//! over this run's; a value-less first receipt takes the slot too. Strength, breadth, put/call and
//! junk bond are settled once a day: the live index carries the last session's score (or the one
//! before, when the last session's raw input is late — said in `skipped`). A daily row waits for
//! late daily inputs (once a source has started) inside the recheck window
//! ([`WAIT_SESSIONS`]), is not written before all three KRX inputs have started, and writes every
//! component — a component without a score as a value-less row. Index = the mean of the present
//! component scores; fewer than 3 = no value; 5 or more = `HEALTHY`, 3–4 = `DEGRADED`.
//!
//! No judgement: scores only.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::quant::numeric::fsum;

/// Market scope.
pub const MARKET: &str = "KR";
/// Live index feature.
pub const INDEX_ID: &str = "kr_mkt_fear_greed_kospi";
/// Daily index feature.
pub const DAILY_ID: &str = "kr_mkt_fear_greed_kospi_daily";
/// Components, in order.
pub const COMPONENTS: [&str; 7] = [
    "momentum",
    "strength",
    "breadth",
    "put_call",
    "volatility",
    "junk_bond",
    "safe_haven",
];
/// Components settled once a day.
pub const DAILY_ONLY: [&str; 4] = ["strength", "breadth", "put_call", "junk_bond"];
/// Of those, the ranked ones.
pub const RANKED_DAILY: [&str; 2] = ["put_call", "junk_bond"];
/// Recent sessions the krx/ecos jobs re-collect every day.
pub const RECHECK_SESSIONS: usize = 5;
/// Recent sessions a daily row waits for a late input.
pub const WAIT_SESSIONS: usize = RECHECK_SESSIONS + 1;
/// The derivation version written on every row.
pub const DERIVED_VERSION: &str = "3.0.0";
const MA_MOMENTUM: usize = 125;
const PUT_CALL_AVERAGE: usize = 5;
const MA_VOLATILITY: usize = 50;
const RETURN_LAG: usize = 20;
const RANK_WINDOW: usize = 250;
const MIN_RANK: usize = 120;
const DAILY_MIN_RANK: usize = 225;
const CARRY_SESSIONS: usize = 2;
const SPREAD_DIGITS: usize = 6;
const MIN_COMPONENTS: usize = 3;
const HEALTHY_COMPONENTS: usize = 5;

/// The late daily inputs: component → (session field, source label), in order.
pub const LATE_DAILY: [(&str, Field, &str); 4] = [
    (
        "strength",
        Field::Strength,
        "KOSPI 52주 신고가·신저가(KRX 보드 + lake 일봉 52주)",
    ),
    (
        "breadth",
        Field::Breadth,
        "KRX 유가증권 일별(상승·하락 거래량)",
    ),
    ("put_call", Field::Pcr, "KRX 옵션 일별"),
    ("junk_bond", Field::Credit, "ECOS 회사채 금리차"),
];
/// The KRX inputs — a daily row is written only once all three have started.
const KRX_FIELDS: [Field; 3] = [Field::Strength, Field::Breadth, Field::Pcr];

const DAILY_INPUTS: [(&str, Slot); 10] = [
    ("kr_mkt_kospi", Slot::Kospi),
    ("kr_mkt_vkospi", Slot::Vkospi),
    ("kr_mkt_ktb10y_etf", Slot::Etf),
    ("kr_breadth_kospi_adv_volume_close", Slot::AdvVolume),
    ("kr_breadth_kospi_dec_volume_close", Slot::DecVolume),
    ("kr_breadth_kospi_high52w_close", Slot::Highs),
    ("kr_breadth_kospi_low52w_close", Slot::Lows),
    ("kr_opt_k200_put_call", Slot::Pcr),
    ("kr_rate_corp_aa_3y", Slot::Aa),
    ("kr_rate_corp_bbb_3y", Slot::Bbb),
];
const LIVE_INPUTS: [&str; 3] = [
    "kr_mkt_kospi_last",
    "kr_mkt_vkospi_last",
    "kr_mkt_ktb10y_etf_last",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Slot {
    Kospi,
    Vkospi,
    Etf,
    AdvVolume,
    DecVolume,
    Highs,
    Lows,
    Pcr,
    Aa,
    Bbb,
}

/// A session field a late-input check reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// Net new highs.
    Strength,
    /// Volume breadth.
    Breadth,
    /// Put/call.
    Pcr,
    /// Credit spread.
    Credit,
}

/// One `features` row as the derivation reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatureInput {
    /// `instrument_id` (`None` when the row has none).
    pub instrument_id: Option<String>,
    /// `feature_id`.
    pub feature_id: String,
    /// `feature_version`.
    pub feature_version: Option<String>,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// `quality`.
    pub quality: Option<String>,
    /// `value` (float kinds).
    pub value: Option<f64>,
    /// `value_raw` (fixed kinds).
    pub value_raw: Option<i64>,
    /// `value_scale`.
    pub value_scale: Option<i64>,
}

/// One session's inputs (or the live moment's).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    /// `YYYY-MM-DD` (Korean date).
    pub day: String,
    /// KOSPI.
    pub kospi: Option<f64>,
    /// VKOSPI.
    pub vkospi: Option<f64>,
    /// KTB 10y ETF.
    pub etf: Option<f64>,
    /// (adv − dec) ÷ (adv + dec) volume.
    pub breadth: Option<f64>,
    /// Put ÷ call volume.
    pub pcr: Option<f64>,
    /// BBB − AA, rounded to 6 places.
    pub credit: Option<f64>,
    /// (highs − lows) ÷ (highs + lows).
    pub strength: Option<f64>,
}

impl Session {
    fn field(&self, field: Field) -> Option<f64> {
        match field {
            Field::Strength => self.strength,
            Field::Breadth => self.breadth,
            Field::Pcr => self.pcr,
            Field::Credit => self.credit,
        }
    }
}

/// A row to write: `feature_row(MARKET, feature_id, ts_ns, now, kind="STAT", value=…,
/// sample_n=…, quality=…, version=DERIVED_VERSION)`.
#[derive(Clone, Debug, PartialEq)]
pub struct RowSpec {
    /// Feature id.
    pub feature_id: String,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// Value (`None` = a value-less `MISSING` row).
    pub value: Option<f64>,
    /// `sample_n` argument.
    pub sample_n: u32,
    /// Explicit quality (`None` = the row builder's default).
    pub quality: Option<&'static str>,
}

/// The derivation's output.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FearGreed {
    /// Rows.
    pub rows: Vec<RowSpec>,
    /// Items not written, with the reason.
    pub skipped: Vec<String>,
}

fn component_index(name: &str) -> usize {
    COMPONENTS
        .iter()
        .position(|c| *c == name)
        .expect("known component")
}

/// `int / 10**scale` with Python's semantics.
fn raw_value(raw: i64, scale: i64) -> f64 {
    if scale >= 0 {
        if raw.unsigned_abs() < (1u64 << 53) && scale <= 22 {
            raw as f64 / 10f64.powi(scale as i32)
        } else {
            format!("{raw}e-{scale}").parse().unwrap_or(f64::NAN)
        }
    } else {
        raw as f64 / 10f64.powf(scale as f64)
    }
}

fn number(row: &FeatureInput) -> Option<f64> {
    match row.quality.as_deref() {
        Some("HEALTHY") | Some("DEGRADED") => {}
        _ => return None,
    }
    if let Some(value) = row.value {
        return Some(value);
    }
    row.value_raw
        .map(|raw| raw_value(raw, row.value_scale.unwrap_or(0)))
}

/// `datetime.fromtimestamp(ts_ns / 1e9, UTC).astimezone(KST).date().isoformat()`.
pub fn kst_day(ts_ns: i64) -> String {
    // `ts_ns / 1_000_000_000` is int/int true division: correctly rounded.
    let seconds: f64 = format!("{ts_ns}e-9").parse().unwrap_or(f64::NAN);
    let mut whole = seconds.trunc();
    let fraction = ((seconds - whole) * 1e6).round_ties_even();
    if fraction >= 1e6 {
        whole += 1.0;
    } else if fraction < 0.0 {
        whole -= 1.0;
    }
    let days = (whole as i64 + 9 * 3600).div_euclid(86_400);
    chrono::DateTime::from_timestamp(days * 86_400, 0)
        .map(|t| t.date_naive().to_string())
        .unwrap_or_default()
}

fn ratio(adv: Option<f64>, dec: Option<f64>) -> Option<f64> {
    let (adv, dec) = (adv?, dec?);
    if adv + dec <= 0.0 {
        return None;
    }
    Some((adv - dec) / (adv + dec))
}

fn net_highs(highs: Option<f64>, lows: Option<f64>) -> Option<f64> {
    let (highs, lows) = (highs?, lows?);
    Some(if highs + lows == 0.0 {
        0.0
    } else {
        (highs - lows) / (highs + lows)
    })
}

fn spread(bbb: Option<f64>, aa: Option<f64>) -> Option<f64> {
    let (bbb, aa) = (bbb?, aa?);
    let x = bbb - aa;
    if !x.is_finite() {
        return Some(x);
    }
    Some(format!("{x:.SPREAD_DIGITS$}").parse().unwrap_or(x))
}

fn fmean(values: &[f64]) -> f64 {
    fsum(values) / values.len() as f64
}

fn full(values: &[Option<f64>]) -> Option<Vec<f64>> {
    values.iter().copied().collect()
}

fn first_present(raw: &[Option<f64>]) -> usize {
    raw.iter().position(Option::is_some).unwrap_or(raw.len())
}

fn rank(raw: &[Option<f64>], i: usize, daily: bool, first: usize) -> Option<f64> {
    let x = raw[i]?;
    let start = (i + 1).saturating_sub(RANK_WINDOW);
    let window: Vec<f64> = raw[start..=i].iter().flatten().copied().collect();
    if daily {
        if (i + 1) < first + RANK_WINDOW || window.len() < DAILY_MIN_RANK {
            return None;
        }
    } else if window.len() < MIN_RANK {
        return None;
    }
    let below = window.iter().filter(|y| **y < x).count();
    let equal = window.iter().filter(|y| **y == x).count();
    Some((below as f64 + equal as f64 / 2.0) / window.len() as f64 * 100.0)
}

/// Component scores per session, oldest first; each point's window ends at that point.
pub fn component_scores(sessions: &[Session], daily: bool) -> Vec<[Option<f64>; 7]> {
    let n = sessions.len();
    let k: Vec<Option<f64>> = sessions.iter().map(|s| s.kospi).collect();
    let v: Vec<Option<f64>> = sessions.iter().map(|s| s.vkospi).collect();
    let e: Vec<Option<f64>> = sessions.iter().map(|s| s.etf).collect();
    let pcr: Vec<Option<f64>> = sessions.iter().map(|s| s.pcr).collect();
    let credit: Vec<Option<f64>> = sessions.iter().map(|s| s.credit).collect();
    let mut momentum = vec![None; n];
    let mut volatility = vec![None; n];
    let mut safe = vec![None; n];
    let mut put_call = vec![None; n];
    for i in 0..n {
        if i + 1 >= MA_MOMENTUM
            && let Some(w) = full(&k[i + 1 - MA_MOMENTUM..=i])
        {
            momentum[i] = Some(w[w.len() - 1] / fmean(&w) - 1.0);
        }
        if i + 1 >= MA_VOLATILITY
            && let Some(w) = full(&v[i + 1 - MA_VOLATILITY..=i])
        {
            volatility[i] = Some(w[w.len() - 1] / fmean(&w) - 1.0);
        }
        if i >= RETURN_LAG {
            let ends = [k[i], k[i - RETURN_LAG], e[i], e[i - RETURN_LAG]];
            if ends.iter().all(|x| x.is_some_and(|x| x > 0.0)) {
                let [k1, k0, e1, e0] = ends.map(|x| x.expect("checked"));
                safe[i] = Some((k1 / k0 - 1.0) - (e1 / e0 - 1.0));
            }
        }
        if i + 1 >= PUT_CALL_AVERAGE
            && let Some(w) = full(&pcr[i + 1 - PUT_CALL_AVERAGE..=i])
        {
            put_call[i] = Some(fmean(&w));
        }
    }
    let ranks = |raw: &[Option<f64>]| -> Vec<Option<f64>> {
        let first = first_present(raw);
        (0..n).map(|i| rank(raw, i, daily, first)).collect()
    };
    let momentum_ranks = ranks(&momentum);
    let volatility_ranks = ranks(&volatility);
    let safe_ranks = ranks(&safe);
    let put_call_ranks = ranks(&put_call);
    let credit_ranks = ranks(&credit);
    sessions
        .iter()
        .enumerate()
        .map(|(i, session)| {
            [
                momentum_ranks[i],
                session.strength.map(|s| 50.0 * (1.0 + s)),
                session.breadth.map(|b| 50.0 * (1.0 + b)),
                put_call_ranks[i].map(|r| 100.0 - r),
                volatility_ranks[i].map(|r| 100.0 - r),
                credit_ranks[i].map(|r| 100.0 - r),
                safe_ranks[i],
            ]
        })
        .collect()
}

/// (index, component count): the mean of the present scores, `None` under 3.
pub fn index_of(scores: &[Option<f64>]) -> (Option<f64>, usize) {
    let present: Vec<f64> = scores.iter().flatten().copied().collect();
    if present.len() < MIN_COMPONENTS {
        return (None, present.len());
    }
    (Some(fmean(&present)), present.len())
}

fn quality(count: usize) -> &'static str {
    if count >= HEALTHY_COMPONENTS {
        "HEALTHY"
    } else {
        "DEGRADED"
    }
}

/// The lake rows → sessions (days with a KOSPI close) + the instants of this version's daily
/// index rows already written.
fn history<'a>(rows: impl Iterator<Item = &'a FeatureInput>) -> (Vec<Session>, HashSet<i64>) {
    let mut daily: BTreeMap<String, HashMap<Slot, Option<f64>>> = BTreeMap::new();
    let mut done = HashSet::new();
    for row in rows {
        if row.instrument_id.as_deref() != Some("MKT:KR") {
            continue;
        }
        if row.feature_id == DAILY_ID {
            if row.feature_version.as_deref() == Some(DERIVED_VERSION) {
                done.insert(row.ts_ns);
            }
            continue;
        }
        let Some(&(_, slot)) = DAILY_INPUTS.iter().find(|(id, _)| *id == row.feature_id) else {
            continue;
        };
        daily
            .entry(kst_day(row.ts_ns))
            .or_default()
            .entry(slot)
            .or_insert_with(|| number(row));
    }
    let sessions = daily
        .into_iter()
        .filter_map(|(day, values)| {
            let get = |slot: Slot| values.get(&slot).copied().flatten();
            get(Slot::Kospi)?;
            Some(Session {
                day,
                kospi: get(Slot::Kospi),
                vkospi: get(Slot::Vkospi),
                etf: get(Slot::Etf),
                breadth: ratio(get(Slot::AdvVolume), get(Slot::DecVolume)),
                pcr: get(Slot::Pcr),
                credit: spread(get(Slot::Bbb), get(Slot::Aa)),
                strength: net_highs(get(Slot::Highs), get(Slot::Lows)),
            })
        })
        .collect();
    (sessions, done)
}

/// This run's live values → (the KOSPI receipt instant, the live session); `None` without a
/// live KOSPI. Strength and breadth have no intraday source.
fn live(rows: &[FeatureInput]) -> Option<(i64, Session)> {
    let mut latest: HashMap<&str, (i64, f64)> = HashMap::new();
    for row in rows {
        let Some(&id) = LIVE_INPUTS.iter().find(|id| **id == row.feature_id) else {
            continue;
        };
        let Some(value) = number(row) else {
            continue;
        };
        if latest.get(id).is_none_or(|held| held.0 < row.ts_ns) {
            latest.insert(id, (row.ts_ns, value));
        }
    }
    let at = latest.get("kr_mkt_kospi_last")?.0;
    let pick = |id: &str| latest.get(id).map(|hit| hit.1);
    Some((
        at,
        Session {
            day: kst_day(at),
            kospi: pick("kr_mkt_kospi_last"),
            vkospi: pick("kr_mkt_vkospi_last"),
            etf: pick("kr_mkt_ktb10y_etf_last"),
            breadth: None,
            pcr: None,
            credit: None,
            strength: None,
        },
    ))
}

/// Is a late input still awaited for session `i`'s daily row?
fn late(sessions: &[Session], i: usize, name: &str, field: Field, first: usize) -> bool {
    let n = sessions.len();
    if first > i || i + WAIT_SESSIONS < n {
        return false;
    }
    let waiting = |j: usize| sessions[j].field(field).is_none() && j + WAIT_SESSIONS >= n;
    if name == "put_call" {
        let from = first.max((i + 1).saturating_sub(PUT_CALL_AVERAGE));
        (from..=i).any(waiting)
    } else {
        waiting(i)
    }
}

fn late_entry(name: &str) -> (Field, &'static str) {
    let (_, field, source) = LATE_DAILY
        .iter()
        .find(|(n, _, _)| *n == name)
        .expect("late input");
    (*field, source)
}

fn missing_reason(name: &str, now: &Session, past: &[Session]) -> String {
    if DAILY_ONLY.contains(&name) && !RANKED_DAILY.contains(&name) {
        let (field, source) = late_entry(name);
        if past.iter().all(|s| s.field(field).is_none()) {
            return format!("{source} 원자료가 lake 에 아직 없다");
        }
        let tail = &past[past.len().saturating_sub(CARRY_SESSIONS)..];
        let gaps: Vec<&str> = tail
            .iter()
            .filter(|s| s.field(field).is_none())
            .map(|s| s.day.as_str())
            .collect();
        return format!("{source} — 최근 거래일 원자료 빠짐({})", gaps.join(", "));
    }
    if DAILY_ONLY.contains(&name) {
        let (field, source) = late_entry(name);
        let average = if name == "put_call" {
            PUT_CALL_AVERAGE
        } else {
            1
        };
        let window = &past[past.len().saturating_sub(RANK_WINDOW + average - 1)..];
        let raw: Vec<Option<f64>> = window.iter().map(|s| s.field(field)).collect();
        let filled = (average - 1..raw.len())
            .filter(|&j| raw[j + 1 - average..=j].iter().all(Option::is_some))
            .count();
        if filled < MIN_RANK {
            return format!(
                "{source} 이력 부족(최근 {RANK_WINDOW}거래일 중 {filled}개 — 점수는 {MIN_RANK}개부터)"
            );
        }
        let span = average + CARRY_SESSIONS - 1;
        let from = window.len().saturating_sub(span);
        let gaps: Vec<&str> = window[from..]
            .iter()
            .zip(&raw[from..])
            .filter(|(_, v)| v.is_none())
            .map(|(s, _)| s.day.as_str())
            .collect();
        return format!("{source} — 최근 거래일 원자료 빠짐({})", gaps.join(", "));
    }
    if name == "volatility" && now.vkospi.is_none() {
        return "VKOSPI 현재값 없음".to_string();
    }
    if name == "safe_haven" && now.etf.is_none() {
        return "국고채10년 ETF 현재가 없음".to_string();
    }
    format!("일봉 이력 부족(요청일 이전 {}거래일)", past.len())
}

/// Committed rows + this run's rows → the fear & greed rows (live, and daily rows not yet
/// written). `committed` is read first, so for the same instant the committed first receipt wins.
/// `session_open` is the exchange calendar's regular open of a `YYYY-MM-DD` session (its error,
/// if any, is returned as is).
///
/// # Errors
///
/// Only `session_open`'s.
pub fn derive<E>(
    committed: &[FeatureInput],
    incoming: &[FeatureInput],
    session_open: &mut impl FnMut(&str) -> Result<i64, E>,
) -> Result<FearGreed, E> {
    let (sessions, done) = history(committed.iter().chain(incoming));
    let mut out = FearGreed::default();
    let n = sessions.len();
    let first_raw: HashMap<Field, usize> = LATE_DAILY
        .iter()
        .map(|(_, field, _)| {
            (
                *field,
                sessions
                    .iter()
                    .position(|s| s.field(*field).is_some())
                    .unwrap_or(n),
            )
        })
        .collect();
    let krx_from = KRX_FIELDS.iter().map(|f| first_raw[f]).max().unwrap_or(0);
    let not_started: Vec<&str> = LATE_DAILY
        .iter()
        .filter(|(_, field, _)| KRX_FIELDS.contains(field) && first_raw[field] == n)
        .map(|(_, _, source)| *source)
        .collect();
    let daily_scores = component_scores(&sessions, true);
    let (mut written, mut waiting, mut unfilled) = (0usize, 0usize, 0usize);
    let mut opens: Vec<i64> = Vec::with_capacity(n);
    for (i, (session, scores)) in sessions.iter().zip(&daily_scores).enumerate() {
        let at = session_open(&session.day)?;
        opens.push(at);
        if done.contains(&at) {
            continue;
        }
        if i < krx_from {
            unfilled += 1;
            continue;
        }
        let late_names: Vec<&str> = LATE_DAILY
            .iter()
            .filter(|(name, field, _)| late(&sessions, i, name, *field, first_raw[field]))
            .map(|(name, _, _)| *name)
            .collect();
        if !late_names.is_empty() {
            waiting += 1;
            let sources: Vec<&str> = late_names.iter().map(|name| late_entry(name).1).collect();
            out.skipped.push(format!(
                "{DAILY_ID} {}: {} 원자료 미수신 — 다음 실행이 다시 본다(최근 {WAIT_SESSIONS}거래일까지 기다린 뒤 있는 지표로 쓴다)",
                session.day,
                sources.join(", ")
            ));
            continue;
        }
        let (value, count) = index_of(scores);
        let Some(value) = value else {
            continue;
        };
        out.rows.push(RowSpec {
            feature_id: DAILY_ID.to_string(),
            ts_ns: at,
            value: Some(value),
            sample_n: count as u32,
            quality: Some(quality(count)),
        });
        for (name, score) in COMPONENTS.iter().zip(scores) {
            out.rows.push(RowSpec {
                feature_id: format!("{DAILY_ID}_{name}"),
                ts_ns: at,
                value: *score,
                sample_n: 1,
                quality: None,
            });
        }
        written += 1;
    }
    if unfilled > 0 {
        let waiting_for = if not_started.is_empty() {
            String::new()
        } else {
            format!(" — 아직 없는 원자료: {}", not_started.join(", "))
        };
        out.skipped.push(format!(
            "{DAILY_ID}: KRX 원자료가 모두 시작되기 전 {unfilled}거래일 — 일별 행을 쓰지 않는다{waiting_for}(bars 보드 백필 `scripts/ops/backfill_krx_board.py` 뒤 KRX 채움 `--provider krx --bars-root <canonical> --history-sessions <N> --derive` 에서 쓴다)"
        ));
    }
    let open_set: HashSet<i64> = opens.iter().copied().collect();
    let kept = done.intersection(&open_set).count();
    let short = n as i64 - written as i64 - waiting as i64 - unfilled as i64 - kept as i64;
    if short != 0 {
        out.skipped.push(format!(
            "{DAILY_ID}: {short}거래일 — 창을 덮는 이력(창 {RANK_WINDOW}거래일 · 표본 {DAILY_MIN_RANK} 이상)의 지표 {MIN_COMPONENTS}개 미만"
        ));
    }

    let Some((at, now)) = live(incoming) else {
        return Ok(out);
    };
    let past: Vec<Session> = sessions
        .iter()
        .filter(|s| s.day < now.day)
        .cloned()
        .collect();
    let mut with_now = past.clone();
    with_now.push(now.clone());
    let mut scores = *component_scores(&with_now, false)
        .last()
        .expect("now is there");
    if !past.is_empty() {
        let all = component_scores(&past, false);
        let recent = &all[all.len().saturating_sub(CARRY_SESSIONS)..];
        for name in DAILY_ONLY {
            let index = component_index(name);
            if scores[index].is_some() {
                continue;
            }
            for (back, prior) in recent.iter().rev().enumerate() {
                if let Some(score) = prior[index] {
                    scores[index] = Some(score);
                    if back > 0 {
                        out.skipped.push(format!(
                            "{INDEX_ID}_{name}: {} {} 원자료 미수신 — {} 점수를 씀",
                            past[past.len() - 1].day,
                            late_entry(name).1,
                            past[past.len() - 1 - back].day
                        ));
                    }
                    break;
                }
            }
        }
    }
    let (value, count) = index_of(&scores);
    for (name, score) in COMPONENTS.iter().zip(scores) {
        let feature_id = format!("{INDEX_ID}_{name}");
        out.rows.push(RowSpec {
            feature_id: feature_id.clone(),
            ts_ns: at,
            value: score,
            sample_n: 1,
            quality: None,
        });
        if score.is_none() {
            let reason = missing_reason(name, &now, &past);
            out.skipped
                .push(format!("{feature_id}: {reason} — 값 없음(MISSING 행)"));
        }
    }
    match value {
        None => {
            out.rows.push(RowSpec {
                feature_id: INDEX_ID.to_string(),
                ts_ns: at,
                value: None,
                sample_n: 1,
                quality: None,
            });
            out.skipped.push(format!(
                "{INDEX_ID}: 지표 {count}개 — {MIN_COMPONENTS}개 미만이라 값 없음(MISSING 행)"
            ));
        }
        Some(value) => out.rows.push(RowSpec {
            feature_id: INDEX_ID.to_string(),
            ts_ns: at,
            value: Some(value),
            sample_n: count as u32,
            quality: Some(quality(count)),
        }),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_new_highs_and_no_new_lows_is_a_balance_not_a_gap() {
        // Both observed as 0 = net 0 (score 50); a missing side is no value.
        assert_eq!(net_highs(Some(0.0), Some(0.0)), Some(0.0));
        assert_eq!(net_highs(None, Some(3.0)), None);
        assert_eq!(
            net_highs(Some(12.0), Some(30.0)),
            Some((12.0 - 30.0) / 42.0)
        );
    }

    #[test]
    fn the_index_needs_three_components() {
        assert_eq!(index_of(&[Some(40.0), Some(60.0), None]), (None, 2));
        assert_eq!(
            index_of(&[Some(40.0), Some(60.0), Some(20.0)]),
            (Some(40.0), 3)
        );
    }
}
