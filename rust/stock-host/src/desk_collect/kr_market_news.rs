//! `kr_market_news` → `kr_market_news.json` (`refresh_desk_market_data.refresh_kr_market_news`
//! with the Naver News search it calls, `naver_news.fetch_naver_news`): the axes that move the
//! whole KR board — market, index, FX, rates, the Fed, oil, trade, the two leading sectors.
//!
//! Each topic is one keyed search (`X-Naver-Client-Id` / `X-Naver-Client-Secret`,
//! `display=15`, newest first). The search's relevance filter (`news_velocity.explain_relevance`
//! without the listed-company dictionary: the query must be a whole token of the title, or of the
//! description with a financial word and not only in a list) runs before the dates are read
//! (`parse_news_articles`: an RFC 2822 `pubDate` with a zone, else the item is skipped). A title is
//! unescaped, its tags stripped, and kept only when one of the topic's standard spellings occurs
//! in it (whitespace and case ignored). Rows are sorted by `published_at` — the source's own
//! offset, compared as text, as Python sorted them — deduplicated by URL (else title) and capped
//! at 80.
//!
//! `PARTIAL` when a topic failed, `OK` with rows, `EMPTY` without; no Naver keys =
//! `UNAVAILABLE_NO_CREDENTIALS` with the stored file's row count; every topic failed and no row =
//! an error. Python's `str.casefold` is `to_lowercase` plus the folds of `ß`, `ſ` and `ς` here
//! (the aliases are Korean and ASCII).
//!
//! The Naver search API terms (2.4, K1 in `docs/research/2026-10-18-source-terms-addendum.md`)
//! let a server keep search results for history lookup at most [`NAVER_RETENTION_DAYS`] days
//! from when they were stored. Every row of the file comes from the one search run at its
//! `generated_at_utc`, so that stamp is each row's stored time. The two branches that write no
//! new file (no keys, every topic failed) therefore still age the stored file out
//! ([`expire_stored_rows`]): past the window its rows go, the status reads `EXPIRED` and
//! `expired_rows` says how many went, from when, and why.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::clock::iso_utc;
use super::market_data::{AxisOutcome, write_json};
use super::pytext::{
    PyDateTime, html_unescape, parsedate_to_datetime, replace_space_runs, strip_tags,
};
use super::{DeskContext, PublicJson};
use crate::legacy_import::py::{py_clip, py_strip, truthy, truthy_opt};

/// The file below the state directory.
pub const KR_MARKET_NEWS_FILE: &str = "kr_market_news.json";
/// `naver_news._NEWS_URL`.
pub const NAVER_NEWS_URL: &str = "https://openapi.naver.com/v1/search/news.json";
/// The Naver call's timeout (`httpx.get(..., timeout=10.0)`).
pub const NAVER_TIMEOUT: Duration = Duration::from_secs(10);
/// `_KR_MARKET_NEWS_DISPLAY`.
pub const KR_MARKET_NEWS_DISPLAY: usize = 15;
/// `_KR_MARKET_NEWS_MAX_ROWS`.
pub const KR_MARKET_NEWS_MAX_ROWS: usize = 80;
/// The terms' server cache window (module doc), counted from the stored time.
pub const NAVER_RETENTION_DAYS: i64 = 21;
/// The reason written beside rows removed past [`NAVER_RETENTION_DAYS`]
/// (`naver_news.NAVER_RETENTION_REASON`).
pub const NAVER_RETENTION_REASON: &str =
    "네이버 검색 API 약관 2.4 — 서버 보관 21일이 지나 저장분을 지웠습니다";
/// `_KR_MARKET_NEWS_TOPICS`: topic, query, the topic's standard spellings (the query first).
pub const KR_MARKET_NEWS_TOPICS: [(&str, &str, &[&str]); 10] = [
    ("MARKET", "증시", &["증시", "주식시장", "증권시장"]),
    ("KOSPI", "코스피", &["코스피", "KOSPI"]),
    ("KOSDAQ", "코스닥", &["코스닥", "KOSDAQ"]),
    (
        "FX",
        "환율",
        &["환율", "원달러", "원·달러", "달러화", "외환"],
    ),
    ("RATES", "금리", &["금리", "국채", "채권", "한은", "금통위"]),
    ("FED", "연준", &["연준", "FOMC", "파월"]),
    ("OIL", "유가", &["유가", "원유", "WTI", "브렌트", "OPEC"]),
    ("TRADE", "관세", &["관세", "무역수지", "수출입"]),
    (
        "SEMICONDUCTOR",
        "반도체",
        &["반도체", "파운드리", "HBM", "D램"],
    ),
    (
        "BATTERY",
        "2차전지",
        &["2차전지", "이차전지", "배터리", "전기차"],
    ),
];

