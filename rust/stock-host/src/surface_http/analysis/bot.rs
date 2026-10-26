//! `ui.runtime_instrument.v1` — what the Rust Shadow runner holds for one
//! instrument (`plan/UI.md` §19): its candidates and their scenarios (A2 ·
//! the 시나리오 tab), its positions, a timeline of the state entries the
//! runner stamped. Runtime generation 29 keeps no no-trade ledger, no decision
//! tape and no display valuation, so the model carries no no-trade rows and
//! no weakening instants, and the mark cells are blank with that cause. Read on request through the §16
//! read-only opener (one deferred read transaction per database).
//!
//! The runner keeps no market column: the instrument ids are the ones the
//! deployment's `shadow_config.v1` names with this market and venue symbol
//! ([`InstrumentMap::ids_of`](crate::surface_http::runtime::read::InstrumentMap::ids_of)).
//! An instrument no deployment names is outside the runner's universe — the
//! lists are empty *because the runner does not look at it*, and
//! `tracked: false` with the reason says so.
//!
//! Rows are the §16 projections (`candidate_row`, `position_row`). The scenario cards (A · B · C) are the open candidates
//! that carry a scenario, in the Z4 order (expiry soonest, then id), the
//! first three lettered by that order — the letter is a position, not a
//! grade. The current mark, the distance to entry, stop and target, a
//! position's unrealized P&L and R multiple and the 52-week range are the
//! desk's ([`crate::surface_http::runtime::display`]: the collector's live
//! quote, the map sweep, the dated daily close — generation 29 keeps no
//! runner display valuation). Each open candidate's grade document, read by
//! the plan (`ui.symbol_plan.v1`), is its card in the runner's day record
//! ([`card_grade`]). `structure_zone` is the
//! runner's own support zone of the instrument — its latest `STRUCTURE.ZONES`
//! fact as it published it (generation 17, `runner_structure_zone`), with the
//! fact's instants — which the chart draws before the desk's zones.
//! `session_floor` is the X-1 floor the runner set for the instrument's newest
//! session — KR the session's own, US the instrument's — as it published it
//! (generation 17, `runner_session_floor`), with the session, the open it is
//! knowable at and the instant it was set; the plan (`ui.symbol_plan.v1`)
//! names its number only for the session in progress.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, ToSql};
use serde_json::{Value, json};

use super::Instrument;
use super::overview::unexplained;
use crate::execution::JudgeViewRow;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::runtime::display;
use crate::surface_http::runtime::read::{
    Candidate, Defect, POSITION_COLUMNS, Position, candidate_rows, decimal, position_rows,
    runner_floors, runner_zones,
};
use crate::surface_http::runtime::{
    Answer, Refused, RuntimeConfig, candidate_row, open_all, position_row, sql_refused,
    waiting_order,
};
use stock_domain::numeric::Fixed;
use stock_strategy::runner_facts::{RunnerSessionFloorDoc, RunnerZoneDoc};

/// Candidates read per deployment (newest first).
const CANDIDATES: usize = 200;
/// Closed candidates published.
const CLOSED: usize = 20;
/// Timeline rows.
const TIMELINE: usize = 100;
/// Scenario cards.
const CARDS: [&str; 3] = ["A", "B", "C"];
/// What `structure_zone` is.
pub const ZONE_TEXT: &str = "러너 지지 존 — 러너가 계산해 판정에 쓰는 STRUCTURE.ZONES 최신 값(기준가 = 그 시각의 종가, 그 아래 가장 가까운 지지 존) · 기준 시각이 그 값의 시점";
/// Why a tracked instrument has no `structure_zone` while the runner was read.
pub const ZONE_ABSENT: &str = "러너가 이 종목의 지지 존을 아직 게시하지 않음 — 세대 17 러너의 표시 발행기가 1분마다 게시(존은 일봉 ATR 이 선 뒤 계산)";
/// What `session_floor` is.
pub const FLOOR_TEXT: &str = "러너 X-1 하한 — 러너가 세션마다 정한 장중 누적 거래대금 하한(국장 = 세션 하나, 미장 = 종목마다) · 기준 시각 = 그 세션 정규장 개장";
/// Why a tracked instrument has no `session_floor` while the runner was read.
pub const FLOOR_ABSENT: &str = "러너가 이 종목에 적용할 세션 하한을 아직 게시하지 않음 — 러너가 개장 뒤 첫 체결 때 세션 입력을 정하고, 표시 발행기가 1분마다 게시";

/// What one deployment holds for the instrument.
#[derive(Default)]
struct Held {
    candidates: Vec<Candidate>,
    positions: Vec<Position>,
    families: BTreeMap<String, (String, i64)>,
    defects: Vec<Defect>,
    /// The runner's zone facts of the instrument's ids, every deployment's.
    zones: Vec<RunnerZoneDoc>,
    /// The runner's session floors that apply to the instrument, every
    /// deployment's.
    floors: Vec<RunnerSessionFloorDoc>,
    /// The judgment layer's display rows of the instrument's ids (`judge_view`, generation 26,
    /// G13), every deployment's — read by the runtime's own reader.
    judge: Vec<JudgeViewRow>,
    /// Why a deployment's `judge_view` did not read.
    judge_errors: Vec<String>,
    /// The market's latest-session day records of the instrument's ids, every deployment's.
    day: DayCards,
}

