//! The selection answers (`ai_candidate_review.v1`, `ai_market_read.v1`, `ai_pm_pass.v1`): their
//! structured-output schemas, their parse, and the checker every answer passes before anything of
//! it is stored or read (`plan/impl/DESK-1101-RUN.md` I-3).
//!
//! # The checker
//!
//! A sentence is `{text, evidence[]}`. It fails when:
//!
//! | code | rule |
//! |---|---|
//! | `EVIDENCE_MISSING` | no evidence id |
//! | `EVIDENCE_UNREGISTERED` | an id the facts do not hold |
//! | `ID_IN_TEXT` | the text names an evidence or menu id (the desk unfolds the ids into "근거 n"; the prose never shows them) |
//! | `NUMBER_UNSOURCED` · `NUMBER_MISMATCH` | a number in won, dollars, %, %p, bp, a multiple (`배`) or shares whose family no cited item has, or no cited value rounds to (`stock_analysis::report::numbers::mentions`, the company report's reader) |
//!
//! A bare number (an ATR multiple, an RSI, a count of sessions) is not checked: it is not a money
//! or ratio claim and the trading memo uses it as words.
//!
//! The answer as a whole fails when its grade, rank, horizon or menu picks do not fit the contract
//! (a `FINAL` at confidence `LOW` is a `WATCH` — the prompt forbids it, the checker demotes and
//! says so; a rank on a non-final is dropped; a menu pick that is not a menu id is a failure). A
//! failed answer is asked again once with the failures listed; the second answer's failing
//! sentences are dropped and named, and an answer whose required lists (`thesis`, `bear_case`)
//! end up empty is `AI_CHECK_FAILED`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stock_analysis::report::contract::Evidence;
use stock_analysis::report::numbers::{Family, family_of, mentions};

use super::facts::Facts;

/// The candidate review's schema name.
pub const CANDIDATE_SCHEMA: &str = "ai_candidate_review.v1";
/// The market read's.
pub const MARKET_SCHEMA: &str = "ai_market_read.v1";
/// The PM pass's.
pub const PM_SCHEMA: &str = "ai_pm_pass.v1";
/// The checker's revision.
pub const CHECKER_REVISION: &str = "ai-selection-checker.2026-11-01.1";

/// `one_line` at most.
pub const ONE_LINE_CHARS: usize = 40;
/// Sentences a list holds at most.
pub const LIST_MAX: usize = 3;

fn sentence_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["text", "evidence"],
        "properties": {
            "text": {"type": "string"},
            "evidence": {"type": "array", "items": {"type": "string"}}
        }
    })
}

fn sentences() -> Value {
    json!({"type": "array", "items": sentence_schema()})
}

/// `ai_candidate_review.v1`.
#[must_use]
pub fn candidate_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["final_grade", "rank", "confidence", "horizon", "one_line", "bot_view",
                     "thesis", "catalysts", "strengths", "bear_case", "invalidation", "watch",
                     "event_risk", "scenario_adjust", "agreement", "agreement_note"],
        "properties": {
            "final_grade": {"type": "string", "enum": ["FINAL", "WATCH", "REJECT"]},
            "rank": {"type": "integer"},
            "confidence": {"type": "string", "enum": ["HIGH", "MEDIUM", "LOW"]},
            "horizon": {"type": "string", "enum": ["INTRADAY", "SWING_SHORT", "SWING", "POSITION"]},
            "one_line": {"type": "string"},
            "bot_view": sentences(),
            "thesis": sentences(),
            "catalysts": sentences(),
            "strengths": sentences(),
            "bear_case": sentences(),
            "invalidation": sentences(),
            "watch": sentences(),
            "event_risk": {"type": "array", "items": {
                "type": "object",
                "additionalProperties": false,
                "required": ["kind", "days_to_event", "sentence"],
                "properties": {
                    "kind": {"type": "string",
                             "enum": ["EARNINGS", "DIVIDEND", "RIGHTS", "DISCLOSURE", "OTHER"]},
                    "days_to_event": {"type": "integer"},
                    "sentence": sentence_schema()
                }
            }},
            "scenario_adjust": {
                "type": "object",
                "additionalProperties": false,
                "required": ["entry", "invalidation", "stop", "targets", "reason"],
                "properties": {
                    "entry": {"type": "string"},
                    "invalidation": {"type": "string"},
                    "stop": {"type": "string"},
                    "targets": {"type": "array", "items": {"type": "string"}},
                    "reason": sentence_schema()
                }
            },
            "agreement": {"type": "string", "enum": ["AGREE", "PARTIAL", "DISAGREE"]},
            "agreement_note": sentence_schema()
        }
    })
}