/// `news_velocity._PARTICLE_SUFFIXES`: the noun particles a name may carry and still be the name.
const PARTICLE_SUFFIXES: [&str; 25] = [
    "는", "은", "이", "가", "을", "를", "의", "와", "과", "도", "만", "로", "에", "랑", "에서",
    "에게", "으로", "부터", "까지", "마저", "조차", "라며", "라는", "이라", "처럼",
];
/// `news_velocity._ENUM_SEPARATORS`.
const ENUM_SEPARATORS: [char; 3] = ['·', ',', '、'];
/// `news_velocity._FINANCIAL_CONTEXT_KEYWORDS`.
const FINANCIAL_CONTEXT_KEYWORDS: [&str; 22] = [
    "주가",
    "급등",
    "급락",
    "상한가",
    "하한가",
    "신고가",
    "거래량",
    "공시",
    "실적",
    "영업이익",
    "순이익",
    "매출",
    "수주",
    "공급계약",
    "유상증자",
    "무상증자",
    "자사주",
    "배당",
    "지분",
    "합병",
    "목표가",
    "투자의견",
];

/// One parsed search result (`NewsArticleRow`).
#[derive(Clone, Debug, PartialEq)]
pub struct NaverArticle {
    /// The `pubDate`, with its zone.
    pub pub_date: PyDateTime,
    /// The raw title (`<b>` highlights and entities kept).
    pub title: String,
    /// `originallink`, else `link`.
    pub url: String,
}

