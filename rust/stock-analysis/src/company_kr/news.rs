//! `news` — KR news by content, never the articles (정민님 2026-10-18 저녁 ②; lead 2026-10-18 item
//! 1): the Naver Search API terms (K1, `docs/research/2026-10-18-source-terms-addendum.md`) allow no
//! lasting storage of an item and no AI input, so the stored document's `news` list stays empty
//! ([`LIST_BLANK`]) and `news_activity` ([`crate::news_activity`]) carries the headlines' tone
//! counts — 호재 · 악재 · 중립 by the code word list [`crate::news_tone`]; the desk reads the titles at
//! view time from `company_news.v1` KR's 21-day window by the listed keys. The Python producer
//! searched Naver on every analysis (`news_loader` → `build_naver_news_load`) and kept the
//! articles — retired with it.
//!
//! * The company is the filer's ticker (a class share reads its issuer's news, as the Python
//!   searched the issuer's DART name).
//! * Reads: the ticker's `company_news.v1` KR `READ` rows received by the cutoff, over the news
//!   window's months. None → UNSUPPORTED (not collected is not "no news"); the last failed with no
//!   good read before it → BROKEN; the last good read older than the day before the cutoff's Seoul
//!   day, or a failure after it → STALE.
//! * Items: only those about the company searched ([`crate::news_relevance`], the retired Python's
//!   filter, with the batch's KR listed names — none read: its fallback, said in the evidence).
//! * Days: as the screen counts them ([`crate::screen_inputs::news_days`], one rule) — the days of
//!   the last [`crate::screen_sources::NAVER_ITEM_DAYS`] the reads cover, counted and toned from the
//!   held items; nothing older, nothing stored (G2-T4 2026-10-19, K1 2.3). The windows, counts and
//!   tone are then the story's `ns_*` at that cutoff.
//! * `items` = the newest [`crate::news_activity::MAX_ITEMS`] held item keys (not due at the cutoff
//!   — [`crate::company_news::kr_due`], the storage rule: what the document lists is what may be
//!   stored — available and published by it) with their tone — keys for the desk to find titles
//!   by, not text.

use chrono_tz::Asia::Seoul;

use crate::company_news::{EMPTY, ITEM, KR, NewsRow, OK, kr_due, read_instrument};
use crate::news_activity::months;
use crate::news_tone::{Lang, classify};
use crate::screen_sources::{TickerNews, news_entry};
use crate::story_inputs::{self as story, news_window_start};
use crate::time::date_label;

use super::{Evidence, Fail, Loaded, Outcome, Request, kst_day};

/// The evidence source (the held items and reads).
pub const SOURCE: &str = "company_news";
/// `news_activity.sources`: the reads and the held items.
pub const SOURCES: [&str; 1] = ["company_news"];
/// The empty `news` list's reason (module doc).
pub const LIST_BLANK: &str = "국장 뉴스 기사(제목·링크)는 저장 문서에 두지 않음 — 네이버 검색 API 약관 K1(21일 보관·AI 입력 금지); 제목 어조별 수(호재·악재·중립)는 news_activity, 제목은 데스크가 company_news.v1 KR 21일 창에서 읽음";
/// A good read older than this many days before the cutoff's Seoul day is STALE.
const FRESH_DAYS: i32 = 1;

fn read_day(row: &NewsRow) -> Option<i32> {
    row.item_key
        .strip_prefix("read|")
        .and_then(|d| crate::time::parse_date(d).ok())
}

fn complete(row: &NewsRow) -> bool {
    matches!(row.status.as_deref(), Some(OK | EMPTY))
}

