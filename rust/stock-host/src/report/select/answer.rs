//! The selection answers (`ai_candidate_review.v1`, `ai_market_read.v1`, `ai_pm_pass.v1`) and the
//! desk's insight (`ai_insight.v1`, P1-4 `INSIGHT`): their structured-output schemas, their parse,
//! and the checker every answer passes before anything of it is stored or read
//! (`plan/impl/DESK-1101-RUN.md` I-3).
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
//! | `NUMBER_SIGN` | a won, dollar, %, %p or bp number whose stated direction (`+`/`−`, `순매수` · `상승` · `올라` · `플러스` after it, `순매도` · `하락` · `내려` · `마이너스` …, `numbers::Mention::direction`) no cited value it rounds to has the sign of (`2,811억원을 순매수` against −2,811억); and a sentence with no directed number that names one direction only while every signed move it cites — a net flow (`순매수` in the name), a change (`등락`, an id with `-CHG`) — points the other way (`외국인이 순매수로 돌아섰다` on a negative flow) |
//! | `INDEX_LEVEL_MISMATCH` | a sentence citing an index level (a text item showing one plain number with its decimals — an index, VKOSPI, VIX, a strike) states a bare number that no cited plain number rounds to, within the finer of the two roundings (`VKOSPI 51.42` against 52.32); names holding a number (`S&P 500`, `코스피 200`), clock times, short dates, ordinals, `N ATR` are not read as levels |
//!
//! Any other bare number (an ATR multiple, an RSI, a count of sessions) is not checked: it is not
//! a money or ratio claim and the trading memo uses it as words.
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
use stock_analysis::report::contract::{Evidence, Unit};
use stock_analysis::report::numbers::{Direction, Family, family_of, mentions, polarity};

use super::facts::Facts;

/// The candidate review's schema name.
pub const CANDIDATE_SCHEMA: &str = "ai_candidate_review.v1";
/// The market read's.
pub const MARKET_SCHEMA: &str = "ai_market_read.v1";
/// The PM pass's.
pub const PM_SCHEMA: &str = "ai_pm_pass.v1";
/// The checker's revision.
pub const CHECKER_REVISION: &str = "ai-selection-checker.2026-11-04.2";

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

/// A sentence by reference to the schema's one definition (`$defs.sentence`).
fn sentence_ref() -> Value {
    json!({"$ref": "#/$defs/sentence"})
}

/// Sentences by reference ([`sentence_ref`]).
fn sentence_refs() -> Value {
    json!({"type": "array", "items": sentence_ref()})
}