/// `news_velocity._clean_text`: the `<b>` / `</b>` highlights removed (one pass), then unescaped.
fn clean_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix("<b>") {
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("</b>") {
            rest = tail;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    html_unescape(&out)
}

/// `news_velocity._is_token_char`: a Hangul syllable or `str.isalnum()`.
fn is_token_char(ch: char) -> bool {
    ('가'..='힣').contains(&ch) || ch.is_alphanumeric()
}

/// `text.find(name, start)` over code points.
fn find_from(text: &[char], name: &[char], start: usize) -> Option<usize> {
    if name.is_empty() || name.len() > text.len() {
        return None;
    }
    (start..=text.len() - name.len()).find(|at| text[*at..*at + name.len()] == *name)
}

/// `news_velocity._mention_indices` without a dictionary (the particle rule): where `name` stands
/// as a token, alone or followed by a particle.
fn mention_indices(text: &[char], name: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut start = 0;
    while let Some(at) = find_from(text, name, start) {
        start = at + 1;
        if at > 0 && is_token_char(text[at - 1]) {
            continue;
        }
        let end = at + name.len();
        let mut stop = end;
        while stop < text.len() && is_token_char(text[stop]) {
            stop += 1;
        }
        if stop > end {
            let suffix: String = text[end..stop].iter().collect();
            if !PARTICLE_SUFFIXES.contains(&suffix.as_str()) {
                continue;
            }
        }
        out.push(at);
    }
    out
}

/// `news_velocity._is_enumeration_mention`: every mention sits in a list (a separator before or
/// after, or ` 등` after).
fn is_enumeration_mention(text: &[char], name: &[char]) -> bool {
    let indices = mention_indices(text, name);
    if indices.is_empty() {
        return false;
    }
    indices.iter().all(|at| {
        let before = at.checked_sub(1).map(|i| text[i]);
        let after = &text[at + name.len()..];
        let enum_before = before.is_some_and(|ch| ENUM_SEPARATORS.contains(&ch));
        let enum_after = after.first().is_some_and(|ch| ENUM_SEPARATORS.contains(ch))
            || after.starts_with(&[' ', '등']);
        enum_before || enum_after
    })
}

/// `news_velocity.explain_relevance(name, title, description)[0]` (no dictionary).
pub fn is_relevant(name: &str, title: &str, description: &str) -> bool {
    let name = py_strip(name);
    if name.is_empty() {
        return true;
    }
    let name: Vec<char> = name.chars().collect();
    let title_c = clean_text(title);
    let title_chars: Vec<char> = title_c.chars().collect();
    if !mention_indices(&title_chars, &name).is_empty() {
        return true;
    }
    let desc_c = clean_text(description);
    let desc_chars: Vec<char> = desc_c.chars().collect();
    if mention_indices(&desc_chars, &name).is_empty() {
        return false;
    }
    if is_enumeration_mention(&desc_chars, &name) {
        return false;
    }
    FINANCIAL_CONTEXT_KEYWORDS
        .iter()
        .any(|keyword| title_c.contains(keyword) || desc_c.contains(keyword))
}

/// `item.get(key) if isinstance(item.get(key), str) else ""`.
pub fn text_of(item: &serde_json::Map<String, Value>, key: &str) -> String {
    item.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// An item's `pubDate` as `parse_news_articles` reads it: present, RFC 2822, with a zone — else
/// `None` (the item is skipped).
pub fn item_date(item: &serde_json::Map<String, Value>) -> Option<PyDateTime> {
    let raw_date = item.get("pubDate");
    if !truthy_opt(raw_date) {
        return None;
    }
    raw_date
        .and_then(Value::as_str)
        .and_then(parsedate_to_datetime)
        .filter(|moment| moment.offset_secs.is_some())
}

/// An item's URL as `parse_news_articles` reads it: `originallink`, else `link`.
pub fn item_url(item: &serde_json::Map<String, Value>) -> String {
    [item.get("originallink"), item.get("link")]
        .into_iter()
        .flatten()
        .find(|value| truthy(value))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The item objects of one Naver news search (`display`, newest first) as Naver sent them, before
/// any filter — the read [`fetch_naver_news`] filters and the KR company news keeps raw
/// (`kr_company_news`); `Err` where Python raised (a failed call, an answer without an item list,
/// an item that is not an object).
///
/// # Errors
///
/// As above, `"<exception>: <detail>"` without any key value.
pub async fn fetch_naver_items<H: PublicJson>(
    http: &H,
    query: &str,
    (client_id, client_secret): (&str, &str),
    display: usize,
) -> Result<Vec<serde_json::Map<String, Value>>, String> {
    let display = display.clamp(1, 100).to_string();
    let params = [
        ("query", query),
        ("display", display.as_str()),
        ("sort", "date"),
    ];
    let headers = [
        ("X-Naver-Client-Id", client_id),
        ("X-Naver-Client-Secret", client_secret),
    ];
    let raw = http
        .get_json_keyed(NAVER_NEWS_URL, &params, &headers, NAVER_TIMEOUT)
        .await
        .map_err(|error| format!("NaverNewsError: {error}"))?;
    let Value::Object(raw) = raw else {
        return Err("AttributeError: the Naver answer is not an object".to_owned());
    };
    let items = match raw.get("items") {
        None => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => {
            return Err("NaverNewsParseError: items must be list".to_owned());
        }
    };
    // The relevance filter keeps a non-object item; the parser then fails the search.
    items
        .iter()
        .map(|item| match item {
            Value::Object(item) => Ok(item.clone()),
            _ => Err("AttributeError: a Naver item is not an object".to_owned()),
        })
        .collect()
}

/// `fetch_naver_news(query, client_id=…, client_secret=…, display=…)`: the relevance-filtered,
/// dated articles of one search ([`fetch_naver_items`]), in the answer's order.
///
/// # Errors
///
/// As [`fetch_naver_items`].
pub async fn fetch_naver_news<H: PublicJson>(
    http: &H,
    query: &str,
    keys: (&str, &str),
    display: usize,
) -> Result<Vec<NaverArticle>, String> {
    let items = fetch_naver_items(http, query, keys, display).await?;
    let mut articles = Vec::new();
    for item in &items {
        if !is_relevant(
            query,
            &text_of(item, "title"),
            &text_of(item, "description"),
        ) {
            continue;
        }
        let Some(pub_date) = item_date(item) else {
            continue;
        };
        articles.push(NaverArticle {
            pub_date,
            title: text_of(item, "title"),
            url: item_url(item),
        });
    }
    Ok(articles)
}

/// `_normalized_headline`: whitespace removed, case folded (module doc).
fn normalized_headline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in replace_space_runs(text, "").to_lowercase().chars() {
        match ch {
            'ß' => out.push_str("ss"),
            'ſ' => out.push('s'),
            'ς' => out.push('σ'),
            other => out.push(other),
        }
    }
    out
}

/// Python `len(x)` of a stored value (`rows` of the existing file); `Err` where `len` raises.
fn py_len(value: &Value) -> Result<i64, String> {
    let count = match value {
        Value::Array(items) => items.len(),
        Value::Object(map) => map.len(),
        Value::String(text) => text.chars().count(),
        other => {
            return Err(format!(
                "TypeError: object of type {} has no len()",
                if other.is_number() { "number" } else { "bool" }
            ));
        }
    };
    Ok(i64::try_from(count).unwrap_or(i64::MAX))
}

/// The stored file's row count (`len((existing or {}).get("rows") or [])`).
fn existing_row_count(path: &Path) -> Result<i64, String> {
    let existing = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let Some(existing) = existing.filter(truthy) else {
        return Ok(0);
    };
    let Value::Object(existing) = existing else {
        return Err("AttributeError: the stored kr_market_news is not an object".to_owned());
    };
    match existing.get("rows") {
        Some(rows) if truthy(rows) => py_len(rows),
        _ => Ok(0),
    }
}

/// The stored file aged out at `now` (module doc): when it holds rows whose stored time — the
/// file's `generated_at_utc`, else (no readable stamp) the file's modification time, else none —
/// is more than [`NAVER_RETENTION_DAYS`] days before `now` or cannot be told at all, the rows are
/// removed, the status set to `EXPIRED` and `expired_rows` written; the other keys stay. Returns
/// the rows the file holds afterwards ([`existing_row_count`]'s reading).
///
/// # Errors
///
/// The stored file is not an object; it cannot be rewritten.
fn expire_stored_rows(path: &Path, now: DateTime<Utc>) -> Result<i64, String> {
    let rows = existing_row_count(path)?;
    if rows == 0 {
        return Ok(0);
    }
    let Some(Value::Object(mut stored)) = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return Ok(rows);
    };
    let stamped = stored
        .get("generated_at_utc")
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|at| (at.with_timezone(&Utc), "generated_at_utc"));
    let stored_at = stamped.or_else(|| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .map(|modified| (DateTime::<Utc>::from(modified), "file_modified"))
    });
    let window_start = now - chrono::Duration::days(NAVER_RETENTION_DAYS);
    if stored_at.is_some_and(|(at, _)| at >= window_start) {
        return Ok(rows);
    }
    stored.insert("rows".to_owned(), json!([]));
    stored.insert("status".to_owned(), json!("EXPIRED"));
    stored.insert(
        "expired_rows".to_owned(),
        json!({
            "count": rows,
            "stored_at_utc": stored_at.map(|(at, _)| iso_utc(at)),
            "stored_basis": stored_at.map(|(_, basis)| basis),
            "removed_at_utc": iso_utc(now),
            "retention_days": NAVER_RETENTION_DAYS,
            "reason": NAVER_RETENTION_REASON,
        }),
    );
    write_json(path, &Value::Object(stored))?;
    Ok(0)
}

