//! `news` — KR news as daily counts and a burst only (lead 2026-10-18 item 1), never the articles:
//! the Naver Search API terms (K1, `docs/research/2026-10-18-source-terms-addendum.md`) allow no
//! lasting storage of an item and no AI input, so the stored document's `news` list stays empty
//! ([`LIST_BLANK`]) and `news_activity` carries the counts; the desk reads the titles at view time
//! from `company_news.v1` KR's 21-day window. The Python producer searched Naver on every analysis
//! (`news_loader` → `build_naver_news_load`) and kept the articles — retired with it.
//!
//! * The company is the filer's ticker (a class share reads its issuer's news, as the Python
//!   searched the issuer's DART name).
//! * Reads: the ticker's `company_news.v1` KR `READ` rows received by the cutoff, over the news
//!   window's months ([`crate::screen_sources::read_news`]'s reach). None → UNSUPPORTED (not
//!   collected is not "no news"); the last failed with no good read before it → BROKEN; the last
//!   good read older than the day before the cutoff's Seoul day, or a failure after it → STALE.
//! * Counts: the stored `scrin_news` daily counts of the filer's master id (available by the
//!   cutoff, [`crate::screen_sources::read_news_counts`]), plus — as the screen does
//!   (`screen_inputs.rs`, news_surge KR) — the days of the last [`NAVER_ITEM_DAYS`] the reads
//!   cover that no stored count holds, counted from the kept items. Then
//!   [`crate::story_inputs::news_surge`] at the newest complete read: the same numbers the screen's
//!   `ns_count_3d` / `ns_count_60d` / `ns_ratio` give at that cutoff.
//! * `burst` = the ratio at or above [`BURST_THRESHOLD`]; a ratio that cannot be measured leaves
//!   ratio and flag `None` with the story cause's name as `blank_reason` (`BASE_ZERO` keeps the
//!   two counts).
//! * `item_ids` = the newest [`MAX_ITEM_IDS`] kept item keys (published within
//!   [`crate::company_news::KR_KEEP_DAYS`] of the cutoff, available and published by it) — keys
//!   for the desk to find titles by, not text.

use std::collections::{BTreeMap, BTreeSet};

use chrono_tz::Asia::Seoul;

use crate::company_news::{EMPTY, ITEM, KR, NewsRow, OK, kr_expired, read_instrument};
use crate::py_compat::{PyDict, PyValue};
use crate::screen_sources::NAVER_ITEM_DAYS;
use crate::story_inputs::{
    self as story, NEWS_BASE_DAYS, NEWS_MAX_GAP_DAYS, NEWS_RECENT_DAYS, news_window_start,
};
use crate::time::{date_label, date_of, date32, session_date};

use super::{Evidence, Fail, Loaded, Outcome, Request, compact_sorted, kst_day, revision};

/// The evidence source (the counts' feature set).
pub const SOURCE: &str = "scrin_news";
/// `news_activity.sources`: the counts and the reads / kept items.
pub const SOURCES: [&str; 2] = ["scrin_news", "company_news"];
/// The ratio at or above which the recent days are a burst [U] (lead to confirm; the story
/// item's score runs from 1× to 4×).
pub const BURST_THRESHOLD: f64 = 2.0;
/// Item keys kept in `news_activity.item_ids` (one read lists at most 100 items).
pub const MAX_ITEM_IDS: usize = 100;
/// The empty `news` list's reason (module doc).
pub const LIST_BLANK: &str = "국장 뉴스 기사(제목·링크)는 저장 문서에 두지 않음 — 네이버 검색 API 약관 K1(21일 보관·AI 입력 금지); 일별 건수·급증은 news_activity, 제목은 데스크가 company_news.v1 KR 21일 창에서 읽음";
/// A good read older than this many days before the cutoff's Seoul day is STALE.
const FRESH_DAYS: i32 = 1;

/// The UTC months (`YYYY-MM`) the reads of the news window at `as_of` can sit in (a read's
/// receipt month, an item's publication month).
pub fn months(as_of: i32) -> Vec<String> {
    let from = news_window_start(as_of) - NEWS_MAX_GAP_DAYS - 2;
    let out: BTreeSet<String> = (from..=as_of + 1)
        .filter_map(date_of)
        .map(|d| d.format("%Y-%m").to_string())
        .collect();
    out.into_iter().collect()
}

fn read_day(row: &NewsRow) -> Option<i32> {
    row.item_key
        .strip_prefix("read|")
        .and_then(|d| crate::time::parse_date(d).ok())
}

fn complete(row: &NewsRow) -> bool {
    matches!(row.status.as_deref(), Some(OK | EMPTY))
}

