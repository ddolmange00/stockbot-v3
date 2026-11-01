//! The price basis of an intraday answer (`chart` module notes, "Price basis
//! of the minutes"): the lane's daily DAT-13 view as of the request, put on
//! the minutes session by session.
//!
//! The lake's minutes are exchange prints. The daily view multiplies a daily
//! bar by `target / baked` (`stock_data::adjust::view`, module doc): `target`
//! = the product of the knowable factors whose ex-date lies after the bar's
//! session up to the view's last bar, `baked` = what a migrated provider
//! history already carries (one for a print). A session's minutes take its
//! `target` alone: the daily multiplier on a print, the daily multiplier over
//! the `RAW` policy's (`1 / baked`, the kernel's own) on a migrated session —
//! never a factor made here.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::{Value, json};
use stock_analysis::time::date_label;
use stock_data::adjust::{BarBasis, CutReason, FactorStatus, Ratio, SeriesCut};

use super::{
    BACK_ADJUSTED, BASIS_UNREADABLE, ChartBasis, InstrumentReads, Minute, Row, action_value,
    assemble_daily, chart_basis, cut_value, scan,
};
use crate::surface_http::blank;

/// `cuts[].reason` at the first session from an ex-date the daily view does
/// not reach yet (no completed daily bar on or after it): the minutes from
/// there are on the new basis, the ones before on the view's.
pub const EX_DATE_AFTER_DAILY_VIEW: &str = "EX_DATE_AFTER_DAILY_VIEW";

/// What an intraday answer's minutes are on.
pub(super) struct MinuteBasis {
    /// The daily view's basis (`None`: no minute to put on one).
    basis: Option<ChartBasis>,
    /// Session (`Date32`) → the multiple of its minutes; `None` = it has none
    /// (the stored prints, cut from both neighbours).
    multiples: HashMap<i32, Option<Ratio>>,
    /// Session a cut falls on → its `cuts[]` entry (`trade_date` and `row_ts`
    /// are set where it is placed).
    cuts: BTreeMap<i32, Value>,
    /// Sessions without a multiple, and why.
    unknown: BTreeMap<i32, String>,
    /// Session → its `break_marks[]` entry (the daily view's flags and
    /// verdicts; `row_ts` is set where it is placed).
    marks: BTreeMap<i32, Value>,
}

/// Where the cuts fall in a served page ([`MinuteBasis::place`]).
pub(super) struct Placed {
    /// The first bar after the last cut (`BACK_ADJUSTED`; 0 otherwise): the
    /// drawn overlays start there.
    pub(super) basis_from: usize,
    /// The `cuts[]` of the served bars.
    cuts: Vec<Value>,
    /// The `break_marks[]` of the served bars (at a session's first minute).
    marks: Vec<Value>,
    /// The trade date of the session the last cut falls on (`BACK_ADJUSTED`).
    overlay_from: Option<String>,
}

fn session_of(trade_date: &str) -> Option<i32> {
    stock_analysis::time::parse_date(trade_date).ok()
}

/// An `UNREADABLE` basis: the stored minutes, and why (`cause`, a closed-code reason whose
/// sentence is the basis's `blank_reason`).
fn unreadable(cause: Value) -> ChartBasis {
    ChartBasis {
        code: BASIS_UNREADABLE,
        blank_reason: cause["text"].as_str().map(str::to_string),
        cause: Some(cause),
        as_of_ns: 0,
        view: None,
        days: Vec::new(),
        cuts_blank_reason: Some("가격 기준을 정할 수 없어 단절 목록 없음".to_string()),
        marks: Vec::new(),
        bar_basis: Vec::new(),
        raw_multipliers: None,
    }
}

/// `row` × `multiple` at its own scale (half-even), volume ÷ `multiple`,
/// turnover as traded — the daily view's rule (`stock_data::adjust::view`
/// `rebase`, no extra decimals).
fn rebase(row: &Row, multiple: Ratio) -> Result<Row, String> {
    let price = |raw: i64| {
        multiple
            .apply(raw, row.scale, row.scale)
            .map_err(|e| e.to_string())
    };
    Ok(Row {
        open: price(row.open)?,
        high: price(row.high)?,
        low: price(row.low)?,
        close: price(row.close)?,
        volume: multiple
            .recip()
            .apply(row.volume, 0, 0)
            .map_err(|e| e.to_string())?,
        ..*row
    })
}

