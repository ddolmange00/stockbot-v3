//! `ui.lists.v1` — `GET /api/v1/lists?market=KR|US` (`plan/impl/DESK-1018.md` §3.7, contract C9;
//! f1 2026-10-18): the desk's three lists in one read — the owner's interest list on top, then the
//! runner's watch list and today's candidate list, and today's moves between them. Read on
//! request through the §16 read-only opener, one deferred read per database, every Shadow
//! deployment of the market.
//!
//! | block | source |
//! |---|---|
//! | `interest` | the owner's interest list — the desk's own ledger (`data/state/desk_interest.sqlite`, [`interest_list::read`], C10), in the owner's order; `ledger.status` `OK` · `MISSING` (nothing ever added) · `UNREADABLE` (its items `null` with why — never an empty list) |
//! | `watch` · `candidate` | the runner's registry (`runtime.sqlite` generation 28, `runner_candidate_lists`, each row read as `RunnerCandidateListDoc` and validated — [`read::candidate_list_rows`]); a deployment whose `runtime.sqlite` does not open at generation 28 (an older file has no such table) leaves the lists `null` with the opener's reason |
//! | a row's coordinates | the runner's own candidate record and display valuation, the reader the scenario board uses ([`read::lane_rows`] → [`super::candidate_row`] → [`display::decorate_candidate`]): the scenario's entry `E`, structure floor `X`, stop `H` and expiry, the distance to entry / stop in bp |
//! | `last_step_at` of a row | the candidate record's last entry-state step (`candidate_record` `last_step_at_ns`, the scenario board's `last_step_at`) — not `since`, which a move between the lists resets |
//! | `moves` | `runner_candidate_list_events` of the market from the market-local midnight of today on ([`read::candidate_list_events`]), newest first, at most [`MOVES_CAP`] (the cut counted) |
//! | `on` of an interest item | which of the runner's lists hold the symbol and whether a lot holds shares of it (`position_state` not `CLOSED` with a quantity — `position_row`'s held rule), in `WATCH` · `CANDIDATE` · `HELD` order |
//! | `latest_alert` | the alert centre's own feed as it last served it ([`super::alert_feed::feed_as_served`] — the kept `ui.alert_feed.v1` answer, else built once): the symbol's group with the newest `last_at` — its kind, tier and instant |
//! | `flags` (KR) | the runner's designation reader ([`crate::composition::runner_inputs::LakeInputs::designation`] over the `LakeInputs` the 종합 tab already holds — `analysis::observed_tags::designations`), fresh from the latest completed KR session as the universe gate reads it ([`crate::composition::universe_gate::completed_session`]); US: not applicable by market |
//! | `quote` | the map sweep's KIS quote (`live_sweep.v1.sqlite`, [`intraday::read_for`]) — price and KIS's change rate against the previous close, judged for today's session and the sweep's staleness by the portfolio panel's own rule ([`portfolio_risk::Live::today`]); a symbol the sweep does not cover falls back to the runner's display mark (its price and instant; no previous close, so its change is blank with why) |
//! | `latest_news` | the newest filing the alert centre's rules read for the symbol in its window (KR DART list `title_kept`, US SEC `sec_kept` or adverse — [`super::alert_feed::newest_filings`]); symbol news has no batch source (`gaps`) |
//! | `next_event` | the published `ui.calendar.v1` — the symbol's earliest `EARNINGS` row dated today or later (KR the periodic-report pattern, US the earnings calendar) |
//!
//! Order: watch and candidate rows by `since` newest first, then the candidate id; interest in the
//! owner's order; one row per candidate (two packages may list one instrument — the desk groups).
//!
//! Every list reason the runner wrote is an owner `lists` code of the reason registry
//! (`rust/stock-reasons/registry/lists.toml`); a blank cell carries a `blank::*` reason whose `text`
//! is the registry's sentence and whose `cause` is the code itself (`{owner, code, args}`), and a
//! move's `reason` is `{code, text, args}`. A code the registry does not hold is said so and
//! counted in `row_defects`.
//!
//! Nothing here is a judgement: no score, grade or rank of its own — the scores are the runner's
//! preview card as it published them, the alerts the feed's, the flags the runner's reader's.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use stock_data::kr_status::{Block, Designation, Notice};
use stock_domain::market::MarketId;
use stock_strategy::runner_facts::{RunnerCandidateListDoc, RunnerCandidateListEventDoc};

use super::display::{self, Display};
use super::portfolio_risk::{self, Live};
use super::read::{self, Defect, DisplayFacts, InstrumentMap};
use super::{
    Answer, NANOS_PER_MICRO, Opened, Refused, at_ns, candidate_row, check_market, local_date,
    named, open_all, sql_refused,
};
use crate::composition::runner_inputs::DesignationReading;
use crate::surface_http::atlas::intraday::{self, SweepSnapshot};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::interest_list::{self, Ledger};
use crate::surface_http::materializer::{Model, Store};

/// `ui.lists.v1`.
pub const LISTS_MODEL: &str = "ui.lists.v1";
/// Moves a read carries, newest first: past it the oldest go and `moves_total_count` says how
/// many there were.
pub const MOVES_CAP: usize = super::LIST_CAP;
/// The lists an interest item can be on, in the order `on` states them.
pub const ON_ORDER: [&str; 3] = ["WATCH", "CANDIDATE", "HELD"];

/// Lists codes whose blank means the cell does not apply (no table, no story), not "not yet".
const NOT_APPLICABLE_CODES: [&str; 2] = ["LISTS_NO_SCORE_TABLE", "LISTS_NO_STORY_CARD"];
/// The registry owners a closed candidate's terminal reason is looked up under, in order.
const TERMINAL_OWNERS: [&str; 4] = ["candidate", "entry", "no_trade", "scenario"];

// ── reasons ─────────────────────────────────────────────────────────────────

/// The registry's words of a candidate-machine terminal reason (`THESIS_INVALIDATED` …).
fn terminal_words(code: &str) -> String {
    TERMINAL_OWNERS
        .iter()
        .find_map(|owner| {
            stock_reasons::Owner::from_id(owner)
                .and_then(|owner| stock_reasons::Reason::parse(owner, code))
        })
        .map_or_else(
            || format!("종결 사유 {code} — 사유 사전에 이 종결 사유의 말이 없음"),
            |reason| reason.ko().to_string(),
        )
}

/// The registry's words of a junk-filter code a first-filter reason names (`why=JUNK_RUN_NOT_READ`,
/// `rule=JUNK_AUDIT` — owner `junk`); `ALL_RULES_UNJUDGED` is the filter's own (every rule
/// unjudged, no run cause).
pub(crate) fn junk_words(code: &str) -> String {
    if code == "ALL_RULES_UNJUDGED" {
        return "여덟 규칙 모두 판정하지 못함".to_string();
    }
    stock_reasons::Owner::from_id("junk")
        .and_then(|owner| stock_reasons::Reason::parse(owner, code))
        .map_or_else(
            || format!("잡주 거르개 사유 {code} — 사유 사전에 이 사유의 말이 없음"),
            |reason| {
                let ko = reason.ko();
                ko.strip_prefix("잡주 거르개 — ").unwrap_or(ko).to_string()
            },
        )
}

/// A lists reason in its text form (`CODE` or `CODE{arg=…}`, as the runner writes it) read
/// against the registry: the reason and its sentence with its arguments in words — a closed
/// candidate's terminal reason (`terminal=`), the first filter's cause (`why=`), the rule that
/// held (`rule=`) and how many rules went unjudged (`unjudged=`). `Err` = the sentence saying
/// the code is not registered.
pub fn lists_reason(text: &str) -> Result<(stock_reasons::ReasonRef, String), String> {
    let owner = stock_reasons::Owner::from_id(crate::composition::candidate_lists::REASON_OWNER)
        .ok_or_else(|| "사유 사전에 워치 · 후보 목록 사유 묶음(lists)이 없음".to_string())?;
    let reason = stock_reasons::ReasonRef::parse_text(owner, text)
        .ok_or_else(|| format!("사유 사전에 없는 목록 사유 {text}"))?;
    let mut words = reason.reason.ko().to_string();
    let arg = |name: &str| {
        reason.args.get(name).and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
    };
    if let Some(terminal) = arg("terminal") {
        words = format!("{words} — {}", terminal_words(&terminal));
    }
    if let Some(why) = arg("why") {
        words = format!("{words} — {}", junk_words(&why));
    }
    if let Some(rule) = arg("rule") {
        words = format!("{words} — {}", junk_words(&rule));
    }
    if let Some(n) = arg("unjudged") {
        words = format!("{words} — 판정 못 한 규칙 {n}개");
    }
    Ok((reason, words))
}