/// `ai_market_read.v1`.
#[must_use]
pub fn market_schema() -> Value {
    let setup = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["setup", "sentence"],
        "properties": {"setup": {"type": "string"}, "sentence": sentence_schema()}
    });
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["regime", "direction", "sentiment", "risk_perception", "flows",
                     "volatility_expectation", "favored_setups", "disfavored_setups",
                     "key_risks", "summary"],
        "properties": {
            "regime": {"type": "string", "enum": ["RISK_ON", "NEUTRAL", "RISK_OFF"]},
            "direction": sentences(),
            "sentiment": sentences(),
            "risk_perception": sentences(),
            "flows": sentences(),
            "volatility_expectation": sentences(),
            "favored_setups": {"type": "array", "items": setup.clone()},
            "disfavored_setups": {"type": "array", "items": setup},
            "key_risks": sentences(),
            "summary": sentences()
        }
    })
}

/// `ai_pm_pass.v1`.
#[must_use]
pub fn pm_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["ranked"],
        "properties": {"ranked": {"type": "array", "items": {
            "type": "object",
            "additionalProperties": false,
            "required": ["symbol", "setup", "rank", "keep", "reason"],
            "properties": {
                "symbol": {"type": "string"},
                "setup": {"type": "string"},
                "rank": {"type": "integer"},
                "keep": {"type": "boolean"},
                "reason": sentence_schema()
            }
        }}}
    })
}

/// One sentence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sentence {
    /// The words.
    pub text: String,
    /// The ids it rests on.
    pub evidence: Vec<String>,
}

/// One event risk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRisk {
    /// `EARNINGS` …
    pub kind: String,
    /// Days to it (`-1` = not known).
    pub days_to_event: i64,
    /// What.
    pub sentence: Sentence,
}

/// The scenario adjustment, in menu ids (`KEEP` = the scenario's own).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScenarioAdjust {
    /// `E`.
    pub entry: String,
    /// `X`.
    pub invalidation: String,
    /// `H`.
    pub stop: String,
    /// Targets (`["KEEP"]` = the scenario's).
    pub targets: Vec<String>,
    /// Why.
    pub reason: Sentence,
}

/// `ai_candidate_review.v1` as answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateReview {
    /// `FINAL` · `WATCH` · `REJECT`.
    pub final_grade: String,
    /// `FINAL`'s rank from 1; `0` otherwise.
    pub rank: i64,
    /// `HIGH` · `MEDIUM` · `LOW`.
    pub confidence: String,
    /// The holding horizon.
    pub horizon: String,
    /// The list's one line.
    pub one_line: String,
    /// The bot's view in words.
    pub bot_view: Vec<Sentence>,
    /// Why.
    pub thesis: Vec<Sentence>,
    /// Catalysts.
    pub catalysts: Vec<Sentence>,
    /// Strengths.
    pub strengths: Vec<Sentence>,
    /// What makes it wrong.
    pub bear_case: Vec<Sentence>,
    /// What invalidates it.
    pub invalidation: Vec<Sentence>,
    /// For a `WATCH`: what would make it a final candidate.
    pub watch: Vec<Sentence>,
    /// Coming events.
    pub event_risk: Vec<EventRisk>,
    /// The scenario adjustment.
    pub scenario_adjust: ScenarioAdjust,
    /// Agreement with the bot.
    pub agreement: String,
    /// Where it differs.
    pub agreement_note: Sentence,
}

/// One favoured or disfavoured setup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupView {
    /// The setup code.
    pub setup: String,
    /// Why.
    pub sentence: Sentence,
}

/// `ai_market_read.v1` as answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketRead {
    /// `RISK_ON` · `NEUTRAL` · `RISK_OFF`.
    pub regime: String,
    /// Direction.
    pub direction: Vec<Sentence>,
    /// Sentiment.
    pub sentiment: Vec<Sentence>,
    /// Risk perception.
    pub risk_perception: Vec<Sentence>,
    /// Who buys and sells.
    pub flows: Vec<Sentence>,
    /// Volatility ahead.
    pub volatility_expectation: Vec<Sentence>,
    /// Setups the regime favours.
    pub favored_setups: Vec<SetupView>,
    /// Setups it does not.
    pub disfavored_setups: Vec<SetupView>,
    /// Today's risks.
    pub key_risks: Vec<Sentence>,
    /// Two sentences.
    pub summary: Vec<Sentence>,
}

/// One PM row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PmRow {
    /// The symbol.
    pub symbol: String,
    /// The setup.
    pub setup: String,
    /// The rank.
    pub rank: i64,
    /// Kept a final candidate (`false` = demoted to `WATCH`).
    pub keep: bool,
    /// Why.
    pub reason: Sentence,
}