/// One kept row before the sort.
struct NewsRow {
    topic: &'static str,
    title: String,
    url: String,
    published_at: String,
}

/// `refresh_kr_market_news(settings, state_dir, now=now)` (module doc).
///
/// # Errors
///
/// Every topic failed and none gave a row; the stored file is not an object; the file cannot be
/// written.
pub async fn kr_market_news<H: PublicJson, A>(
    ctx: &DeskContext<H, A>,
    now: DateTime<Utc>,
) -> Result<AxisOutcome, String> {
    let path = ctx.state_dir.join(KR_MARKET_NEWS_FILE);
    let (Some(client_id), Some(client_secret)) = (
        ctx.producer.get("NAVER_CLIENT_ID"),
        ctx.producer.get("NAVER_CLIENT_SECRET"),
    ) else {
        let rows = expire_stored_rows(&path, now)?;
        return Ok(AxisOutcome::new("UNAVAILABLE_NO_CREDENTIALS", Some(rows)));
    };
    let mut rows: Vec<NewsRow> = Vec::new();
    let mut failed_topics: Vec<&str> = Vec::new();
    for (topic, query, aliases) in KR_MARKET_NEWS_TOPICS {
        let articles = match fetch_naver_news(
            &ctx.http,
            query,
            (client_id, client_secret),
            KR_MARKET_NEWS_DISPLAY,
        )
        .await
        {
            Ok(articles) => articles,
            Err(_) => {
                failed_topics.push(topic);
                continue;
            }
        };
        let aliases: Vec<String> = aliases.iter().copied().map(normalized_headline).collect();
        for article in articles {
            let title = strip_tags(&html_unescape(&article.title), "");
            let title = py_strip(&title);
            if title.is_empty() {
                continue;
            }
            let normalized = normalized_headline(title);
            if !aliases
                .iter()
                .any(|alias| normalized.contains(alias.as_str()))
            {
                continue;
            }
            rows.push(NewsRow {
                topic,
                title: py_clip(title, 300),
                url: article.url,
                published_at: article.pub_date.isoformat(),
            });
        }
    }
    if rows.is_empty() && !failed_topics.is_empty() {
        // No new file: the stored rows still leave once past the terms' window. The fetch
        // failure stays the error; a stored file that cannot be aged out is named beside it.
        let stored = expire_stored_rows(&path, now)
            .err()
            .map(|error| format!("; stored file: {error}"))
            .unwrap_or_default();
        return Err(format!(
            "RuntimeError: KR market news fetch failed for {}/{} topics{stored}",
            failed_topics.len(),
            KR_MARKET_NEWS_TOPICS.len()
        ));
    }
    // A stable sort, newest first: equal stamps keep the topics' order (Python's reverse sort).
    rows.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut deduped: Vec<Value> = Vec::new();
    for row in rows {
        let key_source = if row.url.is_empty() {
            &row.title
        } else {
            &row.url
        };
        let key = py_strip(key_source).to_lowercase();
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        deduped.push(json!({
            "market": "KR",
            "topic": row.topic,
            "title": row.title,
            "url": row.url,
            "published_at": row.published_at,
            "source": "Naver News Search",
        }));
        if deduped.len() >= KR_MARKET_NEWS_MAX_ROWS {
            break;
        }
    }
    let status = if !failed_topics.is_empty() {
        "PARTIAL"
    } else if deduped.is_empty() {
        "EMPTY"
    } else {
        "OK"
    };
    let count = i64::try_from(deduped.len()).unwrap_or(i64::MAX);
    let topics: Vec<&str> = KR_MARKET_NEWS_TOPICS
        .iter()
        .map(|(topic, _, _)| *topic)
        .collect();
    let payload = json!({
        "schema": "kr_market_news.v1",
        "status": status,
        "generated_at_utc": iso_utc(now),
        "source": "Naver News Search API",
        "topics": topics,
        "failed_topics": failed_topics,
        "rows": deduped,
    });
    write_json(&path, &payload)?;
    Ok(AxisOutcome::new(status, Some(count)))
}

