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
//! * `news_activity` ([`crate::news_activity`], 정민님 2026-10-18 저녁 ②): the headlines of the
//!   story's two news windows by tone ([`crate::news_tone`], English — the KR rule in English
//!   words), counted over the days the reads cover (the screen's US rule: every item, each covered
//!   day), the kept items' keys with their tone; its revision is a member of the evidence.

use sha2::{Digest, Sha256};

use crate::company_news::{EMPTY, ITEM, NewsRow, OK, US, read_instrument};
use crate::news_tone::{Lang, classify};
use crate::py_compat::{PyDict, PyValue, isoformat_utc, py_strip};
use crate::screen_sources::{TickerNews, news_entry};
use crate::story_inputs as story;
use crate::time::{date_label, date32};

use super::{Evidence, Fail, Request};

/// The evidence source.
pub const SOURCE: &str = "finnhub_company_news";
/// Days before the cutoff's New York day the window starts (`_FINNHUB_NEWS_LOOKBACK_DAYS`).
pub const LOOKBACK_DAYS: i64 = 30;
/// Facts kept (`_MAX_NEWS_FACTS`).
pub const MAX_FACTS: usize = 12;
/// A good read older than this many days before the cutoff's day is STALE.
const FRESH_DAYS: i32 = 1;
/// `news_activity.sources`.
pub const ACTIVITY_SOURCES: [&str; 1] = ["company_news"];

/// `_digest`: sha256 of the parts joined by U+001F, the first 24 hex.
pub fn digest(parts: &[&str]) -> String {
    hex::encode(Sha256::digest(parts.join("\u{1f}").as_bytes()))[..24].to_string()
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

/// The `news_activity` of `rows` (the ticker's rows of [`crate::news_activity::months`]) at the
/// request's cutoff (module doc): its New York day's windows.
pub fn activity(request: &Request, rows: &[NewsRow]) -> crate::news_activity::Activity {
    let as_of = request.et_day();
    let mut own = TickerNews::default();
    for row in rows.iter().filter(|r| r.ticker == request.symbol) {
        if let Some(entry) = news_entry(
            row,
            chrono_tz::America::New_York,
            Lang::En,
            request.cutoff_ns,
            None,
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
    let counts = story::day_counts(&own.published, &covered);
    let tones = story::day_tones(&own.toned(), &covered)
        .into_iter()
        .map(|(day, counts)| (day, Some(counts)))
        .collect();
    let floor = story::news_window_start(as_of);
    let kept: Vec<crate::news_activity::Item> = rows
        .iter()
        .filter(|r| r.ticker == request.symbol && r.row_kind == ITEM)
        .filter(|r| r.available_at_ns <= request.cutoff_ns)
        .filter_map(|r| {
            let at = r.published_at_ns.filter(|at| *at <= request.cutoff_ns)?;
            let day = crate::time::session_date(chrono_tz::America::New_York, at).map(date32)?;
            (day >= floor).then(|| crate::news_activity::Item {
                id: r.item_key.clone(),
                published_ns: at,
                verdict: classify(Lang::En, r.headline.as_deref().unwrap_or_default()),
            })
        })
        .collect();
    crate::news_activity::build(
        &request.pit_cutoff,
        &counts,
        &tones,
        newest,
        as_of,
        kept,
        &ACTIVITY_SOURCES,
        "us_news_activity_",
    )
}

/// The facts, evidence and `news_activity` of `rows` (the ticker's rows of the window's months)
/// at the request's cutoff (module doc).
pub fn from_rows(
    request: &Request,
    rows: &[NewsRow],
) -> std::result::Result<(Evidence, Vec<PyValue>, PyValue), Fail> {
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
            read_day(last_good).map(date_label).unwrap_or_default()
        ));
    }
    if read_day(last_good).is_none_or(|d| d < end_day - FRESH_DAYS) {
        notes.push(format!(
            "마지막 성공 수집 {} (분석일 {})",
            read_day(last_good).map(date_label).unwrap_or_default(),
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
        (b.published_at_ns, b.provider_id, &b.item_key).cmp(&(
            a.published_at_ns,
            a.provider_id,
            &a.item_key,
        ))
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
        notes.insert(
            0,
            "Finnhub company-news 조회 창에 종목 뉴스 없음".to_string(),
        );
    }
    let activity = activity(request, rows);
    if let Some(cause) = activity.blank {
        notes.push(format!("뉴스 어조 수 일부 계산 안 됨({cause})"));
    }
    // The activity is pinned by the evidence: its revision is a member after the facts'.
    members.push(activity.revision.clone());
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
    Ok((evidence, facts, activity.payload))
}

/// The news section of `request` from the analysis lake (module doc): the ticker's bucket of the
/// months the activity's windows reach (they hold the facts' window).
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
) -> (Evidence, Vec<PyValue>, Option<PyValue>) {
    let months = crate::news_activity::months(request.et_day());
    let rows = match read_instrument(lakes.analysis, US, &request.symbol, &months) {
        Ok(rows) => rows,
        Err(error) => {
            let fail: Fail = error.into();
            return (fail.evidence("news", SOURCE), Vec::new(), None);
        }
    };
    match from_rows(request, &rows) {
        Ok((evidence, facts, activity)) => (evidence, facts, Some(activity)),
        Err(fail) => (fail.evidence("news", SOURCE), Vec::new(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        kind: &str,
        key: &str,
        at: i64,
        published: Option<i64>,
        status: Option<&str>,
    ) -> NewsRow {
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
            row(
                "ITEM",
                "c",
                1_792_100_000_000_000_000,
                Some(1_792_010_000_000_000_000),
                None,
            ),
        ];
        let (evidence, facts, activity) = from_rows(&request, &rows).expect("news");
        let activity = activity.as_dict().expect("activity");
        assert_eq!(
            activity.get("tone_rule"),
            Some(&PyValue::Str(crate::news_tone::RULE.into()))
        );
        assert!(evidence.member_revisions.last().is_some_and(|r| {
            Some(&PyValue::Str(r.clone())) == activity.get("source_revision")
        }));
        assert_eq!(facts.len(), 2);
        let first = facts[0].as_dict().expect("dict");
        assert_eq!(
            first.get("title").and_then(PyValue::as_str),
            Some("Apple does a thing")
        );
        assert_eq!(
            first.get("source").and_then(PyValue::as_str),
            Some("finnhub")
        );
        assert_eq!(
            first.get("published_at").and_then(PyValue::as_str),
            Some(isoformat_utc(1_792_010_000_000_000_000).as_str()),
            "newest first"
        );
        assert_eq!(
            evidence.health,
            super::super::Health::Live,
            "read the day before"
        );
        // No read by the cutoff → not collected.
        assert!(matches!(
            from_rows(&request, &rows[1..]),
            Err(Fail::Unavailable(_))
        ));
        // Only a failed read → broken.
        let failed = vec![row(
            "READ",
            "read|2026-10-14",
            read_at,
            None,
            Some("FAILED:HTTP_500"),
        )];
        assert_eq!(
            from_rows(&request, &failed).err(),
            Some(Fail::Broken("HTTP_500".into()))
        );
    }
}