/// `ai_pm_pass.v1` as answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PmPass {
    /// Every final candidate, ranked.
    pub ranked: Vec<PmRow>,
}

/// A failure of one sentence or of the answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// Where (`thesis[1]`, `final_grade`).
    pub at: String,
    /// The code.
    pub code: String,
    /// In words.
    pub detail: String,
}

/// What the checker made of an answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked<T> {
    /// The answer as it stands after the checker (failing sentences dropped only on
    /// [`settle`]).
    pub answer: T,
    /// Every failure.
    pub failures: Vec<Failure>,
    /// What the checker changed (`FINAL_LOW_DEMOTED` …).
    pub notes: Vec<String>,
}

fn id_core(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
}

/// A menu id (`L01`) anywhere, or a registered evidence id, named in the prose.
fn names_an_id(word: &str, registry: &BTreeMap<&str, &Evidence>) -> bool {
    let w = id_core(word);
    let menu = w.len() >= 3 && w.starts_with('L') && w[1..].chars().all(|c| c.is_ascii_digit());
    menu || (w.contains('-') && registry.contains_key(w))
}

/// The failures of one sentence against `registry` (module doc, "The checker").
#[must_use]
pub fn check_sentence(
    at: &str,
    s: &Sentence,
    registry: &BTreeMap<&str, &Evidence>,
) -> Vec<Failure> {
    let mut out = Vec::new();
    let fail = |code: &str, detail: String| Failure {
        at: at.to_owned(),
        code: code.to_owned(),
        detail,
    };
    if s.text.trim().is_empty() {
        out.push(fail("EMPTY", "빈 문장".to_owned()));
        return out;
    }
    if s.evidence.is_empty() {
        out.push(fail("EVIDENCE_MISSING", "근거 id 없음".to_owned()));
    }
    let mut cited: Vec<&Evidence> = Vec::new();
    for id in &s.evidence {
        match registry.get(id.as_str()) {
            Some(e) => cited.push(e),
            None => out.push(fail(
                "EVIDENCE_UNREGISTERED",
                format!("묶음에 없는 근거 id {id}"),
            )),
        }
    }
    if let Some(word) = s.text.split_whitespace().find(|w| names_an_id(w, registry)) {
        out.push(fail("ID_IN_TEXT", format!("본문에 근거 id {word}")));
    }
    let cites_days = cited
        .iter()
        .any(|e| e.number().is_some() && family_of(e.unit) == Some(Family::Days));
    for mention in mentions(&s.text) {
        let Some(family) = mention.family else {
            continue;
        };
        if matches!(family, Family::Count) || (family == Family::Days && !cites_days) {
            continue;
        }
        let values: Vec<f64> = cited
            .iter()
            .filter(|e| family_of(e.unit) == Some(family))
            .filter_map(|e| e.number())
            .collect();
        if values.is_empty() {
            out.push(fail(
                "NUMBER_UNSOURCED",
                format!("'{}'와 같은 단위의 값이 인용 근거에 없음", mention.raw),
            ));
        } else if !values.iter().any(|v| mention.matches(*v)) {
            out.push(fail(
                "NUMBER_MISMATCH",
                format!("'{}'와 일치하는 값이 인용 근거에 없음", mention.raw),
            ));
        }
    }
    out
}

fn check_list(
    name: &str,
    list: &[Sentence],
    registry: &BTreeMap<&str, &Evidence>,
    required: bool,
    out: &mut Vec<Failure>,
) {
    if required && list.is_empty() {
        out.push(Failure {
            at: name.to_owned(),
            code: "LIST_EMPTY".to_owned(),
            detail: format!("{name} 은 1문장 이상"),
        });
    }
    if list.len() > LIST_MAX {
        out.push(Failure {
            at: name.to_owned(),
            code: "LIST_LONG".to_owned(),
            detail: format!("{name} 은 {LIST_MAX}문장까지 — {}문장", list.len()),
        });
    }
    for (i, s) in list.iter().enumerate() {
        out.extend(check_sentence(&format!("{name}[{i}]"), s, registry));
    }
}

fn menu_pick(at: &str, pick: &str, facts: &Facts, out: &mut Vec<Failure>) {
    if pick != "KEEP" && facts.menu_item(pick).is_none() {
        out.push(Failure {
            at: at.to_owned(),
            code: "MENU_ID_UNKNOWN".to_owned(),
            detail: format!("레벨 메뉴에 없는 id {pick:?} (메뉴 id 또는 KEEP)"),
        });
    }
}