/// The `blank::*` reason of a cell the runner left blank with the lists code `text`: the kind
/// follows the registry row (a data gap is `NOT_READY`, a contract fault `UNJUDGEABLE`, a record
/// or a table that does not apply `NOT_APPLICABLE`), its `text` is the registry's sentence and
/// its `cause` the code (`{owner, code, args}`). A code the registry does not hold is
/// `UNJUDGEABLE` saying so, and a [`Defect`] of `key`.
pub fn reason_blank(text: &str, key: &str, defects: &mut Vec<Defect>) -> Value {
    match lists_reason(text) {
        Ok((reason, words)) => {
            let code = reason.reason.code();
            let mut out = if NOT_APPLICABLE_CODES.contains(&code) {
                blank::not_applicable(words)
            } else {
                match reason.reason.kind() {
                    stock_reasons::Kind::DataGap | stock_reasons::Kind::Unjudged => {
                        blank::not_ready(words, None, None, "")
                    }
                    stock_reasons::Kind::Fault => {
                        blank::unjudgeable(words, "runner_candidate_lists", "계약 위반")
                    }
                    _ => blank::not_applicable(words),
                }
            };
            if let Value::Object(map) = &mut out {
                map.insert(
                    "cause".into(),
                    serde_json::to_value(&reason)
                        .unwrap_or_else(|_| json!({"owner": "lists", "code": code})),
                );
            }
            out
        }
        Err(why) => {
            defects.push(Defect {
                table: "runner_candidate_lists",
                key: key.to_string(),
                reason: why.clone(),
            });
            let mut out = blank::unjudgeable(why, "stock-reasons lists", "미등록 코드");
            if let Value::Object(map) = &mut out {
                map.insert(
                    "cause".into(),
                    json!({"owner": "lists", "code": text, "args": {}}),
                );
            }
            out
        }
    }
}

/// A move's `reason`: `{code, text, args}` from the registry, or the code with the sentence that
/// it is not registered (and a [`Defect`]).
fn move_reason(text: &str, key: &str, defects: &mut Vec<Defect>) -> Value {
    match lists_reason(text) {
        Ok((reason, words)) => {
            json!({"code": reason.reason.code(), "text": words, "args": reason.args})
        }
        Err(why) => {
            defects.push(Defect {
                table: "runner_candidate_list_events",
                key: key.to_string(),
                reason: why.clone(),
            });
            json!({"code": text, "text": why, "args": {}})
        }
    }
}

// ── the runner's lists ───────────────────────────────────────────────────────

/// One watch or candidate row before the per-symbol columns are put on it.
#[derive(Clone, Debug)]
pub struct ListRow {
    /// `WATCH` or `CANDIDATE`.
    pub list: String,
    /// Since when it is on the list.
    pub since_ns: i64,
    /// The candidate.
    pub candidate_id: String,
    /// Its venue symbol, when the deployment names it in the row's market.
    pub symbol: Option<String>,
    /// The row's cells.
    pub row: Map<String, Value>,
}

/// What the deployments' runner stores gave for one market.
#[derive(Debug, Default)]
pub struct Runner {
    /// The watch and candidate rows.
    pub rows: Vec<ListRow>,
    /// Today's moves `(at_ns, candidate, kind, json)`.
    pub moves: Vec<(i64, String, String, Value)>,
    /// Venue symbols a lot holds shares of.
    pub held: BTreeSet<String>,
    /// The newest `published_at_ns` of the rows read.
    pub newest_published_ns: Option<i64>,
    /// Each read deployment's display facts (the quote's fallback mark).
    pub displays: Vec<DisplayFacts>,
    /// Rows that did not read, and codes the registry does not hold.
    pub defects: Vec<Defect>,
}

impl Runner {
    /// The venue symbols on `list`.
    pub fn symbols_on(&self, list: &str) -> BTreeSet<String> {
        self.rows
            .iter()
            .filter(|r| r.list == list)
            .filter_map(|r| r.symbol.clone())
            .collect()
    }
}

/// Which lists hold `symbol` (`ON_ORDER`): the runner's watch and candidate lists by their venue
/// symbols, `HELD` when a lot holds shares of it.
pub fn on_lists(
    symbol: &str,
    watch: &BTreeSet<String>,
    candidate: &BTreeSet<String>,
    held: &BTreeSet<String>,
) -> Vec<&'static str> {
    ON_ORDER
        .iter()
        .zip([watch, candidate, held])
        .filter(|(_, set)| set.contains(symbol))
        .map(|(code, _)| *code)
        .collect()
}

/// Why a scenario coordinate of a listed candidate is blank when the candidate's record gave none.
fn no_record() -> Value {
    blank::unjudgeable(
        "러너 후보 기록에 이 후보의 준비된 시나리오가 없음 — 목록 게시 뒤 후보가 시나리오 준비를 벗어났거나 기록 행을 읽지 못함(row_defects)",
        "runtime.sqlite candidate_record",
        "행 없음",
    )
}

/// One registry row as the lists carry it: the runner's scores and reasons, the scenario's
/// coordinates and the display valuation of `valued` (the candidate's
/// [`super::candidate_row`] decorated by [`display::decorate_candidate`]; `None` when its record
/// is not `SCENARIO_READY` now).
pub fn list_row(
    doc: &RunnerCandidateListDoc,
    valued: Option<&Value>,
    instruments: &InstrumentMap,
    names: &NameIndex,
    defects: &mut Vec<Defect>,
) -> ListRow {
    let symbol = instruments
        .symbol(&doc.instrument_id)
        .filter(|_| instruments.market(&doc.instrument_id) == Some(doc.market.as_str()))
        .map(str::to_string);
    let (name, name_reason) = named(names, Some(doc.market.as_str()), symbol.as_deref());
    let scenario = valued.map(|v| &v["scenario"]).filter(|s| s.is_object());
    let level = |key: &str| scenario.map_or(Value::Null, |s| s[key].clone());
    let distance = valued.map(|v| &v["distance"]);
    let bp = |key: &str| distance.map_or(Value::Null, |d| d[key]["distance_bp"].clone());
    let mut row = json!({
        "candidate_id": doc.candidate_id,
        "instrument_id": doc.instrument_id,
        "symbol": symbol,
        "name": name,
        "strategy_id": doc.strategy_id,
        "list": doc.list,
        "entry_state": doc.entry_state,
        "score_basis": doc.score_basis,
        "first_filter": doc.first_filter,
        "scenario_id": doc.scenario_id,
        "scenario_revision": doc.scenario_revision,
        "playbook": doc.playbook,
        "grade": doc.grade,
        "c_ppm": doc.c_ppm,
        "p_ppm": doc.p_ppm,
        "s_ppm": doc.s_ppm,
        "coverage_s_ppm": doc.coverage_s_ppm,
        "story_context": doc.story_context,
        "arm_distance_atr_ppm": doc.arm_distance_atr_ppm,
        "entry": level("entry"),
        "structure_floor": level("structure_floor"),
        "stop": level("stop"),
        "entry_distance_bp": bp("entry"),
        "stop_distance_bp": bp("stop"),
        "expires_at": level("expiry_at"),
        "since": at_ns(doc.since_ns),
        // The candidate's last entry-state step (its record's `last_step_at`, the scenario
        // board's), apart from `since`, which a list move resets (FIX-1021 B4).
        "last_step_at": valued.map_or(Value::Null, |v| v["last_step_at"].clone()),
        "published_at": at_ns(doc.published_at_ns),
    });
    let step_why = valued.and_then(|v| v.get("last_step_at_blank_reason").cloned());
    let key = doc.candidate_id.as_str();
    let mut given: BTreeMap<&str, Value> = BTreeMap::new();
    for (field, why) in [
        ("c_ppm", &doc.c_blank_reason),
        ("p_ppm", &doc.p_blank_reason),
        ("s_ppm", &doc.s_blank_reason),
        ("coverage_s_ppm", &doc.coverage_s_blank_reason),
        ("arm_distance_atr_ppm", &doc.arm_distance_atr_blank_reason),
    ] {
        if let Some(why) = why {
            given.insert(field, reason_blank(why, key, defects));
        }
    }
    if let (Some(why), Value::Object(map)) = (&doc.first_filter_reason, &mut row) {
        map.insert(
            "first_filter_blank_reason".into(),
            reason_blank(why, key, defects),
        );
    }
    // The card's grade and playbook are blank exactly when the card is (the C score's reason);
    // the story's context when the story is (S's).
    let card_why = given.get("c_ppm").cloned();
    let story_why = given.get("s_ppm").cloned();
    let distance_why = distance
        .and_then(|d| d["blank_reason"].as_str())
        .map(str::to_string);
    let stop_set = scenario.is_some_and(|s| !s["stop"].is_null());
    blank::reason_nulls(&mut row, |field: &str| {
        if let Some(why) = given.get(field) {
            return why.clone();
        }
        match field {
            "symbol" => blank::unjudgeable(
                "배포 설정 종목 지도에 이 종목의 시장 기호가 없음",
                "shadow_config instruments",
                "기호 없음",
            ),
            "name" => blank::unjudgeable(
                name_reason
                    .clone()
                    .unwrap_or_else(|| "종목명 사전에서 이름을 찾지 못함".to_string()),
                "종목명 사전",
                "이름 없음",
            ),
            "playbook" | "grade" => card_why.clone().unwrap_or_else(|| {
                blank::unjudgeable(
                    format!("목록 행에 카드의 {field} 가 없음"),
                    "runner_candidate_lists",
                    "값 없음",
                )
            }),
            "story_context" => story_why.clone().unwrap_or_else(|| {
                blank::unjudgeable(
                    "목록 행에 스토리 맥락이 없음",
                    "runner_candidate_lists",
                    "값 없음",
                )
            }),
            "last_step_at" if valued.is_none() => no_record(),
            "entry" | "structure_floor" | "stop" | "expires_at" | "entry_distance_bp"
            | "stop_distance_bp"
                if scenario.is_none() =>
            {
                no_record()
            }
            "last_step_at" => step_why.clone().unwrap_or_else(|| {
                blank::unjudgeable(
                    "러너 후보 기록에 진입 단계 시각이 없음",
                    "runtime.sqlite candidate_record",
                    "값 없음",
                )
            }),
            "structure_floor" => {
                blank::not_applicable("이 시나리오는 구조 무효선 X 를 얼리지 않음")
            }
            "stop" => blank::not_applicable("시나리오에 손절가 없음"),
            "stop_distance_bp" if !stop_set => blank::not_applicable("시나리오에 손절가 없음"),
            "expires_at" => blank::not_applicable("시나리오에 만료 시각 없음"),
            "entry_distance_bp" | "stop_distance_bp" => match &distance_why {
                Some(why) => blank::unjudgeable(why.clone(), "러너 표시 평가", "값 없음"),
                None => blank::unjudgeable(
                    "러너 표시 평가에 이 거리가 없음",
                    "러너 표시 평가",
                    "값 없음",
                ),
            },
            _ => blank::unjudgeable(
                "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                "runner_candidate_lists",
                "범위 밖",
            ),
        }
    });
    let Value::Object(row) = row else {
        unreachable!("a json! object")
    };
    ListRow {
        list: doc.list.clone(),
        since_ns: doc.since_ns,
        candidate_id: doc.candidate_id.clone(),
        symbol,
        row,
    }
}

