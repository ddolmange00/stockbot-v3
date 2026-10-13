//! The report checker (`plan/impl/COMPANY-REPORT.md` §3-2): every sentence the LLM wrote, held
//! against the bundle it was given. Deterministic, no clock, no network.
//!
//! A sentence gets one code — the first rule it breaks, in the order of [`CheckCode`] below — and
//! every failure in `details`:
//!
//! 1. `UNAVAILABLE` ('확인 불가 — needs'): any number is `UNAVAILABLE_WITH_NUMBER`; it needs no
//!    evidence.
//! 2. No evidence id: `EVIDENCE_MISSING`.
//! 3. An id the bundle does not register (a context `L` id included): `EVIDENCE_UNREGISTERED`.
//! 4. A number without a unit or counter: `NUMBER_UNITLESS`.
//! 5. A number whose family no cited numeric evidence has: `NUMBER_UNSOURCED`; one whose family is
//!    cited but no cited value rounds to it: `NUMBER_MISMATCH`. A days number (`45일`) is checked
//!    only when a cited value is in days — otherwise `N일` is a period.
//! 6. Only grade-C evidence cited and none of the attribution forms: `ATTRIBUTION`.

use std::collections::BTreeMap;

use super::contract::{
    Bundle, Check, CheckCode, CheckSummary, DraftSentence, Evidence, Grade, Kind,
};
use super::numbers::{Family, family_of, mentions};

/// The forms that say who claims a grade-C statement (ValueUp verifier-0.2.0, extended).
pub const ATTRIBUTION_FORMS: [&str; 14] = [
    "에 따르면",
    "에 의하면",
    "라고",
    "고 밝혔",
    "밝혔다",
    "밝혔으며",
    "밝힌다",
    "주장",
    "측은",
    "보도했",
    "보도한다",
    "인용",
    "의견",
    "전했다",
];

/// The check of one sentence against the bundle's evidence.
pub fn check_sentence(sentence: &DraftSentence, registry: &BTreeMap<&str, &Evidence>) -> Check {
    let found = mentions(&sentence.text);
    if sentence.kind == Kind::Unavailable {
        return if found.is_empty() {
            pass()
        } else {
            Check {
                code: CheckCode::UnavailableWithNumber,
                details: found
                    .iter()
                    .map(|m| format!("'확인 불가' 문장에 숫자: {}", m.raw))
                    .collect(),
            }
        };
    }
    let mut failures: Vec<(CheckCode, String)> = Vec::new();
    if sentence.evidence_ids.is_empty() {
        failures.push((CheckCode::EvidenceMissing, "근거 id 없음".to_owned()));
    }
    let mut cited: Vec<&Evidence> = Vec::new();
    for id in &sentence.evidence_ids {
        match registry.get(id.as_str()) {
            Some(evidence) => cited.push(evidence),
            None => failures.push((
                CheckCode::EvidenceUnregistered,
                format!("묶음에 없는 근거 id: {id}"),
            )),
        }
    }
    let cites_days = cited
        .iter()
        .any(|e| e.number().is_some() && family_of(e.unit) == Some(Family::Days));
    for mention in &found {
        let Some(family) = mention.family else {
            failures.push((
                CheckCode::NumberUnitless,
                format!("단위 없는 숫자: {}", mention.raw),
            ));
            continue;
        };
        if family == Family::Days && !cites_days {
            continue;
        }
        let values: Vec<f64> = cited
            .iter()
            .filter(|e| family_of(e.unit) == Some(family))
            .filter_map(|e| e.number())
            .collect();
        if values.is_empty() {
            failures.push((
                CheckCode::NumberUnsourced,
                format!("'{}'와 같은 단위의 값이 인용 근거에 없음", mention.raw),
            ));
        } else if !values.iter().any(|value| mention.matches(*value)) {
            failures.push((
                CheckCode::NumberMismatch,
                format!("'{}'와 일치하는 값이 인용 근거에 없음", mention.raw),
            ));
        }
    }
    if !cited.is_empty()
        && cited.iter().all(|e| e.grade == Grade::C)
        && !ATTRIBUTION_FORMS
            .iter()
            .any(|form| sentence.text.contains(form))
    {
        failures.push((
            CheckCode::Attribution,
            "C 등급 출처만 인용한 문장은 발화 주체를 밝혀야 함".to_owned(),
        ));
    }
    match failures.iter().map(|(code, _)| *code).min() {
        None => pass(),
        Some(code) => Check {
            code,
            details: failures.into_iter().map(|(_, detail)| detail).collect(),
        },
    }
}

fn pass() -> Check {
    Check {
        code: CheckCode::Pass,
        details: Vec::new(),
    }
}

/// Every sentence of a draft checked against `bundle`, in order.
pub fn check_draft(sentences: &[DraftSentence], bundle: &Bundle) -> Vec<Check> {
    let registry = bundle.registry();
    sentences
        .iter()
        .map(|sentence| check_sentence(sentence, &registry))
        .collect()
}

/// The report's summary of its sentences' checks.
pub fn summarize<'a>(checks: impl IntoIterator<Item = (&'a Check, bool)>) -> CheckSummary {
    let mut summary = CheckSummary::default();
    for (check, rewritten) in checks {
        summary.sentences += 1;
        summary.rewritten += u32::from(rewritten);
        if check.code == CheckCode::Pass {
            summary.passed += 1;
        } else {
            summary.failed += 1;
        }
        *summary
            .codes
            .entry(check.code.code().to_owned())
            .or_default() += 1;
    }
    summary.status = if summary.failed == 0 {
        "PASS"
    } else {
        "PARTIAL"
    }
    .to_owned();
    summary
}