/// Parses and checks a candidate review against its facts.
///
/// # Errors
///
/// The text is not the schema's JSON.
pub fn check_candidate(text: &str, facts: &Facts) -> Result<Checked<CandidateReview>, String> {
    let mut answer: CandidateReview =
        serde_json::from_str(text).map_err(|e| format!("{CANDIDATE_SCHEMA}: {e}"))?;
    let registry = facts.registry();
    let mut failures = Vec::new();
    let mut notes = Vec::new();
    if !["FINAL", "WATCH", "REJECT"].contains(&answer.final_grade.as_str()) {
        failures.push(Failure {
            at: "final_grade".into(),
            code: "GRADE_UNKNOWN".into(),
            detail: answer.final_grade.clone(),
        });
    }
    if answer.final_grade == "FINAL" && answer.confidence == "LOW" {
        answer.final_grade = "WATCH".to_owned();
        notes.push("FINAL_LOW_DEMOTED: 확신도 LOW 의 FINAL 은 WATCH 로".to_owned());
    }
    if answer.final_grade == "FINAL" && answer.rank < 1 {
        answer.rank = i64::from(u16::MAX);
        notes.push("FINAL_RANK_MISSING: 순위 없는 FINAL 은 맨 뒤".to_owned());
    }
    if answer.final_grade != "FINAL" && answer.rank != 0 {
        answer.rank = 0;
        notes.push("RANK_DROPPED: FINAL 이 아닌 답의 순위는 버림".to_owned());
    }
    if answer.one_line.chars().count() > ONE_LINE_CHARS {
        failures.push(Failure {
            at: "one_line".into(),
            code: "ONE_LINE_LONG".into(),
            detail: format!(
                "{ONE_LINE_CHARS}자까지 — {}자",
                answer.one_line.chars().count()
            ),
        });
    }
    if answer.one_line.trim().is_empty() {
        failures.push(Failure {
            at: "one_line".into(),
            code: "EMPTY".into(),
            detail: "한 줄 요약이 비어 있음".into(),
        });
    }
    check_list("bot_view", &answer.bot_view, &registry, true, &mut failures);
    check_list("thesis", &answer.thesis, &registry, true, &mut failures);
    check_list(
        "catalysts",
        &answer.catalysts,
        &registry,
        false,
        &mut failures,
    );
    check_list(
        "strengths",
        &answer.strengths,
        &registry,
        false,
        &mut failures,
    );
    check_list(
        "bear_case",
        &answer.bear_case,
        &registry,
        true,
        &mut failures,
    );
    check_list(
        "invalidation",
        &answer.invalidation,
        &registry,
        false,
        &mut failures,
    );
    check_list(
        "watch",
        &answer.watch,
        &registry,
        answer.final_grade == "WATCH",
        &mut failures,
    );
    for (i, e) in answer.event_risk.iter().enumerate() {
        failures.extend(check_sentence(
            &format!("event_risk[{i}]"),
            &e.sentence,
            &registry,
        ));
    }
    let adjust = &answer.scenario_adjust;
    menu_pick("scenario_adjust.entry", &adjust.entry, facts, &mut failures);
    menu_pick(
        "scenario_adjust.invalidation",
        &adjust.invalidation,
        facts,
        &mut failures,
    );
    menu_pick("scenario_adjust.stop", &adjust.stop, facts, &mut failures);
    for (i, t) in adjust.targets.iter().enumerate() {
        menu_pick(
            &format!("scenario_adjust.targets[{i}]"),
            t,
            facts,
            &mut failures,
        );
    }
    failures.extend(check_sentence(
        "scenario_adjust.reason",
        &adjust.reason,
        &registry,
    ));
    failures.extend(check_sentence(
        "agreement_note",
        &answer.agreement_note,
        &registry,
    ));
    Ok(Checked {
        answer,
        failures,
        notes,
    })
}

/// Parses and checks a market read.
///
/// # Errors
///
/// The text is not the schema's JSON.
pub fn check_market(
    text: &str,
    facts: &Facts,
    setups: &[String],
) -> Result<Checked<MarketRead>, String> {
    let answer: MarketRead =
        serde_json::from_str(text).map_err(|e| format!("{MARKET_SCHEMA}: {e}"))?;
    let registry = facts.registry();
    let mut failures = Vec::new();
    for (name, list, required) in [
        ("direction", &answer.direction, true),
        ("sentiment", &answer.sentiment, true),
        ("risk_perception", &answer.risk_perception, true),
        ("flows", &answer.flows, false),
        (
            "volatility_expectation",
            &answer.volatility_expectation,
            true,
        ),
        ("key_risks", &answer.key_risks, false),
        ("summary", &answer.summary, true),
    ] {
        check_list(name, list, &registry, required, &mut failures);
    }
    for (name, list) in [
        ("favored_setups", &answer.favored_setups),
        ("disfavored_setups", &answer.disfavored_setups),
    ] {
        for (i, row) in list.iter().enumerate() {
            if !setups.contains(&row.setup) {
                failures.push(Failure {
                    at: format!("{name}[{i}].setup"),
                    code: "SETUP_UNKNOWN".into(),
                    detail: format!("오늘 셋업 목록에 없는 {:?}", row.setup),
                });
            }
            failures.extend(check_sentence(
                &format!("{name}[{i}]"),
                &row.sentence,
                &registry,
            ));
        }
    }
    Ok(Checked {
        answer,
        failures,
        notes: Vec::new(),
    })
}