/// A market's latest-session day records, every deployment's read ([`DayCards::read`]).
#[derive(Default)]
pub(crate) struct DayCards {
    /// The A/B cards (`candidate_day`, the runner's own restart rule — `max(session)` of the
    /// market).
    cards: Vec<stock_domain::sqlite::day_records::StoredCandidateDay>,
    /// The C/D names: `(session, grade, instrument id)` (`candidate_day_names`).
    low: Vec<(String, String, String)>,
    /// Why a deployment's day records did not read.
    errors: Vec<String>,
}

impl DayCards {
    /// Adds one deployment's latest-session day records of `market` — of `ids` only, or every
    /// name when `None`; a failed read is kept as its reason.
    pub(crate) fn read(&mut self, tx: &Connection, market: &str, ids: Option<&[String]>) {
        match day_cards(tx, market, ids) {
            Ok((cards, low)) => {
                self.cards.extend(cards);
                self.low.extend(low);
            }
            Err(why) => self.errors.push(why),
        }
    }

    /// A deployment whose runtime database did not open: its reason.
    pub(crate) fn unread(&mut self, why: String) {
        self.errors.push(why);
    }

    /// The A/B cards read (`candidate_day`, every deployment's) — the 꿀종목 list's runner
    /// overlay reads them by name (`surface_http::honey`).
    pub(crate) fn cards(&self) -> &[stock_domain::sqlite::day_records::StoredCandidateDay] {
        &self.cards
    }

    /// The C/D names read: `(session, grade, instrument id)` (`candidate_day_names`).
    pub(crate) fn low(&self) -> &[(String, String, String)] {
        &self.low
    }

    /// Why a deployment's day records did not read.
    pub(crate) fn errors(&self) -> &[String] {
        &self.errors
    }
}

/// The market's latest-session day records of `ids` (`candidate_day` A/B rows, `candidate_day_names`
/// C/D names — `max(session)` of each table for the market, the runner's own restart rule); every
/// name when `ids` is `None`.
#[allow(clippy::type_complexity)]
fn day_cards(
    tx: &Connection,
    market: &str,
    ids: Option<&[String]>,
) -> Result<
    (
        Vec<stock_domain::sqlite::day_records::StoredCandidateDay>,
        Vec<(String, String, String)>,
    ),
    String,
> {
    use stock_domain::sqlite::day_records;
    let wanted = |id: &String| ids.is_none_or(|ids| ids.contains(id));
    let latest = |table: &str| -> Result<Option<String>, String> {
        tx.query_row(
            &format!("SELECT max(session) FROM {table} WHERE market = ?1"),
            [market],
            |r| r.get(0),
        )
        .map_err(|error| format!("러너 일일 후보 기록({table})을 읽지 못함 — {error}"))
    };
    let mut cards = Vec::new();
    if let Some(session) = latest("candidate_day")? {
        for day in day_records::candidate_days(tx, &session, market)
            .map_err(|error| format!("러너 일일 후보 기록을 읽지 못함 — {error}"))?
        {
            if wanted(&day.row.symbol) {
                cards.push(day);
            }
        }
    }
    let mut low = Vec::new();
    if let Some(session) = latest("candidate_day_names")? {
        for names in day_records::candidate_names(tx, &session, market)
            .map_err(|error| format!("러너 일일 후보 이름 기록을 읽지 못함 — {error}"))?
        {
            for symbol in names.symbols.iter().filter(|s| wanted(s)) {
                low.push((session.clone(), names.grade.clone(), symbol.clone()));
            }
        }
    }
    Ok((cards, low))
}

/// The card grades an entry is admitted at (FIX-1025 C1 · C2, `plan::EntryGrades`): the deploy's
/// `runner.entry_grades` as the runner reads it (`ShadowConfig::resting_policy`), else the
/// runner's default (A and B) with why the deploy's did not read.
pub(crate) fn entry_grades(
    config: &RuntimeConfig,
) -> (crate::composition::plan::EntryGrades, Option<String>) {
    match crate::surface_http::outlook::shadow(config) {
        Ok((shadow, _)) => (shadow.resting_policy().entry_grades.clone(), None),
        Err(why) => (
            crate::composition::plan::EntryGrades::default(),
            Some(format!(
                "배포 설정을 읽지 못해 러너 기본 진입 등급(A·B)으로 봄 — {why}"
            )),
        ),
    }
}