/// One move as `moves[]` carries it.
pub fn move_json(
    event: &RunnerCandidateListEventDoc,
    instruments: &InstrumentMap,
    names: &NameIndex,
    defects: &mut Vec<Defect>,
) -> Value {
    let symbol = instruments
        .symbol(&event.instrument_id)
        .filter(|_| instruments.market(&event.instrument_id) == Some(event.market.as_str()));
    let (name, name_reason) = named(names, Some(event.market.as_str()), symbol);
    let key = format!("{}@{}#{}", event.candidate_id, event.at_ns, event.kind);
    let mut out = json!({
        "at": at_ns(event.at_ns),
        "candidate_id": event.candidate_id,
        "instrument_id": event.instrument_id,
        "symbol": symbol,
        "name": name,
        "kind": event.kind,
        "from_list": event.from_list,
        "to_list": event.to_list,
        "reason": move_reason(&event.reason, &key, defects),
    });
    blank::reason_nulls(&mut out, |field: &str| match field {
        "symbol" => blank::unjudgeable(
            "배포 설정 종목 지도에 이 종목의 시장 기호가 없음",
            "shadow_config instruments",
            "기호 없음",
        ),
        "name" => blank::unjudgeable(
            name_reason
                .clone()
                .unwrap_or_else(|| "종목명 사전에서 이름을 찾지 못함".to_string()),
            "종목명 사전",
            "이름 없음",
        ),
        _ => blank::unjudgeable(
            "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            "runner_candidate_list_events",
            "범위 밖",
        ),
    });
    out
}

/// The runner's lists of `market` in every deployment `opened` read, the moves from `since_ns`
/// (`None` = the day's start could not be told: no move is read), the held symbols and the display
/// facts — one deferred read transaction per `runtime.sqlite`. A deployment whose database did not
/// open is skipped (its reason is the opener's file line).
///
/// # Errors
///
/// [`Refused::Unavailable`] for a read that failed now (a lock, a vanished file).
pub(crate) fn read_runner(
    opened: &Opened,
    names: &NameIndex,
    market: &str,
    now_ns: i64,
    since_ns: Option<i64>,
) -> Result<Runner, Refused> {
    let mut out = Runner::default();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let tx = conn.unchecked_transaction().map_err(sql_refused)?;
        let docs =
            read::candidate_list_rows(&tx, Some(market), &mut out.defects).map_err(sql_refused)?;
        let events = match since_ns {
            Some(since) => read::candidate_list_events(&tx, market, since, &mut out.defects)
                .map_err(sql_refused)?,
            None => Vec::new(),
        };
        let shown = read::display_facts(&tx, &mut out.defects).map_err(sql_refused)?;
        let ready: BTreeMap<String, read::Candidate> =
            read::lane_rows(&tx, "SCENARIO_READY", None, &mut out.defects)
                .map_err(sql_refused)?
                .into_iter()
                .map(|c| (c.record.id.as_str().to_string(), c))
                .collect();
        let positions = read::position_rows(
            &tx,
            &format!(
                "SELECT {} FROM position_state WHERE json_extract(state_json, '$.phase') IS NOT 'CLOSED' ORDER BY updated_at_ns DESC, position_id",
                read::POSITION_COLUMNS
            ),
            &[],
            &mut out.defects,
        )
        .map_err(sql_refused)?;
        tx.finish().map_err(sql_refused)?;
        let display = Display::from_display(&shown, now_ns);
        for doc in &docs {
            let valued = ready.get(&doc.candidate_id).map(|c| {
                let mut row = candidate_row(c, &opened.instruments, None, names);
                display::decorate_candidate(&mut row, display);
                row
            });
            out.newest_published_ns = Some(
                out.newest_published_ns
                    .map_or(doc.published_at_ns, |n| n.max(doc.published_at_ns)),
            );
            let row = list_row(
                doc,
                valued.as_ref(),
                &opened.instruments,
                names,
                &mut out.defects,
            );
            out.rows.push(row);
        }
        for event in &events {
            let json = move_json(event, &opened.instruments, names, &mut out.defects);
            out.moves.push((
                event.at_ns,
                event.candidate_id.clone(),
                event.kind.clone(),
                json,
            ));
        }
        for p in positions {
            // `position_row`'s held rule: shares held, not an entry still waiting.
            if p.state.qty().raw() > 0
                && opened.instruments.market(&p.instrument_id) == Some(market)
                && let Some(symbol) = opened.instruments.symbol(&p.instrument_id)
            {
                out.held.insert(symbol.to_string());
            }
        }
        out.displays.push(shown);
    }
    out.rows.sort_by(|a, b| {
        b.since_ns
            .cmp(&a.since_ns)
            .then_with(|| a.candidate_id.cmp(&b.candidate_id))
    });
    out.moves.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    Ok(out)
}

// ── the per-symbol columns ─────────────────────────────────────────────────────

/// One per-symbol column of the rows: each symbol's cell or why it has none, and the reason of a
/// symbol the column holds no entry for.
#[derive(Clone, Debug)]
pub struct Column {
    /// Symbol → its cell, or why it has none.
    pub cells: BTreeMap<String, Result<Value, Value>>,
    /// Why a symbol not in `cells` has none.
    pub otherwise: Value,
}

impl Column {
    /// A column with no cell: every symbol's is blank for `why`.
    pub fn blank(why: Value) -> Column {
        Column {
            cells: BTreeMap::new(),
            otherwise: why,
        }
    }

    /// Puts `symbol`'s cell under `key` in `row` (or `null` and `<key>_blank_reason`).
    pub(crate) fn put(&self, row: &mut Map<String, Value>, key: &str, symbol: Option<&str>) {
        let cell = match symbol {
            None => Err(blank::unjudgeable(
                "종목 기호가 없어 이 칸을 찾지 못함",
                "shadow_config instruments",
                "기호 없음",
            )),
            Some(symbol) => match self.cells.get(symbol) {
                Some(cell) => cell.clone(),
                None => Err(self.otherwise.clone()),
            },
        };
        match cell {
            Ok(value) => {
                row.insert(key.to_string(), value);
            }
            Err(why) => {
                row.insert(key.to_string(), Value::Null);
                row.insert(format!("{key}_blank_reason"), why);
            }
        }
    }
}

/// The five per-symbol columns.
#[derive(Clone, Debug)]
pub struct Columns {
    /// `latest_alert`.
    pub alert: Column,
    /// `flags`.
    pub flags: Column,
    /// `quote`.
    pub quote: Column,
    /// `latest_news`.
    pub news: Column,
    /// `next_event`.
    pub event: Column,
}

impl Columns {
    /// Every column blank for `why` (a test, or a read that gave nothing).
    pub fn blank(why: &Value) -> Columns {
        Columns {
            alert: Column::blank(why.clone()),
            flags: Column::blank(why.clone()),
            quote: Column::blank(why.clone()),
            news: Column::blank(why.clone()),
            event: Column::blank(why.clone()),
        }
    }

    fn put(&self, row: &mut Map<String, Value>, symbol: Option<&str>) {
        self.alert.put(row, "latest_alert", symbol);
        self.flags.put(row, "flags", symbol);
        self.quote.put(row, "quote", symbol);
        self.news.put(row, "latest_news", symbol);
        self.event.put(row, "next_event", symbol);
    }
}

/// `latest_alert` from the alert centre's feed (`ui.alert_feed.v1` data): per symbol the group
/// with the newest `last_at` — `{kind, tier, tier_code, at}`, the feed's own values.
pub fn alert_column(feed: Result<&Value, Value>) -> Column {
    let feed = match feed {
        Ok(feed) => feed,
        Err(why) => return Column::blank(why),
    };
    let mut newest: BTreeMap<String, &Value> = BTreeMap::new();
    for group in feed["groups"].as_array().into_iter().flatten() {
        let (Some(symbol), Some(at)) = (group["symbol"].as_str(), group["last_at"].as_str()) else {
            continue;
        };
        let newer = newest
            .get(symbol)
            .is_none_or(|held| held["last_at"].as_str().is_some_and(|known| known < at));
        if newer {
            newest.insert(symbol.to_string(), group);
        }
    }
    Column {
        cells: newest
            .into_iter()
            .map(|(symbol, group)| {
                (
                    symbol,
                    Ok(json!({
                        "kind": group["kind"],
                        "tier": group["tier"],
                        "tier_code": group["tier_code"],
                        "at": group["last_at"],
                        "muted": group["muted"],
                    })),
                )
            })
            .collect(),
        otherwise: blank::not_applicable(format!(
            "최근 {}일 알림 센터에 이 종목의 알림 없음",
            super::alert_feed::WINDOW_NS / (86_400 * 1_000_000_000)
        )),
    }
}