/// The section of `ticker` from its `rows` (its `company_news.v1` KR rows of [`months`]) at the
/// request's cutoff (module doc): the `news` evidence and the `news_activity` payload.
///
/// # Errors
///
/// No read by the cutoff (UNSUPPORTED), only failed reads (BROKEN).
pub fn from_parts(
    request: &Request,
    ticker: &str,
    rows: &[NewsRow],
    names: &crate::news_relevance::ListedNames,
) -> Outcome {
    let as_of = kst_day(request);
    let mine: Vec<&NewsRow> = rows
        .iter()
        .filter(|r| r.market == KR && r.ticker == ticker && r.available_at_ns <= request.cutoff_ns)
        .collect();
    let mut reads: Vec<&NewsRow> = mine.iter().copied().filter(|r| r.is_read()).collect();
    reads.sort_by_key(|r| (r.available_at_ns, r.item_key.clone()));
    let Some(last) = reads.last() else {
        return Err(Fail::Unavailable(format!(
            "company_news.v1 KR 에 {ticker} 의 수집 기록이 {}~{} 사이 컷오프 이전에 없음 — stock-surface kr-company-news 수집 대상 밖이거나 아직 읽히지 않음",
            date_label(news_window_start(as_of)),
            date_label(as_of)
        )));
    };
    let Some(last_good) = reads.iter().rev().find(|r| complete(r)) else {
        let code = last.status.clone().unwrap_or_default();
        return Err(Fail::Broken(
            code.strip_prefix("FAILED:").unwrap_or(&code).to_string(),
        ));
    };
    let mut notes: Vec<String> = Vec::new();
    if !std::ptr::eq(*last, *last_good) {
        notes.push(format!(
            "최근 수집 실패({}) — 직전 성공 수집({}) 기준",
            last.status.as_deref().unwrap_or_default(),
            read_day(last_good).map(date_label).unwrap_or_default()
        ));
    }
    if read_day(last_good).is_none_or(|d| d < as_of - FRESH_DAYS) {
        notes.push(format!(
            "마지막 성공 수집 {} (분석일 {})",
            read_day(last_good).map(date_label).unwrap_or_default(),
            date_label(as_of)
        ));
    }
    let stale = !notes.is_empty();

    // The screen's rule: the reads and the held items as the screen reads them, then its days.
    let mut relevance = crate::news_relevance::Relevance::new(names);
    let mut own = TickerNews::default();
    for row in &mine {
        if let Some(entry) = news_entry(
            row,
            Seoul,
            Lang::Ko,
            request.cutoff_ns,
            Some(&mut relevance),
        ) {
            own.push(entry);
        }
    }
    let newest = own
        .reads
        .iter()
        .map(|(day, _)| *day)
        .filter(|day| *day <= as_of)
        .max();
    let covered = story::covered_days(&own.reads, as_of);
    let (counts, tones) = crate::screen_inputs::news_days(
        &own,
        &covered,
        Some(crate::screen_inputs::kr_floor(as_of)),
    );
    let kept: Vec<crate::news_activity::Item> = mine
        .iter()
        .filter(|r| r.row_kind == ITEM)
        .filter(|r| r.published_at_ns.is_some_and(|p| p <= request.cutoff_ns))
        .filter(|r| !kr_due(r, request.cutoff_ns))
        .filter(|r| relevance.kept(r))
        .map(|r| crate::news_activity::Item {
            id: r.item_key.clone(),
            published_ns: r.published_at_ns.unwrap_or_default(),
            verdict: classify(Lang::Ko, r.headline.as_deref().unwrap_or_default()),
        })
        .collect();
    let activity = crate::news_activity::build(
        &request.pit_cutoff,
        &counts,
        &tones,
        newest,
        as_of,
        kept,
        &SOURCES,
        "kr_news_activity_",
    );
    if let Some(cause) = activity.blank {
        notes.push(format!("뉴스 어조 수 일부 계산 안 됨({cause})"));
    }
    if names.is_empty() {
        notes.push(
            "뉴스 관련성 = 조사 규칙(상장사명 사전 없음 — instrument_reference 를 읽지 못함)"
                .to_string(),
        );
    }
    notes.insert(0, LIST_BLANK.to_string());
    let evidence = Evidence::usable(
        "news",
        SOURCE,
        activity.revision.clone(),
        vec![activity.revision.clone()],
        &request.pit_cutoff,
        stale,
        Some(activity.coverage),
        Some(notes.join(" · ")),
    );
    Ok(Loaded {
        evidence,
        payload: activity.payload,
    })
}