/// An open candidate's grade document since runtime generation 29: its card in the runner's day
/// record of the market's latest session — the planner's `ScoreCard` grade (`day_book::note_of`,
/// written from the list preview's cards and the planner's own, `note_planned_cards`), the grade
/// FIX-1025 C2 admits every entry at (`plan.rs` `below_threshold`: a trigger's card at the gate,
/// a starter's own card in `size_starter`, a waiting candidate's in `hold_request`, against
/// `runner.entry_grades`). An A/B card is a `candidate_day` row (its latest grade: a fall to C or
/// D is `last_grade`); a C/D name is in `candidate_day_names`, by instrument. `grade` and
/// `starter_grade` are that grade when the runner admits it, else `null` with why — a card
/// outside the entry grades is no candidate grade shown to the owner (2026-10-26); its `basis`
/// and `card_session` stay, so a reader still tells a refused card from none. The §3-3 axis report
/// (`CandidateGradeReport::starter_grade`, `starter_grade_*` on the starter's
/// `CAPITAL_DECISION`) is recorded only (decision h) and kept nowhere since generation 29: its
/// fields are blank with that cause.
pub(crate) fn card_grade(
    candidate: &Candidate,
    day: &DayCards,
    (admitted, admitted_why): (&crate::composition::plan::EntryGrades, Option<&str>),
) -> Value {
    let strategy = format!(
        "{}@{}",
        candidate.record.id.strategy_id(),
        candidate.record.id.strategy_version()
    );
    let card = day
        .cards
        .iter()
        .filter(|d| d.row.symbol == candidate.instrument_id && d.row.strategy == strategy)
        .max_by(|a, b| {
            a.row
                .session
                .cmp(&b.row.session)
                .then(a.updated_ns.cmp(&b.updated_ns))
        });
    let low = day
        .low
        .iter()
        .filter(|(_, _, id)| *id == candidate.instrument_id)
        .max_by(|a, b| a.0.cmp(&b.0));
    let (grade, basis, session, setup, score_ppm, updated) = match (card, low) {
        (Some(d), _) => (
            d.last_grade.clone().unwrap_or_else(|| d.row.grade.clone()),
            "CANDIDATE_DAY",
            d.row.session.clone(),
            Some(d.row.setup.clone()),
            Some(d.row.score_ppm),
            rfc3339_micros(d.downgraded_ns.unwrap_or(d.updated_ns).div_euclid(1_000)),
        ),
        (None, Some((session, grade, _))) => (
            grade.clone(),
            "CANDIDATE_DAY_NAMES",
            session.clone(),
            None,
            None,
            None,
        ),
        (None, None) => {
            let why = if day.errors.is_empty() {
                "러너 일일 후보 기록의 최근 세션에 이 후보의 카드가 없음 — 아직 카드를 매기지 않음(러너는 카드 등급으로 진입을 받음)".to_string()
            } else {
                day.errors.join("; ")
            };
            return json!({"grade": null, "cause": null, "blank_reason": why});
        }
    };
    let enters = admitted.admits_code(&grade);
    let spelled = admitted.spelled();
    let report =
        "§3-3 축 등급 보고서는 기록만 하고 진입 관문이 아님 — 러너 기록 세대 29부터 저장하지 않음";
    // A card outside the entry grades (C · D by default) is no candidate grade to show
    // (2026-10-26): its letter is left out, the card's basis and session stay (a refusal reads
    // them — `symbol_plan::card_admitted`).
    let outside = format!(
        "카드 등급이 러너 진입 등급({spelled}) 밖 — 진입 후보 등급이 아니라 등급을 싣지 않음"
    );
    let mut out = json!({
        "grade": enters.then(|| grade.clone()),
        "basis": basis,
        "card_session": session,
        "card_setup": setup,
        "card_score_ppm": score_ppm,
        "card_updated_at": updated,
        "starter_grade": enters.then(|| grade.clone()),
        "admitted_grades": spelled.clone(),
        "admitted_basis": if admitted_why.is_some() { "RUNNER_DEFAULT" } else { "DEPLOY" },
        "rule_version": null,
        "a_reachable": null,
        "axes_hit": [],
        "axes_missing": [],
        "playbook": null,
        "source_eligible": null,
        "source_tags": [],
        // Why the admitted grades are the runner's default (the deploy's did not read).
        "admitted_reason": admitted_why,
        // The desk's grade reader takes a null grade's sentence here (`candidateGrade.ts`).
        "blank_reason": (!enters).then(|| outside.clone()),
    });
    if !enters {
        out["grade_blank_reason"] = blank::not_applicable(outside);
    }
    blank::reason_nulls(&mut out, |key: &str| match key {
        "starter_grade" => blank::not_applicable(format!(
            "카드 등급이 러너 진입 등급({spelled}) 밖이라 진입을 받지 않음"
        )),
        "card_setup" | "card_score_ppm" | "card_updated_at" => blank::not_applicable(
            "러너는 진입 등급(A·B) 카드만 셋업 · 점수 행으로 남기고 그 밖은 이름만 남김 — 셋업 · 점수 행 없음",
        ),
        _ => blank::not_applicable(report),
    });
    out
}

fn read_held(
    conn: &Connection,
    market: &str,
    ids: &[String],
    held: &mut Held,
) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    for id in ids {
        let sql = format!(
            "SELECT candidate_id, instrument_id, record_json FROM candidate_record WHERE instrument_id = ?1 \
             ORDER BY created_at_ns DESC, candidate_id LIMIT {CANDIDATES}"
        );
        held.candidates.extend(candidate_rows(
            &tx,
            &sql,
            &[id as &dyn ToSql],
            &mut held.defects,
        )?);
        held.positions.extend(position_rows(
            &tx,
            &format!(
                "SELECT {POSITION_COLUMNS} FROM position_state WHERE instrument_id = ?1 ORDER BY updated_at_ns DESC, position_id"
            ),
            &[id as &dyn ToSql],
            &mut held.defects,
        )?);
        if let Some((family, at)) = tx
            .query_row(
                "SELECT family, decision_at_ns FROM instrument_family WHERE instrument_id = ?1",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?
        {
            held.families.insert(id.clone(), (family, at));
        }
    }
    let zones = runner_zones(&tx, ids, &mut held.defects)?;
    held.zones.extend(zones);
    let floors = runner_floors(&tx, market, ids, &mut held.defects)?;
    held.floors.extend(floors);
    // The judgment layer's display (G13): every row is one machine of one entity; the
    // instrument's are read on the instrument index (de fa030787d), not the whole table. A table
    // that does not read is that deployment's reason, never the model's failure.
    let wanted: Vec<&str> = ids.iter().map(String::as_str).collect();
    match crate::service::durable::judge_view::read_instruments(&tx, None, &wanted) {
        Ok(rows) => held.judge.extend(rows),
        Err(error) => held.judge_errors.push(error.to_string()),
    }
    held.day.read(&tx, market, Some(ids));
    tx.finish()
}