/// Parses and checks a PM pass over the final candidates `finals` (`(symbol, setup)`): every row
/// one of them, each at most once; it may demote (`keep = false`) and rank, never promote.
///
/// # Errors
///
/// The text is not the schema's JSON.
pub fn check_pm(
    text: &str,
    facts: &Facts,
    finals: &[(String, String)],
) -> Result<Checked<PmPass>, String> {
    let mut answer: PmPass = serde_json::from_str(text).map_err(|e| format!("{PM_SCHEMA}: {e}"))?;
    let registry = facts.registry();
    let mut failures = Vec::new();
    let mut notes = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    answer.ranked.retain(|row| {
        let key = (row.symbol.clone(), row.setup.clone());
        if !finals.contains(&key) {
            notes.push(format!(
                "PM_NOT_FINAL_DROPPED: {} {} 는 최종 후보가 아님 (승격 불가)",
                row.symbol, row.setup
            ));
            return false;
        }
        seen.insert(key)
    });
    for (i, row) in answer.ranked.iter().enumerate() {
        failures.extend(check_sentence(
            &format!("ranked[{i}].reason"),
            &row.reason,
            &registry,
        ));
    }
    Ok(Checked {
        answer,
        failures,
        notes,
    })
}

/// The single-sentence fields a failure can clear without failing the answer.
const SINGLE_SENTENCES: [&str; 2] = ["scenario_adjust.reason", "agreement_note"];

/// The codes of a sentence's failures.
const SENTENCE_CODES: [&str; 6] = [
    "EMPTY",
    "EVIDENCE_MISSING",
    "EVIDENCE_UNREGISTERED",
    "ID_IN_TEXT",
    "NUMBER_UNSOURCED",
    "NUMBER_MISMATCH",
];