/// The section of `ticker` from its `rows` (its `company_news.v1` KR rows of [`months`]) and its
/// stored daily `counts` (`scrin_news`, day → items) at the request's cutoff (module doc): the
/// `news` evidence and the `news_activity` payload.
///
/// # Errors
///
/// No read by the cutoff (UNSUPPORTED), only failed reads (BROKEN).
pub fn from_parts(
    request: &Request,
    ticker: &str,
    rows: &[NewsRow],
    counts: &BTreeMap<i32, i64>,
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

    // The screen's KR counts: the stored ones, plus the covered days of the last 21 without one.
    let windows: Vec<(i32, Option<i32>)> = reads
        .iter()
        .filter(|r| complete(r))
        .filter_map(|r| read_day(r).map(|d| (d, r.window_from)))
        .collect();
    let newest = windows.iter().map(|(d, _)| *d).filter(|d| *d <= as_of).max();
    let covered = story::covered_days(&windows, as_of);
    let floor = as_of - (NAVER_ITEM_DAYS - 1);
    let recent: BTreeSet<i32> = covered.range(floor..).copied().collect();
    let items: Vec<&NewsRow> = mine
        .iter()
        .copied()
        .filter(|r| r.row_kind == ITEM)
        .filter(|r| r.published_at_ns.is_some_and(|p| p <= request.cutoff_ns))
        .collect();
    let published: Vec<i32> = items
        .iter()
        .filter_map(|r| r.published_at_ns.and_then(|p| session_date(Seoul, p)))
        .map(date32)
        .collect();
    let mut counts = counts.clone();
    for (day, n) in story::day_counts(&published, &recent) {
        counts.entry(day).or_insert(n);
    }
    let surge = story::news_surge(&counts, newest, as_of);

    // The window the surge reads: the 63 days before the newest complete read.
    let span = NEWS_RECENT_DAYS + NEWS_BASE_DAYS;
    let (start, end) = match surge.as_of.or(newest) {
        Some(n) => (n - span, n - 1),
        None => (news_window_start(as_of), as_of - 1),
    };
    let daily: Vec<PyValue> = counts
        .range(start..=end)
        .map(|(day, n)| {
            let mut d = PyDict::new();
            d.set("date", date_label(*day));
            d.set("items", *n);
            PyValue::Dict(d)
        })
        .collect();
    let counted = daily.len();
    let mut kept: Vec<&NewsRow> = items
        .iter()
        .copied()
        .filter(|r| !kr_expired(r, request.cutoff_ns))
        .collect();
    kept.sort_by(|a, b| {
        (b.published_at_ns, &b.item_key).cmp(&(a.published_at_ns, &a.item_key))
    });
    let mut ids: Vec<String> = Vec::new();
    for row in kept {
        if ids.len() == MAX_ITEM_IDS {
            break;
        }
        if !ids.contains(&row.item_key) {
            ids.push(row.item_key.clone());
        }
    }

    let count = |r: &story::Reading<i64>| r.as_ref().ok().map_or(PyValue::Null, |n| PyValue::Int(*n));
    let ratio = surge.ratio.as_ref().ok().copied();
    let blank = surge.ratio.as_ref().err().map(|c| c.name());
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", PyValue::Null);
    d.set("window_start", date_label(start));
    d.set("window_end", date_label(end));
    d.set("daily_counts", PyValue::List(daily));
    d.set("recent_days", i64::from(NEWS_RECENT_DAYS));
    d.set("base_days", i64::from(NEWS_BASE_DAYS));
    d.set("recent_count", count(&surge.count_3d));
    d.set("base_count", count(&surge.count_60d));
    d.set("burst_ratio", ratio.map_or(PyValue::Null, PyValue::Float));
    d.set("burst_threshold", BURST_THRESHOLD);
    d.set(
        "burst",
        ratio.map_or(PyValue::Null, |r| PyValue::Bool(r >= BURST_THRESHOLD)),
    );
    d.set("blank_reason", blank.map_or(PyValue::Null, PyValue::from));
    d.set("item_ids", PyValue::str_list(&ids));
    d.set(
        "sources",
        PyValue::str_list(&SOURCES.map(str::to_string)),
    );
    // The revision is of the content; the payload then carries it (the evidence pins it).
    let rev = revision("kr_news_activity_", &compact_sorted(&PyValue::Dict(d.clone())));
    d.set("source_revision", rev.as_str());
    if let Some(cause) = blank {
        notes.push(format!("급증 비 계산 안 됨({cause})"));
    }
    notes.insert(0, LIST_BLANK.to_string());
    let evidence = Evidence::usable(
        "news",
        SOURCE,
        rev.clone(),
        vec![rev],
        &request.pit_cutoff,
        stale,
        Some((counted as f64 / f64::from(span)).min(1.0)),
        Some(notes.join(" · ")),
    );
    Ok(Loaded {
        evidence,
        payload: PyValue::Dict(d),
    })
}