/// Why a `judge_view` row's last decision is blank: the machine has chosen no coded row other
/// than its default one yet — or the runtime has not decided it since it started and the runner
/// committed none (de c800a3a93, `composition::manage::view` "Last decision and waits").
pub const JUDGE_NO_LAST: &str = "이 기계가 아직 기본 행 밖의 결정을 고른 적 없음 — 러너가 기동한 뒤 아직 판단하지 않았고 이전 기록도 없을 수 있음";

/// One `judge_view` row on the desk (G13): the machine's state with its arguments and memory as
/// the runner stated them, its last decision (or why none — [`JUDGE_NO_LAST`]) and what its other
/// rows wait for on the event last decided (de c800a3a93), the table it was judged by and when.
/// The ladder row's rungs carry their own `last` / `waiting` (design appendix D): each rung's
/// last decision's instant reads as the row's (`at`), its trigger and planned shares as decimals
/// (`trigger`, `qty`). FIX-1025 H5: a planned rung's `reserve_reach` passes as the runner stated
/// it, and the row's `reserve_reach_floor` (raw on the lot's price grid) also reads as a decimal
/// (`reach_floor`) on the rungs' grid. The desk words the state; it judges nothing.
fn judge_json(row: &JudgeViewRow) -> Value {
    let at = |ns: i64| rfc3339_micros(ns.div_euclid(1_000));
    let mut out = json!({
        "entity_kind": row.entity_kind.code(),
        "entity_id": row.entity_id,
        "account_id": row.account_id,
        "instrument_id": row.instrument_id,
        "machine": row.machine,
        "state": row.state,
        "state_args": row.state_args,
        "memory": row.memory,
        "last": row.last.as_ref().map(|last| json!({
            "row": last.row,
            "owner": last.owner,
            "code": last.code,
            "truth": last.truth,
            "at": at(last.at_ns),
        })),
        "waiting": row.waiting,
        "table_hash": row.table_hash,
        "decided_at": at(row.decided_at_ns),
    });
    if row.last.is_none() {
        out["last_blank_reason"] = Value::String(JUDGE_NO_LAST.to_string());
    }
    let fixed = |value: Option<&Value>| {
        let value = value?;
        Some(decimal(
            value.get("raw")?.as_i64()?,
            value.get("scale")?.as_i64()?,
        ))
    };
    // The grid the rungs' triggers are on — one for every rung, else none.
    let mut grids = out["state_args"]["rungs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|rung| rung["trigger_price"]["scale"].as_i64());
    let grid = grids
        .next()
        .filter(|first| grids.all(|scale| scale == *first));
    if let (Some(floor), Some(grid)) = (out["state_args"]["reserve_reach_floor"].as_i64(), grid) {
        out["state_args"]["reach_floor"] = Value::String(decimal(floor, grid));
    }
    if let Some(rungs) = out["state_args"]
        .get_mut("rungs")
        .and_then(Value::as_array_mut)
    {
        for rung in rungs.iter_mut().filter_map(Value::as_object_mut) {
            if let Some(trigger) = fixed(rung.get("trigger_price")) {
                rung.insert("trigger".into(), Value::String(trigger));
            }
            if let Some(qty) = fixed(rung.get("planned_qty")) {
                rung.insert("qty".into(), Value::String(qty));
            }
            if let Some(last) = rung.get_mut("last").and_then(Value::as_object_mut)
                && let Some(ns) = last.get("at_ns").and_then(Value::as_i64)
            {
                last.insert("at".into(), at(ns).map_or(Value::Null, Value::String));
            }
        }
    }
    out
}

/// `session_floor` of a published floor: its session, the runner's status of
/// it (`floor_status`), the value with its basis and what it read or why not,
/// and its instants.
fn floor_json(f: &RunnerSessionFloorDoc) -> Value {
    let at = |ns: i64| rfc3339_micros(ns.div_euclid(1_000));
    let day = |d: chrono::NaiveDate| d.format("%Y-%m-%d").to_string();
    let mut out = json!({
        "status": "READY",
        "blank_reason": null,
        "text": FLOOR_TEXT,
        "market": f.market,
        "session": day(f.session),
        "instrument_id": f.instrument_id,
        "floor_status": f.status,
        "value": f.value,
        "basis": f.basis,
        "raw_quantile": f.raw_quantile,
        "regular_share": f.regular_share,
        "sample_sessions": f.sample_sessions,
        "sample_first": f.sample_first.map(day),
        "sample_last": f.sample_last.map(day),
        "skipped_sessions": f.skipped_sessions,
        "anchor": f.anchor.map(day),
        "why": f.why,
        "as_of": at(f.as_of_ns),
        "computed_at": at(f.computed_at_ns),
        "published_at": at(f.published_at_ns),
    });
    blank::reason_nulls(&mut out, |key| floor_reason(f, key));
    out
}

/// Why a cell of a published X-1 floor is blank (`RunnerSessionFloorDoc`): KR sets one floor per
/// session over a month cohort (its quantile and month anchor), the US one per instrument over its
/// own regular-volume share; an unset floor (`NOT_READY`) carries only why and what it read.
fn floor_reason(f: &RunnerSessionFloorDoc, key: &str) -> Value {
    let us = f.market == "US";
    match (key, f.why.as_deref()) {
        ("why", _) => blank::not_applicable("하한 설정됨 — 미설정 사유 없음"),
        // One cause per market for the other market's cells.
        ("anchor" | "raw_quantile", _) if us => blank::not_applicable(
            "미장 하한은 종목마다 자기 정규장 거래량으로 정함 — 국장 코호트 칸(월 기준일·코호트 분위) 없음",
        ),
        ("instrument_id" | "regular_share", _) if !us => blank::not_applicable(
            "국장 하한은 세션 하나에 월 코호트 하나 — 미장 하한 칸(종목·정규장 거래량 비중) 없음",
        ),
        ("anchor", _) => blank::unjudgeable(
            "거래일 달력이 그 달의 날짜를 알지 못해 월 기준일 없음",
            "거래일 달력",
            "날짜 없음",
        ),
        (_, Some(why)) => blank::not_ready(
            format!("러너가 이 세션 하한을 정하지 못함 — {why}"),
            u64::try_from(f.sample_sessions).ok(),
            None,
            "세션",
        ),
        ("raw_quantile" | "regular_share", None) => {
            blank::unjudgeable("러너 하한 판독에 이 값 없음", "러너 X-1 하한", "값 없음")
        }
        _ => unexplained("러너 세션 하한", key),
    }
}

/// `structure_zone` of a published zone fact: the anchor, the band below it
/// when there is one, and the fact's instants (the session date of its
/// anchoring bar for the chart, `as_of_date`).
fn zone_json(z: &RunnerZoneDoc) -> Value {
    let price = |p: Fixed| decimal(p.raw(), i64::from(p.scale()));
    let at = |ns: i64| rfc3339_micros(ns.div_euclid(1_000));
    let mut out = json!({
        "status": "READY",
        "blank_reason": null,
        "text": ZONE_TEXT,
        "instrument_id": z.instrument_id,
        "anchor": z.anchor.map(price),
        "has_zone": z.zone.is_some(),
        "lo": z.zone.as_ref().map(|band| price(band.lo)),
        "hi": z.zone.as_ref().map(|band| price(band.hi)),
        "role": z.zone.as_ref().and_then(|band| band.role.clone()),
        "as_of_date": crate::surface_http::runtime::session_date(z.occurred_at_ns),
        "occurred_at": at(z.occurred_at_ns),
        "available_at": at(z.available_at_ns),
        "published_at": at(z.published_at_ns),
        "quality": z.quality,
        "revision": z.revision,
    });
    // `RunnerZoneDoc`: the anchor only when the fact states one, the band only when a support
    // zone lies below it, the role only when the fact carries one.
    blank::reason_nulls(&mut out, |key| match key {
        "anchor" => blank::unjudgeable(
            "러너 존 사실에 기준가(그 시각의 종가) 표기 없음",
            "STRUCTURE.ZONES 사실",
            "기준가 없음",
        ),
        "lo" | "hi" | "role" if z.zone.is_none() => {
            blank::not_applicable("기준가 아래 지지 존 없음(has_zone false) — 존 경계·역할 없음")
        }
        "role" => blank::unjudgeable(
            "존 사실에 역할(zone_role) 표기 없음",
            "STRUCTURE.ZONES 사실",
            "표기 없음",
        ),
        "as_of_date" => blank::unjudgeable(
            "존 기준 봉 시각의 시장 세션 날짜를 정하지 못함",
            "STRUCTURE.ZONES 사실 occurred_at",
            "세션 날짜 없음",
        ),
        _ => unexplained("러너 지지 존", key),
    });
    out
}

/// The cards' order and letters.
fn scenario_cards(open: &[&Candidate], rows: &BTreeMap<String, Value>) -> Vec<Value> {
    open.iter()
        .filter(|c| c.record.scenario.is_some())
        .take(CARDS.len())
        .zip(CARDS)
        .map(|(c, slot)| {
            json!({
                "slot": slot,
                "candidate": rows.get(c.record.id.as_str()).cloned().unwrap_or(Value::Null),
            })
        })
        .collect()
}

/// Why a timeline cell is blank: a candidate state row carries no no-trade reasons (the runner
/// keeps none since generation 29); a cell the projected row left empty keeps that row's own
/// reason.
fn timeline_reason(source: &Value, key: &str) -> Value {
    let given = &source[format!("{key}_blank_reason")];
    match key {
        "reasons" => blank::not_applicable(
            "후보 상태 행 — 상태 전이에는 미진입 사유가 없음(러너는 세대 29부터 미진입 기록을 저장하지 않음)",
        ),
        _ if !given.is_null() => given.clone(),
        _ => unexplained("러너 타임라인", key),
    }
}

/// Timeline rows: each state the runner stamped on a candidate — newest first.
fn timeline(candidates: &[Value]) -> Vec<Value> {
    let mut rows: Vec<(String, Value)> = Vec::new();
    for c in candidates {
        let base = |at: &Value, state: &str, terminal: &Value| {
            at.as_str().map(|at| {
                let mut row = json!({
                    "at": at, "kind": "CANDIDATE", "candidate_id": c["candidate_id"],
                    "strategy_id": c["strategy_id"], "state": state,
                    "terminal_reason": terminal, "reasons": null,
                });
                blank::reason_nulls(&mut row, |key| timeline_reason(c, key));
                (at.to_string(), row)
            })
        };
        rows.extend(base(&c["created_at"], "DISCOVERED", &Value::Null));
        rows.extend(base(&c["observing_at"], "OBSERVING", &Value::Null));
        rows.extend(base(&c["ready_at"], "SCENARIO_READY", &Value::Null));
        rows.extend(base(&c["ended_at"], "CLOSED", &c["terminal_reason"]));
    }
    // RFC 3339 UTC with fixed width sorts as text.
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    rows.into_iter()
        .take(TIMELINE)
        .map(|(_, row)| row)
        .collect()
}

/// `ui.runtime_instrument.v1` without the desk's lake reads (the mark's daily-close fallback and
/// the 52-week range then say so — [`read_with`]).
pub fn read(config: &RuntimeConfig, names: &NameIndex, inst: &Instrument, now_us: i64) -> Answer {
    read_with(config, names, inst, now_us, None)
}

/// `ui.runtime_instrument.v1` with the desk's lake reads (`reads`, [`display::Book`]).
pub fn read_with(
    config: &RuntimeConfig,
    names: &NameIndex,
    inst: &Instrument,
    now_us: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Answer {
    read_detailed(config, names, inst, now_us, reads).map(|read| (read.data, read.files))
}

/// [`read`] and, beside it, the grade document of each open candidate (keyed
/// by candidate id) — the conditional plan (`ui.symbol_plan.v1`) reads it;
/// this model itself does not carry it. Since generation 29 it is the
/// candidate's card in the runner's day record ([`card_grade`]).
pub(crate) struct Detailed {
    pub data: Value,
    pub files: Vec<SourceFile>,
    pub grades: BTreeMap<String, Value>,
}

/// The grade documents of the instrument's open candidates, keyed by candidate id
/// ([`card_grade`]) — what the plan (`ui.symbol_plan.v1`) reads beside [`read`].
///
/// # Errors
///
/// As [`read`].
pub fn read_grades(
    config: &RuntimeConfig,
    names: &NameIndex,
    inst: &Instrument,
    now_us: i64,
) -> Result<BTreeMap<String, Value>, Refused> {
    read_detailed(config, names, inst, now_us, None).map(|read| read.grades)
}

/// [`read`] with the open candidates' grade documents ([`Detailed`]).
pub(crate) fn read_detailed(
    config: &RuntimeConfig,
    names: &NameIndex,
    inst: &Instrument,
    now_us: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Result<Detailed, Refused> {
    let opened = open_all(config);
    let ids = opened.instruments.ids_of(inst.market, &inst.symbol);
    let mut held = Held::default();
    for (_, runtime, _) in &opened.deployments {
        if let Some(conn) = runtime {
            read_held(conn, inst.market, &ids, &mut held).map_err(sql_refused)?;
        }
    }
    let db_reasons: Vec<String> = opened
        .files
        .iter()
        .filter(|f| f.name == "runtime_db" && f.status != SourceStatus::Ok)
        .filter_map(|f| f.blank_reason.clone())
        .collect();
    let (status, blank) = if !config.configured() {
        (
            "NOT_CONFIGURED",
            Some(
                "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string(),
            ),
        )
    } else if !opened.instruments.configured() {
        (
            "NOT_READY",
            Some("배포 설정(--shadow-config)이 없어 종목을 러너 종목으로 잇지 못함".to_string()),
        )
    } else if !db_reasons.is_empty() {
        ("NOT_READY", Some(db_reasons.join("; ")))
    } else {
        ("READY", None)
    };
    let tracked =
        (status != "NOT_CONFIGURED" && opened.instruments.configured()).then_some(!ids.is_empty());
    let tracked_reason = match tracked {
        Some(false) => Some(format!(
            "배포 설정에 {} {} 없음 — 러너 유니버스 밖 종목(러너가 보지 않음)",
            inst.market, inst.symbol
        )),
        // Undecided: the runner or its deployment is not configured (the source's own reason).
        None => blank.clone(),
        Some(true) => None,
    };
    let ready = status == "READY";
    let families = &held.families;
    let book = display::Book::new(
        config,
        &opened.instruments,
        reads,
        now_us.saturating_mul(1_000),
    );
    let shown = book.display();
    let row_of = |c: &Candidate| {
        let mut row = candidate_row(c, &opened.instruments, Some(families), names);
        display::decorate_candidate(&mut row, shown);
        row
    };
    let mut open: Vec<&Candidate> = held
        .candidates
        .iter()
        .filter(|c| c.record.state.code() != "CLOSED")
        .collect();
    open.sort_by(|a, b| waiting_order(a, b));
    let mut closed: Vec<&Candidate> = held
        .candidates
        .iter()
        .filter(|c| c.record.state.code() == "CLOSED")
        .collect();
    closed.sort_by(|a, b| {
        let end = |c: &Candidate| c.record.terminal.map_or(i64::MIN, |t| t.at_ns);
        end(b)
            .cmp(&end(a))
            .then_with(|| a.record.id.as_str().cmp(b.record.id.as_str()))
    });
    let rows: BTreeMap<String, Value> = held
        .candidates
        .iter()
        .map(|c| (c.record.id.as_str().to_string(), row_of(c)))
        .collect();
    let open_rows: Vec<Value> = open
        .iter()
        .filter_map(|c| rows.get(c.record.id.as_str()).cloned())
        .collect();
    let closed_rows: Vec<Value> = closed
        .iter()
        .take(CLOSED)
        .filter_map(|c| rows.get(c.record.id.as_str()).cloned())
        .collect();
    let cards = scenario_cards(&open, &rows);
    let with_scenario = open.iter().filter(|c| c.record.scenario.is_some()).count();
    let open_positions: Vec<Value> = held
        .positions
        .iter()
        .filter(|p| p.state.phase().code() != "CLOSED")
        .map(|p| {
            let mut row = position_row(p, &opened.instruments, names);
            display::decorate_position(&mut row, shown);
            row
        })
        .collect();
    // The instrument's own mark and 52-week range: the first runner id that
    // has one (a symbol is one runner instrument in every deployment seen).
    let current = ids
        .iter()
        .map(|id| shown.mark(id))
        .find(|mark| !mark["price"].is_null())
        .or_else(|| ids.first().map(|id| shown.mark(id)))
        .unwrap_or_else(|| {
            json!({"price": null, "status": "MISSING", "blank_reason": tracked_reason.clone().or_else(|| blank.clone())})
        });
    let week52 = ids
        .iter()
        .map(|id| shown.week52(id))
        .find(|w| !w["high"].is_null())
        .or_else(|| ids.first().map(|id| shown.week52(id)))
        .unwrap_or_else(|| {
            json!({"high": null, "low": null, "position_bp": null, "blank_reason": tracked_reason.clone().or_else(|| blank.clone())})
        });
    let closed_positions = held
        .positions
        .iter()
        .filter(|p| p.state.phase().code() == "CLOSED")
        .count();
    let all_rows: Vec<Value> = held.candidates.iter().map(&row_of).collect();
    let scenario_blank = if !cards.is_empty() {
        None
    } else if let Some(reason) = blank.clone().filter(|_| !ready) {
        Some(reason)
    } else if let Some(reason) = tracked_reason.clone() {
        Some(reason)
    } else if !open.is_empty() {
        Some(format!(
            "열린 후보 {}건 — 아직 시나리오 없음(발견·관찰 단계)",
            open.len()
        ))
    } else if let Some(last) = closed.first() {
        Some(format!(
            "열린 후보 없음 — 최근 후보 종결({})",
            last.record.terminal.map_or(
                "REASON_NOT_RECORDED: 종결 후보에 종결 기록(terminal) 없음",
                |t| t.reason.code()
            )
        ))
    } else {
        Some("러너 후보 기록 없음 — 이 종목에서 발견된 후보가 아직 없음".to_string())
    };
    // The grade document: the card in the runner's day record (`card_grade`).
    let (admitted, admitted_why) = entry_grades(config);
    let grades: BTreeMap<String, Value> = open
        .iter()
        .map(|c| {
            (
                c.record.id.as_str().to_string(),
                card_grade(c, &held.day, (&admitted, admitted_why.as_deref())),
            )
        })
        .collect();
    // The runner's own support zone: the newest publication of the
    // instrument's ids among the deployments.
    let structure_zone = match held
        .zones
        .iter()
        .max_by_key(|z| (z.published_at_ns, z.occurred_at_ns))
    {
        Some(zone) => zone_json(zone),
        None => {
            let reason = blank
                .clone()
                .filter(|_| !ready)
                .or_else(|| tracked_reason.clone())
                .unwrap_or_else(|| ZONE_ABSENT.to_string());
            json!({
                "status": "NOT_READY", "blank_reason": reason, "text": ZONE_TEXT,
                "instrument_id": null, "anchor": null, "has_zone": false, "lo": null,
                "hi": null, "role": null, "as_of_date": null, "occurred_at": null,
                "available_at": null, "published_at": null, "quality": null,
                "revision": null,
            })
        }
    };
    // The runner's session floor for the instrument: the newest session among
    // the deployments' publications.
    let session_floor = match held
        .floors
        .iter()
        .max_by_key(|f| (f.session, f.published_at_ns))
    {
        Some(floor) => floor_json(floor),
        None => {
            let reason = blank
                .clone()
                .filter(|_| !ready)
                .or_else(|| tracked_reason.clone())
                .unwrap_or_else(|| FLOOR_ABSENT.to_string());
            json!({
                "status": "NOT_READY", "blank_reason": reason, "text": FLOOR_TEXT,
                "market": inst.market, "session": null, "instrument_id": null,
                "floor_status": null, "value": null, "basis": null, "raw_quantile": null,
                "regular_share": null, "sample_sessions": null, "sample_first": null,
                "sample_last": null, "skipped_sessions": null, "anchor": null, "why": null,
                "as_of": null, "computed_at": null, "published_at": null,
            })
        }
    };
    let (name, name_reason) = super::overview::dictionary_name(names, inst);
    // G13: the judgment layer's rows of the instrument, or why none.
    let judge: Vec<Value> = held.judge.iter().map(judge_json).collect();
    let judge_blank = if !held.judge_errors.is_empty() {
        Some(format!(
            "러너 판단 층 표시(runtime.sqlite judge_view)를 읽지 못함 — {}",
            held.judge_errors.join("; ")
        ))
    } else if judge.is_empty() {
        Some(blank.clone().unwrap_or_else(|| {
            "러너 판단 층 표시에 이 종목의 행이 없음 — 보유 로트가 없거나 러너가 아직 그 회차를 남기지 않음".to_string()
        }))
    } else {
        None
    };
    let data = json!({
            "market": inst.market,
            "symbol": inst.symbol,
            "name": name,
            "name_blank_reason": name_reason,
            "runtime_source": {"kind": "RUNTIME", "status": status, "blank_reason": blank},
            "instrument_ids": ids,
            "tracked": tracked,
            "tracked_blank_reason": tracked_reason,
            "current": current,
            "week52": week52,
            "structure_zone": structure_zone,
            "session_floor": session_floor,
            "scenario_cards": cards,
            "scenario_cards_total_count": with_scenario,
            "scenario_blank_reason": scenario_blank,
            "open": open_rows,
            "closed": closed_rows,
            "closed_total_count": closed.len(),
            "positions": open_positions,
            "closed_positions": closed_positions,
            "judge": judge,
            "judge_blank_reason": judge_blank,
            "timeline": timeline(&all_rows),
            "gaps": [],
            "row_defects": held.defects.iter().map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason})).collect::<Vec<_>>(),
    });
    Ok(Detailed {
        data,
        files: opened.files,
        grades,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{JUDGE_NO_LAST, judge_json};
    use crate::execution::{JudgeEntityKind, JudgeLastDecision, JudgeViewRow};

    fn row(machine: &str, state_args: serde_json::Value) -> JudgeViewRow {
        JudgeViewRow {
            entity_kind: JudgeEntityKind::Lot,
            entity_id: "KR-SHADOW-1:A".into(),
            account_id: "KR-SHADOW-1".into(),
            instrument_id: "005930".into(),
            machine: machine.into(),
            state: "Watching".into(),
            state_args,
            memory: json!({"values": {}, "frozen": {}, "recorded": {}}),
            last: None,
            waiting: json!([]),
            table_hash: "a".repeat(64),
            decided_at_ns: 1_800_000_000_000_000_000,
        }
    }

    /// G13 (de c800a3a93): a machine's last decision and waits pass through as the runner states
    /// them, a missing last with its reason; a ladder rung's own last reads its instant as the
    /// row's does and its trigger as a decimal, a rung never decided keeps neither key.
    #[test]
    fn a_rows_last_and_its_rungs_read_as_the_runner_states_them() {
        let mut decided = row("zone.resist", json!({}));
        decided.last = Some(JudgeLastDecision {
            row: "r2".into(),
            owner: "zone".into(),
            code: "ZONE_TOUCHED".into(),
            truth: json!({"band_touched": {"truth": "T"}}),
            at_ns: 1_800_000_000_000_000_000,
        });
        decided.waiting = json!([{"row": "r3", "owner": "zone", "code": null,
            "blocking": [{"atom": "m15_fresh", "truth": "U", "causes": ["INPUT_MISSING{input=bars}"]}]}]);
        let out = judge_json(&decided);
        assert_eq!(out["last"]["code"], "ZONE_TOUCHED");
        assert_eq!(out["last"]["truth"]["band_touched"]["truth"], "T");
        assert!(out["last"]["at"].is_string());
        assert!(out.get("last_blank_reason").is_none());
        assert_eq!(out["waiting"][0]["blocking"][0]["atom"], "m15_fresh");

        let ladder = judge_json(&row(
            "ladder",
            json!({"rungs": [
                {"id": "1", "kind": "LADDER", "trigger_price": {"raw": 6800000, "scale": 2},
                 "state": "Planned", "last": {"row": "l1", "owner": "ladder", "code": "LADDER_LEG_SENT",
                     "truth": {}, "at_ns": 1_800_000_000_000_000_000_i64}, "waiting": []},
                {"id": "2", "kind": "LADDER", "trigger_price": {"raw": 66000, "scale": 0},
                 "state": "Planned"}
            ]}),
        ));
        let rungs = ladder["state_args"]["rungs"].as_array().unwrap();
        assert_eq!(rungs[0]["trigger"], "68000.00");
        assert!(rungs[0]["last"]["at"].is_string());
        assert_eq!(rungs[1]["trigger"], "66000");
        assert!(rungs[1].get("last").is_none() && rungs[1].get("waiting").is_none());
        assert_eq!(ladder["last_blank_reason"], JUDGE_NO_LAST);
        // No floor stated (and the rungs on two grids): no decimal floor.
        assert!(ladder["state_args"].get("reach_floor").is_none());
    }

    /// FIX-1025 H5: a planned leg's reach passes through, its shares and the reach floor read as
    /// decimals on the rungs' grid.
    #[test]
    fn a_planned_legs_reach_and_the_floor_read_as_the_runner_states_them() {
        let ladder = judge_json(&row(
            "ladder",
            json!({"reserve_reach_floor": 990000, "rungs": [
                {"id": "leg2", "kind": "LADDER", "trigger_price": {"raw": 985000, "scale": 2},
                 "planned_qty": {"raw": 111, "scale": 0}, "state": "Planned",
                 "reserve_reach": "OUT_OF_REACH"},
                {"id": "leg3", "kind": "LADDER", "trigger_price": {"raw": 995000, "scale": 2},
                 "planned_qty": {"raw": 111, "scale": 0}, "state": "Planned",
                 "reserve_reach": "IN_REACH"}
            ]}),
        ));
        assert_eq!(ladder["state_args"]["reach_floor"], "9900.00");
        assert_eq!(ladder["state_args"]["reserve_reach_floor"], 990000);
        let rungs = ladder["state_args"]["rungs"].as_array().unwrap();
        assert_eq!(rungs[0]["qty"], "111");
        assert_eq!(rungs[0]["reserve_reach"], "OUT_OF_REACH");
        assert_eq!(rungs[1]["reserve_reach"], "IN_REACH");
    }
}