/// The multiple of each of `sessions` (`Date32`) on the `BACK_ADJUSTED` daily view `basis` — the
/// minutes' rule ([`MinuteBasis::fill`]), shared by the chart's CVD (`super::cvd`), whose stored
/// session deltas are the prints' volumes as the minutes are; `Err` = why a session has none.
pub(super) fn session_multiples(
    basis: &ChartBasis,
    sessions: &BTreeSet<i32>,
) -> Vec<(i32, Result<Ratio, String>)> {
    let mut out = MinuteBasis {
        basis: None,
        multiples: HashMap::new(),
        cuts: BTreeMap::new(),
        unknown: BTreeMap::new(),
        marks: BTreeMap::new(),
    };
    out.fill(basis, sessions);
    sessions
        .iter()
        .map(|session| {
            let multiple = match out.multiples.get(session) {
                Some(Some(multiple)) => Ok(*multiple),
                _ => Err(out
                    .unknown
                    .get(session)
                    .cloned()
                    .unwrap_or_else(|| "일봉 뷰가 이 세션의 배수를 내지 않음".to_string())),
            };
            (*session, multiple)
        })
        .collect()
}

/// Whether the minutes of `session` (`Date32`) — a session after the daily view's last bar
/// (its daily bar not committed yet) — are on the view's basis, by the minutes' rule
/// ([`MinuteBasis::fill`] on `basis`, the view the daily answer built — never a second one): `Ok`
/// = they are the prints the view adjusts onto (a `RAW_NO_ACTION` lane; a `BACK_ADJUSTED` one no
/// action re-bases from its last bar through `session` — the multiple of a session past the
/// last bar is one, so no `UNKNOWN_BASIS` arises there); `Err((code, why))` =
/// [`BASIS_UNREADABLE`] with the basis's own cause, or [`EX_DATE_AFTER_DAILY_VIEW`] with the
/// `cuts[]` entry (an ex-date — else record date — after the view's last bar, on or before
/// `session`: the forming day's prints are on the new basis).
pub(super) fn forming_session(
    basis: &ChartBasis,
    session: i32,
) -> Result<(), (&'static str, Value)> {
    if basis.code == BASIS_UNREADABLE {
        // Its cause as a closed-code reason (a sentence alone when the basis kept only that).
        let cause = basis.unread_cause();
        let cause = match cause.as_str() {
            Some(text) => blank::unjudgeable(text, "price_basis", "기준 미확인"),
            None => cause,
        };
        return Err((BASIS_UNREADABLE, cause));
    }
    if basis.code != BACK_ADJUSTED {
        return Ok(());
    }
    let last = basis.days.last().copied();
    let mut out = MinuteBasis {
        basis: None,
        multiples: HashMap::new(),
        cuts: BTreeMap::new(),
        unknown: BTreeMap::new(),
        marks: BTreeMap::new(),
    };
    out.fill(basis, &BTreeSet::from([session]));
    match out
        .cuts
        .range(..=session)
        .next_back()
        .filter(|(day, _)| last.is_some_and(|last| **day > last))
    {
        Some((_, cut)) => Err((EX_DATE_AFTER_DAILY_VIEW, cut.clone())),
        None => Ok(()),
    }
}