#[cfg(test)]
mod tests {
    use super::super::producer::ProducerKeys;
    use super::super::testing::{
        FakeHttp, ScriptedKis, assert_json_eq, context, producer_keys, scratch_dir,
    };
    use super::*;

    const NOW: &str = "2026-08-23T00:20:05.250000+00:00";

    fn dir(tag: &str) -> std::path::PathBuf {
        scratch_dir(&format!("kr-news-{tag}"))
    }

    fn keys(id: Option<&str>, secret: Option<&str>) -> ProducerKeys {
        let mut pairs = Vec::new();
        if let Some(id) = id {
            pairs.push(("NAVER_CLIENT_ID", id));
        }
        if let Some(secret) = secret {
            pairs.push(("NAVER_CLIENT_SECRET", secret));
        }
        producer_keys(&pairs)
    }

    fn answer(text: &str) -> Result<Value, &'static str> {
        Ok(serde_json::from_str(text).expect("a recorded body"))
    }

    /// Recorded Naver bodies of the market news queries (the item shapes Naver's search API
    /// answers — as the retired Python market-news job and its tests recorded them), by query.
    fn recorded() -> FakeHttp {
        let mut http = FakeHttp::default();
        let by = |query: &str| format!("{NAVER_NEWS_URL}?query={query}");
        http.by_query.insert(by("증시"), answer(r#"{"items": [
            {"title": "<b>증시</b> 시장 영향 점검", "originallink": "https://news.example.com/shared",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:15:00 +0900"},
            {"title": "주식시장 &quot;반등&quot; 기대", "originallink": "https://news.example.com/m2",
             "description": "증시 주가 급등 기대", "pubDate": "Sun, 23 Aug 2026 09:20:00 +0900"},
            {"title": "삼성전자·SK하이닉스 등 대형주", "originallink": "https://news.example.com/m3",
             "description": "증시·환율 등 혼조 급락", "pubDate": "Sun, 23 Aug 2026 09:21:00 +0900"},
            {"title": "증시는 숨고르기", "originallink": "https://news.example.com/m4",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:15:00 +0900"},
            {"title": "증시전문가 전망", "originallink": "https://news.example.com/m5",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:22:00 +0900"},
            {"title": "증시 날짜 없음", "originallink": "https://news.example.com/m6",
             "description": ""},
            {"title": "증시 시간대 미표기", "originallink": "https://news.example.com/m7",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:30:00 -0000"}]}"#));
        http.by_query.insert(by("코스피"), answer(r#"{"items": [
            {"title": "<b>코스피</b> 시장 영향 점검", "originallink": "https://news.example.com/kospi",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:15:00 +0900"},
            {"title": "KOSPI 2,600 회복 … 외국인 순매수", "originallink": "https://news.example.com/k2",
             "description": "코스피 거래량 급증", "pubDate": "Sat, 22 Aug 2026 23:00:00 GMT"},
            {"title": "KOSPI 2,600 회복", "originallink": "https://news.example.com/k3",
             "description": "코스피 지수 상승", "pubDate": "Sun, 23 Aug 2026 09:10:00 +0900"},
            {"title": "프로야구 관중 신기록", "originallink": "https://news.example.com/k4",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:11:00 +0900"}]}"#));
        http.by_query.insert(
            by("환율"),
            answer(
                r#"{"items": [
            {"title": "원·달러 환율 1,390원 마감", "originallink": "https://news.example.com/fx1",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:05:00 +0900"},
            {"title": "환경부 신규 규제 발표", "originallink": "https://news.example.com/fx2",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:06:00 +0900"}]}"#,
            ),
        );
        http.by_query.insert(by("금리"), Err("HTTPStatusError"));
        http.by_query
            .insert(by("연준"), answer(r#"{"items": "not-a-list"}"#));
        http.by_query.insert(by("유가"), answer(r#"{"items": []}"#));
        http.by_query.insert(
            by("관세"),
            answer(
                r#"{"items": [
            {"title": "관세 협상 타결", "originallink": "https://news.example.com/shared",
             "description": "", "pubDate": "Sun, 23 Aug 2026 08:00:00 +0900"}]}"#,
            ),
        );
        http.by_query.insert(by("반도체"), answer(r#"{"items": [
            {"title": "&lt;반도체&gt; HBM 수출 &amp; 투자", "originallink": "https://news.example.com/s1",
             "description": "", "pubDate": "Sun, 23 Aug 2026 09:15:00 +0900"}]}"#));
        http
    }

    /// The Python axis' file on the same answers at the same instant (`gen_kr_market_news.py`):
    /// the relevance filter (a description mention with a financial word kept, a list mention and
    /// a prefixed word dropped), undated and naive items skipped, the tag strip after the
    /// unescape, the text sort over mixed offsets, the URL dedupe, four failed topics.
    const OBSERVED: &str = r#"{"schema": "kr_market_news.v1", "status": "PARTIAL",
        "generated_at_utc": "2026-08-23T00:20:05.250000+00:00", "source": "Naver News Search API",
        "topics": ["MARKET", "KOSPI", "KOSDAQ", "FX", "RATES", "FED", "OIL", "TRADE",
                   "SEMICONDUCTOR", "BATTERY"],
        "failed_topics": ["KOSDAQ", "RATES", "FED", "BATTERY"],
        "rows": [
         {"market": "KR", "topic": "MARKET", "title": "주식시장 \"반등\" 기대",
          "url": "https://news.example.com/m2", "published_at": "2026-08-23T09:20:00+09:00",
          "source": "Naver News Search"},
         {"market": "KR", "topic": "MARKET", "title": "증시 시장 영향 점검",
          "url": "https://news.example.com/shared", "published_at": "2026-08-23T09:15:00+09:00",
          "source": "Naver News Search"},
         {"market": "KR", "topic": "MARKET", "title": "증시는 숨고르기",
          "url": "https://news.example.com/m4", "published_at": "2026-08-23T09:15:00+09:00",
          "source": "Naver News Search"},
         {"market": "KR", "topic": "KOSPI", "title": "코스피 시장 영향 점검",
          "url": "https://news.example.com/kospi", "published_at": "2026-08-23T09:15:00+09:00",
          "source": "Naver News Search"},
         {"market": "KR", "topic": "SEMICONDUCTOR", "title": "HBM 수출 & 투자",
          "url": "https://news.example.com/s1", "published_at": "2026-08-23T09:15:00+09:00",
          "source": "Naver News Search"},
         {"market": "KR", "topic": "FX", "title": "원·달러 환율 1,390원 마감",
          "url": "https://news.example.com/fx1", "published_at": "2026-08-23T09:05:00+09:00",
          "source": "Naver News Search"},
         {"market": "KR", "topic": "KOSPI", "title": "KOSPI 2,600 회복 … 외국인 순매수",
          "url": "https://news.example.com/k2", "published_at": "2026-08-22T23:00:00+00:00",
          "source": "Naver News Search"}]}"#;

    /// The Python axis' file and result on the recorded answers; every call keyed with the two
    /// Naver headers, `display=15`, no key value in the recorded calls.
    #[tokio::test]
    async fn the_python_axis_file_on_recorded_answers() {
        let state = dir("observed");
        let http = recorded();
        let calls = http.calls.clone();
        let mut ctx = context(http, Err("none".into()), state.clone(), NOW);
        ctx.producer = keys(Some("naver-id"), Some("naver-secret"));
        let now = ctx.now();
        let outcome = kr_market_news(&ctx, now).await.expect("observed");
        assert_eq!(outcome, AxisOutcome::new("PARTIAL", Some(7)));
        let written: Value = serde_json::from_slice(
            &std::fs::read(state.join(KR_MARKET_NEWS_FILE)).expect("written"),
        )
        .expect("json");
        assert_json_eq(&written, &serde_json::from_str(OBSERVED).expect("expected"));
        let calls = calls.lock().expect("calls").clone();
        assert_eq!(calls.len(), 10);
        assert!(calls.iter().all(|call| call
            == &format!(
                "KEYED {NAVER_NEWS_URL}?query&display&sort \
                 [X-Naver-Client-Id,X-Naver-Client-Secret]"
            )));
        assert!(!calls.concat().contains("naver-id") && !calls.concat().contains("naver-secret"));
        let _ = std::fs::remove_dir_all(state);
    }

    /// Without both keys the stored file is untouched and its row count reported; every topic
    /// failing is the Python error; every topic empty is `EMPTY` (the Python values of the same
    /// cases).
    #[tokio::test]
    async fn no_keys_all_failed_and_empty_as_python() {
        let state = dir("blank");
        std::fs::create_dir_all(&state).expect("state");
        let stored = r#"{"schema": "kr_market_news.v1", "status": "OK", "rows": [{"title": "a"}, {"title": "b"}, {"title": "c"}]}"#;
        std::fs::write(state.join(KR_MARKET_NEWS_FILE), stored).expect("stored");
        let mut ctx = context(recorded(), Err("none".into()), state.clone(), NOW);
        ctx.producer = keys(Some("naver-id"), None);
        let now = ctx.now();
        assert_eq!(
            kr_market_news(&ctx, now).await,
            Ok(AxisOutcome::new("UNAVAILABLE_NO_CREDENTIALS", Some(3)))
        );
        assert_eq!(
            std::fs::read_to_string(state.join(KR_MARKET_NEWS_FILE)).expect("kept"),
            stored
        );

        let failing = dir("failed");
        let mut ctx = context(
            FakeHttp::default(),
            Err::<ScriptedKis, _>("none".into()),
            failing.clone(),
            NOW,
        );
        ctx.producer = keys(Some("naver-id"), Some("naver-secret"));
        assert_eq!(
            kr_market_news(&ctx, now).await,
            Err("RuntimeError: KR market news fetch failed for 10/10 topics".to_owned())
        );
        assert!(!failing.join(KR_MARKET_NEWS_FILE).exists());

        let empty = dir("empty");
        let mut http = FakeHttp::default();
        http.answers
            .insert(NAVER_NEWS_URL.to_owned(), answer(r#"{"items": []}"#));
        let mut ctx = context(http, Err("none".into()), empty.clone(), NOW);
        ctx.producer = keys(Some("naver-id"), Some("naver-secret"));
        assert_eq!(
            kr_market_news(&ctx, now).await,
            Ok(AxisOutcome::new("EMPTY", Some(0)))
        );
        let written: Value = serde_json::from_slice(
            &std::fs::read(empty.join(KR_MARKET_NEWS_FILE)).expect("written"),
        )
        .expect("json");
        assert_json_eq(
            &written,
            &serde_json::from_str(
                r#"{"schema": "kr_market_news.v1", "status": "EMPTY",
                "generated_at_utc": "2026-08-23T00:20:05.250000+00:00",
                "source": "Naver News Search API",
                "topics": ["MARKET", "KOSPI", "KOSDAQ", "FX", "RATES", "FED", "OIL", "TRADE",
                           "SEMICONDUCTOR", "BATTERY"],
                "failed_topics": [], "rows": []}"#,
            )
            .expect("expected"),
        );
        for path in [state, failing, empty] {
            let _ = std::fs::remove_dir_all(path);
        }
    }

    /// K1 (Naver search API terms 2.4): with no search this cycle — no keys, or every topic
    /// failed — the stored rows still go once their stored time (`generated_at_utc`) is more than
    /// 21 days before now; a file inside the window is left byte for byte.
    #[tokio::test]
    async fn stored_rows_age_out_past_the_terms_window_without_a_search() {
        let stored = |stamp: &str| {
            format!(
                r#"{{"schema": "kr_market_news.v1", "status": "OK", "generated_at_utc": "{stamp}", "source": "Naver News Search API", "rows": [{{"title": "a"}}, {{"title": "b"}}]}}"#
            )
        };
        // NOW is 2026-08-23T00:20:05.25Z: the window starts 2026-08-02T00:20:05.25Z.
        let inside = stored("2026-08-02T00:20:05.250000+00:00");
        let past = stored("2026-08-02T00:20:05.249999+00:00");
        let expired = serde_json::json!({
            "schema": "kr_market_news.v1", "status": "EXPIRED",
            "generated_at_utc": "2026-08-02T00:20:05.249999+00:00",
            "source": "Naver News Search API", "rows": [],
            "expired_rows": {
                "count": 2, "stored_at_utc": "2026-08-02T00:20:05.249999+00:00",
                "stored_basis": "generated_at_utc",
                "removed_at_utc": "2026-08-23T00:20:05.250000+00:00",
                "retention_days": NAVER_RETENTION_DAYS, "reason": NAVER_RETENTION_REASON,
            },
        });

        let keyless = dir("expire-keyless");
        std::fs::create_dir_all(&keyless).expect("state");
        let file = keyless.join(KR_MARKET_NEWS_FILE);
        std::fs::write(&file, &inside).expect("stored");
        let mut ctx = context(recorded(), Err("none".into()), keyless.clone(), NOW);
        ctx.producer = keys(None, None);
        let now = ctx.now();
        assert_eq!(
            kr_market_news(&ctx, now).await,
            Ok(AxisOutcome::new("UNAVAILABLE_NO_CREDENTIALS", Some(2)))
        );
        assert_eq!(std::fs::read_to_string(&file).expect("kept"), inside);
        std::fs::write(&file, &past).expect("stored");
        assert_eq!(
            kr_market_news(&ctx, now).await,
            Ok(AxisOutcome::new("UNAVAILABLE_NO_CREDENTIALS", Some(0)))
        );
        let written: Value =
            serde_json::from_slice(&std::fs::read(&file).expect("written")).expect("json");
        assert_json_eq(&written, &expired);

        let failing = dir("expire-failed");
        std::fs::create_dir_all(&failing).expect("state");
        let file = failing.join(KR_MARKET_NEWS_FILE);
        std::fs::write(&file, &past).expect("stored");
        let mut ctx = context(
            FakeHttp::default(),
            Err::<ScriptedKis, _>("none".into()),
            failing.clone(),
            NOW,
        );
        ctx.producer = keys(Some("naver-id"), Some("naver-secret"));
        assert_eq!(
            kr_market_news(&ctx, now).await,
            Err("RuntimeError: KR market news fetch failed for 10/10 topics".to_owned())
        );
        let written: Value =
            serde_json::from_slice(&std::fs::read(&file).expect("written")).expect("json");
        assert_json_eq(&written, &expired);
        for path in [keyless, failing] {
            let _ = std::fs::remove_dir_all(path);
        }
    }

    /// `explain_relevance` cases of `test_news_velocity.py` (fallback mode).
    #[test]
    fn relevance_as_the_python_filter() {
        assert!(is_relevant(
            "카카오",
            "IT 업계 동향",
            "카카오 주가 급등에 투자자 관심"
        ));
        assert!(!is_relevant(
            "카카오",
            "IT 업계 동향",
            "카카오 서비스 화면 캡처"
        ));
        assert!(is_relevant("", "아무 기사", ""));
        assert!(is_relevant(
            "현대해상",
            "강연하는 정경선 <b>현대해상</b> 부사장",
            ""
        ));
        assert!(!is_relevant(
            "카카오",
            "10만 인공위성 시대…스타트업에 250억",
            "카카오 등 증권가 관심"
        ));
        assert!(!is_relevant(
            "카카오",
            "돌아온 외국인…코스피 7200 회복",
            "카카오 등 대형주 매수세 확산"
        ));
        assert!(is_relevant(
            "대한광통신",
            "통신장비 업종 들썩",
            "대한광통신 주가 급등"
        ));
        assert!(is_relevant(
            "한화",
            "방산 수출 확대",
            "한화 3조원 공급계약 체결"
        ));
        assert!(!is_relevant("카카오", "카카오페이 결제액 최대", ""));
        assert!(is_relevant("카카오", "카카오는 신사업 발표", ""));
        assert!(!is_relevant(
            "삼성전자",
            "스페인 축구 소식",
            "삼성전자 TV 로 시청"
        ));
    }
}