/// A KRX designation category's words (`stock_data::kr_status`).
fn block_words(block: Block) -> &'static str {
    match block {
        Block::Management => "관리종목",
        Block::InvestRisk => "투자위험",
        Block::InvestWarning => "투자경고",
        Block::TradingHalt => "거래정지",
        Block::Liquidation => "정리매매",
    }
}

/// A non-blocking notice's code and words.
fn notice_of(notice: Notice) -> (&'static str, &'static str) {
    match notice {
        Notice::InvestCaution => ("INVEST_CAUTION", "투자주의"),
        Notice::Overheat => ("OVERHEAT", "단기과열"),
    }
}

/// `flags` of KR symbols from the runner's designation readings: a blocking category
/// (`blocks: true`) or a notice (`blocks: false`), each `{code, text, blocks, observed_at}`; an
/// undecidable observation or none is `null` with why — never an empty list that reads as clear.
/// `problem` = the reader's last refresh problem (what was read stays), said beside a missing one.
pub fn flag_column(readings: Vec<(String, DesignationReading)>, problem: Option<String>) -> Column {
    let suffix = problem
        .map(|p| format!(" · 지정 원천 새로 읽기 문제: {p}"))
        .unwrap_or_default();
    let cells = readings
        .into_iter()
        .map(|(symbol, reading)| {
            let cell = match reading {
                DesignationReading::Decided {
                    designation,
                    observed_ns,
                } => {
                    let at = at_ns(observed_ns);
                    let flag = |code: &str, text: &str, blocks: bool| {
                        let mut f = json!({"code": code, "text": text, "blocks": blocks, "observed_at": at});
                        blank::reason_nulls(&mut f, |_| {
                            blank::unjudgeable(
                                "관측 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                "features kr_status",
                                "범위 밖",
                            )
                        });
                        f
                    };
                    match designation {
                        Designation::Blocked { blocks, notices } => Ok(Value::Array(
                            blocks
                                .iter()
                                .map(|b| flag(b.code(), block_words(*b), true))
                                .chain(notices.iter().map(|n| {
                                    let (code, text) = notice_of(*n);
                                    flag(code, text, false)
                                }))
                                .collect(),
                        )),
                        Designation::Clear { notices } => Ok(Value::Array(
                            notices
                                .iter()
                                .map(|n| {
                                    let (code, text) = notice_of(*n);
                                    flag(code, text, false)
                                })
                                .collect(),
                        )),
                        Designation::Unknown {
                            missing,
                            unknown_codes,
                        } => {
                            let mut why = blank::unjudgeable(
                                format!(
                                    "거래소 지정 관측({})에 빈 칸 {} · 표 밖 코드 {} — 지정 여부를 정하지 못함{suffix}",
                                    at.as_deref().unwrap_or("시각 범위 밖"),
                                    missing.join(","),
                                    unknown_codes.join(",")
                                ),
                                "features kr_status",
                                "칸 없음",
                            );
                            if let Value::Object(map) = &mut why {
                                map.insert("detail".into(), json!({"missing": missing, "unknown_codes": unknown_codes}));
                            }
                            Err(why)
                        }
                    }
                }
                DesignationReading::Unknown(detail) => {
                    let mut why = blank::unjudgeable(
                        format!("최근 완료 세션 뒤 이 종목의 거래소 지정 관측이 없음 — 지정 여부를 정하지 못함{suffix}"),
                        "features kr_status",
                        "관측 없음",
                    );
                    if let Value::Object(map) = &mut why {
                        map.insert("detail".into(), json!(detail));
                    }
                    Err(why)
                }
            };
            (symbol, cell)
        })
        .collect();
    Column {
        cells,
        otherwise: blank::unjudgeable(
            "이 종목의 거래소 지정을 읽지 않음",
            "features kr_status",
            "읽지 않음",
        ),
    }
}

/// `quote` of `symbol`: the sweep's KIS quote — `price`, `change_pct` (KIS's rate against the
/// previous close, judged for today's session and the sweep's staleness by [`Live::today`]),
/// `as_of`, `source` — else the runner's display mark (`mark`, its price and instant; its change is
/// blank: a mark keeps no previous close), else why neither.
pub fn quote_cell(
    symbol: &str,
    market: &str,
    live: &Live<'_>,
    mark: Option<Value>,
) -> Result<Value, Value> {
    if let Some(stock) = live.rows.stocks.get(symbol)
        && live.store_blank.is_none()
    {
        let price = stock
            .quote
            .price
            .map(|p| read::decimal(p, i64::from(stock.quote.price_scale)));
        let mut cell = json!({
            "price": price,
            "change_pct": null,
            "as_of": at_ns(stock.received_ns),
            "source": {"code": "KIS_SWEEP", "text": "KIS 종목 시세 스윕(지도 시세 수집)"},
        });
        match live.today(intraday::stock_reading(live.rows, market, symbol), symbol) {
            Ok((pct, _)) => cell["change_pct"] = json!(pct),
            Err(why) => cell["change_pct_blank_reason"] = why,
        }
        blank::reason_nulls(&mut cell, |field| match field {
            "price" => blank::unjudgeable(
                format!("KIS 시세 응답에 {symbol} 의 현재가 칸이 없거나 숫자가 아님"),
                "종목 스윕",
                "칸 없음",
            ),
            _ => blank::unjudgeable(
                "수신 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                "live_sweep",
                "범위 밖",
            ),
        });
        return Ok(cell);
    }
    let swept_why = live.store_blank.clone().unwrap_or_else(|| {
        blank::not_ready(
            format!(
                "시세 스윕에 {symbol} 행이 없음 — 스윕 대상(국장 지도 종목 · 미장 시총 상위 {}) 밖이거나 첫 주기 전",
                intraday::US_TOP_N
            ),
            None,
            None,
            "",
        )
    });
    match mark {
        Some(mark) if mark["price"].is_string() => {
            let swept_text = swept_why["text"].as_str().unwrap_or_default().to_string();
            let mut cell = json!({
                "price": mark["price"],
                "change_pct": null,
                "change_pct_blank_reason": blank::unjudgeable(
                    format!("러너 기준가에는 전일 종가 대비가 없음 — {swept_text}"),
                    "러너 표시 평가",
                    "전일 종가 없음",
                ),
                "as_of": mark["as_of"],
                "source": {"code": "RUNNER_MARK", "text": "러너 기준가(러너 표시 평가)", "basis": mark["source"], "status": mark["status"]},
            });
            blank::reason_nulls(&mut cell, |_| {
                blank::unjudgeable(
                    "러너 기준가의 시각이 없거나 범위 밖",
                    "러너 표시 평가",
                    "값 없음",
                )
            });
            if let Some(source) = cell.get_mut("source") {
                blank::reason_nulls(source, |_| {
                    blank::unjudgeable(
                        "러너 기준가의 원천 표지가 없음",
                        "러너 표시 평가",
                        "값 없음",
                    )
                });
            }
            Ok(cell)
        }
        _ => Err(swept_why),
    }
}

/// `latest_news` from [`super::alert_feed::newest_filings`]: `{kind: DISCLOSURE, at, title, id}`;
/// none in the window, a symbol not read and a list not read each say why.
pub(crate) fn news_column(
    read: Result<BTreeMap<String, Result<Option<super::alert_feed::Filed>, String>>, Value>,
) -> Column {
    let window_days = super::alert_feed::WINDOW_NS / (86_400 * 1_000_000_000);
    let none = blank::not_applicable(format!(
        "최근 {window_days}일 안에 규칙이 읽는 이 종목의 공시 없음 — 종목 뉴스 줄은 이 표가 아직 읽지 않음(gaps)"
    ));
    match read {
        Err(why) => Column::blank(why),
        Ok(by) => Column {
            cells: by
                .into_iter()
                .map(|(symbol, found)| {
                    let cell = match found {
                        Ok(Some(filed)) => {
                            let mut cell = json!({
                                "kind": "DISCLOSURE",
                                "at": at_ns(filed.at_ns),
                                "title": filed.title,
                                "id": filed.id,
                            });
                            blank::reason_nulls(&mut cell, |_| {
                                blank::unjudgeable(
                                    "공시 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                    "공시 목록",
                                    "범위 밖",
                                )
                            });
                            Ok(cell)
                        }
                        Ok(None) => Err(none.clone()),
                        Err(why) => Err(blank::unjudgeable(why, "공시 목록", "읽지 못함")),
                    };
                    (symbol, cell)
                })
                .collect(),
            otherwise: none,
        },
    }
}

