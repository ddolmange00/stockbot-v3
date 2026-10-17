//! `news` — the Finnhub company news `stock-filings finnhub-pass` keeps in `company_news.v1`
//! (84, 2026-10-15) instead of the `/company-news` call of every analysis (`news_loader` →
//! `build_finnhub_news_load`, `finnhub_analysis_loaders.py:52-97`).
//!
//! * The window is the Python's: the cutoff's New York day and the [`LOOKBACK_DAYS`] before it.
//!   An item counts when it was listed by a read received by the cutoff and published by it, on a
//!   UTC day inside the window.
//! * Newest first (Finnhub's order: publication, then its id), then the Python's filter: a
//!   positive instant, a non-blank headline, an `http(s)` URL; at most [`MAX_FACTS`]. The
//!   `NewsFact`s and their revisions (`finnhub_news_` + sha256 of `symbol ␟ published ␟ title ␟
//!   url`[:24]) and the manifest are the Python's.
//! * The reads say what the items cannot: no read by the cutoff → UNSUPPORTED ("not collected" is
//!   not "no news"). The last read failed with no good read before it → BROKEN. The last good read
//!   older than a day, or a failure after it → STALE, saying which.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};

use crate::company_news::{EMPTY, ITEM, NewsRow, OK, read_month};
use crate::py_compat::{PyDict, PyValue, isoformat_utc, py_strip};
use crate::time::{date_label, date_of, date32};

use super::{Evidence, Fail, Request};

/// The evidence source.
pub const SOURCE: &str = "finnhub_company_news";
/// Days before the cutoff's New York day the window starts (`_FINNHUB_NEWS_LOOKBACK_DAYS`).
pub const LOOKBACK_DAYS: i64 = 30;
/// Facts kept (`_MAX_NEWS_FACTS`).
pub const MAX_FACTS: usize = 12;
/// A good read older than this many days before the cutoff's day is STALE.
const FRESH_DAYS: i32 = 1;
const NS_PER_DAY: i64 = 86_400 * 1_000_000_000;

/// `_digest`: sha256 of the parts joined by U+001F, the first 24 hex.
pub fn digest(parts: &[&str]) -> String {
    hex::encode(Sha256::digest(parts.join("\u{1f}").as_bytes()))[..24].to_string()
}

fn month_of_ns(ns: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
        .format("%Y-%m")
        .to_string()
}

/// The UTC months from `from_ns` to `to_ns` (`YYYY-MM`).
fn months(from_ns: i64, to_ns: i64) -> Vec<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    let mut at = from_ns;
    while at <= to_ns {
        out.insert(month_of_ns(at));
        at += NS_PER_DAY;
    }
    out.insert(month_of_ns(to_ns));
    out.into_iter().collect()
}

/// `NewsFact.to_dict()`.
fn fact(title: &str, published_at: &str, source: &str, url: &str, revision: &str) -> PyValue {
    let mut d = PyDict::new();
    d.set("title", title);
    d.set("published_at", published_at);
    d.set("source", source);
    d.set("url", url);
    d.set("source_revision", revision);
    PyValue::Dict(d)
}

/// The facts and evidence of `rows` (the ticker's rows of the window's months) at the request's
/// cutoff (module doc).
pub fn from_rows(request: &Request, rows: &[NewsRow]) -> std::result::Result<(Evidence, Vec<PyValue>), Fail> {
    let end_day = request.et_day();
    let start_day = end_day - LOOKBACK_DAYS as i32;
    let mine = |r: &&NewsRow| r.ticker == request.symbol && r.available_at_ns <= request.cutoff_ns;
    // The reads: the last one, and the last good one.
    let mut reads: Vec<&NewsRow> = rows.iter().filter(mine).filter(|r| r.is_read()).collect();
    reads.sort_by_key(|r| r.available_at_ns);
    let good = |r: &&&NewsRow| matches!(r.status.as_deref(), Some(OK) | Some(EMPTY));
    let Some(last) = reads.last() else {
        return Err(Fail::Unavailable(format!(
            "Finnhub company-news 수집 기록이 컷오프 이전에 없음 — {} 은(는) 아직 읽히지 않았다(stock-filings finnhub-pass).",
            request.symbol
        )));
    };
    let Some(last_good) = reads.iter().rev().find(good) else {
        let code = last.status.clone().unwrap_or_default();
        return Err(Fail::Broken(
            code.strip_prefix("FAILED:").unwrap_or(&code).to_string(),
        ));
    };
    let read_day = |r: &NewsRow| {
        r.item_key
            .strip_prefix("read|")
            .and_then(|d| crate::time::parse_date(d).ok())
    };
    let mut notes: Vec<String> = Vec::new();
    if !std::ptr::eq(*last, *last_good) {
        notes.push(format!(
            "최근 수집 실패({}) — 직전 성공 수집({}) 기준",
            last.status.as_deref().unwrap_or_default(),
            read_day(*last_good).map(date_label).unwrap_or_default()
        ));
    }
    if read_day(*last_good).is_none_or(|d| d < end_day - FRESH_DAYS) {
        notes.push(format!(
            "마지막 성공 수집 {} (분석일 {})",
            read_day(*last_good).map(date_label).unwrap_or_default(),
            date_label(end_day)
        ));
    }
    let stale = !notes.is_empty();
    // The items, newest first.
    let mut items: Vec<&NewsRow> = rows
        .iter()
        .filter(mine)
        .filter(|r| r.row_kind == ITEM)
        .filter(|r| {
            r.published_at_ns.is_some_and(|at| {
                let day = crate::time::session_date(chrono_tz::UTC, at).map(date32);
                at > 0
                    && at <= request.cutoff_ns
                    && day.is_some_and(|d| start_day <= d && d <= end_day)
            })
        })
        .collect();
    items.sort_by(|a, b| {
        (b.published_at_ns, b.provider_id, &b.item_key).cmp(&(a.published_at_ns, a.provider_id, &a.item_key))
    });
    let mut facts = Vec::new();
    let mut members = Vec::new();
    for item in items {
        let title = py_strip(item.headline.as_deref().unwrap_or_default());
        let url = py_strip(item.url.as_deref().unwrap_or_default());
        if title.is_empty() || !(url.starts_with("https://") || url.starts_with("http://")) {
            continue;
        }
        let Some(at) = item.published_at_ns else {
            continue;
        };
        // `datetime.fromtimestamp(ts_epoch, tz=UTC).isoformat()` of whole seconds.
        let published_at = isoformat_utc(at - at.rem_euclid(1_000_000_000));
        let source = match py_strip(item.source.as_deref().unwrap_or_default()) {
            "" => "finnhub",
            s => s,
        };
        let revision = format!(
            "finnhub_news_{}",
            digest(&[request.symbol.as_str(), published_at.as_str(), title, url])
        );
        facts.push(fact(title, &published_at, source, url, &revision));
        members.push(revision);
        if facts.len() >= MAX_FACTS {
            break;
        }
    }
    let manifest = if members.is_empty() {
        digest(&[request.symbol.as_str(), "empty"])
    } else {
        digest(&members.iter().map(String::as_str).collect::<Vec<_>>())
    };
    if facts.is_empty() {
        notes.insert(0, "Finnhub company-news 조회 창에 종목 뉴스 없음".to_string());
    }
    let evidence = Evidence::usable(
        "news",
        SOURCE,
        format!("finnhub_news_manifest_{manifest}"),
        members,
        &request.pit_cutoff,
        stale,
        Some(1.0),
        (!notes.is_empty()).then(|| notes.join(" · ")),
    );
    Ok((evidence, facts))
}

