//! `public_figures` → `public_figure_posts.sqlite3` (`refresh_desk_market_data.refresh_public_figures`
//! with `public_figure_feed.fetch_public_figure_posts` and `public_figure_store.PublicFigureStore`):
//! the verified official sources of the desk's people radar, their RSS / Atom posts of the last 7
//! days kept as immutable evidence.
//!
//! # Sources
//!
//! The registry `config/public_figure_sources.json` (`public_figure_sources.v1`). A source is
//! refused by code before any call: an unverified identity, an unsupported platform, a feed or
//! evidence URL that is not `https://` with a host, X (needs its API), a platform other than RSS
//! (no adapter). A feed is refused unread when it carries a DTD (`<!doctype` / `<!entity`, the
//! entity-amplification guard); a failed call, a body over 2 MB or a document that is not XML is
//! `FETCH_ERROR` with the exception's name. Items are `.//item` (else Atom `.//entry`), read as
//! ElementTree reads them ([`super::xmltree`]); an item whose link is not https on the feed's own
//! host, without a date or without a title is dropped and counted by reason.
//!
//! # A post
//!
//! Title and excerpt are unescaped, their tags made spaces, whitespace collapsed, the first 25
//! words kept; the date is UTC `Z` (ISO, else RFC 2822; a naive time is UTC); `post_id` =
//! sha256 of `person_id \n guid-or-link`, `raw_sha256` = sha256 of `title \n excerpt \n link`.
//! Posts older than 7 days are left out (a text comparison of the `Z` stamps, as Python), the
//! first of a duplicate id kept, newest first.
//!
//! # The store
//!
//! `capture` statement for statement: the same tables and index (the desk reads them —
//! `legacy_import::desk_projection::figures`), one transaction; a new post is inserted with its
//! canonical JSON (sorted keys, compact, non-ASCII kept — the same bytes as Python's); a post
//! already stored is never rewritten — when its content other than `collected_at_utc` changed,
//! the new observation is appended to `public_figure_post_revisions` (idempotent per content) and
//! returned. `PARTIAL` when any source or item was refused, `row_count` = the posts.
//!
//! Differences from the Python fetch (the shared client of this process): the feed request
//! follows redirects and sends this process' user agent (Python: no redirects, its own agent); a
//! body that is not UTF-8 is `FETCH_ERROR DecodingError` (Python decoded with replacement
//! characters). No recorded Atom feed exists in the Python tests: the Atom path is implemented
//! from the Python code, its parity is not captured.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::clock::iso_utc;
use super::market_data::AxisOutcome;
use super::pytext::{html_unescape, parsedate_to_datetime, py_split, strip_tags};
use super::store::sha256_hex;
use super::xmltree::{XmlElement, parse_document};
use super::{DeskContext, PublicJson};
use crate::legacy_import::desk_projection::pyv::{isoformat_utc, py_eq, str_or_empty};
use crate::legacy_import::py::{fromisoformat_utc, py_float_repr, py_str, py_strip, truthy};

/// The registry below the config directory.
pub const PUBLIC_FIGURE_SOURCES: &str = "public_figure_sources.json";
/// `PUBLIC_FIGURE_STORE_FILENAME` below the state directory.
pub const PUBLIC_FIGURE_STORE_FILE: &str = "public_figure_posts.sqlite3";
/// `_default_fetch`'s timeout.
pub const FEED_TIMEOUT: Duration = Duration::from_secs(15);
/// `_default_fetch`'s body cap (bytes).
pub const FEED_SIZE_CAP: usize = 2_000_000;
/// How far back a post is kept (`now - timedelta(days=7)`).
pub const LOOKBACK_DAYS: i64 = 7;
/// The revision receipt's reason.
pub const SOURCE_CONTENT_REVISED: &str = "SOURCE_CONTENT_REVISED";

const VERIFICATIONS: [&str; 3] = ["DOMAIN_OWNED", "DOMAIN_LINKED", "ACCOUNT_DOMAIN_LINKED"];
const PLATFORMS: [&str; 5] = [
    "RSS",
    "BLUESKY_PUBLIC",
    "MASTODON_PUBLIC",
    "YOUTUBE_ATOM",
    "X_OFFICIAL",
];
const XML_DECLARATION_TOKENS: [&str; 2] = ["<!doctype", "<!entity"];
const ATOM: Option<&str> = Some("http://www.w3.org/2005/Atom");
const DUBLIN_CORE: Option<&str> = Some("http://purl.org/dc/elements/1.1/");

/// The store's tables and index (`PublicFigureStore.__init__`).
const STORE_DDL: &str = "
                CREATE TABLE IF NOT EXISTS public_figure_posts (
                  post_id TEXT PRIMARY KEY,
                  person_id TEXT NOT NULL,
                  published_at_utc TEXT NOT NULL,
                  collected_at_utc TEXT NOT NULL,
                  source_url TEXT NOT NULL,
                  raw_title TEXT,
                  raw_excerpt TEXT,
                  raw_sha256 TEXT NOT NULL,
                  mapped_symbols_json TEXT NOT NULL,
                  interpretation_json TEXT,
                  payload_json TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS public_figure_published
                ON public_figure_posts(published_at_utc DESC);
                CREATE TABLE IF NOT EXISTS public_figure_post_revisions (
                  post_id TEXT NOT NULL,
                  revision_sha256 TEXT NOT NULL,
                  observed_at_utc TEXT NOT NULL,
                  payload_json TEXT NOT NULL,
                  PRIMARY KEY (post_id, revision_sha256)
                );
                ";

/// One refusal or drop (`FeedError`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedError {
    /// The source's `person_id` (`UNKNOWN` without one).
    pub person_id: String,
    /// The reason code.
    pub code: String,
    /// The detail (`dropped=N …`, the exception's name, the refused token).
    pub detail: Option<String>,
}

/// What a poll of the registry gave (`FeedReceipt`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedReceipt {
    /// The posts, newest first.
    pub posts: Vec<Map<String, Value>>,
    /// The refusals and drops, in source order.
    pub errors: Vec<FeedError>,
}

/// A stored post that arrived with other content (`_record_revision`'s receipt).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevisionReceipt {
    /// The post.
    pub post_id: String,
    /// sha256 of the new observation's canonical content (without `collected_at_utc`).
    pub revision_sha256: String,
    /// When it was observed (`collected_at_utc`).
    pub observed_at_utc: String,
}

// ── text rules ──────────────────────────────────────────────────────────────────────────

/// `_utc(value)`: an ISO instant (else RFC 2822) as UTC `…Z`, a naive time read as UTC.
fn utc(value: &str) -> Option<String> {
    let text = py_strip(value);
    if text.is_empty() {
        return None;
    }
    let micros = match fromisoformat_utc(text) {
        Some((micros, _)) => micros,
        None => parsedate_to_datetime(text)?.utc_micros(),
    };
    Some(isoformat_utc(micros)?.replace("+00:00", "Z"))
}

