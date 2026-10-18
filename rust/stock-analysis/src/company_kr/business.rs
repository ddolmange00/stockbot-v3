//! `business_facts` (section `business`) — sentences copied from the company's latest 사업보고서
//! as `stock-filings dart-business` keeps it (provider cache `source=dart`: `bizcorp_<corp>` names
//! the company's latest kept report, `bizdoc_<rcept_no>` holds its II. 사업의 내용 sections
//! verbatim — `overview` (1. 사업의 개요) when the record has it, else `business` (2–4, KR map §2.9))
//! instead of the list call and the `document.xml` download of every analysis
//! (`business_loader`, KRP:715-741; `parse_business_document_zip`, `build_dart_business_load`).
//!
//! * The report: received within [`LOOKBACK_DAYS`] of the cutoff's Seoul day, kept by the cutoff
//!   (the cache rows' write instants), no `[첨부정정]`.
//! * Sentences = `parse_business_document_zip`'s rule over the kept section text: each `<P>`
//!   paragraph's text (tags dropped, entities decoded, white space collapsed), not a `☞`/`※` note
//!   nor a "참고하시기 바랍니다" pointer, split after `.`/`!`/`?` before a Hangul syllable or a Latin
//!   letter, [`MIN_CHARS`]–[`MAX_CHARS`] characters, unique, the first [`MAX_SENTENCES`] — every
//!   sentence a substring of the filing (nothing composed).
//! * Revisions are the Python's (`dart_business_sentence_` / `dart_business_manifest_` digests).

use serde_json::Value;

use crate::py_compat::{PyDict, PyValue};
use crate::time::{date_label, parse_date};

use super::issuer::Filer;
use super::{Evidence, Fail, Loaded, Outcome, Request, compact_sorted, kst_day, revision};

/// The evidence source.
pub const SOURCE: &str = "provider_cache_dart_bizdoc";
/// Days back a report may be from (the Python's 550-day list window).
pub const LOOKBACK_DAYS: i32 = 550;
/// Sentences kept.
pub const MAX_SENTENCES: usize = 5;
/// A sentence's least characters.
pub const MIN_CHARS: usize = 10;
/// Its most.
pub const MAX_CHARS: usize = 500;