/// `ai_candidate_review.v1`. The sentence object is defined once (`$defs`) and referenced: inline
/// ten times over, the API refused the schema's compiled grammar as too large (11-01 21:32, the
/// first real run: every candidate `HTTP 400 … compiled grammar is too large`).
#[must_use]
pub fn candidate_schema() -> Value {
    json!({
        "$defs": {"sentence": sentence_schema()},
        "type": "object",
        "additionalProperties": false,
        "required": ["final_grade", "rank", "confidence", "horizon", "one_line", "bot_view",
                     "thesis", "catalysts", "strengths", "bear_case", "invalidation", "watch",
                     "event_risk", "scenario_adjust", "agreement", "agreement_note",
                     "earnings_view"],
        "properties": {
            "final_grade": {"type": "string", "enum": ["FINAL", "WATCH", "REJECT"]},
            "rank": {"type": "integer"},
            "confidence": {"type": "string", "enum": ["HIGH", "MEDIUM", "LOW"]},
            "horizon": {"type": "string", "enum": ["INTRADAY", "SWING_SHORT", "SWING", "POSITION"]},
            "one_line": {"type": "string"},
            "bot_view": sentence_refs(),
            "thesis": sentence_refs(),
            "catalysts": sentence_refs(),
            "strengths": sentence_refs(),
            "bear_case": sentence_refs(),
            "invalidation": sentence_refs(),
            "watch": sentence_refs(),
            "event_risk": {"type": "array", "items": {
                "type": "object",
                "additionalProperties": false,
                "required": ["kind", "days_to_event", "sentence"],
                "properties": {
                    "kind": {"type": "string",
                             "enum": ["EARNINGS", "DIVIDEND", "RIGHTS", "DISCLOSURE", "OTHER"]},
                    "days_to_event": {"type": "integer"},
                    "sentence": sentence_ref()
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
                    "reason": sentence_ref()
                }
            },
            "agreement": {"type": "string", "enum": ["AGREE", "PARTIAL", "DISAGREE"]},
            "agreement_note": sentence_ref(),
            // OVERHAUL-1103 O-17: the view of an earnings event in the window (`NO_EVENT` when
            // the bundle states none in it).
            "earnings_view": {
                "type": "object",
                "additionalProperties": false,
                "required": ["expect", "reaction", "confidence", "reasons", "event_date"],
                "properties": {
                    "expect": {"type": "string",
                               "enum": ["BEAT", "INLINE", "MISS", "UNSURE", "NO_EVENT"]},
                    "reaction": {"type": "string",
                                 "enum": ["UP", "FLAT", "DOWN", "UNSURE", "NO_EVENT"]},
                    "confidence": {"type": "string", "enum": ["LOW", "MID", "HIGH"]},
                    "reasons": {"type": "array", "items": {"type": "string"}},
                    "event_date": {"type": "string"}
                }
            }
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

/// `ai_pm_pass.v1` over the pass's finals `keys` (`(symbol, setup)`): the symbol and the setup are
/// enums of theirs, so the decoder cannot name anything else (OVERHAUL-1103 O-13: on Sonnet the
/// free string came back blank twice of two runs, and the pass ranked nothing).
#[must_use]
pub fn pm_schema(keys: &[(String, String)]) -> Value {
    let symbols: Vec<String> = keys
        .iter()
        .map(|k| k.0.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let setups: Vec<String> = keys
        .iter()
        .map(|k| k.1.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["ranked"],
        "properties": {"ranked": {"type": "array", "items": {
            "type": "object",
            "additionalProperties": false,
            "required": ["symbol", "setup", "rank", "keep", "reason"],
            "properties": {
                "symbol": {"type": "string", "enum": symbols},
                "setup": {"type": "string", "enum": setups},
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
    /// OVERHAUL-1103 O-17: the view of an earnings event in the window (an answer before the
    /// field has none).
    #[serde(default)]
    pub earnings_view: Option<EarningsViewAnswer>,
}

/// `earnings_view` as answered (OVERHAUL-1103 O-17): what the result and the price's reaction are
/// expected to be against the bundle's earnings block, and the block's ids it rests on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarningsViewAnswer {
    /// `BEAT` · `INLINE` · `MISS` · `UNSURE` · `NO_EVENT`.
    pub expect: String,
    /// `UP` · `FLAT` · `DOWN` · `UNSURE` · `NO_EVENT`.
    pub reaction: String,
    /// `LOW` · `MID` · `HIGH`.
    pub confidence: String,
    /// The earnings block's ids (`ERN-…`).
    pub reasons: Vec<String>,
    /// The event judged (`YYYY-MM-DD`; blank with `NO_EVENT`).
    #[serde(default)]
    pub event_date: String,
}

impl EarningsViewAnswer {
    /// The runner file's view (`ai_selection.v1` `earnings_view`); `None` = `NO_EVENT` or a code
    /// outside the contract.
    #[must_use]
    pub fn view(&self) -> Option<stock_strategy::playbook::earnings::EarningsView> {
        if self.expect == "NO_EVENT" || self.reaction == "NO_EVENT" {
            return None;
        }
        let confidence = match self.confidence.as_str() {
            "MID" => "MID",
            "HIGH" => "HIGH",
            _ => "LOW",
        };
        serde_json::from_value(json!({
            "expect": self.expect,
            "reaction": self.reaction,
            "confidence": confidence,
            "reasons": self.reasons,
            "event_date": (!self.event_date.trim().is_empty()).then(|| self.event_date.trim()),
        }))
        .ok()
    }
}

/// OVERHAUL-1103 O-17: the failures of `answer`'s earnings view against `facts`: with an event in
/// the window ([`super::facts::earnings_in_window`]) a view is required (`EARNINGS_VIEW_MISSING`)
/// and its reasons must be the earnings block's registered ids (`EARNINGS_VIEW_UNSOURCED`). Settled,
/// either drops the view and keeps the review ([`settle_candidate`]): the view only narrows.
fn check_earnings_view(
    answer: &CandidateReview,
    facts: &Facts,
    registry: &BTreeMap<&str, &Evidence>,
    failures: &mut Vec<Failure>,
) {
    if !super::facts::earnings_in_window(facts) {
        return;
    }
    let Some(view) = answer
        .earnings_view
        .as_ref()
        .filter(|view| view.expect != "NO_EVENT" && view.reaction != "NO_EVENT")
    else {
        failures.push(Failure {
            at: "earnings_view".into(),
            code: "EARNINGS_VIEW_MISSING".into(),
            detail: "실적 발표가 진입 창 안인데 earnings_view 가 NO_EVENT 이거나 없음".into(),
        });
        return;
    };
    let unsourced: Vec<&str> = view
        .reasons
        .iter()
        .map(String::as_str)
        .filter(|id| {
            !id.starts_with(super::facts::EARNINGS_ID_PREFIX) || !registry.contains_key(id)
        })
        .collect();
    if view.reasons.is_empty() || !unsourced.is_empty() {
        failures.push(Failure {
            at: "earnings_view".into(),
            code: "EARNINGS_VIEW_UNSOURCED".into(),
            detail: if view.reasons.is_empty() {
                "earnings_view.reasons 가 비어 있음 — 실적 묶음(ERN-) id 를 단다".into()
            } else {
                format!("실적 묶음에 없는 id: {}", unsourced.join(", "))
            },
        });
    }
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
    let found = mentions(&s.text);
    let mut directed = false;
    for mention in &found {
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
        let matched: Vec<f64> = values
            .iter()
            .copied()
            .filter(|v| mention.matches(*v))
            .collect();
        // A number a cited item's label states in the family is sourced too, never sign-checked,
        // whatever the item's own unit: a band's other bound ("지지 구간 $193.61–$194.39": the value
        // is one bound, the label both; 11-01 the first real runs rewrote most reviews over it), or
        // the period a label names ("1주 수익률" — its value a percent, the "1주" read as a share
        // count; 11-03 every rewrite of the same-input model comparison, OVERHAUL-1103 O-9).
        let stated = matched.is_empty()
            && cited
                .iter()
                .flat_map(|e| mentions(&e.label))
                .any(|m| m.family == Some(family) && mention.matches(m.value));
        if stated {
            continue;
        }
        if values.is_empty() {
            out.push(fail(
                "NUMBER_UNSOURCED",
                format!("'{}'와 같은 단위의 값이 인용 근거에 없음", mention.raw),
            ));
        } else if stated {
            continue;
        } else if matched.is_empty() {
            out.push(fail(
                "NUMBER_MISMATCH",
                format!("'{}'와 일치하는 값이 인용 근거에 없음", mention.raw),
            ));
        } else if SIGNED.contains(&family) && mention.direction.is_some() {
            directed = true;
            if !matched.iter().any(|v| mention.agrees(*v)) {
                out.push(fail(
                    "NUMBER_SIGN",
                    format!(
                        "'{}'를 {}(으)로 썼으나 인용 근거 값은 {} — 부호가 반대",
                        mention.raw,
                        direction_words(mention.direction),
                        signed_words(&matched)
                    ),
                ));
            }
        }
    }
    if !directed && let Some(f) = flow_sign(&s.text, &cited) {
        out.push(fail("NUMBER_SIGN", f));
    }
    if let Some(f) = level_mismatch(&s.text, &cited) {
        out.push(fail("INDEX_LEVEL_MISMATCH", f));
    }
    out
}

/// The families whose numbers carry a sign the text can contradict (module doc, `NUMBER_SIGN`).
const SIGNED: [Family; 5] = [
    Family::Krw,
    Family::Usd,
    Family::Pct,
    Family::Pp,
    Family::Bp,
];

fn direction_words(direction: Option<Direction>) -> &'static str {
    match direction {
        Some(Direction::Up) => "상승·순매수 쪽",
        Some(Direction::Down) => "하락·순매도 쪽",
        None => "방향 없이",
    }
}

fn signed_words(values: &[f64]) -> String {
    values
        .iter()
        .map(|v| {
            if *v < 0.0 {
                format!("음수 {v}")
            } else {
                format!("양수 {v}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether `e` is a signed move: a net flow (`순매수` in its name), a change (`등락`, an id with
/// `-CHG`) — a number whose sign is the claim, unlike a level or a percentile.
fn signed_move(e: &Evidence) -> bool {
    e.number().is_some_and(|v| v != 0.0)
        && family_of(e.unit).is_some_and(|f| SIGNED.contains(&f))
        && (e.label.contains("순매수") || e.label.contains("등락") || e.id.contains("-CHG"))
}

/// Phrases that name a direction without claiming the cited move went that way — a hedge, a risk,
/// a condition, a trend or a regime word (`하락 대비`, `하락하면`, `상승 추세`, `반등 시도`): cut before
/// [`flow_sign`] reads a sentence's words.
const NON_MOVE_PHRASES: [&str; 22] = [
    "하락 대비",
    "하락대비",
    "하락 위험",
    "하락 압력",
    "하락 가능성",
    "하락 시",
    "하락하면",
    "하락 추세",
    "상승 여력",
    "상승 가능성",
    "상승 위험",
    "상승 시",
    "상승하면",
    "상승 추세",
    "반등 시도",
    "반등하면",
    "오르면",
    "내리면",
    "떨어지면",
    "순매수로 돌아서면",
    "순매도로 돌아서면",
    "늘어나면",
];

/// A sentence that states no number's direction but names one direction only, while every signed
/// move it cites ([`signed_move`]) points the other way (`외국인이 순매수로 돌아섰다` on a −1.2조
/// flow): why it fails, `None` when it does not.
fn flow_sign(text: &str, cited: &[&Evidence]) -> Option<String> {
    let moves: Vec<&&Evidence> = cited.iter().filter(|e| signed_move(e)).collect();
    let first = moves.first()?.number()?;
    let down = first < 0.0;
    if moves
        .iter()
        .any(|e| e.number().is_some_and(|v| (v < 0.0) != down))
    {
        return None;
    }
    let mut claims = text.to_owned();
    for phrase in NON_MOVE_PHRASES {
        claims = claims.replace(phrase, " ");
    }
    let (says_up, says_down) = polarity(&claims);
    let contradicts = if down {
        says_up && !says_down
    } else {
        says_down && !says_up
    };
    contradicts.then(|| {
        format!(
            "문장은 {}(으)로 썼으나 인용한 흐름·등락 근거({})는 모두 {}",
            if down {
                "상승·순매수 쪽"
            } else {
                "하락·순매도 쪽"
            },
            moves
                .iter()
                .map(|e| format!("{} {}", e.id, e.display))
                .collect::<Vec<_>>()
                .join(", "),
            if down { "음수" } else { "양수" }
        )
    })
}

/// A cited index level: a text item whose display is one plain number with its decimals stated
/// (`facts` `Items::level` — an index, a volatility index, a strike), as `(value, half its last
/// digit)`.
fn level_of(e: &Evidence) -> Option<(f64, f64)> {
    plain_number(e).filter(|_| e.decimals.is_some())
}

/// A text item whose display is one plain number (`52.32`, `5,730.74`, a rank `13`), as `(value,
/// half its last stated digit)`.
fn plain_number(e: &Evidence) -> Option<(f64, f64)> {
    if e.unit != Unit::Text {
        return None;
    }
    let shown = e.display.replace(',', "");
    let value: f64 = shown.trim().parse().ok()?;
    let decimals = shown
        .split_once('.')
        .map_or(0, |(_, frac)| i32::try_from(frac.len()).unwrap_or(0));
    value
        .is_finite()
        .then(|| (value, 0.5 * 10f64.powi(-decimals)))
}

/// Names that hold a number which is no level (`S&P 500`, `코스피 200`), cut before the bare numbers
/// of a sentence citing an index level are read.
const NUMBERED_NAMES: [&str; 22] = [
    "S&P 500",
    "S&P500",
    "코스피 200",
    "코스피200",
    "KOSPI 200",
    "코스닥 150",
    "코스닥150",
    "KOSDAQ 150",
    "나스닥 100",
    "나스닥100",
    "NASDAQ 100",
    "Nasdaq 100",
    "러셀 2000",
    "러셀2000",
    "Russell 2000",
    "다우 30",
    "닛케이 225",
    "니케이 225",
    "Nikkei 225",
    "KRX 300",
    "STOXX 600",
    "유로스톡스 50",
];

/// `text` with what is no level cut out ([`NUMBERED_NAMES`], clock times `08:30`, short dates
/// `10-29`, ordinals `3번째`, `N ATR`, `Nσ`, `RSI(14)`): each replaced by a space.
fn level_text(text: &str) -> String {
    let mut out = text.to_owned();
    for name in NUMBERED_NAMES {
        out = out.replace(name, " ");
    }
    out = out.replace("RSI(14)", " ").replace("RSI 14", " ");
    let chars: Vec<char> = out.chars().collect();
    let mut kept = String::with_capacity(out.len());
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() || (i > 0 && chars[i - 1].is_ascii_digit()) {
            kept.push(chars[i]);
            i += 1;
            continue;
        }
        let mut j = i;
        while chars
            .get(j)
            .is_some_and(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        {
            j += 1;
        }
        let after: String = chars[j..].iter().take(6).collect();
        let short = j - i <= 2;
        let joined = |mark: char| {
            short
                && chars.get(j) == Some(&mark)
                && chars.get(j + 1).is_some_and(char::is_ascii_digit)
        };
        let cut = joined(':')
            || joined('-')
            || after.starts_with("번째")
            || after.trim_start().starts_with("ATR")
            || after.starts_with('σ');
        if cut {
            // The run and, for a time or a date, the part after its mark.
            let mut k = j;
            if joined(':') || joined('-') {
                k += 1;
                while chars.get(k).is_some_and(char::is_ascii_digit) {
                    k += 1;
                }
            }
            kept.push(' ');
            i = k;
        } else {
            kept.extend(&chars[i..j]);
            i = j;
        }
    }
    kept
}

/// A bare number of a sentence that cites an index level ([`level_of`]) and matches none of the
/// cited plain numbers ([`plain_number`]) within the finer of its own and the item's rounding
/// (`VKOSPI 51.42` against a cited 52.32): why it fails, `None` when every one matches.
fn level_mismatch(text: &str, cited: &[&Evidence]) -> Option<String> {
    if !cited.iter().any(|e| level_of(e).is_some()) {
        return None;
    }
    let plain: Vec<(f64, f64, &str)> = cited
        .iter()
        .filter_map(|e| plain_number(e).map(|(v, half)| (v, half, e.display.as_str())))
        .collect();
    let wrong: Vec<String> = mentions(&level_text(text))
        .into_iter()
        .filter(|m| m.family.is_none())
        .filter(|m| {
            !plain.iter().any(|(v, half, _)| {
                (m.value - v.abs()).abs() <= m.tolerance.max(*half) + 1e-9 * v.abs().max(1.0)
            })
        })
        .map(|m| m.raw)
        .collect();
    (!wrong.is_empty()).then(|| {
        format!(
            "'{}'가 인용한 지수·수준 근거 값({})과 다름",
            wrong.join("', '"),
            plain
                .iter()
                .map(|(_, _, shown)| *shown)
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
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
    check_earnings_view(&answer, facts, &registry, &mut failures);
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
const SENTENCE_CODES: [&str; 8] = [
    "EMPTY",
    "EVIDENCE_MISSING",
    "EVIDENCE_UNREGISTERED",
    "ID_IN_TEXT",
    "NUMBER_UNSOURCED",
    "NUMBER_MISMATCH",
    "NUMBER_SIGN",
    "INDEX_LEVEL_MISMATCH",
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
            // OVERHAUL-1103 O-17: a view that fails is dropped, the review kept (it only narrows).
            "EARNINGS_VIEW_MISSING" | "EARNINGS_VIEW_UNSOURCED" => {
                checked.answer.earnings_view = None;
                checked
                    .notes
                    .push(format!("EARNINGS_VIEW_DROPPED: {} {}", f.code, f.detail));
            }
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
    // The desk shows no setup code ([`name_setup_codes`]).
    let mut named = name_setup_codes(&mut a.one_line);
    if named > 0 {
        a.one_line = a.one_line.chars().take(ONE_LINE_CHARS).collect();
    }
    for list in [
        &mut a.bot_view,
        &mut a.thesis,
        &mut a.catalysts,
        &mut a.strengths,
        &mut a.bear_case,
        &mut a.invalidation,
        &mut a.watch,
    ] {
        for s in list.iter_mut() {
            named += name_setup_codes(&mut s.text);
        }
    }
    for e in &mut a.event_risk {
        named += name_setup_codes(&mut e.sentence.text);
    }
    named += name_setup_codes(&mut a.scenario_adjust.reason.text);
    named += name_setup_codes(&mut a.agreement_note.text);
    if named > 0 {
        checked.notes.push(format!("SETUP_CODES_NAMED: {named}"));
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
    let mut named = 0usize;
    for list in [
        &mut a.direction,
        &mut a.sentiment,
        &mut a.risk_perception,
        &mut a.flows,
        &mut a.volatility_expectation,
        &mut a.key_risks,
        &mut a.summary,
    ] {
        for s in list.iter_mut() {
            named += name_setup_codes(&mut s.text);
        }
    }
    for row in a
        .favored_setups
        .iter_mut()
        .chain(a.disfavored_setups.iter_mut())
    {
        named += name_setup_codes(&mut row.sentence.text);
    }
    if named > 0 {
        checked.notes.push(format!("SETUP_CODES_NAMED: {named}"));
    }
    Ok(checked)
}

/// A setup code's short name in a sentence: the [`super::facts::SETUP_NAMES`] name before its
/// " — " (`PB_PULL` → `눌림 매수`).
fn setup_short_name(code: &str) -> Option<&'static str> {
    super::facts::SETUP_NAMES
        .iter()
        .find(|(known, _)| *known == code)
        .map(|(_, name)| name.split(" — ").next().unwrap_or(name))
}

/// Takes the setup codes out of a sentence the desk shows (lead 2026-11-03: the KR market read of
/// 11-03 said "돌파 추격(PB_BRK)은 피하고 지지 띠 분할 매수(PB_PULL)와 …"; the prompt bars codes,
/// the model added them anyway): a parenthesis holding only setup codes (`(PB_PULL)`,
/// `(PB_PULL·PB_REV)`) goes with the space before it — the words before it already name the
/// setup — and a bare code (`PB_BRK_PB 우선`) becomes its short name. A code is a whole run of
/// `A–Z 0–9 _`, so `PB_BRK` is never read inside `PB_BRK_PB`; any other run stays. Returns how
/// many codes it took out.
pub fn name_setup_codes(text: &mut String) -> usize {
    let code_char = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut named = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '(' {
            if let Some(len) = chars[i + 1..].iter().position(|c| *c == ')') {
                let inner: String = chars[i + 1..i + 1 + len].iter().collect();
                let parts: Vec<&str> = inner
                    .split([',', '·', '/', ' ', '、'])
                    .filter(|p| !p.is_empty())
                    .collect();
                if !parts.is_empty() && parts.iter().all(|p| setup_short_name(p).is_some()) {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    named += parts.len();
                    i += len + 2;
                    continue;
                }
            }
        } else if code_char(c) && (i == 0 || !code_char(chars[i - 1])) {
            let end = (i..chars.len())
                .find(|&j| !code_char(chars[j]))
                .unwrap_or(chars.len());
            let word: String = chars[i..end].iter().collect();
            match setup_short_name(&word) {
                Some(name) => {
                    out.push_str(name);
                    named += 1;
                }
                None => out.push_str(&word),
            }
            i = end;
            continue;
        }
        out.push(c);
        i += 1;
    }
    if named > 0 {
        *text = out;
    }
    named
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

// ── the desk's insight (`ai_insight.v1`) ──────────────────────────────────────

/// The desk's manual insight's schema name (`report::insight`, `config/ai_selection/insight.md`).
pub const INSIGHT_SCHEMA: &str = "ai_insight.v1";
/// `verdict_now`: buy now, wait for the place, avoid.
pub const INSIGHT_VERDICTS: [&str; 3] = ["BUY_NOW", "WAIT", "AVOID"];
/// A view's stance (`SPLIT_BUY` = buy in parts).
pub const INSIGHT_STANCES: [&str; 4] = ["BUY_NOW", "WAIT", "SPLIT_BUY", "AVOID"];
/// The three views, in the order the desk shows them (단타 · 스윙 · 중장기).
pub const INSIGHT_HORIZONS: [&str; 3] = ["INTRADAY", "SWING", "POSITION"];
/// A level slot left empty.
pub const NO_LEVEL: &str = "NONE";
/// Headline sentences at most.
pub const HEADLINE_MAX: usize = 2;
/// The agreements.
pub const AGREEMENTS: [&str; 3] = ["AGREE", "PARTIAL", "DISAGREE"];

/// `ai_insight.v1` (the prompt's 판단 1–7).
#[must_use]
pub fn insight_schema() -> Value {
    let pick = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["level", "reason"],
        "properties": {"level": {"type": "string"}, "reason": sentence_schema()}
    });
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["verdict_now", "confidence", "headline", "views", "scenario_proposal",
                     "bear_case", "event_risk", "watch_conditions", "bot_view", "agreement",
                     "agreement_note"],
        "properties": {
            "verdict_now": {"type": "string", "enum": INSIGHT_VERDICTS},
            "confidence": {"type": "string", "enum": ["HIGH", "MEDIUM", "LOW"]},
            "headline": sentences(),
            "views": {"type": "array", "items": {
                "type": "object",
                "additionalProperties": false,
                "required": ["horizon", "stance", "sentences", "entry", "stop", "target"],
                "properties": {
                    "horizon": {"type": "string", "enum": INSIGHT_HORIZONS},
                    "stance": {"type": "string", "enum": INSIGHT_STANCES},
                    "sentences": sentences(),
                    "entry": {"type": "string"},
                    "stop": {"type": "string"},
                    "target": {"type": "string"}
                }
            }},
            "scenario_proposal": {
                "type": "object",
                "additionalProperties": false,
                "required": ["horizon", "entry", "invalidation", "stop", "target1", "target2"],
                "properties": {
                    "horizon": {"type": "string", "enum": INSIGHT_HORIZONS},
                    "entry": pick.clone(),
                    "invalidation": pick.clone(),
                    "stop": pick.clone(),
                    "target1": pick.clone(),
                    "target2": pick
                }
            },
            "bear_case": sentences(),
            "event_risk": sentences(),
            "watch_conditions": sentences(),
            "bot_view": sentences(),
            "agreement": {"type": "string", "enum": AGREEMENTS},
            "agreement_note": sentence_schema()
        }
    })
}

/// One view (단타 · 스윙 · 중장기): its stance, why, and its levels as menu ids (`NONE` = none).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsightView {
    /// [`INSIGHT_HORIZONS`].
    pub horizon: String,
    /// [`INSIGHT_STANCES`].
    pub stance: String,
    /// The core reason (1–2 sentences).
    pub sentences: Vec<Sentence>,
    /// Entry level (menu id or [`NO_LEVEL`]).
    pub entry: String,
    /// Stop level.
    pub stop: String,
    /// Target level.
    pub target: String,
}

/// One level of the scenario proposal with why it was picked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelPick {
    /// A menu id or [`NO_LEVEL`].
    pub level: String,
    /// Why (empty for [`NO_LEVEL`]).
    pub reason: Sentence,
}

/// The scenario the insight proposes for its most favourable view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsightProposal {
    /// The view it is for.
    pub horizon: String,
    /// `E`.
    pub entry: LevelPick,
    /// `X` (may be [`NO_LEVEL`]).
    pub invalidation: LevelPick,
    /// `H`.
    pub stop: LevelPick,
    /// The first target.
    pub target1: LevelPick,
    /// The second target (may be [`NO_LEVEL`]).
    pub target2: LevelPick,
}

/// The proposal's slots, in price order from the top of the scenario (names as the checker
/// reports them).
pub const PROPOSAL_SLOTS: [&str; 5] = ["entry", "invalidation", "stop", "target1", "target2"];

impl InsightProposal {
    /// The pick of `slot` ([`PROPOSAL_SLOTS`]).
    #[must_use]
    pub fn pick(&self, slot: &str) -> Option<&LevelPick> {
        match slot {
            "entry" => Some(&self.entry),
            "invalidation" => Some(&self.invalidation),
            "stop" => Some(&self.stop),
            "target1" => Some(&self.target1),
            "target2" => Some(&self.target2),
            _ => None,
        }
    }

    fn pick_mut(&mut self, slot: &str) -> Option<&mut LevelPick> {
        match slot {
            "entry" => Some(&mut self.entry),
            "invalidation" => Some(&mut self.invalidation),
            "stop" => Some(&mut self.stop),
            "target1" => Some(&mut self.target1),
            "target2" => Some(&mut self.target2),
            _ => None,
        }
    }

    /// Every slot [`NO_LEVEL`] (an insight that avoids every view proposes none).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        PROPOSAL_SLOTS
            .iter()
            .filter_map(|s| self.pick(s))
            .all(|p| p.level == NO_LEVEL)
    }

    fn clear(&mut self) {
        for slot in PROPOSAL_SLOTS {
            if let Some(p) = self.pick_mut(slot) {
                p.level = NO_LEVEL.to_owned();
                p.reason.text.clear();
                p.reason.evidence.clear();
            }
        }
    }

    /// The proposal as a scenario adjustment for [`super::adjust::check`]: an empty slot keeps the
    /// scenario's own coordinate (`KEEP`).
    #[must_use]
    pub fn to_adjust(&self) -> ScenarioAdjust {
        let id = |p: &LevelPick| {
            if p.level == NO_LEVEL {
                "KEEP".to_owned()
            } else {
                p.level.clone()
            }
        };
        let targets: Vec<String> = [&self.target1, &self.target2]
            .iter()
            .filter(|p| p.level != NO_LEVEL)
            .map(|p| p.level.clone())
            .collect();
        ScenarioAdjust {
            entry: id(&self.entry),
            invalidation: id(&self.invalidation),
            stop: id(&self.stop),
            targets: if targets.is_empty() {
                vec!["KEEP".to_owned()]
            } else {
                targets
            },
            reason: self.entry.reason.clone(),
        }
    }
}

/// `ai_insight.v1` as answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Insight {
    /// [`INSIGHT_VERDICTS`].
    pub verdict_now: String,
    /// `HIGH` · `MEDIUM` · `LOW`.
    pub confidence: String,
    /// Why, 1–2 sentences.
    pub headline: Vec<Sentence>,
    /// One per horizon, in [`INSIGHT_HORIZONS`] order after the checker.
    pub views: Vec<InsightView>,
    /// The proposed scenario.
    pub scenario_proposal: InsightProposal,
    /// What makes it wrong (required).
    pub bear_case: Vec<Sentence>,
    /// Coming events that meet the holding period.
    pub event_risk: Vec<Sentence>,
    /// What to check before buying (required).
    pub watch_conditions: Vec<Sentence>,
    /// How the bot sees the name (required).
    pub bot_view: Vec<Sentence>,
    /// [`AGREEMENTS`].
    pub agreement: String,
    /// Where it agrees and differs.
    pub agreement_note: Sentence,
}

fn structural(at: &str, code: &str, detail: String) -> Failure {
    Failure {
        at: at.to_owned(),
        code: code.to_owned(),
        detail,
    }
}

/// `stop < invalidation ≤ entry < target1 < target2` over the prices present, or the first break
/// in words.
fn order_break(levels: &[(&str, Option<f64>)]) -> Option<String> {
    let at = |name: &str| {
        levels
            .iter()
            .find(|(n, _)| *n == name)
            .and_then(|(_, p)| *p)
    };
    let (e, x, h, t1, t2) = (
        at("entry"),
        at("invalidation"),
        at("stop"),
        at("target1").or_else(|| at("target")),
        at("target2"),
    );
    let pairs = [
        (h, e, "손절", "진입", true),
        (h, x, "손절", "무효선", true),
        (x, e, "무효선", "진입", false),
        (e, t1, "진입", "목표", true),
        (t1, t2, "목표 1", "목표 2", true),
    ];
    pairs.iter().find_map(|(lo, hi, lo_name, hi_name, strict)| {
        let (Some(lo), Some(hi)) = (lo, hi) else {
            return None;
        };
        let broken = if *strict { lo >= hi } else { lo > hi };
        broken.then(|| format!("{lo_name} {lo} 이 {hi_name} {hi} 보다 아래가 아님"))
    })
}

/// Parses and checks an insight against its facts (module doc, "The checker" + the insight's
/// contract: one view per horizon, menu ids or `NONE`, levels in order, a complete proposal).
/// An `AVOID` view's levels are cleared here (a note, not a failure).
///
/// # Errors
///
/// The text is not the schema's JSON.
pub fn check_insight(text: &str, facts: &Facts) -> Result<Checked<Insight>, String> {
    let mut answer: Insight =
        serde_json::from_str(text).map_err(|e| format!("{INSIGHT_SCHEMA}: {e}"))?;
    let registry = facts.registry();
    let mut failures = Vec::new();
    let mut notes = Vec::new();
    for (at, value, allowed) in [
        ("verdict_now", &answer.verdict_now, &INSIGHT_VERDICTS[..]),
        (
            "confidence",
            &answer.confidence,
            &["HIGH", "MEDIUM", "LOW"][..],
        ),
        ("agreement", &answer.agreement, &AGREEMENTS[..]),
    ] {
        if !allowed.contains(&value.as_str()) {
            failures.push(structural(at, "CODE_UNKNOWN", format!("{value:?}")));
        }
    }
    check_list("headline", &answer.headline, &registry, true, &mut failures);
    if answer.headline.len() > HEADLINE_MAX {
        failures.push(structural(
            "headline",
            "LIST_LONG",
            format!(
                "headline 은 {HEADLINE_MAX}문장까지 — {}문장",
                answer.headline.len()
            ),
        ));
    }
    // One view per horizon, in the desk's order; a repeat is dropped.
    let mut views = Vec::new();
    for horizon in INSIGHT_HORIZONS {
        let of: Vec<InsightView> = answer
            .views
            .iter()
            .filter(|v| v.horizon == horizon)
            .cloned()
            .collect();
        if of.len() > 1 {
            notes.push(format!(
                "VIEW_REPEAT_DROPPED: {horizon} {}개 중 첫째",
                of.len()
            ));
        }
        match of.into_iter().next() {
            Some(view) => views.push(view),
            None => failures.push(structural(
                &format!("views.{horizon}"),
                "VIEW_MISSING",
                format!("{horizon} 관점이 없음 — 단타·스윙·중장기 셋 모두"),
            )),
        }
    }
    answer.views = views;
    let price = |id: &str| facts.menu_item(id).map(|m| m.price);
    for view in &mut answer.views {
        let at = format!("views.{}", view.horizon);
        if !INSIGHT_STANCES.contains(&view.stance.as_str()) {
            failures.push(structural(
                &format!("{at}.stance"),
                "CODE_UNKNOWN",
                format!("{:?}", view.stance),
            ));
        }
        check_list(&at, &view.sentences, &registry, true, &mut failures);
        if view.stance == "AVOID"
            && [&view.entry, &view.stop, &view.target]
                .iter()
                .any(|l| l.as_str() != NO_LEVEL)
        {
            view.entry = NO_LEVEL.to_owned();
            view.stop = NO_LEVEL.to_owned();
            view.target = NO_LEVEL.to_owned();
            notes.push(format!("AVOID_LEVELS_CLEARED: {at}"));
        }
        let mut known = true;
        for (slot, id) in [
            ("entry", &view.entry),
            ("stop", &view.stop),
            ("target", &view.target),
        ] {
            if id != NO_LEVEL && price(id).is_none() {
                known = false;
                failures.push(structural(
                    &format!("{at}.{slot}"),
                    "MENU_ID_UNKNOWN",
                    format!("레벨 메뉴에 없는 id {id:?} (메뉴 id 또는 NONE)"),
                ));
            }
        }
        if known
            && let Some(why) = order_break(&[
                ("entry", price(&view.entry)),
                ("stop", price(&view.stop)),
                ("target", price(&view.target)),
            ])
        {
            failures.push(structural(&format!("{at}.levels"), "LEVEL_ORDER", why));
        }
    }
    let proposal = &mut answer.scenario_proposal;
    let mut known = true;
    for slot in PROPOSAL_SLOTS {
        let Some(pick) = proposal.pick_mut(slot) else {
            continue;
        };
        let at = format!("scenario_proposal.{slot}");
        if pick.level == NO_LEVEL {
            pick.reason.text.clear();
            pick.reason.evidence.clear();
            continue;
        }
        if price(&pick.level).is_none() {
            known = false;
            failures.push(structural(
                &at,
                "MENU_ID_UNKNOWN",
                format!("레벨 메뉴에 없는 id {:?} (메뉴 id 또는 NONE)", pick.level),
            ));
        }
        failures.extend(check_sentence(
            &format!("{at}.reason"),
            &pick.reason,
            &registry,
        ));
    }
    if !proposal.is_empty() {
        let missing: Vec<&str> = ["entry", "stop", "target1"]
            .into_iter()
            .filter(|s| proposal.pick(s).is_some_and(|p| p.level == NO_LEVEL))
            .collect();
        if !missing.is_empty() {
            failures.push(structural(
                "scenario_proposal",
                "PROPOSAL_INCOMPLETE",
                format!("진입·손절·목표 1 은 메뉴 id — 비어 있는 칸 {missing:?}"),
            ));
        } else if known {
            let levels: Vec<(&str, Option<f64>)> = PROPOSAL_SLOTS
                .iter()
                .map(|s| {
                    (
                        *s,
                        proposal
                            .pick(s)
                            .filter(|p| p.level != NO_LEVEL)
                            .and_then(|p| price(&p.level)),
                    )
                })
                .collect();
            if let Some(why) = order_break(&levels) {
                failures.push(structural("scenario_proposal.levels", "LEVEL_ORDER", why));
            }
        }
    }
    check_list(
        "bear_case",
        &answer.bear_case,
        &registry,
        true,
        &mut failures,
    );
    check_list(
        "event_risk",
        &answer.event_risk,
        &registry,
        false,
        &mut failures,
    );
    check_list(
        "watch_conditions",
        &answer.watch_conditions,
        &registry,
        true,
        &mut failures,
    );
    check_list("bot_view", &answer.bot_view, &registry, true, &mut failures);
    if !answer.agreement_note.text.trim().is_empty() {
        failures.extend(check_sentence(
            "agreement_note",
            &answer.agreement_note,
            &registry,
        ));
    }
    Ok(Checked {
        answer,
        failures,
        notes,
    })
}

/// The lists of an insight a failing sentence is dropped from (`name` as the checker names them).
fn insight_lists(a: &mut Insight) -> Vec<(String, &mut Vec<Sentence>)> {
    let mut out: Vec<(String, &mut Vec<Sentence>)> = vec![
        ("headline".to_owned(), &mut a.headline),
        ("bear_case".to_owned(), &mut a.bear_case),
        ("event_risk".to_owned(), &mut a.event_risk),
        ("watch_conditions".to_owned(), &mut a.watch_conditions),
        ("bot_view".to_owned(), &mut a.bot_view),
    ];
    for view in &mut a.views {
        out.push((format!("views.{}", view.horizon), &mut view.sentences));
    }
    out
}

/// An insight settled (as [`settle_candidate`]): a failing sentence dropped (a list's) or cleared
/// (a single one's) and named, a level outside the menu emptied, a view whose levels break their
/// order left without levels, an incomplete or disordered proposal emptied; `Err` when a
/// structural failure stands (a code outside its set, a missing view) or a required list — the
/// headline, every view, the bear case, the checks before entry, the bot's view — is left empty.
///
/// # Errors
///
/// `AI_CHECK_FAILED` with the failures.
pub fn settle_insight(mut checked: Checked<Insight>) -> Result<Checked<Insight>, String> {
    let mut dropped: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut fatal: Vec<Failure> = Vec::new();
    for f in std::mem::take(&mut checked.failures) {
        let sentence = SENTENCE_CODES.contains(&f.code.as_str())
            && (f.at.contains('[') || f.at.ends_with(".reason") || f.at == "agreement_note");
        let a = &mut checked.answer;
        match f.code.as_str() {
            _ if sentence => {
                dropped.insert(f.at.clone());
            }
            "MENU_ID_UNKNOWN" | "LEVEL_ORDER" => {
                let (head, slot) = f.at.rsplit_once('.').unwrap_or((f.at.as_str(), ""));
                if head == "scenario_proposal" {
                    if slot == "levels" {
                        a.scenario_proposal.clear();
                    } else if let Some(p) = a.scenario_proposal.pick_mut(slot) {
                        p.level = NO_LEVEL.to_owned();
                        p.reason.text.clear();
                        p.reason.evidence.clear();
                    }
                } else if let Some(view) = a
                    .views
                    .iter_mut()
                    .find(|v| head == format!("views.{}", v.horizon))
                {
                    match slot {
                        "entry" => view.entry = NO_LEVEL.to_owned(),
                        "stop" => view.stop = NO_LEVEL.to_owned(),
                        "target" => view.target = NO_LEVEL.to_owned(),
                        _ => {
                            view.entry = NO_LEVEL.to_owned();
                            view.stop = NO_LEVEL.to_owned();
                            view.target = NO_LEVEL.to_owned();
                        }
                    }
                }
                checked
                    .notes
                    .push(format!("LEVEL_CLEARED: {} {} {}", f.at, f.code, f.detail));
            }
            "PROPOSAL_INCOMPLETE" => {
                a.scenario_proposal.clear();
                checked
                    .notes
                    .push(format!("PROPOSAL_DROPPED: {}", f.detail));
            }
            "LIST_LONG" => checked.notes.push(format!("LIST_CUT: {}", f.at)),
            _ => fatal.push(f),
        }
    }
    if !fatal.is_empty() {
        return Err(format!(
            "AI_CHECK_FAILED: {}",
            words(&fatal.iter().collect::<Vec<_>>())
        ));
    }
    let a = &mut checked.answer;
    // A proposal left without its entry, stop or first target after the drops is no proposal.
    if !a.scenario_proposal.is_empty()
        && ["entry", "stop", "target1"].iter().any(|s| {
            a.scenario_proposal
                .pick(s)
                .is_some_and(|p| p.level == NO_LEVEL)
        })
    {
        a.scenario_proposal.clear();
        checked
            .notes
            .push("PROPOSAL_DROPPED: 진입·손절·목표 1 중 빈 칸".to_owned());
    }
    for (name, list) in insight_lists(a) {
        let mut i = 0usize;
        list.retain(|_| {
            let keep = !dropped.contains(&format!("{name}[{i}]"));
            i += 1;
            keep
        });
        list.truncate(if name == "headline" {
            HEADLINE_MAX
        } else {
            LIST_MAX
        });
    }
    for slot in PROPOSAL_SLOTS {
        if dropped.contains(&format!("scenario_proposal.{slot}.reason"))
            && let Some(p) = a.scenario_proposal.pick_mut(slot)
        {
            p.reason.text.clear();
            p.reason.evidence.clear();
        }
    }
    if dropped.contains("agreement_note") {
        a.agreement_note.text.clear();
        a.agreement_note.evidence.clear();
    }
    if !dropped.is_empty() {
        checked.notes.push(format!(
            "SENTENCES_DROPPED: {}",
            dropped.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    let empty: Vec<String> = insight_lists(a)
        .into_iter()
        .filter(|(name, list)| name != "event_risk" && list.is_empty())
        .map(|(name, _)| name)
        .collect();
    if !empty.is_empty() {
        return Err(format!(
            "AI_CHECK_FAILED: 검사 뒤 빈 칸 {}",
            empty.join(", ")
        ));
    }
    // The desk shows no setup code ([`name_setup_codes`]).
    let mut named = name_setup_codes(&mut a.agreement_note.text);
    for (_, list) in insight_lists(a) {
        for s in list.iter_mut() {
            named += name_setup_codes(&mut s.text);
        }
    }
    if named > 0 {
        checked.notes.push(format!("SETUP_CODES_NAMED: {named}"));
    }
    Ok(checked)
}

/// The instruction of the insight's second ask.
#[must_use]
pub fn insight_rewrite_instruction(failures: &[Failure]) -> String {
    let list: Vec<&Failure> = failures.iter().collect();
    format!(
        "검사기가 아래 칸을 거부했다. 같은 스키마로 답 전체를 다시 쓴다. 근거 id 는 묶음에 있는 것만 \
         evidence 칸에, 본문에는 쓰지 않는다. 원·달러·%·%p·배·주 숫자와 지수 수준은 인용한 근거의 \
         값 그대로만, 순매수·순매도·상승·하락은 근거 값의 부호대로 쓴다. \
         레벨은 레벨 메뉴 id 나 NONE 만, 손절 < 무효 ≤ 진입 < 목표 순서로. 단타·스윙·중장기 관점을 하나씩 \
         모두 쓴다.\n{}",
        words(&list)
    )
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

/// Failures the settle step repairs by cutting — a list past [`LIST_MAX`] keeps its first sentences,
/// a long one-liner its first characters — so they never cost a second ask by themselves
/// (OVERHAUL-1103 O-9: on 11-02 the most frequent first failure was a list of four to six
/// sentences, each a whole rewrite at the price of the first answer).
const CUT_NOT_REWRITTEN: [&str; 2] = ["LIST_LONG", "ONE_LINE_LONG"];

/// Whether a candidate answer's failures need the second ask: any failure the settle step does not
/// repair by cutting ([`CUT_NOT_REWRITTEN`]).
#[must_use]
pub fn worth_a_rewrite(failures: &[Failure]) -> bool {
    failures
        .iter()
        .any(|f| !CUT_NOT_REWRITTEN.contains(&f.code.as_str()))
}

/// The instruction of the second ask.
#[must_use]
pub fn rewrite_instruction(failures: &[Failure]) -> String {
    let list: Vec<&Failure> = failures.iter().collect();
    format!(
        "검사기가 아래 칸을 거부했다. 같은 스키마로 답 전체를 다시 쓴다. 근거 id 는 묶음에 있는 것만 \
         evidence 칸에, 본문에는 쓰지 않는다. 원·달러·%·%p·배·주 숫자와 지수 수준은 인용한 근거의 \
         값 그대로만, 순매수·순매도·상승·하락은 근거 값의 부호대로 쓴다. \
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
            closes: Vec::new(),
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

    fn labelled(id: &str, label: &str, value: f64, unit: Unit) -> Evidence {
        Evidence {
            label: label.into(),
            ..evidence(id, value, unit)
        }
    }

    fn level(id: &str, shown: &str, decimals: u32) -> Evidence {
        Evidence {
            value: EvidenceValue::Text(shown.into()),
            unit: Unit::Text,
            decimals: Some(decimals),
            display: shown.into(),
            ..evidence(id, 0.0, Unit::Text)
        }
    }

    /// A band's other bound, stated in the cited level's label, is sourced (11-01: most first
    /// answers of the first real runs failed on it); a number the label does not state still fails.
    #[test]
    fn a_band_bound_the_cited_label_states_is_sourced() {
        let ev = vec![labelled(
            "L08",
            "지지 구간 $193.61–$194.39 (상태 FLIPPED, 강도 7, 닿은 횟수 33)",
            194.39,
            Unit::Usd,
        )];
        let f = facts_of(ev, &[]);
        let reg = f.registry();
        let codes = |text: &str| -> Vec<String> {
            check_sentence("a", &s(text, &["L08"]), &reg)
                .into_iter()
                .map(|f| f.code)
                .collect()
        };
        assert!(codes("지지 띠 하단 $193.61 을 종가로 지켰다.").is_empty());
        assert!(codes("지지 띠 상단 $194.39 위에 있다.").is_empty());
        assert_eq!(codes("지지 띠 $190.00 을 지켰다."), vec!["NUMBER_MISMATCH"]);
    }

    /// OVERHAUL-1103 O-13: the PM schema names only the pass's finals — the decoder cannot return a
    /// blank or unknown symbol (Sonnet did, twice of two runs on 11-03).
    #[test]
    fn the_pm_schema_names_only_the_finals() {
        let keys = [
            ("017890".to_owned(), "PB_PULL".to_owned()),
            ("259960".to_owned(), "PB_REV".to_owned()),
            ("096770".to_owned(), "PB_PULL".to_owned()),
        ];
        let schema = pm_schema(&keys);
        let item = &schema["properties"]["ranked"]["items"]["properties"];
        assert_eq!(
            item["symbol"]["enum"],
            json!(["017890", "096770", "259960"])
        );
        assert_eq!(item["setup"]["enum"], json!(["PB_PULL", "PB_REV"]));
    }

    /// OVERHAUL-1103 O-9: a long list or one-liner alone is cut by the settle step, not sent back;
    /// any other failure beside it still costs the second ask.
    #[test]
    fn a_long_list_alone_is_cut_not_rewritten() {
        let f = |code: &str| Failure {
            at: "bear_case".into(),
            code: code.into(),
            detail: String::new(),
        };
        assert!(!worth_a_rewrite(&[]));
        assert!(!worth_a_rewrite(&[f("LIST_LONG"), f("ONE_LINE_LONG")]));
        assert!(worth_a_rewrite(&[f("LIST_LONG"), f("NUMBER_UNSOURCED")]));
        assert!(worth_a_rewrite(&[f("MENU_ID_UNKNOWN")]));
    }

    /// OVERHAUL-1103 O-9: the period a cited label names ("1주 수익률") is sourced although the
    /// item's value is a percent — 11-03 the checker read "1주" as a share count and sent every
    /// such answer back; a share count no cited label or value states still fails.
    #[test]
    fn a_period_the_cited_label_names_is_sourced() {
        let ev = vec![labelled("MKT-RET-W1", "1주 수익률", 16.8, Unit::Pct)];
        let f = facts_of(ev, &[]);
        let reg = f.registry();
        let codes = |text: &str| -> Vec<String> {
            check_sentence("a", &s(text, &["MKT-RET-W1"]), &reg)
                .into_iter()
                .map(|f| f.code)
                .collect()
        };
        assert!(codes("최근 1주 수익률이 16.8%로 급등한 직후다.").is_empty());
        assert_eq!(
            codes("1,000주를 넘게 받아야 한다."),
            vec!["NUMBER_UNSOURCED"]
        );
    }

    #[test]
    fn a_number_said_the_other_way_round_fails_the_sign_check() {
        let ev = vec![
            labelled(
                "FLOW-KOSPI-FOREIGN_CUM5_KRW",
                "KOSPI 외국인 5거래일 순매수",
                -281_100_000_000.0,
                Unit::Krw,
            ),
            labelled(
                "FLOW-KOSPI-INSTITUTION_CUM5_KRW",
                "KOSPI 기관 5거래일 순매수",
                2_536_300_000_000.0,
                Unit::Krw,
            ),
            labelled("STRIP-KOSPI-CHG", "KOSPI 등락률", -3.48, Unit::Pct),
            labelled("STRIP-VIX-CHG", "VIX 등락률", 12.91, Unit::Pct),
            labelled(
                "MACRO-US_RATE_UST_10Y",
                "미 국채 10년 금리",
                4.94,
                Unit::Pct,
            ),
        ];
        let f = facts_of(ev, &[]);
        let reg = f.registry();
        let codes = |text: &str, ids: &[&str]| -> Vec<String> {
            check_sentence("a", &s(text, ids), &reg)
                .into_iter()
                .map(|f| f.code)
                .collect()
        };
        let flow = ["FLOW-KOSPI-FOREIGN_CUM5_KRW"];
        let kospi = ["STRIP-KOSPI-CHG"];
        // Pass: the sign the value has.
        for (text, ids) in [
            ("외국인이 5거래일 동안 2,811억원을 순매도했다.", &flow[..]),
            ("외국인이 5거래일 동안 2,811억원을 팔았다.", &flow[..]),
            ("코스피가 3.48% 내렸다.", &kospi[..]),
            ("코스피가 −3.48%로 마감했다.", &kospi[..]),
            ("외국인이 계속 팔았다.", &flow[..]),
            (
                "코스피는 3.48% 내렸고 VIX 는 12.91% 올랐다.",
                &["STRIP-KOSPI-CHG", "STRIP-VIX-CHG"][..],
            ),
            (
                "외국인은 순매도, 기관은 순매수다.",
                &[
                    "FLOW-KOSPI-FOREIGN_CUM5_KRW",
                    "FLOW-KOSPI-INSTITUTION_CUM5_KRW",
                ][..],
            ),
            // A hedge or a condition is no claim of the cited move's way.
            (
                "VIX 가 뛰어 하락 대비 수요가 커졌다.",
                &["STRIP-VIX-CHG"][..],
            ),
            ("코스피가 더 상승하면 추격 매수가 붙는다.", &kospi[..]),
            // A level reached is no move; a level is no signed move.
            (
                "미 10년물 금리가 4.94%로 내려왔다.",
                &["MACRO-US_RATE_UST_10Y"][..],
            ),
            ("미 10년물 금리가 내렸다.", &["MACRO-US_RATE_UST_10Y"][..]),
        ] {
            assert!(
                codes(text, ids).is_empty(),
                "{text}: {:?}",
                codes(text, ids)
            );
        }
        // Fail: the other way round, by the word after, the sign, or the words alone.
        for (text, ids) in [
            ("외국인이 5거래일 동안 2,811억원을 순매수했다.", &flow[..]),
            ("외국인이 2,811억원을 사들였다.", &flow[..]),
            ("코스피가 3.48% 올랐다.", &kospi[..]),
            ("코스피가 +3.48%로 마감했다.", &kospi[..]),
            ("외국인이 순매수로 돌아섰다.", &flow[..]),
            ("코스피가 크게 올랐다.", &kospi[..]),
        ] {
            assert_eq!(codes(text, ids), vec!["NUMBER_SIGN"], "{text}");
        }
    }

    #[test]
    fn a_bare_number_beside_a_cited_index_level_must_be_that_level() {
        let ev = vec![
            level("MKT-KR_VKOSPI", "52.32", 2),
            level("MKT-KR_TREND", "5,730.74", 2),
            labelled("MKT-KR_VKOSPI-PCTL", "VKOSPI 백분위", 49.0, Unit::Pct),
            Evidence {
                display: "13".into(),
                value: EvidenceValue::Text("13".into()),
                unit: Unit::Text,
                decimals: None,
                ..evidence("OPT-K200-PC-OI-RANK", 0.0, Unit::Text)
            },
            evidence("Q-FROM-HIGH", -51.4, Unit::Pct),
        ];
        let f = facts_of(ev, &[]);
        let reg = f.registry();
        let codes = |text: &str, ids: &[&str]| -> Vec<String> {
            check_sentence("a", &s(text, ids), &reg)
                .into_iter()
                .map(|f| f.code)
                .collect()
        };
        let vk = ["MKT-KR_VKOSPI", "MKT-KR_VKOSPI-PCTL"];
        for (text, ids) in [
            ("VKOSPI 가 52.32 로 1년 중 49% 자리다.", &vk[..]),
            ("VKOSPI 가 52.3 으로 높다.", &vk[..]),
            ("VKOSPI 가 52 를 넘었다.", &vk[..]),
            (
                "코스피 5,730.74 는 S&P 500 보다 약하다.",
                &["MKT-KR_TREND"][..],
            ),
            (
                "코스피 5,731 근처, 코스피200 옵션 만기 전이다.",
                &["MKT-KR_TREND"][..],
            ),
            ("08:30 ET 발표 전 VKOSPI 52.32 다.", &vk[..]),
            (
                "VKOSPI 52.32 · 순위는 13 이다.",
                &["MKT-KR_VKOSPI", "OPT-K200-PC-OI-RANK"][..],
            ),
            // No level cited: a bare number stays words.
            (
                "고점 대비 51.4% 눌렸고 1.5 ATR 아래다.",
                &["Q-FROM-HIGH"][..],
            ),
        ] {
            assert!(
                codes(text, ids).is_empty(),
                "{text}: {:?}",
                codes(text, ids)
            );
        }
        for (text, ids) in [
            ("VKOSPI 가 51.42 로 높다.", &vk[..]),
            ("코스피가 5,700 에 있다.", &["MKT-KR_TREND"][..]),
            ("코스피 5,730 이다.", &["MKT-KR_TREND"][..]),
        ] {
            assert_eq!(codes(text, ids), vec!["INDEX_LEVEL_MISMATCH"], "{text}");
        }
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

    /// OVERHAUL-1103 O-17: with an earnings event in the window the review must carry an
    /// earnings view citing the earnings block; a missing or unsourced view is dropped on settle and
    /// the review kept; out of the window nothing is asked. The kept view maps to the runner
    /// file's (`NO_EVENT` = none).
    #[test]
    fn an_earnings_view_is_required_in_the_window_and_dropped_when_it_fails() {
        let mut window = evidence(super::super::facts::EARNINGS_WINDOW_ID, 0.0, Unit::Text);
        window.value = EvidenceValue::Text("창 안 — 진입 창 안".into());
        window.display = "창 안 — 진입 창 안".into();
        let next = evidence("ERN-NEXT", 0.0, Unit::Text);
        let f = facts_of(
            vec![evidence("TRD-E", 17_520.0, Unit::Krw), window, next],
            &["L01"],
        );
        // No view: a failure, settled away with the review kept.
        let checked = check_candidate(&review("FINAL", 1, "HIGH").to_string(), &f).expect("parse");
        assert!(
            checked
                .failures
                .iter()
                .any(|x| x.code == "EARNINGS_VIEW_MISSING"),
            "{:?}",
            checked.failures
        );
        let settled = settle_candidate(checked).expect("settles");
        assert!(settled.answer.earnings_view.is_none());
        assert!(
            settled
                .notes
                .iter()
                .any(|n| n.starts_with("EARNINGS_VIEW_DROPPED"))
        );
        // A view citing an id outside the earnings block: unsourced.
        let mut bad = review("FINAL", 1, "HIGH");
        bad["earnings_view"] = json!({"expect": "BEAT", "reaction": "UP", "confidence": "MID",
                                      "reasons": ["TRD-E"], "event_date": "2026-11-03"});
        let checked = check_candidate(&bad.to_string(), &f).expect("parse");
        assert!(
            checked
                .failures
                .iter()
                .any(|x| x.code == "EARNINGS_VIEW_UNSOURCED")
        );
        // A sourced view passes and maps to the runner file's.
        let mut good = review("FINAL", 1, "HIGH");
        good["earnings_view"] = json!({"expect": "BEAT", "reaction": "UP", "confidence": "MID",
                                       "reasons": ["ERN-NEXT"], "event_date": "2026-11-03"});
        let checked = check_candidate(&good.to_string(), &f).expect("parse");
        assert!(checked.failures.is_empty(), "{:?}", checked.failures);
        let view = checked
            .answer
            .earnings_view
            .as_ref()
            .and_then(EarningsViewAnswer::view)
            .expect("a view");
        assert!(view.admits());
        assert_eq!(view.event_date.as_deref(), Some("2026-11-03"));
        // Out of the window: nothing asked; NO_EVENT maps to none.
        let plain = facts_of(vec![evidence("TRD-E", 17_520.0, Unit::Krw)], &["L01"]);
        let mut none = review("FINAL", 1, "HIGH");
        none["earnings_view"] = json!({"expect": "NO_EVENT", "reaction": "NO_EVENT",
                                       "confidence": "LOW", "reasons": [], "event_date": ""});
        let checked = check_candidate(&none.to_string(), &plain).expect("parse");
        assert!(checked.failures.is_empty(), "{:?}", checked.failures);
        assert!(
            checked
                .answer
                .earnings_view
                .as_ref()
                .and_then(EarningsViewAnswer::view)
                .is_none()
        );
        // The schema asks for it.
        assert!(
            candidate_schema()["required"]
                .as_array()
                .expect("required")
                .iter()
                .any(|key| key == "earnings_view")
        );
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

    /// Every `$ref` of a schema names one of its own `$defs`, and the candidate schema defines the
    /// sentence once (the API compiles a grammar of it; inline it was too large, 11-01).
    #[test]
    fn every_reference_resolves_in_its_schema() {
        fn refs(v: &Value, out: &mut Vec<String>) {
            match v {
                Value::Object(map) => {
                    if let Some(Value::String(target)) = map.get("$ref") {
                        out.push(target.clone());
                    }
                    map.values().for_each(|v| refs(v, out));
                }
                Value::Array(items) => items.iter().for_each(|v| refs(v, out)),
                _ => {}
            }
        }
        for schema in [
            candidate_schema(),
            market_schema(),
            pm_schema(&[("005930".to_owned(), "PB_PULL".to_owned())]),
            insight_schema(),
        ] {
            let mut found = Vec::new();
            refs(&schema, &mut found);
            for target in found {
                let name = target.strip_prefix("#/$defs/").expect("a local definition");
                assert!(schema["$defs"][name].is_object(), "{target} in {schema}");
            }
        }
        let text = candidate_schema().to_string();
        assert_eq!(text.matches("\"evidence\":{").count(), 1, "{text}");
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
        for schema in [
            candidate_schema(),
            market_schema(),
            pm_schema(&[("005930".to_owned(), "PB_PULL".to_owned())]),
            insight_schema(),
        ] {
            assert!(closed(&schema), "{schema}");
        }
    }

    /// The menu of a recorded insight: L01 120 (target) · L02 110 (resistance) · L03 100 (entry)
    /// · L04 96 (invalidation) · L05 92 (stop).
    fn insight_facts() -> Facts {
        let mut f = facts_of(
            vec![
                evidence("TRD-E", 100.0, Unit::Krw),
                evidence("Q-FROM-HIGH", -40.0, Unit::Pct),
                evidence("FLOW-FOREIGN-D5", -213_400_000_000.0, Unit::Krw),
            ],
            &[],
        );
        f.menu = [
            ("L01", 120.0),
            ("L02", 110.0),
            ("L03", 100.0),
            ("L04", 96.0),
            ("L05", 92.0),
        ]
        .iter()
        .map(|(id, price)| facts::MenuItem {
            id: (*id).to_owned(),
            kind: "SUPPORT_BAND",
            label: "지지".into(),
            price: *price,
            band: None,
        })
        .collect();
        f
    }

    /// A recorded answer as the model returns it (structured output, no network).
    fn recorded_insight() -> Value {
        let line = |text: &str, ids: &[&str]| json!({"text": text, "evidence": ids});
        let pick =
            |level: &str, why: &str| json!({"level": level, "reason": line(why, &["TRD-E"])});
        json!({
            "verdict_now": "WAIT",
            "confidence": "MEDIUM",
            "headline": [line("고점 대비 40% 눌렸지만 외국인이 5거래일 동안 2,134억원을 팔았다.", &["Q-FROM-HIGH", "FLOW-FOREIGN-D5"])],
            "views": [
                {"horizon": "POSITION", "stance": "SPLIT_BUY", "sentences": [line("고점 대비 40% 눌린 자리라 나눠 산다.", &["Q-FROM-HIGH"])],
                 "entry": "L03", "stop": "L05", "target": "L01"},
                {"horizon": "INTRADAY", "stance": "AVOID", "sentences": [line("오늘 매도가 이어진다.", &["FLOW-FOREIGN-D5"])],
                 "entry": "L03", "stop": "NONE", "target": "NONE"},
                {"horizon": "SWING", "stance": "WAIT", "sentences": [line("진입가는 100원이다.", &["TRD-E"])],
                 "entry": "L03", "stop": "L05", "target": "L02"}
            ],
            "scenario_proposal": {"horizon": "SWING", "entry": pick("L03", "진입가는 100원이다."),
                "invalidation": pick("L04", "지지 아래가 무효다."), "stop": pick("L05", "구조 아래에 여유를 둔다."),
                "target1": pick("L02", "첫 저항까지 간다."), "target2": {"level": "NONE", "reason": line("", &[])}},
            "bear_case": [line("외국인 매도가 이어지면 지지가 깨진다.", &["FLOW-FOREIGN-D5"])],
            "event_risk": [],
            "watch_conditions": [line("지지에서 거래량이 줄며 버티는지 본다.", &["TRD-E"])],
            "bot_view": [line("봇은 이 종목을 눌림 매수 후보로 본다.", &["TRD-E"])],
            "agreement": "PARTIAL",
            "agreement_note": line("봇은 지금 자리를 보지만 매도 압력을 더 기다린다.", &["FLOW-FOREIGN-D5"])
        })
    }

    #[test]
    fn a_recorded_insight_parses_checks_and_settles() {
        let f = insight_facts();
        let checked = check_insight(&recorded_insight().to_string(), &f).expect("parse");
        assert!(checked.failures.is_empty(), "{:?}", checked.failures);
        // The views come back in the desk's order; an AVOID view loses its levels.
        let horizons: Vec<&str> = checked
            .answer
            .views
            .iter()
            .map(|v| v.horizon.as_str())
            .collect();
        assert_eq!(horizons, INSIGHT_HORIZONS);
        assert_eq!(checked.answer.views[0].entry, NO_LEVEL);
        assert!(
            checked
                .notes
                .iter()
                .any(|n| n.starts_with("AVOID_LEVELS_CLEARED"))
        );
        let settled = settle_insight(checked).expect("settles");
        assert!(!settled.answer.scenario_proposal.is_empty());
        // The proposal as an adjustment: an empty slot keeps the scenario's own.
        let adjust = settled.answer.scenario_proposal.to_adjust();
        assert_eq!(adjust.targets, vec!["L02"]);
        assert_eq!(adjust.invalidation, "L04");
    }

    #[test]
    fn the_insight_contract_is_held() {
        let f = insight_facts();
        let codes = |answer: &Value| -> Vec<(String, String)> {
            check_insight(&answer.to_string(), &f)
                .expect("parse")
                .failures
                .into_iter()
                .map(|x| (x.at, x.code))
                .collect()
        };
        // A missing view fails the answer, also after settle.
        let mut missing = recorded_insight();
        missing["views"].as_array_mut().expect("views").remove(1);
        assert!(codes(&missing).contains(&("views.INTRADAY".into(), "VIEW_MISSING".into())));
        assert!(settle_insight(check_insight(&missing.to_string(), &f).expect("p")).is_err());
        // A level outside the menu is emptied on settle; the view stays.
        let mut unknown = recorded_insight();
        unknown["views"][2]["target"] = json!("L99");
        assert!(codes(&unknown).contains(&("views.SWING.target".into(), "MENU_ID_UNKNOWN".into())));
        let settled =
            settle_insight(check_insight(&unknown.to_string(), &f).expect("p")).expect("s");
        let swing = settled
            .answer
            .views
            .iter()
            .find(|v| v.horizon == "SWING")
            .expect("swing");
        assert_eq!(
            (swing.entry.as_str(), swing.target.as_str()),
            ("L03", NO_LEVEL)
        );
        // A stop above the entry breaks the order: the view loses its levels.
        let mut order = recorded_insight();
        order["views"][2]["stop"] = json!("L02");
        assert!(codes(&order).contains(&("views.SWING.levels".into(), "LEVEL_ORDER".into())));
        // A proposal without a stop is dropped, not the answer.
        let mut open = recorded_insight();
        open["scenario_proposal"]["stop"] =
            json!({"level": "NONE", "reason": {"text": "", "evidence": []}});
        assert!(codes(&open).contains(&("scenario_proposal".into(), "PROPOSAL_INCOMPLETE".into())));
        let settled = settle_insight(check_insight(&open.to_string(), &f).expect("p")).expect("s");
        assert!(settled.answer.scenario_proposal.is_empty());
        // A sentence with a number no cited fact holds is dropped; the list it empties fails it.
        let mut number = recorded_insight();
        number["bear_case"] =
            json!([{"text": "외국인이 9,999억원을 팔았다.", "evidence": ["FLOW-FOREIGN-D5"]}]);
        assert!(codes(&number).contains(&("bear_case[0]".into(), "NUMBER_MISMATCH".into())));
        assert!(settle_insight(check_insight(&number.to_string(), &f).expect("p")).is_err());
        // An id in the prose and an unregistered id are sentence failures.
        let mut ids = recorded_insight();
        ids["watch_conditions"] = json!([
            {"text": "L03 에서 산다.", "evidence": ["TRD-E"]},
            {"text": "거래량을 본다.", "evidence": ["NOPE"]},
            {"text": "수급을 본다.", "evidence": ["FLOW-FOREIGN-D5"]}
        ]);
        let found = codes(&ids);
        assert!(found.contains(&("watch_conditions[0]".into(), "ID_IN_TEXT".into())));
        assert!(found.contains(&("watch_conditions[1]".into(), "EVIDENCE_UNREGISTERED".into())));
        let settled = settle_insight(check_insight(&ids.to_string(), &f).expect("p")).expect("s");
        assert_eq!(settled.answer.watch_conditions.len(), 1);
        assert!(check_insight("{}", &f).is_err());
    }

    /// Lead 2026-11-03: the KR market read of 11-03 carried raw setup codes in its words — a
    /// parenthesis of codes goes, a bare code becomes its short name, any other run stays.
    #[test]
    fn a_setup_code_in_the_words_is_taken_out() {
        let mut text =
            "돌파 추격(PB_BRK)은 피하고 지지 띠 분할 매수(PB_PULL)와 이탈 실패 회복(PB_REV)만 남긴다"
                .to_owned();
        assert_eq!(name_setup_codes(&mut text), 3);
        assert_eq!(
            text,
            "돌파 추격은 피하고 지지 띠 분할 매수와 이탈 실패 회복만 남긴다"
        );
        let mut bare = "PB_BRK_PB 우선, PB_BRK 는 뒤 (PB_PULL·PB_REV) 끝".to_owned();
        assert_eq!(name_setup_codes(&mut bare), 4);
        assert_eq!(bare, "돌파 뒤 첫 눌림 우선, 돌파 직전 매수 는 뒤 끝");
        let kept = "VKOSPI(MKT_X) 와 깨진 저항의 재확인(리테스트) S04_SWING";
        let mut other = kept.to_owned();
        assert_eq!(name_setup_codes(&mut other), 0);
        assert_eq!(other, kept);
    }

    /// The settled market read the desk shows holds no setup code; the note counts them.
    #[test]
    fn a_settled_market_read_names_its_setups() {
        let s = |text: &str| Sentence {
            text: text.into(),
            evidence: vec!["MKT-KR_VKOSPI".into()],
        };
        let read = MarketRead {
            regime: "RISK_OFF".into(),
            direction: vec![s(
                "돌파 추격(PB_BRK)은 피하고 지지 띠 분할 매수(PB_PULL)와 이탈 실패 회복(PB_REV)만 남긴다",
            )],
            sentiment: vec![s("공포가 크다")],
            risk_perception: vec![s("위험 회피")],
            flows: Vec::new(),
            volatility_expectation: vec![s("변동성이 높다")],
            favored_setups: vec![SetupView {
                setup: "PB_PULL".into(),
                sentence: s("PB_PULL 은 지지에서 산다"),
            }],
            disfavored_setups: Vec::new(),
            key_risks: Vec::new(),
            summary: vec![s("PB_REV 만 본다")],
        };
        let settled = settle_market(Checked {
            answer: read,
            failures: Vec::new(),
            notes: Vec::new(),
        })
        .expect("settled");
        let a = &settled.answer;
        assert_eq!(
            a.direction[0].text,
            "돌파 추격은 피하고 지지 띠 분할 매수와 이탈 실패 회복만 남긴다"
        );
        assert_eq!(
            a.favored_setups[0].sentence.text,
            "눌림 매수 은 지지에서 산다"
        );
        assert_eq!(
            a.favored_setups[0].setup, "PB_PULL",
            "the code field stays a code"
        );
        assert_eq!(a.summary[0].text, "스프링·실패한 이탈의 회복(반전) 만 본다");
        assert!(
            settled.notes.contains(&"SETUP_CODES_NAMED: 5".to_owned()),
            "{:?}",
            settled.notes
        );
    }
}