/// `_plain_excerpt(value)`: unescaped, tags as spaces, whitespace collapsed, 25 words.
fn plain_excerpt(value: &str) -> String {
    let text = strip_tags(&html_unescape(value), " ");
    py_split(&text)
        .into_iter()
        .take(25)
        .collect::<Vec<_>>()
        .join(" ")
}

/// `urllib.parse.urlsplit(url)`'s scheme and netloc (Python 3.12); `Err` for an unbalanced IPv6
/// bracket, where Python raised `ValueError`.
fn urlsplit(url: &str) -> Result<(String, String), String> {
    let url: String = url
        .trim_start_matches(|ch: char| ch <= ' ')
        .chars()
        .filter(|ch| !matches!(ch, '\t' | '\r' | '\n'))
        .collect();
    let mut rest = url.as_str();
    let mut scheme = String::new();
    if let Some(colon) = rest.find(':') {
        let head = &rest[..colon];
        if colon > 0
            && head.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && head
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
        {
            scheme = head.to_ascii_lowercase();
            rest = &rest[colon + 1..];
        }
    }
    let netloc = match rest.strip_prefix("//") {
        Some(after) => {
            let end = after.find(['/', '?', '#']).unwrap_or(after.len());
            &after[..end]
        }
        None => "",
    };
    if netloc.contains('[') != netloc.contains(']') {
        return Err("ValueError: Invalid IPv6 URL".to_owned());
    }
    Ok((scheme, netloc.to_owned()))
}

/// `SplitResult.hostname`: lower-case, without user info, port or IPv6 brackets.
fn hostname(netloc: &str) -> Option<String> {
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, host)| host);
    let host = match hostinfo.split_once('[') {
        Some((_, bracketed)) => bracketed
            .split_once(']')
            .map_or(bracketed, |(host, _)| host),
        None => hostinfo.split_once(':').map_or(hostinfo, |(host, _)| host),
    };
    if host.is_empty() {
        return None;
    }
    Some(match host.split_once('%') {
        Some((name, zone)) => format!("{}%{zone}", name.to_lowercase()),
        None => host.to_lowercase(),
    })
}

/// `urlparse(text).hostname`.
fn url_host(text: &str) -> Result<Option<String>, String> {
    Ok(hostname(&urlsplit(text)?.1))
}

/// `_safe_https(text, host=host)`: the stripped URL when it is `https` with a host (that host).
fn safe_https(text: &str, host: Option<&str>) -> Result<Option<String>, String> {
    let text = py_strip(text);
    let (scheme, netloc) = urlsplit(text)?;
    let Some(found) = hostname(&netloc) else {
        return Ok(None);
    };
    if scheme != "https" || host.is_some_and(|host| host != found) {
        return Ok(None);
    }
    Ok(Some(text.to_owned()))
}

// ── one feed ────────────────────────────────────────────────────────────────────────────

/// Why a feed gave nothing (`_fetch_rss` raised).
enum FeedFailure {
    /// `FeedContentRejected`: the refused token.
    Rejected(String),
    /// Any other exception: its name.
    Failed(String),
}

/// `str(node.get("href") or node.text or "").strip()` of the first tag present.
fn field(item: &XmlElement, names: &[(Option<&str>, &str)]) -> String {
    for (namespace, local) in names {
        if let Some(node) = item.find(*namespace, local) {
            let href = node.attribute("href").filter(|href| !href.is_empty());
            let text = href.or(node.text.as_deref()).unwrap_or_default();
            return py_strip(text).to_owned();
        }
    }
    String::new()
}

/// `_fetch_rss(source, fetch, collected_at)`: the feed's posts and a drop receipt per reason.
async fn fetch_rss<H: PublicJson>(
    http: &H,
    source: &Map<String, Value>,
    collected_at: &str,
) -> Result<(Vec<Map<String, Value>>, Vec<FeedError>), FeedFailure> {
    let failed = |name: &str| FeedFailure::Failed(name.to_owned());
    let feed_url = source.get("url").map(py_str).unwrap_or_default();
    let feed_host = url_host(&feed_url).map_err(|_| failed("ValueError"))?;
    let person_id = match source.get("person_id") {
        Some(value) if truthy(value) => py_str(value),
        _ => "UNKNOWN".to_owned(),
    };
    let body = http
        .get_text(&feed_url, &[], FEED_TIMEOUT)
        .await
        .map_err(|error| failed(error.kind))?;
    if body.len() > FEED_SIZE_CAP {
        return Err(failed("ValueError"));
    }
    let lowered = body.to_lowercase();
    if let Some(token) = XML_DECLARATION_TOKENS
        .iter()
        .find(|token| lowered.contains(*token))
    {
        return Err(FeedFailure::Rejected(format!(
            "xml declaration rejected: {token}"
        )));
    }
    let root = parse_document(&body).map_err(|_| failed("ParseError"))?;
    let mut items = root.descendants(None, "item");
    if items.is_empty() {
        items = root.descendants(ATOM, "entry");
    }
    let mut posts = Vec::new();
    let mut drops: BTreeMap<&str, usize> = BTreeMap::new();
    let mut mismatched_hosts: BTreeSet<String> = BTreeSet::new();
    for item in items {
        let published = utc(&field(
            item,
            &[(None, "pubDate"), (DUBLIN_CORE, "date"), (ATOM, "updated")],
        ));
        let link = field(item, &[(None, "link"), (ATOM, "link")]);
        let source_url =
            safe_https(&link, feed_host.as_deref()).map_err(|_| failed("ValueError"))?;
        let title = plain_excerpt(&field(item, &[(None, "title"), (ATOM, "title")]));
        let Some(source_url) = source_url else {
            let link_host = url_host(&link)
                .map_err(|_| failed("ValueError"))?
                .unwrap_or_default();
            if !link_host.is_empty() && Some(link_host.as_str()) != feed_host.as_deref() {
                mismatched_hosts.insert(link_host);
                *drops.entry("ITEM_HOST_MISMATCH").or_default() += 1;
            } else {
                *drops.entry("ITEM_LINK_NOT_HTTPS").or_default() += 1;
            }
            continue;
        };
        let Some(published) = published else {
            *drops.entry("ITEM_MISSING_TIMESTAMP").or_default() += 1;
            continue;
        };
        if title.is_empty() {
            *drops.entry("ITEM_MISSING_TITLE").or_default() += 1;
            continue;
        }
        let raw_excerpt = plain_excerpt(&field(item, &[(None, "description"), (ATOM, "summary")]));
        let guid = field(item, &[(None, "guid"), (None, "id")]);
        let identity = if guid.is_empty() { &source_url } else { &guid };
        let raw_sha256 = sha256_hex(&format!("{title}\n{raw_excerpt}\n{source_url}"));
        // `source["person_id"]` (a `KeyError` without one).
        let person = source.get("person_id").ok_or_else(|| failed("KeyError"))?;
        let display_name = match source.get("display_name") {
            Some(value) if truthy(value) => py_str(value),
            _ => py_str(person),
        };
        let platform = source.get("platform").ok_or_else(|| failed("KeyError"))?;
        let verification = source
            .get("verification")
            .ok_or_else(|| failed("KeyError"))?;
        let post = json!({
            "schema": "public_figure_post.v1",
            "post_id": sha256_hex(&format!("{}\n{identity}", py_str(person))),
            "person_id": py_str(person),
            "display_name": display_name,
            "platform": py_str(platform),
            "verification": py_str(verification),
            "published_at_utc": published,
            "collected_at_utc": collected_at,
            "source_url": source_url,
            "raw_title": title,
            "raw_excerpt": raw_excerpt,
            "raw_sha256": raw_sha256,
            "mapped_symbols": [],
            "interpretation": null,
        });
        if let Value::Object(post) = post {
            posts.push(post);
        }
    }
    let host_text = feed_host.as_deref().unwrap_or("None");
    let dropped = drops
        .into_iter()
        .map(|(code, count)| {
            let mut detail = format!("dropped={count}");
            if code == "ITEM_HOST_MISMATCH" && !mismatched_hosts.is_empty() {
                let hosts: Vec<&str> = mismatched_hosts
                    .iter()
                    .take(3)
                    .map(String::as_str)
                    .collect();
                detail = format!(
                    "{detail} feed_host={host_text} item_hosts={}",
                    hosts.join(",")
                );
            }
            FeedError {
                person_id: person_id.clone(),
                code: code.to_owned(),
                detail: Some(detail),
            }
        })
        .collect();
    Ok((posts, dropped))
}

