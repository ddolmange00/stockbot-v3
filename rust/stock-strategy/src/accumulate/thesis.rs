//! `STRATEGY.md` §7-2 청산 사유 ① 논지 무효화 — 대표님 확정 2026-09-27:
//!
//! `thesis_invalidation` = (a §7-1 ⑤ block disclosure in the latest
//! [`BLOCK_WINDOW_DAYS`] days) ∨ (condition ① financials or ③ catalyst not met
//! on the current data).
//!
//! * **Block disclosures** — the five block categories of
//!   `stockbot/markets/kr/signals/dart_disclosure.py` (`_SEVERITY_CATEGORIES`
//!   at severity ≤ −70, the `block_threshold`): 감사의견 거절·부적정·한정,
//!   횡령·배임, 상장폐지·관리종목, 부도·회생·파산, 거래정지·매매정지 —
//!   matched on the title as the legacy matches it. A trading halt whose title
//!   also names a reversal (해제·해소·철회·취소·거래재개) is neutralised; the
//!   other four never are (`_NON_REVERSIBLE_CATEGORIES`). The window is the
//!   legacy's `max_age_days` 90 (`DartSeverityParams`).
//! * **Turning not met** — a candidate arms only on grade A (all four met), so
//!   ① or ③ not met on the latest data is the turn. It is read from the same
//!   evaluation the grade is.
//! * **Not invalidated** is stated only when ① and ③ are met **and** the
//!   disclosure feed holds every filing of the 90 days through the last
//!   trading day before the decision. Anything else — a feed missing or short,
//!   ① or ③ unknown — is not decided: stale or partial data never reads as an
//!   intact thesis.

use chrono::{Days, NaiveDate};
use serde::Serialize;

use stock_domain::quality::Quality;

use super::{DecisionDay, Evaluation, Feed, HiddenGemInputs, Input, Verdict, covers, rank};

/// The block list's look-back (`DartSeverityParams.max_age_days`).
pub const BLOCK_WINDOW_DAYS: u64 = 90;

/// One disclosure title, as filed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disclosure {
    pub date: NaiveDate,
    pub title: String,
    /// The filing id (DART `rcept_no`).
    pub filing: String,
}

/// `(category, keywords)` of the five block categories, the legacy's order.
pub const BLOCK_CATEGORIES: [(&str, &[&str]); 5] = [
    (
        "audit_rejection",
        &[
            "감사의견 거절",
            "감사의견거절",
            "감사의견 부적정",
            "감사의견부적정",
            "감사의견한정",
            "감사의견 한정",
        ],
    ),
    ("embezzlement", &["횡령", "배임", "횡령·배임", "횡령ㆍ배임"]),
    (
        "delisting",
        &[
            "상장폐지",
            "상장 폐지",
            "상폐",
            "관리종목지정",
            "관리종목 지정",
        ],
    ),
    (
        "bankruptcy",
        &["부도", "회생절차", "회생개시", "파산", "기업회생"],
    ),
    ("trading_halt", &["거래정지", "매매정지"]),
];
/// Terms that neutralise a reversible (trading-halt) title (`_REVERSAL_TERMS`).
pub const REVERSAL_TERMS: [&str; 5] = ["해제", "해소", "철회", "취소", "거래재개"];

/// The block category of a title, when it is one.
pub fn block_category(title: &str) -> Option<&'static str> {
    let text = title.trim();
    let matched: Vec<&'static str> = BLOCK_CATEGORIES
        .iter()
        .filter(|(_, keywords)| keywords.iter().any(|k| text.contains(k)))
        .map(|(category, _)| *category)
        .collect();
    if let Some(category) = matched.iter().find(|c| **c != "trading_halt") {
        return Some(category);
    }
    if matched.contains(&"trading_halt") && !REVERSAL_TERMS.iter().any(|t| text.contains(t)) {
        return Some("trading_halt");
    }
    None
}

/// The verdict and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Thesis {
    /// `Some(true)` invalidated, `Some(false)` intact, `None` not decided.
    pub invalidated: Option<bool>,
    /// `BLOCK_EVENT` | `FINANCIALS_NOT_MET` | `CATALYST_NOT_MET` | `INTACT` |
    /// `UNDECIDED`.
    pub reason: &'static str,
    /// Why, in words (the block filing, or what is unknown).
    pub notes: Vec<String>,
    /// The worst quality among the inputs read (the evaluation's and the
    /// disclosure feed's).
    pub quality: Quality,
}

/// The thesis on `day`, from the inputs and their evaluation.
pub fn thesis(inputs: &HiddenGemInputs, evaluation: &Evaluation, day: DecisionDay) -> Thesis {
    let window = day.date.checked_sub_days(Days::new(BLOCK_WINDOW_DAYS));
    let mut notes = Vec::new();
    let quality = match &inputs.disclosures {
        Input::Present(feed) if rank(feed.quality) > rank(evaluation.input_quality) => feed.quality,
        _ => evaluation.input_quality,
    };
    let feed: Option<&Feed<Disclosure>> = match &inputs.disclosures {
        Input::Present(feed) => Some(feed),
        other => {
            notes.push(format!("공시 목록: {}", other.why()));
            None
        }
    };
    if let (Some(feed), Some(start)) = (feed, window) {
        let blocks: Vec<String> = feed
            .records
            .iter()
            .filter(|d| d.date >= start && d.date < day.date)
            .filter_map(|d| {
                block_category(&d.title)
                    .map(|c| format!("{} {} ({c}, {})", d.date, d.title, d.filing))
            })
            .collect();
        if !blocks.is_empty() {
            return Thesis {
                invalidated: Some(true),
                reason: "BLOCK_EVENT",
                notes: blocks,
                quality,
            };
        }
    }
    if evaluation.quality_condition.verdict == Verdict::NotMet {
        return Thesis {
            invalidated: Some(true),
            reason: "FINANCIALS_NOT_MET",
            notes: evaluation.quality_condition.notes.clone(),
            quality,
        };
    }
    if evaluation.catalyst.verdict == Verdict::NotMet {
        return Thesis {
            invalidated: Some(true),
            reason: "CATALYST_NOT_MET",
            notes: evaluation.catalyst.notes.clone(),
            quality,
        };
    }
    let complete = feed.is_some_and(|feed| covers(feed, window, day));
    if let Some(feed) = feed
        && !complete
    {
        notes.push(format!(
            "공시 목록이 {} ~ {} 만 빠짐없이 가짐 — 90일을 덮지 못함",
            feed.complete_from, feed.complete_through
        ));
    }
    if complete
        && evaluation.quality_condition.verdict == Verdict::Met
        && evaluation.catalyst.verdict == Verdict::Met
    {
        return Thesis {
            invalidated: Some(false),
            reason: "INTACT",
            notes,
            quality,
        };
    }
    for (part, reading) in [
        ("① 재무", &evaluation.quality_condition),
        ("③ 촉매", &evaluation.catalyst),
    ] {
        if reading.verdict == Verdict::Unknown {
            notes.push(format!("{part} 판정 불가"));
        }
    }
    Thesis {
        invalidated: None,
        reason: "UNDECIDED",
        notes,
        quality,
    }
}