/// `next_event` from the published `ui.calendar.v1` data: per symbol of `market` the earliest
/// `EARNINGS` row dated `today` or later — `{date, kind, title, basis, estimated}`.
pub fn event_column(calendar: Result<&Value, Value>, market: &str, today: Option<&str>) -> Column {
    let data = match calendar {
        Ok(data) => data,
        Err(why) => return Column::blank(why),
    };
    let Some(today) = today else {
        return Column::blank(blank::unjudgeable(
            "오늘 날짜를 정하지 못해 다음 일정을 고르지 못함",
            "시장 시간대",
            "값 없음",
        ));
    };
    let mut first: BTreeMap<String, &Value> = BTreeMap::new();
    for row in data["rows"].as_array().into_iter().flatten() {
        let (Some("EARNINGS"), Some(m), Some(code), Some(date)) = (
            row["kind"].as_str(),
            row["market"].as_str(),
            row["code"].as_str(),
            row["date"].as_str(),
        ) else {
            continue;
        };
        if m != market || date < today {
            continue;
        }
        let sooner = first
            .get(code)
            .is_none_or(|held| held["date"].as_str().is_some_and(|known| date < known));
        if sooner {
            first.insert(code.to_string(), row);
        }
    }
    let title = if market == "KR" {
        "정기보고 · 실적 발표 예정일"
    } else {
        "실적 발표 예정일"
    };
    Column {
        cells: first
            .into_iter()
            .map(|(code, row)| {
                let mut cell = json!({
                    "date": row["date"],
                    "kind": "EARNINGS",
                    "title": title,
                    "basis": row["earnings"]["basis"],
                    "estimated": row["earnings"]["estimated"],
                });
                blank::reason_nulls(&mut cell, |field| {
                    blank::not_applicable(format!("달력 행에 실적 일정의 {field} 없음"))
                });
                (code, Ok(cell))
            })
            .collect(),
        otherwise: blank::not_applicable(
            "달력에 이 종목의 다가오는 실적 일정이 없음 — 배당락일은 보유 종목만(보유 일정, gaps)",
        ),
    }
}

// ── assembly ───────────────────────────────────────────────────────────────

/// What the lists do not carry yet, and who owes it.
fn gaps(market: &str) -> Vec<Value> {
    let gap = |field: &str, code: &str, reason: &str| json!({"field": field, "code": code, "reason": reason});
    let mut out = vec![
        gap(
            "latest_news",
            "SYMBOL_NEWS_BATCH",
            "종목 뉴스 줄 — 종목별 뉴스는 종목 분석 문서에만 있어 목록 전체를 한 번에 읽는 원천이 없음(최근 공시만 실음)",
        ),
        gap(
            "next_event",
            "EX_DIVIDEND_HELD_ONLY",
            "다음 일정의 배당락일 — 달력이 배당락을 싣지 않고 보유 종목만 보유 일정에서 읽음(실적 일정만 실음)",
        ),
    ];
    if market == "US" {
        out.push(gap(
            "flags",
            "US_DESIGNATION_SOURCE",
            "미장 거래 정지 · 지정 표지 — KRX 종목 지정은 국장 제도이고 미장의 거래 정지 원천은 아직 없음",
        ));
    }
    out
}

/// Which of the bot's lists (and held lots) hold a symbol (`on[]`).
type OnLists<'a> = &'a dyn Fn(&str) -> Vec<&'static str>;

/// The interest block over `ledger` (the owner's order), each item's `on` and columns.
fn interest_json(
    ledger: &Ledger,
    market: &str,
    names: &NameIndex,
    on: Option<OnLists<'_>>,
    on_why: &Value,
    columns: &Columns,
    defects: &mut Vec<Defect>,
) -> Value {
    let (status, reason) = match ledger {
        Ledger::Missing => (
            "MISSING",
            Some("아직 넣은 관심 종목 없음 — 기록 파일은 첫 넣기 때 생김".to_string()),
        ),
        Ledger::Read { .. } => ("OK", None),
        Ledger::Unreadable(why) => ("UNREADABLE", Some(why.clone())),
    };
    let items = match ledger {
        Ledger::Missing => json!([]),
        Ledger::Unreadable(_) => Value::Null,
        Ledger::Read {
            active,
            defects: skipped,
        } => {
            for d in skipped {
                defects.push(Defect {
                    table: "interest_rows",
                    key: d.seq.to_string(),
                    reason: format!("{} — 관심 목록은 읽은 줄로 정함", d.reason),
                });
            }
            Value::Array(
                active
                    .iter()
                    .filter(|e| e.market == market)
                    .map(|e| {
                        let (name, name_reason) =
                            named(names, Some(market), Some(e.symbol.as_str()));
                        let mut row = json!({
                            "symbol": e.symbol,
                            "name": name,
                            "rank": e.rank,
                            "note": e.note,
                            "added_at": e.added_at_ns.and_then(at_ns),
                            "changed_at": at_ns(e.changed_at_ns),
                            "on": on.map_or(Value::Null, |on| json!(on(&e.symbol))),
                            "row_defects": e.row_defects,
                        });
                        let added_unread = e.added_at_ns.is_none();
                        blank::reason_nulls(&mut row, |key| match key {
                            "name" => blank::unjudgeable(
                                name_reason.clone().unwrap_or_else(|| {
                                    "종목명 사전에서 이름을 찾지 못함".to_string()
                                }),
                                "종목명 사전",
                                "이름 없음",
                            ),
                            "note" => blank::not_applicable("메모 없음"),
                            "on" => on_why.clone(),
                            "added_at" if added_unread => blank::unjudgeable(
                                "넣은 줄(ADD)을 읽지 못함 — 읽은 고치기 줄로 목록에 둠",
                                "interest_rows",
                                "줄 결함",
                            ),
                            _ => blank::unjudgeable(
                                "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                "at_ns",
                                "범위 밖",
                            ),
                        });
                        if let Value::Object(map) = &mut row {
                            columns.put(map, Some(&e.symbol));
                        }
                        row
                    })
                    .collect(),
            )
        }
    };
    let mut block = json!({
        "ledger": {"status": status, "blank_reason": reason},
        "items": items,
    });
    if let (Some(why), Value::Object(map)) = (&reason, &mut block)
        && items_null(map)
    {
        map.insert(
            "items_blank_reason".into(),
            blank::error(
                format!("관심 목록 기록을 읽지 못함 — {why}"),
                interest_list::DB_FILE,
                why,
                None,
            ),
        );
    }
    block
}

fn items_null(map: &Map<String, Value>) -> bool {
    map.get("items").is_some_and(Value::is_null)
}

/// `ui.lists.v1`'s data from what was read (module doc): `runner_blank` = why the runner's lists
/// are not read (`NOT_READY` — every list block `null` with it), `moves_since` = whether the day's
/// start was told.
#[allow(clippy::too_many_arguments)]
pub fn assemble(
    market: &str,
    runner: Runner,
    runner_blank: Option<String>,
    moves_since: bool,
    ledger: &Ledger,
    names: &NameIndex,
    columns: &Columns,
    sources: Vec<Value>,
) -> Value {
    let mut defects = runner.defects;
    let watch_symbols = runner
        .rows
        .iter()
        .filter(|r| r.list == "WATCH")
        .filter_map(|r| r.symbol.clone())
        .collect::<BTreeSet<_>>();
    let candidate_symbols = runner
        .rows
        .iter()
        .filter(|r| r.list == "CANDIDATE")
        .filter_map(|r| r.symbol.clone())
        .collect::<BTreeSet<_>>();
    let held = runner.held;
    let on = |symbol: &str| on_lists(symbol, &watch_symbols, &candidate_symbols, &held);
    let on_ref: OnLists<'_> = &on;
    let not_ready = runner_blank
        .as_ref()
        .map(|why| blank::not_ready(why.clone(), None, None, ""));
    let on_why = not_ready
        .clone()
        .unwrap_or_else(|| blank::not_applicable("값 없음"));
    let interest = interest_json(
        ledger,
        market,
        names,
        if not_ready.is_some() {
            None
        } else {
            Some(on_ref)
        },
        &on_why,
        columns,
        &mut defects,
    );
    let mut watch = Vec::new();
    let mut candidate = Vec::new();
    for mut row in runner.rows {
        columns.put(&mut row.row, row.symbol.as_deref());
        if row.list == "WATCH" {
            watch.push(Value::Object(row.row));
        } else {
            candidate.push(Value::Object(row.row));
        }
    }
    let list_block = |items: Vec<Value>| match &runner_blank {
        Some(why) => json!({"items": null, "count": null, "blank_reason": why}),
        None => json!({"count": items.len(), "items": items, "blank_reason": null}),
    };
    let mut data = Map::new();
    data.insert("market".into(), json!(market));
    data.insert(
        "as_of".into(),
        json!(runner.newest_published_ns.and_then(at_ns)),
    );
    data.insert("interest".into(), interest);
    data.insert("watch".into(), list_block(watch));
    data.insert("candidate".into(), list_block(candidate));
    match (&runner_blank, moves_since) {
        (None, true) => super::capped(
            &mut data,
            "moves",
            runner.moves.into_iter().map(|(_, _, _, m)| m).collect(),
            MOVES_CAP,
        ),
        (Some(why), _) => {
            data.insert("moves".into(), Value::Null);
            data.insert(
                "moves_blank_reason".into(),
                blank::not_ready(why.clone(), None, None, ""),
            );
        }
        (None, false) => {
            data.insert("moves".into(), Value::Null);
            data.insert(
                "moves_blank_reason".into(),
                blank::unjudgeable(
                    "이 시장의 오늘 자정 시각을 세지 못해 오늘 이동을 고르지 못함",
                    "시장 시간대",
                    "값 없음",
                ),
            );
        }
    }
    data.insert(
        "order".into(),
        json!(
            "관심 = 정민님 순서 · 워치 · 후보 = 오른 시각 최근 순(같으면 후보 id) · 이동 = 최근 순"
        ),
    );
    data.insert("sources".into(), Value::Array(sources));
    data.insert("gaps".into(), Value::Array(gaps(market)));
    data.insert(
        "row_defects".into(),
        Value::Array(
            defects
                .iter()
                .map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason}))
                .collect(),
        ),
    );
    let mut data = Value::Object(data);
    let published_why = runner_blank.clone();
    blank::reason_nulls(&mut data, |key| match (key, &published_why) {
        ("as_of", Some(why)) => blank::not_ready(why.clone(), None, None, ""),
        ("as_of", None) => {
            blank::not_applicable("러너가 게시한 목록 행이 없음 — 워치 · 후보 목록이 비어 있음")
        }
        _ => blank::not_applicable("값 없음"),
    });
    data
}