fn refusal(person_id: &str, code: &str, detail: Option<String>) -> FeedError {
    FeedError {
        person_id: person_id.to_owned(),
        code: code.to_owned(),
        detail,
    }
}

/// `fetch_public_figure_posts(registry, since=since, collected_at_utc=collected_at)` (module
/// doc).
///
/// # Errors
///
/// Where Python raised out of the poll: a registry entry that is not an object, a URL Python's
/// parser refused.
pub async fn fetch_public_figure_posts<H: PublicJson>(
    http: &H,
    registry: &[Value],
    since: &str,
    collected_at: &str,
) -> Result<FeedReceipt, String> {
    let since_utc = utc(since);
    let mut posts: Vec<Map<String, Value>> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut errors = Vec::new();
    for source in registry {
        let Value::Object(source) = source else {
            return Err("AttributeError: a public figure source is not an object".to_owned());
        };
        let text = |key: &str| str_or_empty(source.get(key));
        let person_id = match source.get("person_id") {
            Some(value) if truthy(value) => py_str(value),
            _ => "UNKNOWN".to_owned(),
        };
        let verification = text("verification");
        let platform = text("platform").to_uppercase();
        if !VERIFICATIONS.contains(&verification.as_str()) {
            errors.push(refusal(&person_id, "UNVERIFIED_IDENTITY", None));
            continue;
        }
        if !PLATFORMS.contains(&platform.as_str()) {
            errors.push(refusal(&person_id, "UNSUPPORTED_PLATFORM", None));
            continue;
        }
        if safe_https(&text("url"), None)?.is_none()
            || safe_https(&text("evidence_url"), None)?.is_none()
        {
            errors.push(refusal(&person_id, "URL_NOT_ALLOWLISTED", None));
            continue;
        }
        if platform == "X_OFFICIAL" {
            errors.push(refusal(&person_id, "UNAVAILABLE_REQUIRES_X_API", None));
            continue;
        }
        if platform != "RSS" {
            errors.push(refusal(&person_id, "ADAPTER_NOT_WIRED", None));
            continue;
        }
        let (fetched, dropped) = match fetch_rss(http, source, collected_at).await {
            Ok(feed) => feed,
            Err(FeedFailure::Rejected(detail)) => {
                errors.push(refusal(
                    &person_id,
                    "XML_DECLARATION_REJECTED",
                    Some(detail),
                ));
                continue;
            }
            Err(FeedFailure::Failed(name)) => {
                errors.push(refusal(&person_id, "FETCH_ERROR", Some(name)));
                continue;
            }
        };
        errors.extend(dropped);
        for post in fetched {
            let published = str_or_empty(post.get("published_at_utc"));
            if since_utc
                .as_deref()
                .is_some_and(|since| !since.is_empty() && published.as_str() < since)
            {
                continue;
            }
            let post_id = str_or_empty(post.get("post_id"));
            if seen.insert(post_id) {
                posts.push(post);
            }
        }
    }
    // Newest first; equal stamps keep their order (Python's stable reverse sort).
    posts.sort_by(|a, b| {
        str_or_empty(b.get("published_at_utc")).cmp(&str_or_empty(a.get("published_at_utc")))
    });
    Ok(FeedReceipt { posts, errors })
}

// ── the store ───────────────────────────────────────────────────────────────────────────

/// `_canonical(row)`: sorted keys, `,` / `:` separators, non-ASCII kept.
fn canonical(row: &Map<String, Value>) -> String {
    serde_json::to_string(&Value::Object(row.clone())).unwrap_or_default()
}