/// `_clean_markup`: tags → a space, entities decoded, no-break spaces → spaces, white space
/// collapsed.
pub fn clean(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut in_tag = false;
    for c in markup.chars() {
        match (in_tag, c) {
            (false, '<') => in_tag = true,
            (true, '>') => {
                in_tag = false;
                out.push(' ');
            }
            (false, _) => out.push(c),
            (true, _) => {}
        }
    }
    let decoded = crate::business_us::unescape(&out).replace('\u{a0}', " ");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The `<P …>…</P>` paragraphs of `region` (case-insensitive, as `_PARAGRAPH_RE`).
fn paragraphs(region: &str) -> Vec<&str> {
    let lower = region.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(at) = lower[pos..].find("<p").map(|i| pos + i) {
        // `<P\b`: the tag name ends here.
        let next = lower.as_bytes().get(at + 2).copied();
        if !matches!(next, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')) {
            pos = at + 2;
            continue;
        }
        let Some(gt) = lower[at..].find('>').map(|i| at + i) else {
            break;
        };
        // `</P\s*>`: the first closing tag of that exact name.
        let mut search = gt;
        let close = loop {
            let Some(found) = lower[search..].find("</p").map(|i| search + i) else {
                break None;
            };
            let tail = lower[found + 3..].trim_start();
            if tail.starts_with('>') {
                break Some(found);
            }
            search = found + 3;
        };
        let Some(close) = close else {
            break;
        };
        out.push(&region[gt + 1..close]);
        pos = close + 3;
    }
    out
}

fn is_letter(c: char) -> bool {
    ('가'..='힣').contains(&c) || c.is_ascii_alphabetic()
}

/// `_SENTENCE_BOUNDARY.split`: after `.`/`!`/`?`, the white space before a Hangul syllable or a
/// Latin letter is the boundary.
pub fn split(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    let mut i = 0;
    while i < chars.len() {
        current.push(chars[i]);
        if matches!(chars[i], '.' | '!' | '?') {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && is_letter(chars[j]) {
                out.push(std::mem::take(&mut current));
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out.push(current);
    out
}

/// The sentences of a kept section text (module doc).
pub fn sentences(region: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for paragraph in paragraphs(region) {
        let text = clean(paragraph);
        if text.is_empty()
            || text.starts_with('☞')
            || text.starts_with('※')
            || text.contains("참고하시기 바랍니다")
        {
            continue;
        }
        for sentence in split(&text) {
            let sentence = sentence.trim().to_string();
            let n = sentence.chars().count();
            if !(MIN_CHARS..=MAX_CHARS).contains(&n) || out.contains(&sentence) {
                continue;
            }
            out.push(sentence);
            if out.len() >= MAX_SENTENCES {
                return out;
            }
        }
    }
    out
}

/// `build_dart_business_load` of `sentences` of receipt `receipt` (module doc).
pub fn from_sentences(
    request: &Request,
    receipt: &str,
    sentences: &[String],
    note: Option<String>,
) -> Loaded {
    let mut facts = Vec::with_capacity(sentences.len());
    let mut members = Vec::with_capacity(sentences.len());
    for (index, sentence) in sentences.iter().enumerate() {
        let mut key = PyDict::new();
        key.set("receipt_no", receipt);
        key.set("index", index as i64);
        key.set("text", sentence.as_str());
        let rev = revision(
            "dart_business_sentence_",
            &compact_sorted(&PyValue::Dict(key)),
        );
        let mut d = PyDict::new();
        d.set("text", sentence.as_str());
        d.set("source_revision", rev.as_str());
        d.set("receipt_no", receipt);
        facts.push(PyValue::Dict(d));
        members.push(rev);
    }
    let mut manifest = PyDict::new();
    manifest.set("symbol", request.symbol.as_str());
    manifest.set("receipt_no", receipt);
    manifest.set("members", PyValue::str_list(&members));
    let rev = revision(
        "dart_business_manifest_",
        &compact_sorted(&PyValue::Dict(manifest)),
    );
    Loaded {
        evidence: Evidence::usable(
            "business",
            SOURCE,
            rev,
            members,
            &request.pit_cutoff,
            false,
            Some(1.0),
            note,
        ),
        payload: PyValue::List(facts),
    }
}

/// `business_facts` of `request`, the filer `filer`'s report (module doc).
pub fn load(lakes: super::Lakes<'_>, request: &Request, filer: &Filer) -> Outcome {
    let corp_key = crate::relations_kr::kept_key(&filer.corp_code);
    let found =
        crate::provider_cache::get(lakes.analysis, "dart", std::slice::from_ref(&corp_key))?;
    let Some(kept) = found
        .get(&corp_key)
        .filter(|row| row.written_at_ns <= request.cutoff_ns)
    else {
        return Err(Fail::Empty(format!(
            "OpenDART 사업보고서 미수집(provider_cache dart {corp_key} 없음 또는 컷오프 뒤 기록 — stock-filings dart-business)"
        )));
    };
    let record: Value = serde_json::from_str(&kept.record)
        .map_err(|_| Fail::Broken("InvalidCachedRecord".to_string()))?;
    let Some(kept) = crate::relations_kr::Kept::parse(&record)
        .filter(|k| k.rcept_no.len() == 14 && k.rcept_no.bytes().all(|b| b.is_ascii_digit()))
    else {
        return Err(Fail::Broken("InvalidCachedRecord".to_string()));
    };
    let day = kst_day(request);
    let received = (kept.rcept_dt.len() == 8)
        .then(|| {
            parse_date(&format!(
                "{}-{}-{}",
                &kept.rcept_dt[..4],
                &kept.rcept_dt[4..6],
                &kept.rcept_dt[6..]
            ))
            .ok()
        })
        .flatten();
    if kept.report_nm.trim_start().starts_with("[첨부")
        || received.is_none_or(|d| d > day || d < day - LOOKBACK_DAYS)
    {
        return Err(Fail::Empty(format!(
            "OpenDART 사업보고서 조회 결과 데이터 없음 — 보관된 최신 {} ({}) 이 컷오프 {} 전 {LOOKBACK_DAYS}일 창 밖",
            kept.rcept_no,
            kept.rcept_dt,
            date_label(day)
        )));
    }
    let doc_key = format!("bizdoc_{}", kept.rcept_no);
    let found = crate::provider_cache::get(lakes.analysis, "dart", std::slice::from_ref(&doc_key))?;
    let Some(doc) = found
        .get(&doc_key)
        .filter(|row| row.written_at_ns <= request.cutoff_ns)
    else {
        return Err(Fail::Empty(format!(
            "OpenDART 사업보고서 본문 미수집(provider_cache dart {doc_key} 없음)"
        )));
    };
    let doc: Value = serde_json::from_str(&doc.record)
        .map_err(|_| Fail::Broken("InvalidCachedRecord".to_string()))?;
    let (region, note) = match (doc["overview"].as_str(), doc["business"].as_str()) {
        (Some(overview), _) if !overview.trim().is_empty() => (overview, None),
        (_, Some(business)) => (
            business,
            Some("본문 = II. 사업의 내용 2–4 절(주요 제품·원재료·매출) — 1. 사업의 개요는 보관본에 없음".to_string()),
        ),
        _ => {
            return Err(Fail::Empty(format!(
                "OpenDART 사업보고서({}) 에서 II. 사업의 내용 절을 찾지 못함",
                kept.rcept_no
            )));
        }
    };
    let found = sentences(region);
    if found.is_empty() {
        return Err(Fail::Empty(
            "OpenDART 사업보고서에서 검증 가능한 사업 본문 데이터 없음".to_string(),
        ));
    }
    let note = match (&filer.issuer_of, note) {
        (Some(issuer), Some(n)) => {
            Some(format!("{n}; 발행사 보통주 {issuer} 의 사업보고서(우선주)"))
        }
        (Some(issuer), None) => Some(format!("발행사 보통주 {issuer} 의 사업보고서(우선주)")),
        (None, n) => n,
    };
    Ok(from_sentences(request, &kept.rcept_no, &found, note))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_the_python_rule_over_the_paragraphs() {
        let region = r#"<SECTION-2><TITLE>2. 주요 제품 및 서비스</TITLE>
<P>당사는 반도체를 만듭니다. Memory 사업이 큽니다.또한 짧다.</P>
<p class="x">※ 참고 사항입니다 그리고 더 긴 문장입니다.</p>
<P>상세 내용은 사업보고서를 참고하시기 바랍니다.</P>
<P>당사는&nbsp;반도체를 &amp; 디스플레이를 만듭니다.</P>
<PARA>무시</PARA></SECTION-2>"#;
        let got = sentences(region);
        assert_eq!(
            got,
            vec![
                "당사는 반도체를 만듭니다.".to_string(),
                "Memory 사업이 큽니다.".to_string(),
                "당사는 반도체를 & 디스플레이를 만듭니다.".to_string(),
            ]
        );
        assert_eq!(
            split("가.나 다"),
            vec!["가.".to_string(), "나 다".to_string()]
        );
        assert_eq!(split("3.5% 성장"), vec!["3.5% 성장".to_string()]);
    }
}