/// One `sources` line.
pub(crate) fn source_line(name: &str, status: &str, reason: Option<String>) -> Value {
    json!({"name": name, "status": status, "blank_reason": reason})
}

/// The `text` of a `blank::*` reason (or the sentence itself).
fn text_of(why: &Value) -> Option<String> {
    why.as_str()
        .or_else(|| why["text"].as_str())
        .map(str::to_string)
}

/// The market-local midnight of today, ns (`None` = it could not be told).
fn today_start(market: &str, now_ns: i64) -> Option<i64> {
    let day = local_date(market, now_ns)?;
    let day = NaiveDate::parse_from_str(&day, "%Y-%m-%d").ok()?;
    let id = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    portfolio_risk::midnight_ns(day, id)
}

/// The runner's display mark of `symbol` in `market` (the first deployment that marks one of the
/// instruments the deployment names with it).
fn mark_of(
    displays: &[DisplayFacts],
    instruments: &InstrumentMap,
    market: &str,
    symbol: &str,
    now_ns: i64,
) -> Option<Value> {
    let ids = instruments.ids_of(market, symbol);
    displays.iter().find_map(|facts| {
        let display = Display::from_display(facts, now_ns);
        ids.iter()
            .map(|id| display.mark(id))
            .find(|mark| mark["price"].is_string())
    })
}