/// `json.dumps(value)` with its defaults (`, ` / `: ` separators, `ensure_ascii`): the
/// `mapped_symbols_json` column. Object keys follow the map's order (sorted here; the axis
/// writes an empty list).
fn python_dumps(value: &Value, ensure_ascii: bool) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) if number.is_f64() => number
            .as_f64()
            .map_or_else(|| number.to_string(), py_float_repr),
        Value::Number(number) => number.to_string(),
        Value::String(text) => {
            let encoded = serde_json::to_string(text).unwrap_or_default();
            if !ensure_ascii {
                return encoded;
            }
            let mut out = String::with_capacity(encoded.len());
            for ch in encoded.chars() {
                // `ensure_ascii` escapes everything outside ' '..='~' (DEL included).
                if ch.is_ascii() && ch != '\u{7f}' {
                    out.push(ch);
                } else {
                    let mut units = [0_u16; 2];
                    for unit in ch.encode_utf16(&mut units) {
                        out.push_str(&format!("\\u{unit:04x}"));
                    }
                }
            }
            out
        }
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|item| python_dumps(item, ensure_ascii))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, item)| format!(
                    "{}: {}",
                    python_dumps(&Value::String(key.clone()), ensure_ascii),
                    python_dumps(item, ensure_ascii)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `_sort_key_utc(value)`: an ISO stamp normalised to UTC `Z` for the ordering column; anything
/// else kept verbatim.
fn sort_key_utc(value: Option<&Value>) -> String {
    let text = str_or_empty(value);
    let text = py_strip(&text);
    if text.is_empty() {
        return String::new();
    }
    match fromisoformat_utc(text).and_then(|(micros, _)| isoformat_utc(micros)) {
        Some(iso) => iso.replace("+00:00", "Z"),
        None => text.to_owned(),
    }
}

/// A JSON value bound as Python's `sqlite3` binds the object (`str`, `int`, `float`, `None`).
fn sql(value: Option<&Value>) -> rusqlite::types::Value {
    use rusqlite::types::Value as Sql;
    match value {
        None | Some(Value::Null) => Sql::Null,
        Some(Value::Bool(flag)) => Sql::Integer(i64::from(*flag)),
        Some(Value::Number(number)) => match number.as_i64() {
            Some(int) => Sql::Integer(int),
            None => Sql::Real(number.as_f64().unwrap_or(f64::NAN)),
        },
        Some(Value::String(text)) => Sql::Text(text.clone()),
        Some(other) => Sql::Text(other.to_string()),
    }
}

/// `PublicFigureStore(path).capture(posts)` (module doc): the receipts of the stored posts that
/// arrived with other content.
///
/// # Errors
///
/// A post without `post_id`; the store failed (the transaction is rolled back).
pub fn capture(path: &Path, posts: &[Map<String, Value>]) -> Result<Vec<RevisionReceipt>, String> {
    let sql_error = |error: rusqlite::Error| format!("OperationalError: {error}");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("OSError: {error}"))?;
    }
    let mut conn = Connection::open(path).map_err(sql_error)?;
    conn.busy_timeout(Duration::from_secs(10))
        .map_err(sql_error)?;
    conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
        .map_err(sql_error)?;
    conn.execute_batch(STORE_DDL).map_err(sql_error)?;
    let transaction = conn.transaction().map_err(sql_error)?;
    let mut receipts = Vec::new();
    for row in posts {
        let post_id = py_strip(&str_or_empty(row.get("post_id"))).to_owned();
        if post_id.is_empty() {
            return Err("ValueError: post_id is required".to_owned());
        }
        let payload = canonical(row);
        let existing: Option<String> = transaction
            .query_row(
                "SELECT payload_json FROM public_figure_posts WHERE post_id=?1",
                params![post_id],
                |stored| stored.get(0),
            )
            .optional()
            .map_err(sql_error)?;
        if let Some(existing) = existing {
            let Value::Object(mut stored) = serde_json::from_str::<Value>(&existing)
                .map_err(|error| format!("JSONDecodeError: {error}"))?
            else {
                return Err("AttributeError: a stored post is not an object".to_owned());
            };
            stored.remove("collected_at_utc");
            let mut comparable = row.clone();
            comparable.remove("collected_at_utc");
            if !py_eq(&Value::Object(stored), &Value::Object(comparable.clone())) {
                let revision_sha256 = sha256_hex(&canonical(&comparable));
                let observed_at = str_or_empty(row.get("collected_at_utc"));
                transaction
                    .execute(
                        "INSERT OR IGNORE INTO public_figure_post_revisions (
                          post_id, revision_sha256, observed_at_utc, payload_json
                        ) VALUES (?1, ?2, ?3, ?4)",
                        params![post_id, revision_sha256, observed_at, payload],
                    )
                    .map_err(sql_error)?;
                receipts.push(RevisionReceipt {
                    post_id,
                    revision_sha256,
                    observed_at_utc: observed_at,
                });
            }
            continue;
        }
        let symbols = match row.get("mapped_symbols") {
            Some(value) if truthy(value) => value.clone(),
            _ => json!([]),
        };
        let interpretation = row
            .get("interpretation")
            .filter(|value| !value.is_null())
            .map(|value| python_dumps(value, false));
        transaction
            .execute(
                "INSERT INTO public_figure_posts (
                  post_id, person_id, published_at_utc, collected_at_utc, source_url,
                  raw_title, raw_excerpt, raw_sha256, mapped_symbols_json,
                  interpretation_json, payload_json
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    post_id,
                    sql(row.get("person_id")),
                    sort_key_utc(row.get("published_at_utc")),
                    sql(row.get("collected_at_utc")),
                    sql(row.get("source_url")),
                    sql(row.get("raw_title")),
                    sql(row.get("raw_excerpt")),
                    sql(row.get("raw_sha256")),
                    python_dumps(&symbols, true),
                    interpretation,
                    payload,
                ],
            )
            .map_err(sql_error)?;
    }
    transaction.commit().map_err(sql_error)?;
    Ok(receipts)
}

// ── the axis ────────────────────────────────────────────────────────────────────────────

/// `refresh_public_figures(settings, state_dir, now=now)` (module doc) and the coordinator's
/// reading of its result.
///
/// # Errors
///
/// No config directory; the registry is missing, not JSON or of another schema; the poll raised;
/// the store failed.
pub async fn public_figures<H: PublicJson, A>(
    ctx: &DeskContext<H, A>,
    now: DateTime<Utc>,
) -> Result<AxisOutcome, String> {
    if ctx.config_dir.as_os_str().is_empty() {
        return Err("ConfigError: --config-dir not given".to_owned());
    }
    let registry_path = ctx.config_dir.join(PUBLIC_FIGURE_SOURCES);
    let registry: Value = std::fs::read(&registry_path)
        .map_err(|error| format!("FileNotFoundError: {PUBLIC_FIGURE_SOURCES}: {error}"))
        .and_then(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|error| format!("JSONDecodeError: {PUBLIC_FIGURE_SOURCES}: {error}"))
        })?;
    let Value::Object(registry) = registry else {
        return Err("AttributeError: the public figure registry is not an object".to_owned());
    };
    if registry.get("schema").and_then(Value::as_str) != Some("public_figure_sources.v1") {
        return Err("ValueError: public figure source registry schema mismatch".to_owned());
    }
    let sources: Vec<Value> = match registry.get("sources") {
        Some(Value::Array(sources)) => sources.clone(),
        Some(value) if truthy(value) => {
            return Err("TypeError: the public figure sources are not a list".to_owned());
        }
        _ => Vec::new(),
    };
    let since = iso_utc(now - TimeDelta::days(LOOKBACK_DAYS));
    let receipt = fetch_public_figure_posts(&ctx.http, &sources, &since, &iso_utc(now)).await?;
    capture(
        &ctx.state_dir.join(PUBLIC_FIGURE_STORE_FILE),
        &receipt.posts,
    )?;
    let status = if receipt.errors.is_empty() {
        "OK"
    } else {
        "PARTIAL"
    };
    Ok(AxisOutcome::new(
        status,
        Some(i64::try_from(receipt.posts.len()).unwrap_or(i64::MAX)),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{FakeHttp, ScriptedKis, assert_json_eq, context_in, scratch_dir};
    use super::*;

    const NOW: &str = "2026-09-24T00:00:00.500000+00:00";
    const LATER: &str = "2026-09-24T00:10:00+00:00";
    const FED_URL: &str = "https://www.federalreserve.gov/feeds/press_all.xml";

    /// The registry of `gen_public_figures.py` (the config file's source and the refusals).
    const REGISTRY: &str = r#"{"schema": "public_figure_sources.v1", "sources": [
         {"person_id": "FEDERAL_RESERVE_BOARD", "display_name": "Federal Reserve Board", "platform": "RSS", "url": "https://www.federalreserve.gov/feeds/press_all.xml", "verification": "DOMAIN_OWNED", "evidence_url": "https://www.federalreserve.gov/feeds/feeds.htm", "markets": ["US_STOCK", "KR_STOCK", "CRYPTO"]},
         {"person_id": "famous", "display_name": "Famous CEO", "verification": "DISPLAY_NAME_ONLY", "platform": "BLUESKY_PUBLIC", "url": "https://public.api.bsky.app/xrpc/app.bsky.feed.getAuthorFeed", "evidence_url": "https://example.test/evidence"},
         {"person_id": "BSKY", "verification": "ACCOUNT_DOMAIN_LINKED", "platform": "bluesky_public", "url": "https://public.api.bsky.app/xrpc/app.bsky.feed.getAuthorFeed", "evidence_url": "https://example.test/evidence"},
         {"person_id": "XACCOUNT", "verification": "DOMAIN_LINKED", "platform": "X_OFFICIAL", "url": "https://x.com/someone", "evidence_url": "https://example.test/evidence"},
         {"person_id": "PLAIN", "verification": "DOMAIN_OWNED", "platform": "RSS", "url": "http://example.test/feed.xml", "evidence_url": "https://example.test/evidence"},
         {"person_id": "TIKTOK", "verification": "DOMAIN_OWNED", "platform": "TIKTOK", "url": "https://example.test/feed", "evidence_url": "https://example.test/evidence"},
         {"person_id": "FED", "verification": "DOMAIN_OWNED", "platform": "RSS", "url": "https://www.federalreserve.gov/feed.xml", "evidence_url": "https://www.federalreserve.gov/evidence"},
         {"person_id": "DOWN", "verification": "DOMAIN_OWNED", "platform": "RSS", "url": "https://down.example/feed.xml", "evidence_url": "https://down.example/evidence"},
         {"person_id": "BROKEN", "verification": "DOMAIN_OWNED", "platform": "RSS", "url": "https://broken.example/feed.xml", "evidence_url": "https://broken.example/e"},
         {"person_id": "FEDERAL_RESERVE_BOARD", "display_name": "Federal Reserve Board", "platform": "RSS", "url": "https://www.federalreserve.gov/feeds/press_all.xml", "verification": "DOMAIN_OWNED", "evidence_url": "https://www.federalreserve.gov/feeds/feeds.htm"}]}"#;

    /// `fed_press_feed.xml` with the items of `test_public_figure_feed.py` and more drops.
    const FED_FEED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0">