/// The news section of `request` from the analysis lake (module doc).
pub fn load(lakes: super::Lakes<'_>, request: &Request) -> (Evidence, Vec<PyValue>) {
    let start = date_of(request.et_day() - LOOKBACK_DAYS as i32 - 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .and_then(|d| d.and_utc().timestamp_nanos_opt())
        .unwrap_or(request.cutoff_ns);
    let mut rows = Vec::new();
    for month in months(start, request.cutoff_ns) {
        match read_month(lakes.analysis, &month) {
            Ok(month_rows) => rows.extend(
                month_rows
                    .into_iter()
                    .filter(|r| r.ticker == request.symbol),
            ),
            Err(error) => {
                let fail: Fail = error.into();
                return (fail.evidence("news", SOURCE), Vec::new());
            }
        }
    }
    match from_rows(request, &rows) {
        Ok(found) => found,
        Err(fail) => (fail.evidence("news", SOURCE), Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, key: &str, at: i64, published: Option<i64>, status: Option<&str>) -> NewsRow {
        NewsRow {
            market: "US".into(),
            row_kind: kind.into(),
            instrument_id: Some("US-1".into()),
            ticker: "AAPL".into(),
            name_queried: None,
            item_key: key.into(),
            provider_id: Some(at / 1_000_000_000),
            published_at_ns: published,
            headline: Some(" Apple does a thing ".into()),
            source: Some("".into()),
            url: Some(format!("https://example.com/{key}")),
            summary: None,
            category: None,
            related: None,
            window_from: None,
            window_to: None,
            items: None,
            status: status.map(str::to_string),
            available_at_ns: at,
            last_seen_ns: at,
            source_id: SOURCE.into(),
            source_revision: "finnhub:/company-news".into(),
            collected_at_ns: at,
        }
    }

    #[test]
    fn the_python_facts_and_the_read_states() {
        // 2026-10-15T07:21:03Z; the read of 10-14 (NY) received 10-14T23:00Z.
        let request = Request::new("AAPL", 1_792_048_863_123_456_000);
        let read_at = 1_792_018_800_000_000_000;
        let rows = vec![
            row("READ", "read|2026-10-14", read_at, None, Some(OK)),
            row("ITEM", "a", read_at, Some(1_792_000_000_000_000_000), None),
            row("ITEM", "b", read_at, Some(1_792_010_000_000_000_000), None),
            // received after the cutoff
            row("ITEM", "c", 1_792_100_000_000_000_000, Some(1_792_010_000_000_000_000), None),
        ];
        let (evidence, facts) = from_rows(&request, &rows).expect("news");
        assert_eq!(facts.len(), 2);
        let first = facts[0].as_dict().expect("dict");
        assert_eq!(first.get("title").and_then(PyValue::as_str), Some("Apple does a thing"));
        assert_eq!(first.get("source").and_then(PyValue::as_str), Some("finnhub"));
        assert_eq!(
            first.get("published_at").and_then(PyValue::as_str),
            Some(isoformat_utc(1_792_010_000_000_000_000).as_str()),
            "newest first"
        );
        assert_eq!(evidence.health, super::super::Health::Live, "read the day before");
        // No read by the cutoff → not collected.
        assert!(matches!(from_rows(&request, &rows[1..]), Err(Fail::Unavailable(_))));
        // Only a failed read → broken.
        let failed = vec![row("READ", "read|2026-10-14", read_at, None, Some("FAILED:HTTP_500"))];
        assert_eq!(from_rows(&request, &failed).err(), Some(Fail::Broken("HTTP_500".into())));
    }
}