/// The quote column of `symbols` (module doc): one sweep read and one session judgement per
/// request, the portfolio panel's own; a symbol the sweep does not cover falls back to the
/// runner's display mark of `displays`. The setups screen reads its rows' prices through this
/// too (`setup_screen`, FIX-1021 B4).
#[allow(clippy::too_many_arguments)]
pub(crate) fn quotes(
    store: &Store,
    displays: &[DisplayFacts],
    instruments: &InstrumentMap,
    market: &str,
    symbols: &BTreeSet<String>,
    now_ns: i64,
    files: &mut Vec<SourceFile>,
    sources: &mut Vec<Value>,
) -> Column {
    let config = store.runtime_config();
    let id = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let sweep = match config.state_dirs.first() {
        Some(dir) => intraday::read_for(dir, id, now_ns),
        None => SweepSnapshot {
            blank: Some(
                "배포 설정에 러너 상태 폴더(state_dirs)가 없음 — 스윕 저장소를 찾지 못함".into(),
            ),
            ..SweepSnapshot::default()
        },
    };
    files.extend(sweep.file.clone());
    let day = crate::surface_http::outlook::shadow(config)
        .and_then(|(shadow, _)| {
            shadow
                .market_calendar(id)
                .ok_or_else(|| format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음"))
        })
        .and_then(|calendar| portfolio_risk::sessions_at(calendar.as_ref(), id, now_ns))
        .map(|(day, _)| day);
    let (session_doc, _) = crate::surface_http::market_session::read(config, now_ns);
    let session_state = session_doc["markets"]
        .as_array()
        .and_then(|markets| markets.iter().find(|m| m["market"] == market))
        .and_then(|m| m["state"].as_str())
        .map(str::to_string);
    let (status, why) = intraday::status(&sweep, market, session_state.as_deref(), now_ns);
    sources.push(source_line("live_sweep", status, why));
    let live = Live {
        rows: sweep.rows(market),
        store_blank: portfolio_risk::store_blank(&sweep),
        day,
        in_session: intraday::in_session(session_state.as_deref()),
        cycle_ns: intraday::cycle_ns(market),
        market: id,
        now_ns,
    };
    Column {
        cells: symbols
            .iter()
            .map(|symbol| {
                let mark = mark_of(displays, instruments, market, symbol, now_ns);
                (symbol.clone(), quote_cell(symbol, market, &live, mark))
            })
            .collect(),
        otherwise: blank::unjudgeable("이 종목의 시세를 읽지 않음", "live_sweep", "읽지 않음"),
    }
}

/// The flags column of `symbols` in `market` (module doc).
fn flags(
    root: &Path,
    store: &Store,
    market: &str,
    symbols: &BTreeSet<String>,
    now_ns: i64,
    sources: &mut Vec<Value>,
) -> Column {
    if market == "US" {
        sources.push(source_line(
            "kr_status",
            "NOT_APPLICABLE",
            Some("미장 — KRX 종목 지정은 국장 제도".into()),
        ));
        return Column::blank(blank::not_applicable(
            "미장 종목 — KRX 종목 지정(관리종목 · 투자경고 · 투자위험 · 거래정지 · 정리매매)은 국장 제도이고 미장의 거래 정지 원천은 아직 없음(gaps)",
        ));
    }
    let session = crate::surface_http::outlook::shadow(store.runtime_config())
        .and_then(|(shadow, _)| {
            shadow
                .market_calendar(MarketId::Kr)
                .ok_or_else(|| "배포 설정(--shadow-config)에 KR 거래소 달력 없음".to_string())
        })
        .and_then(|calendar| {
            crate::composition::universe_gate::completed_session(calendar.as_ref(), now_ns)
                .ok_or_else(|| "거래소 달력에 완료된 KR 세션 없음".to_string())
        });
    let fresh_from = match session {
        Ok(day) => day,
        Err(why) => {
            sources.push(source_line("kr_status", "NOT_READY", Some(why.clone())));
            return Column::blank(blank::unjudgeable(
                format!("지정 관측의 기준 세션을 정하지 못함 — {why}"),
                "거래소 달력",
                "값 없음",
            ));
        }
    };
    let tickers: Vec<String> = symbols.iter().cloned().collect();
    let (readings, problem) = crate::surface_http::analysis::observed_tags::designations(
        root, &tickers, now_ns, fresh_from,
    );
    sources.push(match &problem {
        None => source_line("kr_status", "OK", None),
        Some(p) => source_line("kr_status", "PARTIAL", Some(p.clone())),
    });
    flag_column(readings, problem)
}

/// The published calendar's data, or why it does not read.
fn calendar_data(store: &Store) -> Result<Value, Value> {
    let published = store.model(Model::Calendar);
    let envelope: Value = serde_json::from_slice(&published.body).map_err(|e| {
        blank::error(
            format!("게시된 달력을 다시 읽지 못함 — {e}"),
            "ui.calendar.v1",
            &e.to_string(),
            None,
        )
    })?;
    match envelope.get("data") {
        Some(data) if data.is_object() => Ok(data.clone()),
        _ => Err(blank::not_ready(
            "달력이 아직 게시되지 않음 — 첫 달력 빌드 뒤",
            None,
            None,
            "",
        )),
    }
}

/// `ui.lists.v1` of `market` at `now_us` (module doc).
pub fn read(store: &Store, market: Option<&str>, now_us: i64) -> Answer {
    let market = check_market(market)?;
    let names = store.names();
    let config = store.runtime_config();
    let root = store.instrument().root();
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let opened = open_all(config);
    let mut files = opened.files.clone();
    let mut sources = Vec::new();
    let since = today_start(market, now_ns);
    let runner = read_runner(&opened, &names, market, now_ns, since)?;
    let runner_blank = if !config.configured() {
        Some("러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string())
    } else {
        super::not_ready(&opened.files)
    };
    sources.push(match (&runner_blank, opened.instruments.configured()) {
        (Some(why), _) => source_line("runtime_records", "NOT_READY", Some(why.clone())),
        (None, false) => source_line(
            "runtime_records",
            "PARTIAL",
            Some("배포 설정(--shadow-config)이 없어 목록 행의 종목 기호를 정할 수 없음".into()),
        ),
        (None, true) => source_line("runtime_records", "OK", None),
    });
    let ledger = interest_list::read(root);
    files.push(SourceFile {
        name: "desk_interest",
        path: interest_list::DB_FILE.to_string(),
        mtime: None,
        status: match &ledger {
            Ledger::Read { .. } => crate::legacy_import::SourceStatus::Ok,
            Ledger::Missing => crate::legacy_import::SourceStatus::Missing,
            Ledger::Unreadable(_) => crate::legacy_import::SourceStatus::Unreadable,
        },
        blank_reason: match &ledger {
            Ledger::Unreadable(why) => Some(why.clone()),
            _ => None,
        },
    });
    let mut symbols: BTreeSet<String> = runner
        .rows
        .iter()
        .filter_map(|r| r.symbol.clone())
        .collect();
    symbols.extend(ledger.symbols(market));

    // The alert centre's feed as it last served it (`alert_feed::feed_as_served`), else built once.
    let feed = super::alert_feed::feed_as_served(store, market, now_us);
    let alert = match &feed {
        Ok((data, _)) => {
            sources.push(source_line("alert_feed", "OK", None));
            alert_column(Ok(data))
        }
        Err(refused) => {
            let why = match refused {
                Refused::Invalid(_, m) | Refused::NotFound(m) | Refused::Unavailable(m) => {
                    m.clone()
                }
            };
            sources.push(source_line("alert_feed", "UNREADABLE", Some(why.clone())));
            alert_column(Err(blank::error(
                format!("알림 센터를 읽지 못함 — {why}"),
                super::alert_feed::ALERT_FEED,
                &why,
                None,
            )))
        }
    };
    let flags = flags(root, store, market, &symbols, now_ns, &mut sources);
    let quote = quotes(
        store,
        &runner.displays,
        &opened.instruments,
        market,
        &symbols,
        now_ns,
        &mut files,
        &mut sources,
    );
    let news = news_column(super::alert_feed::newest_filings(
        root,
        market,
        &symbols,
        now_ns.saturating_sub(super::alert_feed::WINDOW_NS),
        now_ns,
    ));
    sources.push(match &news.otherwise {
        why if why["code"] == "NOT_APPLICABLE" => source_line("filings", "OK", None),
        why => source_line("filings", "NOT_READY", text_of(why)),
    });
    let today = local_date(market, now_ns);
    let calendar = calendar_data(store);
    sources.push(match &calendar {
        Ok(_) => source_line("calendar", "OK", None),
        Err(why) => source_line("calendar", "NOT_READY", text_of(why)),
    });
    let event = event_column(
        calendar.as_ref().map_err(Clone::clone),
        market,
        today.as_deref(),
    );
    let columns = Columns {
        alert,
        flags,
        quote,
        news,
        event,
    };
    let mut data = assemble(
        market,
        runner,
        runner_blank,
        since.is_some(),
        &ledger,
        &names,
        &columns,
        sources,
    );
    focus_candidates(
        &mut data,
        &super::focus::Focus::read(&config.state_dirs, now_ns),
    );
    Ok((data, files))
}

/// 정민님 2026-10-22: the candidate list carries the rows near their line (or working) in full and
/// counts the rest by why (`candidate.focus`, [`super::focus`]) — the US list held 921 rows and
/// the envelope cut it to none, its `count` still 921. `count` stays the list's size; a list the
/// runner did not read (`items` null) is left as it is.
fn focus_candidates(data: &mut Value, focus: &super::focus::Focus) {
    let Some(block) = data.get_mut("candidate").and_then(Value::as_object_mut) else {
        return;
    };
    let Some(Value::Array(items)) = block.get_mut("items") else {
        return;
    };
    let (shown, why) = focus.split(std::mem::take(items));
    block.insert("items".into(), Value::Array(shown));
    block.insert("focus".into(), why);
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::sqlite::{self, LeasePolicy, WriterId};
    use stock_strategy::runner_facts::{
        RUNNER_CANDIDATE_LIST_EVENT_SCHEMA, RUNNER_CANDIDATE_LISTS_SCHEMA,
    };

    /// 2026-10-16T01:00:00Z — 10:00 KST on a Friday.
    const NOW_NS: i64 = 1_792_112_400_000_000_000;
    const HOUR_NS: i64 = 3_600_000_000_000;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "host-lists-{tag}-{}-{}",
            std::process::id(),
            NOW_NS
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shadow_config(dir: &Path) -> std::path::PathBuf {
        let path = dir.join("shadow_config.json");
        let doc = json!({
            "schema": "shadow_config.v1",
            "instruments": [
                {"instrument_id": "KR:005930", "venue_symbol": {"market": "KR", "symbol": "005930"}},
                {"instrument_id": "KR:000660", "venue_symbol": {"market": "KR", "symbol": "000660"}},
                {"instrument_id": "US:MSFT", "venue_symbol": {"market": "US", "symbol": "MSFT"}},
            ],
        });
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        path
    }

    fn doc(id: &str, instrument: &str, list: &str, since_ns: i64) -> RunnerCandidateListDoc {
        let watch = list == "WATCH";
        RunnerCandidateListDoc {
            schema: RUNNER_CANDIDATE_LISTS_SCHEMA.to_owned(),
            candidate_id: id.to_owned(),
            instrument_id: instrument.to_owned(),
            market: "KR".to_owned(),
            strategy_id: "S03S_SWING_PULLBACK_BUY".to_owned(),
            list: list.to_owned(),
            entry_state: if watch { "WATCH" } else { "ARMED" }.to_owned(),
            score_basis: "PREVIEW".to_owned(),
            first_filter: "UNJUDGED".to_owned(),
            first_filter_reason: Some(
                "LISTS_FIRST_FILTER_UNJUDGED{why=JUNK_RUN_NOT_READ}".to_owned(),
            ),
            scenario_id: "scn-1".to_owned(),
            scenario_revision: 1,
            playbook: if watch { None } else { Some("A2".to_owned()) },
            grade: if watch { None } else { Some("B".to_owned()) },
            c_ppm: if watch { None } else { Some(612_000) },
            c_blank_reason: watch.then(|| "LISTS_PREVIEW_NOT_COMPUTED".to_owned()),
            p_ppm: if watch { None } else { Some(580_000) },
            p_blank_reason: watch.then(|| "LISTS_PREVIEW_NOT_COMPUTED".to_owned()),
            s_ppm: None,
            s_blank_reason: Some(if watch {
                "LISTS_PREVIEW_NOT_COMPUTED".to_owned()
            } else {
                "LISTS_NO_STORY_CARD".to_owned()
            }),
            coverage_s_ppm: None,
            coverage_s_blank_reason: Some(if watch {
                "LISTS_PREVIEW_NOT_COMPUTED".to_owned()
            } else {
                "LISTS_NO_STORY_CARD".to_owned()
            }),
            story_context: None,
            arm_distance_atr_ppm: None,
            arm_distance_atr_blank_reason: Some("LISTS_ARM_DISTANCE_NOT_STATED".to_owned()),
            since_ns,
            published_at_ns: NOW_NS - 60_000_000_000,
        }
    }

    fn event(
        id: &str,
        instrument: &str,
        at_ns: i64,
        kind: &str,
        from: &str,
        to: &str,
        reason: &str,
    ) -> RunnerCandidateListEventDoc {
        RunnerCandidateListEventDoc {
            schema: RUNNER_CANDIDATE_LIST_EVENT_SCHEMA.to_owned(),
            candidate_id: id.to_owned(),
            at_ns,
            kind: kind.to_owned(),
            instrument_id: instrument.to_owned(),
            market: "KR".to_owned(),
            from_list: from.to_owned(),
            to_list: to.to_owned(),
            reason: reason.to_owned(),
        }
    }

    /// A generation-28 `runtime.sqlite` in `dir` (the runtime's own bootstrap) holding `docs` and
    /// `events`, inserted with the writer's statements (`durable/runner_facts.rs`).
    fn runtime_db(
        dir: &Path,
        docs: &[RunnerCandidateListDoc],
        events: &[RunnerCandidateListEventDoc],
    ) {
        let path = dir.join(read::RUNTIME_DB);
        sqlite::open_with_wal_at(
            &path,
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
            NOW_NS - HOUR_NS,
            LeasePolicy::DEFAULT,
        )
        .and_then(|mut db| db.release_lease())
        .unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        for d in docs {
            d.validate().unwrap();
            conn.execute(
                "INSERT INTO runner_candidate_lists
                   (candidate_id, instrument_id, market, list, entry_state, score_basis,
                    first_filter, since_ns, published_at_ns, list_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                rusqlite::params![
                    d.candidate_id,
                    d.instrument_id,
                    d.market,
                    d.list,
                    d.entry_state,
                    d.score_basis,
                    d.first_filter,
                    d.since_ns,
                    d.published_at_ns,
                    serde_json::to_string(d).unwrap(),
                ],
            )
            .unwrap();
        }
        for e in events {
            e.validate().unwrap();
            conn.execute(
                "INSERT INTO runner_candidate_list_events
                   (candidate_id, at_ns, kind, instrument_id, market, from_list, to_list, reason,
                    event_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![
                    e.candidate_id,
                    e.at_ns,
                    e.kind,
                    e.instrument_id,
                    e.market,
                    e.from_list,
                    e.to_list,
                    e.reason,
                    serde_json::to_string(e).unwrap(),
                ],
            )
            .unwrap();
        }
    }

    fn config(dir: &Path) -> super::super::RuntimeConfig {
        super::super::RuntimeConfig {
            state_dirs: vec![dir.to_path_buf()],
            shadow_configs: vec![shadow_config(dir)],
        }
    }

    fn assembled(dir: &Path, ledger: &Ledger) -> Value {
        let opened = open_all(&config(dir));
        let names = NameIndex::default();
        let since = today_start("KR", NOW_NS);
        let runner = read_runner(&opened, &names, "KR", NOW_NS, since).unwrap();
        let blank_why = super::super::not_ready(&opened.files);
        let columns = Columns::blank(&blank::not_ready("시험 — 칸 원천 없음", None, None, ""));
        assemble(
            "KR",
            runner,
            blank_why,
            since.is_some(),
            ledger,
            &names,
            &columns,
            Vec::new(),
        )
    }

    /// Both lists with their scores and the registry's sentences, newest `since` first; today's
    /// moves only, newest first, each reason in words; no `null` without its reason.
    #[test]
    fn both_lists_carry_the_runners_scores_and_reasons_and_todays_moves() {
        let dir = scratch("lists");
        let midnight = today_start("KR", NOW_NS).unwrap();
        runtime_db(
            &dir,
            &[
                doc("c-watch", "KR:005930", "WATCH", NOW_NS - 3 * HOUR_NS),
                doc("c-cand", "KR:000660", "CANDIDATE", NOW_NS - HOUR_NS),
            ],
            &[
                event(
                    "c-old",
                    "KR:005930",
                    midnight - HOUR_NS,
                    "DROPPED",
                    "WATCH",
                    "NONE",
                    "LISTS_CANDIDATE_CLOSED{terminal=THESIS_INVALIDATED}",
                ),
                event(
                    "c-watch",
                    "KR:005930",
                    NOW_NS - 3 * HOUR_NS,
                    "WATCH_ADDED",
                    "NONE",
                    "WATCH",
                    "LISTS_ENTRY_WATCH",
                ),
                event(
                    "c-cand",
                    "KR:000660",
                    NOW_NS - HOUR_NS,
                    "PROMOTED",
                    "WATCH",
                    "CANDIDATE",
                    "LISTS_ARMED_IN_SESSION",
                ),
            ],
        );
        let data = assembled(&dir, &Ledger::Missing);
        assert_eq!(data["market"], "KR");
        assert!(data["as_of"].is_string());
        let watch = &data["watch"]["items"][0];
        assert_eq!(watch["candidate_id"], "c-watch");
        assert_eq!(watch["symbol"], "005930");
        assert!(watch["c_ppm"].is_null());
        assert_eq!(watch["c_ppm_blank_reason"]["code"], "NOT_READY");
        assert_eq!(
            watch["c_ppm_blank_reason"]["cause"]["code"],
            "LISTS_PREVIEW_NOT_COMPUTED"
        );
        // The card's grade is blank for the card's own reason.
        assert_eq!(
            watch["grade_blank_reason"]["cause"]["code"],
            "LISTS_PREVIEW_NOT_COMPUTED"
        );
        assert_eq!(
            watch["first_filter_blank_reason"]["text"],
            "1차 필터(잡주 거르개)를 판정하지 못함 — 통과로 보지 않고 미판정으로 둠 — 잡주 판정 실행을 읽지 못함 — 여덟 규칙 모두 판정 불가"
        );
        assert_eq!(watch["first_filter_blank_reason"]["code"], "NOT_READY");
        // No candidate record in this file: the coordinates say so.
        assert!(watch["entry"].is_null());
        assert_eq!(watch["entry_blank_reason"]["code"], "UNJUDGEABLE");
        let candidate = &data["candidate"]["items"][0];
        assert_eq!(candidate["c_ppm"], 612_000);
        assert_eq!(candidate["grade"], "B");
        assert_eq!(candidate["s_ppm_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(
            candidate["arm_distance_atr_ppm_blank_reason"]["text"],
            "진입 커널이 무장선까지의 거리를 아직 내지 않음"
        );
        // Today's moves only, newest first; yesterday's drop is not read.
        let moves = data["moves"].as_array().unwrap();
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0]["candidate_id"], "c-cand");
        assert_eq!(moves[0]["reason"]["code"], "LISTS_ARMED_IN_SESSION");
        assert_eq!(
            moves[0]["reason"]["text"],
            "오늘 세션에 진입이 무장됨 — 오늘 후보 목록"
        );
        assert!(data["row_defects"].as_array().unwrap().is_empty());
        assert!(
            blank::reasonless_nulls(&data).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&data)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A closed candidate's move says its terminal reason in the registry's words.
    #[test]
    fn a_closed_candidates_reason_names_its_terminal_reason() {
        let (reason, words) =
            lists_reason("LISTS_CANDIDATE_CLOSED{terminal=THESIS_INVALIDATED}").unwrap();
        assert_eq!(reason.reason.code(), "LISTS_CANDIDATE_CLOSED");
        assert_eq!(words, "후보가 닫혀 목록에서 빠짐 — 논지 무효");
        // The first filter's arguments in words: the rule that held, the rules left unjudged.
        let (_, failed) = lists_reason("LISTS_FIRST_FILTER_FAILED{rule=JUNK_AUDIT}").unwrap();
        assert_eq!(
            failed,
            "1차 필터(잡주 거르개)에 걸려 목록에서 빠짐 — 24개월 안 감사의견 한정 · 부적정 · 의견거절(미장: 이전 재무제표를 믿을 수 없다는 공시)"
        );
        let (_, partial) = lists_reason("LISTS_FIRST_FILTER_PARTIAL{unjudged=2}").unwrap();
        assert!(partial.ends_with(" — 판정 못 한 규칙 2개"), "{partial}");
        let (_, all) = lists_reason("LISTS_FIRST_FILTER_UNJUDGED{why=ALL_RULES_UNJUDGED}").unwrap();
        assert!(all.ends_with(" — 여덟 규칙 모두 판정하지 못함"), "{all}");
        let mut defects = Vec::new();
        let why = reason_blank("LISTS_NOT_A_CODE", "c-1", &mut defects);
        assert_eq!(why["code"], "UNJUDGEABLE");
        assert_eq!(defects.len(), 1);
    }

    /// An older `runtime.sqlite` (generation 27, no list tables) is no list — `NOT_READY` with the
    /// opener's reason, never an empty list.
    #[test]
    fn an_old_runtime_db_is_not_ready_not_empty() {
        let dir = scratch("old");
        let conn = rusqlite::Connection::open(dir.join(read::RUNTIME_DB)).unwrap();
        conn.pragma_update(None, "user_version", 27).unwrap();
        drop(conn);
        let data = assembled(&dir, &Ledger::Missing);
        assert!(data["watch"]["items"].is_null());
        assert!(data["candidate"]["items"].is_null());
        assert!(
            data["watch"]["blank_reason"]
                .as_str()
                .unwrap()
                .contains("세대 27")
        );
        assert!(data["moves"].is_null());
        assert_eq!(data["moves_blank_reason"]["code"], "NOT_READY");
        assert!(blank::reasonless_nulls(&data).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The interest ledger's three states: none (nothing ever added — an empty list), read (the
    /// owner's order, each item's `on`), unreadable (`null` with why — never an empty list).
    #[test]
    fn the_interest_ledger_states_are_said() {
        let dir = scratch("interest");
        runtime_db(
            &dir,
            &[doc("c-watch", "KR:005930", "WATCH", NOW_NS - HOUR_NS)],
            &[],
        );
        let missing = assembled(&dir, &Ledger::Missing);
        assert_eq!(missing["interest"]["ledger"]["status"], "MISSING");
        assert_eq!(missing["interest"]["items"], json!([]));
        for (symbol, at) in [("035720", 1), ("005930", 2)] {
            interest_list::record(
                &dir,
                &interest_list::Command::Add {
                    market: "KR".into(),
                    symbol: symbol.into(),
                    note: None,
                },
                "operator",
                NOW_NS - 10 * HOUR_NS + at,
            )
            .unwrap();
        }
        let read = assembled(&dir, &interest_list::read(&dir));
        assert_eq!(read["interest"]["ledger"]["status"], "OK");
        let items = read["interest"]["items"].as_array().unwrap();
        assert_eq!(items[0]["symbol"], "035720");
        assert_eq!(items[0]["on"], json!([]));
        assert_eq!(items[1]["symbol"], "005930");
        assert_eq!(items[1]["on"], json!(["WATCH"]));
        assert!(
            blank::reasonless_nulls(&read).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&read)
        );
        let broken = assembled(
            &dir,
            &Ledger::Unreadable("시험 — 데이터베이스가 아님".into()),
        );
        assert_eq!(broken["interest"]["ledger"]["status"], "UNREADABLE");
        assert!(broken["interest"]["items"].is_null());
        assert_eq!(broken["interest"]["items_blank_reason"]["code"], "ERROR");
        assert!(blank::reasonless_nulls(&broken).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `on`: the runner's lists by venue symbol, then a held lot, in that order.
    #[test]
    fn on_states_the_lists_and_a_held_lot_in_order() {
        let set = |s: &[&str]| {
            s.iter()
                .map(|x| (*x).to_string())
                .collect::<BTreeSet<String>>()
        };
        let (watch, candidate, held) = (
            set(&["005930"]),
            set(&["000660"]),
            set(&["005930", "035720"]),
        );
        assert_eq!(
            on_lists("005930", &watch, &candidate, &held),
            ["WATCH", "HELD"]
        );
        assert_eq!(on_lists("000660", &watch, &candidate, &held), ["CANDIDATE"]);
        assert_eq!(on_lists("035720", &watch, &candidate, &held), ["HELD"]);
        assert!(on_lists("373220", &watch, &candidate, &held).is_empty());
    }

    /// The alert column keeps each symbol's newest group, the feed's own values.
    #[test]
    fn the_latest_alert_is_the_newest_group_of_the_symbol() {
        let feed = json!({"groups": [
            {"symbol": "005930", "kind": "FILING", "tier": 4, "tier_code": "INTEREST", "last_at": "2026-10-16T00:10:00.000000Z", "muted": false},
            {"symbol": "005930", "kind": "CANDIDATE_ARMED", "tier": 3, "tier_code": "CANDIDATE", "last_at": "2026-10-16T00:40:00.000000Z", "muted": false},
        ]});
        let column = alert_column(Ok(&feed));
        let cell = column.cells["005930"].as_ref().unwrap();
        assert_eq!(cell["kind"], "CANDIDATE_ARMED");
        assert_eq!(cell["tier"], 3);
        assert_eq!(column.otherwise["code"], "NOT_APPLICABLE");
    }

    /// The next event is the symbol's earliest earnings row dated today or later.
    #[test]
    fn the_next_event_is_the_earliest_earnings_row_from_today() {
        let calendar = json!({"rows": [
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-10", "earnings": {"basis": "pattern", "estimated": true}},
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-30", "earnings": {"basis": "pattern", "estimated": true}},
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-20", "earnings": {"basis": "deadline", "estimated": false}},
            {"kind": "MACRO", "market": "KR", "code": "BOK", "date": "2026-10-17"},
        ]});
        let column = event_column(Ok(&calendar), "KR", Some("2026-10-16"));
        let cell = column.cells["005930"].as_ref().unwrap();
        assert_eq!(cell["date"], "2026-10-20");
        assert_eq!(cell["basis"], "deadline");
        assert!(!column.cells.contains_key("BOK"));
    }
}