<channel>
<title>Federal Reserve Board - All Press Releases (synthetic fixture)</title>
<link>https://www.federalreserve.gov/newsevents/pressreleases.htm</link>
<item>
<title>Federal Reserve issues FOMC statement</title>
<link>https://www.federalreserve.gov/newsevents/pressreleases/monetary20260923a.htm</link>
<description>The Federal Open Market Committee decided to maintain the target range for the federal funds rate.</description>
<pubDate>Wed, 23 Sep 2026 18:00:00 GMT</pubDate>
<guid>https://www.federalreserve.gov/newsevents/pressreleases/monetary20260923a.htm</guid>
</item>
<item>
<title>Federal Reserve Board issues enforcement action with former employee of Example Bank</title>
<link>https://www.federalreserve.gov/newsevents/pressreleases/enforcement20260922a.htm</link>
<description>Enforcement action.</description>
<pubDate>Tue, 22 Sep 2026 15:00:00 GMT</pubDate>
<guid>https://www.federalreserve.gov/newsevents/pressreleases/enforcement20260922a.htm</guid>
</item>
<item><guid>release-1</guid>
      <title>Policy update &amp;amp; &lt;b&gt;minutes&lt;/b&gt;</title><description>word0 word1 word2 word3 word4 word5 word6 word7 word8 word9 word10 word11 word12 word13 word14 word15 word16 word17 word18 word19 word20 word21 word22 word23 word24 word25 word26 word27 word28 word29 word30 word31 word32 word33 word34 word35 word36 word37 word38 word39</description>
      <pubDate>Mon, 21 Sep 2026 12:00:00 GMT</pubDate>
      <link>https://www.federalreserve.gov/newsevents/pressreleases/test.htm</link>
    </item>
<item><guid>x</guid><title>x</title>
      <pubDate>Mon, 21 Sep 2026 12:00:00 GMT</pubDate>
      <link>https://attacker.test/post</link></item>
<item><guid>plain-http</guid><title>Plain</title>
      <pubDate>Mon, 21 Sep 2026 12:00:00 GMT</pubDate>
      <link>http://www.federalreserve.gov/post</link></item>
<item><guid>no-date</guid><title>Undated</title>
      <link>https://www.federalreserve.gov/undated</link></item>
<item><guid>no-title</guid><title>  </title>
      <pubDate>Mon, 21 Sep 2026 12:00:00 GMT</pubDate>
      <link>https://www.federalreserve.gov/untitled</link></item>
<item><guid>old</guid><title>Old release</title>
      <pubDate>Thu, 10 Sep 2026 12:00:00 GMT</pubDate>
      <link>https://www.federalreserve.gov/old</link></item>
<item><title>No guid</title><description>&lt;p&gt;Body &lt;i&gt;text&lt;/i&gt;&lt;/p&gt;</description>
      <pubDate>2026-09-22T09:30:00+09:00</pubDate>
      <link>https://www.federalreserve.gov/noguid</link></item>