impl MinuteBasis {
    /// The basis of `symbol`'s minutes of the sessions `trade_dates` name.
    pub(super) fn of<'a>(
        reads: &InstrumentReads,
        lake: &Path,
        market: &'static str,
        symbol: &str,
        trade_dates: impl Iterator<Item = &'a str>,
    ) -> MinuteBasis {
        let sessions: BTreeSet<i32> = trade_dates.filter_map(session_of).collect();
        let mut out = MinuteBasis {
            basis: None,
            multiples: HashMap::new(),
            cuts: BTreeMap::new(),
            unknown: BTreeMap::new(),
            marks: BTreeMap::new(),
        };
        if sessions.is_empty() {
            return out;
        }
        let listing = match scan(lake, market) {
            Ok(listing) => listing,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                out.basis = Some(unreadable(blank::error(
                    format!("일봉 lake 를 읽을 수 없어 저장 분봉 그대로 — {error}"),
                    "lake D1",
                    &error.to_string(),
                    None,
                )));
                return out;
            }
        };
        let mut lane = assemble_daily(reads, lake, market, symbol, &listing);
        if !lane.pending.is_empty() {
            out.basis = Some(unreadable(blank::not_ready(
                format!(
                    "일봉 색인 준비 중 — {}개월 검증·해독 전이라 분봉의 가격 기준을 아직 정할 수 없어 저장 분봉 그대로(곧 다시 요청)",
                    lane.pending.len()
                ),
                u64::try_from(lane.months.len()).ok(),
                u64::try_from(lane.months.len() + lane.pending.len()).ok(),
                "개월",
            )));
            return out;
        }
        if lane.all.is_empty() {
            out.basis = Some(unreadable(blank::unjudgeable(
                "이 종목의 완료 일봉이 없어 분봉의 가격 기준을 정할 수 없음 — 저장 분봉 그대로",
                "lake D1",
                "이 종목 행 없음",
            )));
            return out;
        }
        // The daily chart's own view (the same lane, the same instant rule).
        let (basis, _) = chart_basis(
            lake,
            market,
            symbol,
            &mut lane.all,
            &lane.bar_sources,
            &lane.months,
            true,
        );
        if let Some(view) = basis.view.as_deref() {
            // Every place the daily view cuts, by the session after it (on a
            // `RAW_NO_ACTION` lane the stored daily rows' KR MEA-16 breaks).
            for cut in &view.cuts {
                if let Some(day) = basis.days.get(cut.index) {
                    out.cuts
                        .entry(*day)
                        .or_insert_with(|| cut_value(cut, &basis.days));
                }
            }
            // The daily view's break marks, by their session.
            for (day, mark) in &basis.marks {
                out.marks.entry(*day).or_insert_with(|| mark.clone());
            }
        }
        if basis.code == BACK_ADJUSTED {
            out.fill(&basis, &sessions);
        }
        out.basis = Some(basis);
        out
    }

    /// The multiples and the minute-only cuts of a `BACK_ADJUSTED` lane.
    fn fill(&mut self, basis: &ChartBasis, sessions: &BTreeSet<i32>) {
        let (Some(view), Some(&first), Some(&last)) =
            (basis.back_adjusted(), basis.days.first(), basis.days.last())
        else {
            return;
        };
        let days = &basis.days;
        let (raw, raw_error) = match &basis.raw_multipliers {
            Some(Ok(raw)) => (Some(raw.as_slice()), None),
            Some(Err(why)) => (None, Some(why.as_str())),
            None => (None, None),
        };
        // A daily session's minute multiple: the view's multiplier on a print
        // (and on a bar of unknown basis — nothing baked), over the `RAW`
        // policy's on a migrated bar.
        let target = |i: usize| -> Result<Ratio, String> {
            let bar = view
                .bars
                .get(i)
                .ok_or_else(|| "일봉 뷰에 그 세션 봉이 없음".to_string())?;
            match basis.bar_basis.get(i) {
                Some(BarBasis::AdjustedThrough(_) | BarBasis::AdjustedTotalReturnThrough(_)) => {
                    let undone = raw.and_then(|raw| raw.get(i)).ok_or_else(|| {
                        format!(
                            "이관 일봉 세션의 원가 배수를 만들 수 없음{}",
                            raw_error.map(|why| format!(" — {why}")).unwrap_or_default()
                        )
                    })?;
                    bar.multiplier
                        .checked_div(*undone)
                        .map_err(|why| why.to_string())
                }
                _ => Ok(bar.multiplier),
            }
        };
        for &session in sessions {
            // After the view's last bar the minutes are on its basis as traded
            // (an ex-date there is a cut, below) — today's and the live ones.
            let multiple = if session > last {
                Ok(Ratio::ONE)
            } else {
                match days.binary_search(&session) {
                    Ok(i) => target(i),
                    Err(0) => Err("일봉 뷰의 첫 봉보다 앞선 세션".to_string()),
                    // A session the daily lane has no bar of: its neighbours'
                    // multiple when they agree (no factor between them).
                    Err(at) => match (target(at - 1), target(at)) {
                        (Ok(before), Ok(after)) if before == after => Ok(after),
                        _ => Err("이 세션의 완료 일봉이 없고 앞뒤 일봉의 배수가 다름".to_string()),
                    },
                }
            };
            match multiple {
                Ok(multiple) => {
                    self.multiples.insert(session, Some(multiple));
                }
                Err(why) => {
                    self.multiples.insert(session, None);
                    self.unknown.insert(session, why);
                }
            }
        }
        for action in &view.actions {
            // An action without a factor re-bases the prints on its ex-date
            // (the daily view may cut a migrated history earlier — module doc
            // of `stock_data::adjust::view`; a print cliffs on the ex-date).
            if let Some(ex) = action.ex_date
                && action.status.breaks_basis()
                && first < ex
                && ex <= last
            {
                let cut = SeriesCut {
                    index: days.partition_point(|day| *day < ex),
                    reason: CutReason::ActionWithoutFactor {
                        kind: action.kind,
                        ex_date: ex,
                        status: action.status.code().to_string(),
                    },
                };
                self.cuts.entry(ex).or_insert_with(|| cut_value(&cut, days));
            }
        }
        // The runner's H1 rule (`composition::derive_basis` `next_rebase`): the
        // first ex-date (else record date) past the view's last bar of an
        // action that re-bases the lane — the minutes from that session on are
        // not on the view's basis, and no forward factor is carried.
        let next = view
            .actions
            .iter()
            .filter(|action| {
                !matches!(action.status, FactorStatus::NotApplicable { .. })
                    && action.price_factor != Some(Ratio::ONE)
            })
            .filter_map(|action| action.anchor().map(|day| (day, action)))
            .filter(|(day, _)| *day > last)
            .min_by_key(|(day, _)| *day);
        if let Some((day, action)) = next {
            self.cuts.entry(day).or_insert_with(|| {
                let mut cut = json!({
                    "trade_date": date_label(day),
                    "reason": EX_DATE_AFTER_DAILY_VIEW,
                    "text": format!(
                        "기업행위({} · {}) 효력일 이후 세션 — 일봉 뷰가 아직 그날 일봉을 담지 않아 앞뒤 기준이 다름(그날 일봉 커밋 뒤 이어짐)",
                        action.kind.code(),
                        action.status.code()
                    ),
                    "action_kind": action.kind.code(),
                    "ex_date": action.ex_date.map(date_label),
                    "status": action.status.code(),
                });
                // An action placed by its record date (`ResolvedAction::anchor`) states no ex-date.
                blank::reason_nulls(&mut cut, |key: &str| match key {
                    "ex_date" => blank::not_applicable(format!(
                        "효력일(ex-date) 미기재 — 기준일(record date) {} 로 자리 잡음",
                        date_label(day)
                    )),
                    _ => super::unstated("cuts", key),
                });
                cut
            });
        }
    }

    /// Puts each minute on its session's multiple. A minute whose session has
    /// none — or that the multiple cannot be applied to — stays as stored,
    /// and so does every other minute of that session.
    pub(super) fn apply<'a>(&mut self, minutes: impl Iterator<Item = &'a mut Minute>) {
        let minutes: Vec<&mut Minute> = minutes.collect();
        let mut rebased: Vec<Option<Row>> = Vec::with_capacity(minutes.len());
        for minute in &minutes {
            let multiple = session_of(&minute.trade_date)
                .and_then(|session| self.multiples.get(&session).copied().flatten())
                .filter(|multiple| !multiple.is_one());
            rebased.push(match multiple {
                None => None,
                Some(multiple) => match rebase(&minute.row, multiple) {
                    Ok(row) => Some(row),
                    Err(why) => {
                        if let Some(session) = session_of(&minute.trade_date) {
                            self.multiples.insert(session, None);
                            self.unknown
                                .insert(session, format!("배수를 봉에 적용할 수 없음 — {why}"));
                        }
                        None
                    }
                },
            });
        }
        for (minute, row) in minutes.into_iter().zip(rebased) {
            let whole_session = session_of(&minute.trade_date)
                .is_some_and(|session| self.multiples.get(&session).copied().flatten().is_some());
            if let Some(row) = row
                && whole_session
            {
                minute.row = row;
            }
        }
    }

    /// Places the cuts on `series` (every bar read, oldest first; the served
    /// ones from `from`; `has_older` = older bars exist before them).
    /// `newest` = the newest trading day any minute of the instrument is
    /// known on (the lake's newest day, the live cache's): a cut after it —
    /// an action anchored on a day still to come — moves no overlay yet.
    pub(super) fn place(
        &self,
        series: &[Minute],
        from: usize,
        has_older: bool,
        newest: Option<&str>,
    ) -> Placed {
        let sessions: Vec<Option<i32>> = series
            .iter()
            .map(|minute| session_of(&minute.trade_date))
            .collect();
        let mut all = self.cuts.clone();
        // A session without a multiple is cut from both neighbours.
        for (session, why) in &self.unknown {
            let mut value = json!({
                "trade_date": date_label(*session),
                "reason": "UNKNOWN_BASIS",
                "text": format!("이 세션의 수정 배수를 정할 수 없음({why}) — 분봉 원가 그대로, 앞뒤를 잇지 않음"),
                "action_kind": null,
                "ex_date": null,
                "status": null,
            });
            // The same reasons `cut_value` gives a cut that names no action.
            blank::reason_nulls(&mut value, |key: &str| match key {
                "action_kind" | "ex_date" => blank::not_applicable(
                    "UNKNOWN_BASIS 단절 — 기업행위 단절이 아니라 행위 종류·효력일 없음",
                ),
                "status" => blank::not_applicable(
                    "UNKNOWN_BASIS 단절 — 기업행위 단절이 아니라 해석 상태 없음",
                ),
                _ => super::unstated("cuts", key),
            });
            if let Some(next) = sessions.iter().flatten().find(|day| **day > *session) {
                all.entry(*next).or_insert_with(|| value.clone());
            }
            all.entry(*session).or_insert(value);
        }
        let first = sessions.iter().flatten().next().copied();
        let at = |cut: i32| {
            sessions
                .iter()
                .position(|day| day.is_some_and(|d| d >= cut))
        };
        let mut cuts: Vec<Value> = Vec::new();
        let mut last_at: Option<usize> = None;
        for (cut, value) in &all {
            let Some(index) = at(*cut) else { continue };
            // A cut lies between two bars: one read before it, or — at the
            // page's first session — the older page's.
            let between = first.is_some_and(|f| f < *cut) || (has_older && first == Some(*cut));
            if !between || index < from || last_at == Some(index) {
                continue;
            }
            last_at = Some(index);
            let mut value = value.clone();
            value["trade_date"] = json!(series[index].trade_date);
            value["row_ts"] = json!(series[index].row.ts_ns.div_euclid(1_000_000_000));
            cuts.push(value);
        }
        let back = self
            .basis
            .as_ref()
            .is_some_and(|basis| basis.code == BACK_ADJUSTED);
        let reached = sessions
            .iter()
            .flatten()
            .copied()
            .chain(newest.and_then(session_of))
            .max();
        let last_cut = all
            .keys()
            .copied()
            .rfind(|cut| reached.is_some_and(|day| *cut <= day))
            .filter(|_| back);
        // A break mark sits on its session's first minute, when the page holds it.
        let marks: Vec<Value> = self
            .marks
            .iter()
            .filter_map(|(session, value)| {
                let index = sessions.iter().position(|day| *day == Some(*session))?;
                (index >= from).then(|| {
                    let mut value = value.clone();
                    value["trade_date"] = json!(series[index].trade_date);
                    value["row_ts"] = json!(series[index].row.ts_ns.div_euclid(1_000_000_000));
                    value
                })
            })
            .collect();
        Placed {
            basis_from: last_cut.map_or(0, |cut| at(cut).unwrap_or(series.len())),
            cuts,
            marks,
            overlay_from: last_cut.map(date_label),
        }
    }

    /// `price_basis`, `factor_revision`, `applied_actions[]` (the factors that
    /// moved a served bar: ex-date after the first served session), `cuts[]`
    /// (each with the `row_ts` of the first bar after it) and
    /// `cuts_blank_reason` of the answer `data`.
    pub(super) fn insert_into(&self, data: &mut Value, placed: Placed, first: Option<&Minute>) {
        let Some(basis) = &self.basis else {
            // No minute read: there is nothing to put on a basis.
            let none = || blank::not_applicable("읽은 분봉 없음 — 분봉에 얹을 가격 기준 없음");
            data["price_basis"] = Value::Null;
            data["price_basis_blank_reason"] = none();
            data["factor_revision"] = Value::Null;
            data["factor_revision_blank_reason"] = none();
            data["applied_actions"] = json!([]);
            data["cuts"] = Value::Null;
            data["cuts_blank_reason"] = json!("봉 없음");
            data["break_marks"] = Value::Null;
            data["break_marks_blank_reason"] = none();
            return;
        };
        basis.insert_into(data);
        if basis.view.is_some() {
            data["cuts"] = json!(placed.cuts);
            data["break_marks"] = json!(placed.marks);
        }
        if let Some(view) = basis.back_adjusted() {
            let oldest = first.and_then(|minute| session_of(&minute.trade_date));
            data["applied_actions"] = json!(
                view.applied
                    .iter()
                    .filter_map(|i| view.actions.get(*i))
                    .filter(|action| action.ex_date.zip(oldest).is_some_and(|(ex, o)| ex > o))
                    .map(action_value)
                    .collect::<Vec<_>>()
            );
            data["price_basis"]["overlay_from"] = json!(placed.overlay_from);
            // The minutes' last cut replaces the daily view's, and its reason with it.
            if let Some(price_basis) = data["price_basis"].as_object_mut() {
                price_basis.remove("overlay_from_blank_reason");
                if placed.overlay_from.is_none() {
                    price_basis.insert(
                        "overlay_from_blank_reason".into(),
                        blank::not_applicable(
                            "이 분봉들이 닿는 가격 기준 단절 없음 — 겹침은 읽은 분봉 전체로 계산",
                        ),
                    );
                }
            }
        }
    }
}