/// The news section of `request` (module doc): the filer ticker's rows and the batch's counts.
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
    batch: &super::Batch,
    filer: &super::issuer::Filer,
) -> Outcome {
    let counts = match &batch.news_counts {
        Ok(by) => batch
            .filer_ids
            .get(&filer.code)
            .and_then(|id| by.get(id))
            .cloned()
            .unwrap_or_default(),
        Err(why) => return Err(Fail::Broken(why.clone())),
    };
    let rows = read_instrument(lakes.analysis, KR, &filer.code, &months(kst_day(request)))
        .map_err(Fail::from)?;
    from_parts(request, &filer.code, &rows, &counts)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut r = row(crate::company_news::READ, &format!("read|{}", date_label(d)), noon(d));
        r.status = Some(status.to_string());
        r
    }

    fn item(key: &str, published: i64) -> NewsRow {
        let mut r = row(ITEM, key, published + 1);
        r.published_at_ns = Some(published);
        r
    }

    fn request_at(d: i32) -> Request {
        Request::new("005930", noon(d) + 3_600_000_000_000)
    }

    /// Counts over the 63 days and the screen's fresh-day fill: the burst is the story's ratio.
    #[test]
    fn the_activity_is_the_screens_surge_with_the_window_and_the_kept_keys() {
        let as_of = day("2026-10-15");
        let request = request_at(as_of);
        let mut counts: BTreeMap<i32, i64> = BTreeMap::new();
        for d in (as_of - 70)..(as_of - 3) {
            counts.insert(d, 1);
        }
        // The last three days come from the kept items (no stored count yet): 3 + 2 + 1.
        let mut rows = vec![read(as_of - 2, OK), read(as_of - 1, OK), read(as_of, OK)];
        let mut n = 0;
        for (d, k) in [(as_of - 3, 3), (as_of - 2, 2), (as_of - 1, 1)] {
            for _ in 0..k {
                n += 1;
                rows.push(item(&format!("naver_{n:02}"), noon(d)));
            }
        }
        // The first read's window reaches back three days.
        rows[0].window_from = Some(as_of - 5);
        let done = from_parts(&request, "005930", &rows, &counts).expect("loaded");
        let d = done.payload.as_dict().expect("dict");
        assert_eq!(d.get("recent_count"), Some(&PyValue::Int(6)));
        assert_eq!(d.get("base_count"), Some(&PyValue::Int(60)));
        assert_eq!(d.get("burst_ratio"), Some(&PyValue::Float(2.0)));
        assert_eq!(d.get("burst"), Some(&PyValue::Bool(true)));
        assert_eq!(d.get("blank_reason"), Some(&PyValue::Null));
        assert_eq!(
            d.get("window_start"),
            Some(&PyValue::Str(date_label(as_of - 63)))
        );
        assert_eq!(
            d.get("window_end"),
            Some(&PyValue::Str(date_label(as_of - 1)))
        );
        let ids = d.get("item_ids").and_then(PyValue::as_list).expect("ids");
        assert_eq!(ids.len(), 6);
        assert_eq!(ids[0], PyValue::Str("naver_06".to_string()));
        assert_eq!(done.evidence.health, super::super::Health::Live);
        let rev = d.get("source_revision").expect("rev");
        assert_eq!(Some(rev), done.evidence.revision.as_ref().map(|r| PyValue::Str(r.clone())).as_ref());
        assert!(
            done.evidence
                .blank_reason
                .as_deref()
                .is_some_and(|r| r.starts_with(LIST_BLANK))
        );
    }

    /// A short history states its cause; no read is UNSUPPORTED; only failures are BROKEN; an old
    /// read is STALE; an item after the cutoff is not counted.
    #[test]
    fn what_cannot_be_measured_says_why() {
        let as_of = day("2026-10-15");
        let request = request_at(as_of);
        let rows = vec![read(as_of, OK)];
        let done = from_parts(&request, "005930", &rows, &BTreeMap::new()).expect("loaded");
        let d = done.payload.as_dict().expect("dict");
        assert_eq!(
            d.get("blank_reason"),
            Some(&PyValue::Str("NEWS_COUNT_HISTORY_SHORT".to_string()))
        );
        assert_eq!(d.get("burst"), Some(&PyValue::Null));
        assert!(matches!(
            from_parts(&request, "005930", &[], &BTreeMap::new()),
            Err(Fail::Unavailable(_))
        ));
        let failed = vec![read(as_of, "FAILED:HTTP_500")];
        assert!(matches!(
            from_parts(&request, "005930", &failed, &BTreeMap::new()),
            Err(Fail::Broken(code)) if code == "HTTP_500"
        ));
        let old = vec![read(as_of - 4, OK)];
        let done = from_parts(&request, "005930", &old, &BTreeMap::new()).expect("loaded");
        assert_eq!(done.evidence.health, super::super::Health::Stale);
        assert_eq!(
            done.payload.as_dict().and_then(|d| d.get("blank_reason")),
            Some(&PyValue::Str("READ_STALE".to_string()))
        );
        let later = vec![read(as_of, OK), item("naver_late", request.cutoff_ns + 1)];
        let done = from_parts(&request, "005930", &later, &BTreeMap::new()).expect("loaded");
        let ids = done
            .payload
            .as_dict()
            .and_then(|d| d.get("item_ids"))
            .and_then(PyValue::as_list)
            .expect("ids");
        assert!(ids.is_empty());
    }
}