</channel>
</rss>
"#;

    /// `test_feed_with_a_dtd_declaration_is_refused_…`.
    const DTD_FEED: &str = r#"<?xml version="1.0"?>
    <!DOCTYPE rss [<!ENTITY lol "lol">]>
    <rss><channel><item><guid>x</guid><title>&lol;</title>
      <pubDate>Thu, 20 Aug 2026 12:00:00 GMT</pubDate>
      <link>https://www.federalreserve.gov/post</link></item></channel></rss>"#;

    /// Not well-formed XML.
    const BROKEN_FEED: &str = r#"<rss><channel><item><title>x</item></channel></rss>"#;

    /// `fetch_public_figure_posts`' posts on the same feeds.
    const RECEIPT_POSTS: &str = r#"
        [
         {"schema": "public_figure_post.v1", "post_id": "cb0673ac40fb70a860d7306bdcaa49daf98487a5b43f0f53093f1a4cc6535998", "person_id": "FEDERAL_RESERVE_BOARD", "display_name": "Federal Reserve Board", "platform": "RSS", "verification": "DOMAIN_OWNED", "published_at_utc": "2026-09-23T18:00:00Z", "collected_at_utc": "2026-09-24T00:00:00.500000+00:00", "source_url": "https://www.federalreserve.gov/newsevents/pressreleases/monetary20260923a.htm", "raw_title": "Federal Reserve issues FOMC statement", "raw_excerpt": "The Federal Open Market Committee decided to maintain the target range for the federal funds rate.", "raw_sha256": "e9fa5d9fed5da1ae3aa92d55f5710901dfaf0092c6e9996036f5fb6cb3870457", "mapped_symbols": [], "interpretation": null},
         {"schema": "public_figure_post.v1", "post_id": "03000f3e4acce4a4fcfc563c36edfafd13317aacf3d6a8e4b4bda2fdedf0af81", "person_id": "FEDERAL_RESERVE_BOARD", "display_name": "Federal Reserve Board", "platform": "RSS", "verification": "DOMAIN_OWNED", "published_at_utc": "2026-09-22T15:00:00Z", "collected_at_utc": "2026-09-24T00:00:00.500000+00:00", "source_url": "https://www.federalreserve.gov/newsevents/pressreleases/enforcement20260922a.htm", "raw_title": "Federal Reserve Board issues enforcement action with former employee of Example Bank", "raw_excerpt": "Enforcement action.", "raw_sha256": "833fea0ed3165d8acced5fe1b35817fa99d05fb58da93ebb0198b698eda82e15", "mapped_symbols": [], "interpretation": null},
         {"schema": "public_figure_post.v1", "post_id": "54d99f69a8dc0218520f21255b5b0564d2bf8fa9cf5bb48de026b01bdf93f557", "person_id": "FEDERAL_RESERVE_BOARD", "display_name": "Federal Reserve Board", "platform": "RSS", "verification": "DOMAIN_OWNED", "published_at_utc": "2026-09-22T00:30:00Z", "collected_at_utc": "2026-09-24T00:00:00.500000+00:00", "source_url": "https://www.federalreserve.gov/noguid", "raw_title": "No guid", "raw_excerpt": "Body text", "raw_sha256": "b4c133ca9867e182c04579a382d504bef5ea7543030d892d8ec50949f1dcb117", "mapped_symbols": [], "interpretation": null},
         {"schema": "public_figure_post.v1", "post_id": "21e1cb98afdf1a2288518d67efc8d4027334e96e91b95cbc618d9c8d6883c94f", "person_id": "FEDERAL_RESERVE_BOARD", "display_name": "Federal Reserve Board", "platform": "RSS", "verification": "DOMAIN_OWNED", "published_at_utc": "2026-09-21T12:00:00Z", "collected_at_utc": "2026-09-24T00:00:00.500000+00:00", "source_url": "https://www.federalreserve.gov/newsevents/pressreleases/test.htm", "raw_title": "Policy update & minutes", "raw_excerpt": "word0 word1 word2 word3 word4 word5 word6 word7 word8 word9 word10 word11 word12 word13 word14 word15 word16 word17 word18 word19 word20 word21 word22 word23 word24", "raw_sha256": "b022e7b88944d82101da2ecd06ac0810e8e74a2aabc4cdd2021fb4abb946b517", "mapped_symbols": [], "interpretation": null}
        ]"#;

    /// Its errors: person, code, detail.
    const RECEIPT_ERRORS: &str = r#"
        [
         ["FEDERAL_RESERVE_BOARD", "ITEM_HOST_MISMATCH", "dropped=1 feed_host=www.federalreserve.gov item_hosts=attacker.test"],
         ["FEDERAL_RESERVE_BOARD", "ITEM_LINK_NOT_HTTPS", "dropped=1"],
         ["FEDERAL_RESERVE_BOARD", "ITEM_MISSING_TIMESTAMP", "dropped=1"],
         ["FEDERAL_RESERVE_BOARD", "ITEM_MISSING_TITLE", "dropped=1"],
         ["famous", "UNVERIFIED_IDENTITY", null],
         ["BSKY", "ADAPTER_NOT_WIRED", null],
         ["XACCOUNT", "UNAVAILABLE_REQUIRES_X_API", null],
         ["PLAIN", "URL_NOT_ALLOWLISTED", null],
         ["TIKTOK", "UNSUPPORTED_PLATFORM", null],
         ["FED", "XML_DECLARATION_REJECTED", "xml declaration rejected: <!doctype"],
         ["DOWN", "FETCH_ERROR", "HTTPStatusError"],
         ["BROKEN", "FETCH_ERROR", "ParseError"],
         ["FEDERAL_RESERVE_BOARD", "ITEM_HOST_MISMATCH", "dropped=1 feed_host=www.federalreserve.gov item_hosts=attacker.test"],
         ["FEDERAL_RESERVE_BOARD", "ITEM_LINK_NOT_HTTPS", "dropped=1"],
         ["FEDERAL_RESERVE_BOARD", "ITEM_MISSING_TIMESTAMP", "dropped=1"],
         ["FEDERAL_RESERVE_BOARD", "ITEM_MISSING_TITLE", "dropped=1"]
        ]"#;

    /// `public_figure_posts` after the first poll (ordered by `post_id`).
    const FIRST_POSTS: &str = r#"
        [
         ["03000f3e4acce4a4fcfc563c36edfafd13317aacf3d6a8e4b4bda2fdedf0af81", "FEDERAL_RESERVE_BOARD", "2026-09-22T15:00:00Z", "2026-09-24T00:00:00.500000+00:00", "https://www.federalreserve.gov/newsevents/pressreleases/enforcement20260922a.htm", "Federal Reserve Board issues enforcement action with former employee of Example Bank", "Enforcement action.", "833fea0ed3165d8acced5fe1b35817fa99d05fb58da93ebb0198b698eda82e15", "[]", null, "{\"collected_at_utc\":\"2026-09-24T00:00:00.500000+00:00\",\"display_name\":\"Federal Reserve Board\",\"interpretation\":null,\"mapped_symbols\":[],\"person_id\":\"FEDERAL_RESERVE_BOARD\",\"platform\":\"RSS\",\"post_id\":\"03000f3e4acce4a4fcfc563c36edfafd13317aacf3d6a8e4b4bda2fdedf0af81\",\"published_at_utc\":\"2026-09-22T15:00:00Z\",\"raw_excerpt\":\"Enforcement action.\",\"raw_sha256\":\"833fea0ed3165d8acced5fe1b35817fa99d05fb58da93ebb0198b698eda82e15\",\"raw_title\":\"Federal Reserve Board issues enforcement action with former employee of Example Bank\",\"schema\":\"public_figure_post.v1\",\"source_url\":\"https://www.federalreserve.gov/newsevents/pressreleases/enforcement20260922a.htm\",\"verification\":\"DOMAIN_OWNED\"}"],
         ["21e1cb98afdf1a2288518d67efc8d4027334e96e91b95cbc618d9c8d6883c94f", "FEDERAL_RESERVE_BOARD", "2026-09-21T12:00:00Z", "2026-09-24T00:00:00.500000+00:00", "https://www.federalreserve.gov/newsevents/pressreleases/test.htm", "Policy update & minutes", "word0 word1 word2 word3 word4 word5 word6 word7 word8 word9 word10 word11 word12 word13 word14 word15 word16 word17 word18 word19 word20 word21 word22 word23 word24", "b022e7b88944d82101da2ecd06ac0810e8e74a2aabc4cdd2021fb4abb946b517", "[]", null, "{\"collected_at_utc\":\"2026-09-24T00:00:00.500000+00:00\",\"display_name\":\"Federal Reserve Board\",\"interpretation\":null,\"mapped_symbols\":[],\"person_id\":\"FEDERAL_RESERVE_BOARD\",\"platform\":\"RSS\",\"post_id\":\"21e1cb98afdf1a2288518d67efc8d4027334e96e91b95cbc618d9c8d6883c94f\",\"published_at_utc\":\"2026-09-21T12:00:00Z\",\"raw_excerpt\":\"word0 word1 word2 word3 word4 word5 word6 word7 word8 word9 word10 word11 word12 word13 word14 word15 word16 word17 word18 word19 word20 word21 word22 word23 word24\",\"raw_sha256\":\"b022e7b88944d82101da2ecd06ac0810e8e74a2aabc4cdd2021fb4abb946b517\",\"raw_title\":\"Policy update & minutes\",\"schema\":\"public_figure_post.v1\",\"source_url\":\"https://www.federalreserve.gov/newsevents/pressreleases/test.htm\",\"verification\":\"DOMAIN_OWNED\"}"],
         ["54d99f69a8dc0218520f21255b5b0564d2bf8fa9cf5bb48de026b01bdf93f557", "FEDERAL_RESERVE_BOARD", "2026-09-22T00:30:00Z", "2026-09-24T00:00:00.500000+00:00", "https://www.federalreserve.gov/noguid", "No guid", "Body text", "b4c133ca9867e182c04579a382d504bef5ea7543030d892d8ec50949f1dcb117", "[]", null, "{\"collected_at_utc\":\"2026-09-24T00:00:00.500000+00:00\",\"display_name\":\"Federal Reserve Board\",\"interpretation\":null,\"mapped_symbols\":[],\"person_id\":\"FEDERAL_RESERVE_BOARD\",\"platform\":\"RSS\",\"post_id\":\"54d99f69a8dc0218520f21255b5b0564d2bf8fa9cf5bb48de026b01bdf93f557\",\"published_at_utc\":\"2026-09-22T00:30:00Z\",\"raw_excerpt\":\"Body text\",\"raw_sha256\":\"b4c133ca9867e182c04579a382d504bef5ea7543030d892d8ec50949f1dcb117\",\"raw_title\":\"No guid\",\"schema\":\"public_figure_post.v1\",\"source_url\":\"https://www.federalreserve.gov/noguid\",\"verification\":\"DOMAIN_OWNED\"}"],
         ["cb0673ac40fb70a860d7306bdcaa49daf98487a5b43f0f53093f1a4cc6535998", "FEDERAL_RESERVE_BOARD", "2026-09-23T18:00:00Z", "2026-09-24T00:00:00.500000+00:00", "https://www.federalreserve.gov/newsevents/pressreleases/monetary20260923a.htm", "Federal Reserve issues FOMC statement", "The Federal Open Market Committee decided to maintain the target range for the federal funds rate.", "e9fa5d9fed5da1ae3aa92d55f5710901dfaf0092c6e9996036f5fb6cb3870457", "[]", null, "{\"collected_at_utc\":\"2026-09-24T00:00:00.500000+00:00\",\"display_name\":\"Federal Reserve Board\",\"interpretation\":null,\"mapped_symbols\":[],\"person_id\":\"FEDERAL_RESERVE_BOARD\",\"platform\":\"RSS\",\"post_id\":\"cb0673ac40fb70a860d7306bdcaa49daf98487a5b43f0f53093f1a4cc6535998\",\"published_at_utc\":\"2026-09-23T18:00:00Z\",\"raw_excerpt\":\"The Federal Open Market Committee decided to maintain the target range for the federal funds rate.\",\"raw_sha256\":\"e9fa5d9fed5da1ae3aa92d55f5710901dfaf0092c6e9996036f5fb6cb3870457\",\"raw_title\":\"Federal Reserve issues FOMC statement\",\"schema\":\"public_figure_post.v1\",\"source_url\":\"https://www.federalreserve.gov/newsevents/pressreleases/monetary20260923a.htm\",\"verification\":\"DOMAIN_OWNED\"}"]
        ]"#;

    /// `public_figure_post_revisions` after the publisher's edit.
    const SECOND_REVISIONS: &str = r#"
        [
         ["cb0673ac40fb70a860d7306bdcaa49daf98487a5b43f0f53093f1a4cc6535998", "ea11eb4d8cfbe81a182e25718a69d9f4e52d24b3b9437726c5ac4306c34157a7", "2026-09-24T00:10:00+00:00", "{\"collected_at_utc\":\"2026-09-24T00:10:00+00:00\",\"display_name\":\"Federal Reserve Board\",\"interpretation\":null,\"mapped_symbols\":[],\"person_id\":\"FEDERAL_RESERVE_BOARD\",\"platform\":\"RSS\",\"post_id\":\"cb0673ac40fb70a860d7306bdcaa49daf98487a5b43f0f53093f1a4cc6535998\",\"published_at_utc\":\"2026-09-23T18:00:00Z\",\"raw_excerpt\":\"The Federal Open Market Committee decided to maintain the target range for the federal funds rate.\",\"raw_sha256\":\"8c7fce80cc9d64447822aaeb58dde94856fb665599706ae363bdfca42dec08c8\",\"raw_title\":\"Federal Reserve issues FOMC statement (revised)\",\"schema\":\"public_figure_post.v1\",\"source_url\":\"https://www.federalreserve.gov/newsevents/pressreleases/monetary20260923a.htm\",\"verification\":\"DOMAIN_OWNED\"}"]
        ]"#;

    fn feeds(fed: &str) -> FakeHttp {
        let mut http = FakeHttp::default();
        http.texts.insert(FED_URL.to_owned(), Ok(fed.to_owned()));
        http.texts.insert(
            "https://www.federalreserve.gov/feed.xml".to_owned(),
            Ok(DTD_FEED.to_owned()),
        );
        http.texts.insert(
            "https://broken.example/feed.xml".to_owned(),
            Ok(BROKEN_FEED.to_owned()),
        );
        http.texts.insert(
            "https://down.example/feed.xml".to_owned(),
            Err("HTTPStatusError"),
        );
        http
    }

    fn edited() -> String {
        FED_FEED.replace(
            "Federal Reserve issues FOMC statement",
            "Federal Reserve issues FOMC statement (revised)",
        )
    }

    fn figures_context(
        root: &Path,
        http: FakeHttp,
        now: &str,
    ) -> DeskContext<FakeHttp, ScriptedKis> {
        let config = root.join("config");
        std::fs::create_dir_all(&config).expect("config");
        std::fs::write(config.join(PUBLIC_FIGURE_SOURCES), REGISTRY).expect("registry");
        let mut ctx = context_in(
            http,
            Err("none".into()),
            (root.join("state"), root.join("observe")),
            now,
        );
        ctx.config_dir = config;
        ctx
    }

    /// Both tables as JSON rows (the Python capture's shape).
    fn tables(root: &Path) -> (Value, Value) {
        let conn =
            Connection::open(root.join("state").join(PUBLIC_FIGURE_STORE_FILE)).expect("store");
        let rows = |sql: &str, width: usize| -> Value {
            let mut statement = conn.prepare(sql).expect("query");
            let rows = statement
                .query_map([], |row| {
                    (0..width)
                        .map(|index| {
                            row.get::<_, Option<String>>(index)
                                .map(|cell| cell.map_or(Value::Null, Value::String))
                        })
                        .collect::<rusqlite::Result<Vec<Value>>>()
                })
                .expect("rows")
                .collect::<rusqlite::Result<Vec<Vec<Value>>>>()
                .expect("collected");
            Value::Array(rows.into_iter().map(Value::Array).collect())
        };
        (
            rows(
                "SELECT post_id, person_id, published_at_utc, collected_at_utc, source_url, \
                 raw_title, raw_excerpt, raw_sha256, mapped_symbols_json, interpretation_json, \
                 payload_json FROM public_figure_posts ORDER BY post_id",
                11,
            ),
            rows(
                "SELECT post_id, revision_sha256, observed_at_utc, payload_json \
                 FROM public_figure_post_revisions ORDER BY post_id, revision_sha256",
                4,
            ),
        )
    }

    fn expected(text: &str) -> Value {
        serde_json::from_str(text).expect("expected")
    }

    /// `fetch_public_figure_posts` on the recorded feeds: Python's posts (ids, hashes, the
    /// unescaped and truncated text, UTC stamps, the 7-day window, the duplicate source) and
    /// errors (every refusal code, the drops by reason with the off-host detail, the DTD refusal,
    /// the failed call's and the broken XML's exception names), in Python's order.
    #[tokio::test]
    async fn the_python_receipt_on_recorded_feeds() {
        let registry: Value = serde_json::from_str(REGISTRY).expect("registry");
        let sources = registry["sources"].as_array().cloned().unwrap_or_default();
        let http = feeds(FED_FEED);
        let calls = http.calls.clone();
        let receipt =
            fetch_public_figure_posts(&http, &sources, "2026-09-17T00:00:00.500000+00:00", NOW)
                .await
                .expect("polled");
        let posts = Value::Array(receipt.posts.into_iter().map(Value::Object).collect());
        assert_json_eq(&posts, &expected(RECEIPT_POSTS));
        let errors = Value::Array(
            receipt
                .errors
                .into_iter()
                .map(|error| json!([error.person_id, error.code, error.detail]))
                .collect(),
        );
        assert_json_eq(&errors, &expected(RECEIPT_ERRORS));
        assert_eq!(
            calls.lock().expect("calls").clone(),
            [
                format!("TEXT {FED_URL}?"),
                "TEXT https://www.federalreserve.gov/feed.xml?".to_owned(),
                "TEXT https://down.example/feed.xml?".to_owned(),
                "TEXT https://broken.example/feed.xml?".to_owned(),
                format!("TEXT {FED_URL}?"),
            ]
        );
    }

    /// The axis as the Python one stores: `PARTIAL` with 4 posts and the same rows, byte for
    /// byte (the canonical payload, the sort column, `[]`, no interpretation); the publisher's
    /// edit leaves the original and appends one revision, returned again on the next poll but
    /// stored once.
    #[tokio::test]
    async fn the_python_store_and_its_revisions() {
        let root = scratch_dir("public-figures");
        let ctx = figures_context(&root, feeds(FED_FEED), NOW);
        let now = ctx.now();
        assert_eq!(
            public_figures(&ctx, now).await,
            Ok(AxisOutcome::new("PARTIAL", Some(4)))
        );
        let (posts, revisions) = tables(&root);
        assert_json_eq(&posts, &expected(FIRST_POSTS));
        assert_eq!(revisions, json!([]));

        let later = figures_context(&root, feeds(&edited()), LATER);
        let now = later.now();
        assert_eq!(
            public_figures(&later, now).await,
            Ok(AxisOutcome::new("PARTIAL", Some(4)))
        );
        let (posts, revisions) = tables(&root);
        assert_json_eq(&posts, &expected(FIRST_POSTS));
        assert_json_eq(&revisions, &expected(SECOND_REVISIONS));

        let registry: Value = serde_json::from_str(REGISTRY).expect("registry");
        let sources = registry["sources"].as_array().cloned().unwrap_or_default();
        let receipt =
            fetch_public_figure_posts(&later.http, &sources, "2026-09-17T00:10:00+00:00", LATER)
                .await
                .expect("polled");
        let store = root.join("state").join(PUBLIC_FIGURE_STORE_FILE);
        let receipts = capture(&store, &receipt.posts).expect("captured");
        assert_eq!(
            receipts,
            [RevisionReceipt {
                post_id: "cb0673ac40fb70a860d7306bdcaa49daf98487a5b43f0f53093f1a4cc6535998"
                    .to_owned(),
                revision_sha256: "ea11eb4d8cfbe81a182e25718a69d9f4e52d24b3b9437726c5ac4306c34157a7"
                    .to_owned(),
                observed_at_utc: LATER.to_owned(),
            }]
        );
        assert_json_eq(&tables(&root).1, &expected(SECOND_REVISIONS));
        let _ = std::fs::remove_dir_all(root);
    }

    /// The text rules: `_utc`, `_plain_excerpt`, `_safe_https`, Python's `json.dumps` defaults.
    #[test]
    fn text_rules_as_python() {
        assert_eq!(
            utc("Mon, 21 Sep 2026 12:00:00 GMT").as_deref(),
            Some("2026-09-21T12:00:00Z")
        );
        assert_eq!(
            utc("2026-09-22T09:30:00+09:00").as_deref(),
            Some("2026-09-22T00:30:00Z")
        );
        assert_eq!(
            utc("2026-09-22 09:30").as_deref(),
            Some("2026-09-22T09:30:00Z")
        );
        assert_eq!(utc("someday"), None);
        assert_eq!(
            plain_excerpt("<p>Body &amp; <i>text</i></p>\n  more"),
            "Body & text more"
        );
        let host = Some("www.federalreserve.gov");
        assert_eq!(
            safe_https(" HTTPS://WWW.FederalReserve.gov/a ", host),
            Ok(Some("HTTPS://WWW.FederalReserve.gov/a".to_owned()))
        );
        assert_eq!(safe_https("https://attacker.test/post", host), Ok(None));
        assert_eq!(
            safe_https("http://www.federalreserve.gov/a", host),
            Ok(None)
        );
        assert_eq!(safe_https("https:///nohost", None), Ok(None));
        assert!(safe_https("https://[::1/x", None).is_err());
        // `json.dumps(["005930", "삼성", 1.0, None])` (ensure_ascii, the default) and with
        // ensure_ascii=False.
        assert_eq!(
            python_dumps(&json!(["005930", "삼성", 1.0, null]), true),
            r#"["005930", "\uc0bc\uc131", 1.0, null]"#
        );
        assert_eq!(
            python_dumps(&json!(["005930", "삼성", 1.0, null]), false),
            r#"["005930", "삼성", 1.0, null]"#
        );
        assert_eq!(
            sort_key_utc(Some(&json!("2026-08-20T09:00:00+09:00"))),
            "2026-08-20T00:00:00Z"
        );
        assert_eq!(sort_key_utc(Some(&json!("not a time"))), "not a time");
    }
}