/// The news section of `request` (module doc): the filer ticker's rows.
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
    filer: &super::issuer::Filer,
    names: &crate::news_relevance::ListedNames,
) -> Outcome {
    let rows = read_instrument(lakes.analysis, KR, &filer.code, &months(kst_day(request)))
        .map_err(Fail::from)?;
    from_parts(request, &filer.code, &rows, names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::news_relevance::ListedNames;
    use crate::py_compat::PyValue;

    const DAY_NS: i64 = 86_400_000_000_000;

    fn day(text: &str) -> i32 {
        crate::time::parse_date(text).expect("a date")
    }

    /// The Seoul noon of `d` (UTC ns).
    fn noon(d: i32) -> i64 {
        i64::from(d) * DAY_NS + 3 * 3_600_000_000_000
    }

    fn row(kind: &str, key: &str, at: i64) -> NewsRow {
        NewsRow {
            market: KR.to_string(),
            row_kind: kind.to_string(),
            instrument_id: Some("KR:1".to_string()),
            ticker: "005930".to_string(),
            name_queried: Some("삼성전자".to_string()),
            item_key: key.to_string(),
            provider_id: None,
            published_at_ns: None,
            headline: None,
            source: None,
            url: None,
            summary: None,
            category: None,
            related: None,
            window_from: None,
            window_to: None,
            items: None,
            status: None,
            available_at_ns: at,
            last_seen_ns: at,
            source_id: crate::company_news::NAVER_SOURCE_ID.to_string(),
            source_revision: crate::company_news::NAVER_SOURCE_REVISION.to_string(),
            collected_at_ns: at,
        }
    }

    fn read(d: i32, status: &str) -> NewsRow {
        let mut r = row(
            crate::company_news::READ,
            &format!("read|{}", date_label(d)),
            noon(d),
        );
        r.status = Some(status.to_string());
        r
    }

    fn item(key: &str, published: i64, headline: &str) -> NewsRow {
        let mut r = row(ITEM, key, published + 1);
        r.published_at_ns = Some(published);
        r.headline = Some(headline.to_string());
        r
    }

    fn request_at(d: i32) -> Request {
        Request::new("005930", noon(d) + 3_600_000_000_000)
    }

    /// The held items of the windows' days, read every day: the tone is the story's, the window,
    /// the kept keys with their tone; an item not about the company (a passing mention, a listed
    /// affiliate) is neither counted nor listed.
    #[test]
    fn the_activity_is_the_screens_tone_with_the_window_and_the_kept_keys() {
        let as_of = day("2026-10-15");
        let request = request_at(as_of);
        let mut rows: Vec<NewsRow> = ((as_of - 19)..=as_of).map(|d| read(d, OK)).collect();
        // One 호재 headline a day in the base window.
        for d in (as_of - 18)..(as_of - 3) {
            rows.push(item(&format!("naver_b{d}"), noon(d), "삼성전자 수주"));
        }
        // The last three days: 수주(호재), 급락 ×2(악재), 유상증자(악재).
        rows.push(item(
            "naver_01",
            noon(as_of - 3),
            "삼성전자 <b>수주</b> 소식",
        ));
        rows.push(item("naver_02", noon(as_of - 2), "삼성전자 급락"));
        rows.push(item("naver_03", noon(as_of - 2), "삼성전자 주가 급락"));
        rows.push(item("naver_04", noon(as_of - 1), "삼성전자 유상증자 결정"));
        // An item past the 21 days (due at the cutoff) is neither counted nor listed.
        rows.push(item("naver_old", noon(as_of - 21), "삼성전자 수주"));
        // Not about the company: a passing mention, a listed affiliate's name.
        let mut passing = item("naver_x1", noon(as_of - 2), "스페인 축구 소식");
        passing.summary = Some("삼성전자 TV 로 시청".to_string());
        rows.push(passing);
        rows.push(item("naver_x2", noon(as_of - 1), "삼성전자우 급등"));
        let names = ListedNames::from_names(["삼성전자", "삼성전자우"].map(str::to_string));
        let done = from_parts(&request, "005930", &rows, &names).expect("loaded");
        let d = done.payload.as_dict().expect("dict");
        assert_eq!(d.get("recent_items"), Some(&PyValue::Int(4)));
        assert_eq!(d.get("recent_good"), Some(&PyValue::Int(1)));
        assert_eq!(d.get("recent_bad"), Some(&PyValue::Int(3)));
        assert_eq!(d.get("tone"), Some(&PyValue::Str("BAD".to_string())));
        assert_eq!(d.get("base_good"), Some(&PyValue::Int(15)));
        assert_eq!(d.get("blank_reason"), Some(&PyValue::Null));
        assert_eq!(
            d.get("window_start"),
            Some(&PyValue::Str(date_label(as_of - 18)))
        );
        assert_eq!(
            d.get("window_end"),
            Some(&PyValue::Str(date_label(as_of - 1)))
        );
        let items = d.get("items").and_then(PyValue::as_list).expect("items");
        assert_eq!(
            items.len(),
            19,
            "15 + 4 held, the one past 21 days left out"
        );
        let first = items[0].as_dict().expect("item");
        assert_eq!(first.get("id"), Some(&PyValue::Str("naver_04".to_string())));
        assert_eq!(first.get("tone"), Some(&PyValue::Str("BAD".to_string())));
        assert_eq!(done.evidence.health, super::super::Health::Live);
        let rev = d.get("source_revision").expect("rev");
        assert_eq!(
            Some(rev),
            done.evidence
                .revision
                .as_ref()
                .map(|r| PyValue::Str(r.clone()))
                .as_ref()
        );
        assert!(
            done.evidence
                .blank_reason
                .as_deref()
                .is_some_and(|r| r.starts_with(LIST_BLANK))
        );
    }

    /// A short history states its cause; no read is UNSUPPORTED; only failures are BROKEN; an old
    /// read is STALE; an item after the cutoff is not listed.
    #[test]
    fn what_cannot_be_measured_says_why() {
        let as_of = day("2026-10-15");
        let request = request_at(as_of);
        let rows = vec![read(as_of, OK)];
        let none = ListedNames::default();
        let done = from_parts(&request, "005930", &rows, &none).expect("loaded");
        let d = done.payload.as_dict().expect("dict");
        // The recent three days are read (no item: NEUTRAL, 0 of each), the base is short.
        assert_eq!(
            d.get("blank_reason"),
            Some(&PyValue::Str("NEWS_COUNT_HISTORY_SHORT".to_string()))
        );
        assert_eq!(d.get("recent_items"), Some(&PyValue::Int(0)));
        assert_eq!(d.get("tone"), Some(&PyValue::Str("NEUTRAL".to_string())));
        assert_eq!(d.get("base_items"), Some(&PyValue::Null));
        assert!(matches!(
            from_parts(&request, "005930", &[], &none),
            Err(Fail::Unavailable(_))
        ));
        let failed = vec![read(as_of, "FAILED:HTTP_500")];
        assert!(matches!(
            from_parts(&request, "005930", &failed, &none),
            Err(Fail::Broken(code)) if code == "HTTP_500"
        ));
        let old = vec![read(as_of - 4, OK)];
        let done = from_parts(&request, "005930", &old, &none).expect("loaded");
        assert!(
            done.evidence
                .blank_reason
                .as_deref()
                .is_some_and(|r| r.contains("상장사명 사전 없음")),
            "the fallback is said"
        );
        assert_eq!(done.evidence.health, super::super::Health::Stale);
        assert_eq!(
            done.payload.as_dict().and_then(|d| d.get("blank_reason")),
            Some(&PyValue::Str("READ_STALE".to_string()))
        );
        let later = vec![
            read(as_of, OK),
            item("naver_late", request.cutoff_ns + 1, "삼성전자 급등"),
        ];
        let done = from_parts(&request, "005930", &later, &none).expect("loaded");
        let items = done
            .payload
            .as_dict()
            .and_then(|d| d.get("items"))
            .and_then(PyValue::as_list)
            .expect("items");
        assert!(items.is_empty());
    }
}