/// The second answer settled (module doc): a failing sentence dropped (a list's) or cleared (a
/// single one's) and named, a menu pick outside the menu put back to `KEEP` (the scenario's own
/// number — I-3 "어긋난 칸은 원래 값으로"), a long list cut, a long one-line cut; `Err` when a
/// structural failure stands or a required list is left empty.
///
/// # Errors
///
/// `AI_CHECK_FAILED` with the failures.
pub fn settle_candidate(
    mut checked: Checked<CandidateReview>,
) -> Result<Checked<CandidateReview>, String> {
    let mut dropped: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut structural: Vec<Failure> = Vec::new();
    for f in std::mem::take(&mut checked.failures) {
        let sentence = SENTENCE_CODES.contains(&f.code.as_str())
            && (f.at.contains('[') || SINGLE_SENTENCES.contains(&f.at.as_str()));
        match f.code.as_str() {
            _ if sentence => {
                dropped.insert(f.at.clone());
            }
            "ONE_LINE_LONG" => {
                checked.answer.one_line = checked
                    .answer
                    .one_line
                    .chars()
                    .take(ONE_LINE_CHARS)
                    .collect();
                checked.notes.push("ONE_LINE_CUT".to_owned());
            }
            "MENU_ID_UNKNOWN" => {
                let adjust = &mut checked.answer.scenario_adjust;
                match f.at.as_str() {
                    "scenario_adjust.entry" => adjust.entry = "KEEP".to_owned(),
                    "scenario_adjust.invalidation" => adjust.invalidation = "KEEP".to_owned(),
                    "scenario_adjust.stop" => adjust.stop = "KEEP".to_owned(),
                    _ => {
                        dropped.insert(f.at.clone());
                    }
                }
                checked
                    .notes
                    .push(format!("MENU_PICK_KEPT: {} {}", f.at, f.detail));
            }
            "LIST_LONG" => checked.notes.push(format!("LIST_CUT: {}", f.at)),
            _ => structural.push(f),
        }
    }
    if !structural.is_empty() {
        return Err(format!(
            "AI_CHECK_FAILED: {}",
            words(&structural.iter().collect::<Vec<_>>())
        ));
    }
    let a = &mut checked.answer;
    for (name, list) in [
        ("bot_view", &mut a.bot_view),
        ("thesis", &mut a.thesis),
        ("catalysts", &mut a.catalysts),
        ("strengths", &mut a.strengths),
        ("bear_case", &mut a.bear_case),
        ("invalidation", &mut a.invalidation),
        ("watch", &mut a.watch),
    ] {
        let mut i = 0usize;
        list.retain(|_| {
            let keep = !dropped.contains(&format!("{name}[{i}]"));
            i += 1;
            keep
        });
        list.truncate(LIST_MAX);
    }
    let mut i = 0usize;
    a.event_risk.retain(|_| {
        let keep = !dropped.contains(&format!("event_risk[{i}]"));
        i += 1;
        keep
    });
    let mut i = 0usize;
    a.scenario_adjust.targets.retain(|_| {
        let keep = !dropped.contains(&format!("scenario_adjust.targets[{i}]"));
        i += 1;
        keep
    });
    if a.scenario_adjust.targets.is_empty() {
        a.scenario_adjust.targets.push("KEEP".to_owned());
    }
    for (at, sentence) in [
        ("scenario_adjust.reason", &mut a.scenario_adjust.reason),
        ("agreement_note", &mut a.agreement_note),
    ] {
        if dropped.contains(at) {
            sentence.text.clear();
            sentence.evidence.clear();
        }
    }
    if !dropped.is_empty() {
        checked.notes.push(format!(
            "SENTENCES_DROPPED: {}",
            dropped.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if a.thesis.is_empty() || a.bear_case.is_empty() || a.bot_view.is_empty() {
        return Err("AI_CHECK_FAILED: 검사 뒤 thesis·bear_case·bot_view 중 빈 목록".to_owned());
    }
    Ok(checked)
}

/// A market read settled: failing sentences dropped and named; `Err` when the regime is not one
/// of the three or `direction` · `summary` end up empty.
///
/// # Errors
///
/// `AI_CHECK_FAILED`.
pub fn settle_market(mut checked: Checked<MarketRead>) -> Result<Checked<MarketRead>, String> {
    if !["RISK_ON", "NEUTRAL", "RISK_OFF"].contains(&checked.answer.regime.as_str()) {
        return Err(format!(
            "AI_CHECK_FAILED: regime {:?}",
            checked.answer.regime
        ));
    }
    let failed: std::collections::BTreeSet<String> = checked
        .failures
        .iter()
        .filter(|f| f.at.contains('['))
        .map(|f| f.at.split(']').next().unwrap_or("").to_owned() + "]")
        .collect();
    let a = &mut checked.answer;
    for (name, list) in [
        ("direction", &mut a.direction),
        ("sentiment", &mut a.sentiment),
        ("risk_perception", &mut a.risk_perception),
        ("flows", &mut a.flows),
        ("volatility_expectation", &mut a.volatility_expectation),
        ("key_risks", &mut a.key_risks),
        ("summary", &mut a.summary),
    ] {
        let mut i = 0usize;
        list.retain(|_| {
            let keep = !failed.contains(&format!("{name}[{i}]"));
            i += 1;
            keep
        });
        list.truncate(LIST_MAX);
    }
    for (name, list) in [
        ("favored_setups", &mut a.favored_setups),
        ("disfavored_setups", &mut a.disfavored_setups),
    ] {
        let mut i = 0usize;
        list.retain(|_| {
            let keep = !failed.contains(&format!("{name}[{i}]"));
            i += 1;
            keep
        });
    }
    if !failed.is_empty() {
        checked.notes.push(format!(
            "SENTENCES_DROPPED: {}",
            failed.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    checked.failures.clear();
    if a.direction.is_empty() || a.summary.is_empty() {
        return Err("AI_CHECK_FAILED: 검사 뒤 direction·summary 중 빈 목록".to_owned());
    }
    Ok(checked)
}

/// A PM pass settled: failing reasons cleared (the order stands).
#[must_use]
pub fn settle_pm(mut checked: Checked<PmPass>) -> Checked<PmPass> {
    let failed: std::collections::BTreeSet<usize> = checked
        .failures
        .iter()
        .filter_map(|f| {
            f.at.strip_prefix("ranked[")
                .and_then(|rest| rest.split(']').next())
                .and_then(|n| n.parse().ok())
        })
        .collect();
    for (i, row) in checked.answer.ranked.iter_mut().enumerate() {
        if failed.contains(&i) {
            row.reason.text.clear();
            row.reason.evidence.clear();
        }
    }
    if !failed.is_empty() {
        checked
            .notes
            .push(format!("PM_REASONS_CLEARED: {}", failed.len()));
    }
    checked.failures.clear();
    checked
}

/// The failures in words, one a line (the rewrite instruction and the logs).
#[must_use]
pub fn words(failures: &[&Failure]) -> String {
    failures
        .iter()
        .map(|f| format!("- {} {}: {}", f.at, f.code, f.detail))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The instruction of the second ask.
#[must_use]
pub fn rewrite_instruction(failures: &[Failure]) -> String {
    let list: Vec<&Failure> = failures.iter().collect();
    format!(
        "검사기가 아래 칸을 거부했다. 같은 스키마로 답 전체를 다시 쓴다. 근거 id 는 묶음에 있는 것만 \
         evidence 칸에, 본문에는 쓰지 않는다. 원·달러·%·%p·배·주 숫자는 인용한 근거의 값 그대로만 쓴다. \
         시나리오 조정은 레벨 메뉴 id 나 KEEP 만.\n{}",
        words(&list)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::select::facts;
    use stock_analysis::report::contract::{EvidenceValue, Grade, Unit};

    fn evidence(id: &str, value: f64, unit: Unit) -> Evidence {
        Evidence {
            id: id.into(),
            input: "trade".into(),
            label: id.into(),
            value: EvidenceValue::Number(value),
            unit,
            decimals: Some(0),
            display: format!("{value}"),
            grade: Grade::A,
            source: "s".into(),
            source_url: None,
            available_at: "2026-11-01T00:00:00Z".into(),
            finding_category: None,
        }
    }

    fn facts_of(evidence: Vec<Evidence>, menu: &[&str]) -> Facts {
        Facts {
            schema: facts::CANDIDATE_BUNDLE,
            head: "h".into(),
            evidence,
            menu: menu
                .iter()
                .map(|id| facts::MenuItem {
                    id: (*id).to_owned(),
                    kind: "SUPPORT_BAND",
                    label: "지지".into(),
                    price: 100.0,
                    band: None,
                })
                .collect(),
            missing: Vec::new(),
            atr: None,
            text: String::new(),
            hash: String::new(),
        }
    }

    fn s(text: &str, ids: &[&str]) -> Sentence {
        Sentence {
            text: text.into(),
            evidence: ids.iter().map(|i| (*i).to_owned()).collect(),
        }
    }

    #[test]
    fn a_sentence_is_checked_for_ids_and_money_and_ratio_numbers() {
        let ev = vec![
            evidence("TRD-E", 17_520.0, Unit::Krw),
            evidence("Q-FROM-HIGH", -51.4, Unit::Pct),
            evidence("FLOW-FOREIGN-D5", -69_800_000_000.0, Unit::Krw),
        ];
        let f = facts_of(ev, &["L01"]);
        let reg = f.registry();
        assert!(check_sentence("a", &s("진입가는 17,520원이다.", &["TRD-E"]), &reg).is_empty());
        assert!(
            check_sentence(
                "a",
                &s("고점 대비 51.4% 눌렸고 1.5 ATR 아래다.", &["Q-FROM-HIGH"]),
                &reg
            )
            .is_empty()
        );
        assert!(
            check_sentence(
                "a",
                &s(
                    "외국인이 5거래일 동안 698억원을 팔았다.",
                    &["FLOW-FOREIGN-D5"]
                ),
                &reg
            )
            .is_empty()
        );
        let codes = |text: &str, ids: &[&str]| -> Vec<String> {
            check_sentence("a", &s(text, ids), &reg)
                .into_iter()
                .map(|f| f.code)
                .collect()
        };
        assert_eq!(
            codes("진입가는 18,000원이다.", &["TRD-E"]),
            vec!["NUMBER_MISMATCH"]
        );
        assert_eq!(
            codes("고점 대비 51.4% 눌렸다.", &["TRD-E"]),
            vec!["NUMBER_UNSOURCED"]
        );
        assert_eq!(codes("근거 없음.", &[]), vec!["EVIDENCE_MISSING"]);
        assert_eq!(
            codes("없는 근거.", &["NOPE"]),
            vec!["EVIDENCE_UNREGISTERED"]
        );
        assert_eq!(codes("TRD-E 가 진입가다.", &["TRD-E"]), vec!["ID_IN_TEXT"]);
        assert_eq!(codes("L01 에서 산다.", &["TRD-E"]), vec!["ID_IN_TEXT"]);
    }

    fn review(grade: &str, rank: i64, confidence: &str) -> Value {
        let line = json!({"text": "진입가는 17,520원이다.", "evidence": ["TRD-E"]});
        json!({
            "final_grade": grade, "rank": rank, "confidence": confidence, "horizon": "SWING",
            "one_line": "20일선 지지 재확인", "bot_view": [line], "thesis": [line],
            "catalysts": [], "strengths": [], "bear_case": [line], "invalidation": [],
            "watch": if grade == "WATCH" { json!([line]) } else { json!([]) },
            "event_risk": [], "agreement": "AGREE", "agreement_note": line,
            "scenario_adjust": {"entry": "KEEP", "invalidation": "L01", "stop": "KEEP",
                                "targets": ["KEEP"], "reason": line}
        })
    }

    #[test]
    fn the_answer_contract_is_held() {
        let f = facts_of(vec![evidence("TRD-E", 17_520.0, Unit::Krw)], &["L01"]);
        let ok = check_candidate(&review("FINAL", 2, "HIGH").to_string(), &f).expect("parse");
        assert!(ok.failures.is_empty(), "{:?}", ok.failures);
        assert_eq!(ok.answer.rank, 2);
        // FINAL at LOW is a WATCH; a rank on a WATCH is dropped.
        let low = check_candidate(&review("FINAL", 1, "LOW").to_string(), &f).expect("parse");
        assert_eq!(low.answer.final_grade, "WATCH");
        assert_eq!(low.answer.rank, 0);
        // A menu pick outside the menu is a failure; settled, the cell keeps the scenario's.
        let mut bad = review("FINAL", 1, "HIGH");
        bad["scenario_adjust"]["entry"] = json!("L99");
        let checked = check_candidate(&bad.to_string(), &f).expect("parse");
        assert!(checked.failures.iter().any(|x| x.code == "MENU_ID_UNKNOWN"));
        let settled = settle_candidate(checked).expect("settles");
        assert_eq!(settled.answer.scenario_adjust.entry, "KEEP");
        assert!(
            settled
                .notes
                .iter()
                .any(|n| n.starts_with("MENU_PICK_KEPT"))
        );
        // A bad grade fails it.
        let mut grade = review("FINAL", 1, "HIGH");
        grade["final_grade"] = json!("BUY");
        assert!(settle_candidate(check_candidate(&grade.to_string(), &f).expect("p")).is_err());
        // A failing optional sentence is dropped on settle; a failing required list fails it.
        let mut one = review("FINAL", 1, "HIGH");
        one["strengths"] = json!([{"text": "18,000원이다.", "evidence": ["TRD-E"]}]);
        let checked = check_candidate(&one.to_string(), &f).expect("parse");
        assert_eq!(checked.failures.len(), 1);
        let settled = settle_candidate(checked).expect("settles");
        assert!(settled.answer.strengths.is_empty());
        let mut thesis = review("FINAL", 1, "HIGH");
        thesis["thesis"] = json!([{"text": "18,000원이다.", "evidence": ["TRD-E"]}]);
        assert!(settle_candidate(check_candidate(&thesis.to_string(), &f).expect("p")).is_err());
        assert!(check_candidate("{}", &f).is_err());
    }

    #[test]
    fn the_pm_pass_can_demote_and_never_promote() {
        let f = facts_of(vec![evidence("TRD-E", 1.0, Unit::Krw)], &[]);
        let line = json!({"text": "같은 업종 둘 중 하나만 둔다.", "evidence": ["TRD-E"]});
        let text = json!({"ranked": [
            {"symbol": "A", "setup": "PB_PULL", "rank": 1, "keep": true, "reason": line},
            {"symbol": "B", "setup": "PB_PULL", "rank": 2, "keep": false, "reason": line},
            {"symbol": "C", "setup": "PB_PULL", "rank": 3, "keep": true, "reason": line}
        ]})
        .to_string();
        let finals = vec![
            ("A".to_owned(), "PB_PULL".to_owned()),
            ("B".to_owned(), "PB_PULL".to_owned()),
        ];
        let checked = check_pm(&text, &f, &finals).expect("parse");
        assert_eq!(checked.answer.ranked.len(), 2);
        assert!(checked.notes[0].starts_with("PM_NOT_FINAL_DROPPED"));
        assert!(checked.failures.is_empty());
    }

    #[test]
    fn the_schemas_close_every_object() {
        fn closed(v: &Value) -> bool {
            match v {
                Value::Object(map) => {
                    let ok = map.get("type") != Some(&json!("object"))
                        || (map.get("additionalProperties") == Some(&json!(false))
                            && map["required"].as_array().map(Vec::len)
                                == map["properties"].as_object().map(|p| p.len()));
                    ok && map.values().all(closed)
                }
                Value::Array(items) => items.iter().all(closed),
                _ => true,
            }
        }
        for schema in [candidate_schema(), market_schema(), pm_schema()] {
            assert!(closed(&schema), "{schema}");
        }
    }
}
