//! `stock-filings sec-10k` (RPT-N6, RPT-N8 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): the latest 10-K of **every** US filer (`--all`; the relation map and the segments
//! are market-wide like KR's — lead 2026-10-15) or of the instruments in scope (`--symbols-file`:
//! the runner's interest and the requested ones), cut into the pieces the producers read, into
//! the analysis lake's provider cache (`source=sec`). Keyless: SEC asks only a User-Agent naming
//! a contact (`SEC_USER_AGENT`, read by name from the env file, never printed).
//!
//! * What is asked ([`plan`]): every filer (each US instrument's CIK, the `sec_company_tickers`
//!   reference — two share classes are one filer), in order: one whose 10-K or 10-K/A SEC's
//!   daily form index of the last [`INDEX_DAYS`] days lists on or after the day of its last ask;
//!   one never asked; one asked [`STALE_DAYS`] ago or more. A scoped run asks each of its filers.
//!   Every ask leaves `tenkcik_<cik>` ([`asked_key`]): the day, the outcome (`KEPT` · `HELD` ·
//!   `NONE` · `NO_CONTENT`), the latest 10-K's accession, form, filing and acceptance, whether it
//!   has an Item 1A, and how many segment and customer facts it states — what the next run plans
//!   by and what the report says of a company without rows.
//! * Per filer: its submissions (one request) — the 10-K and 10-K/A filings of the [`TENK_DAYS`]
//!   back in `filings.recent`, and the older pages whose span reaches the floor when `recent`
//!   names none. Latest first: a filing the cache holds ends the filer (`HELD`); otherwise its
//!   primary document is read. When it carries contexts but fewer than [`EXHIBIT_FACTS`] facts,
//!   the statements are in another document of the same inline XBRL set (Clorox's annual-report
//!   EX-99.1): the filing's header (`<accession>-index-headers.html`) names them ([`exhibits`]:
//!   `EX-13*`, and the primary's stem with `_`), read too.
//! * Kept (`tenk_<cik>_<accession>`): `cik`, `accession`, `form`, `filed`, `accepted`
//!   (`acceptanceDateTime`), `primary_document`, `documents` (name, bytes), `region` (the
//!   primary's Item 1A, `stock_analysis::risk_factors::item_1a`, or null), `business` (the
//!   primary's Item 1 excerpts the company analysis quotes, `stock_analysis::business_us::excerpts`,
//!   or null; `business_parser`), `segment_facts`
//!   (`stock_analysis::segments_us::ixbrl_facts`) and `customer_facts`
//!   (`stock_analysis::customers_us::concentration_facts`) of the whole set, and when there are
//!   any, its sentences that state a share of a customer or supplier (`customer_statements`,
//!   `stock_analysis::customers_us::statements` — the naming reads them) — the cuts only,
//!   never the documents. A filing with none of the four (a 10-K/A of Part III only) passes to
//!   the next, at most [`MAX_DOCUMENTS`] read.
//! * The ask also lists the 10-Ks kept for the filer (`kept`: accession, form, acceptance, newest
//!   first, at most [`KEPT_HISTORY`]) — a company analysis at a past cutoff finds the 10-K it could
//!   read then.
//! * A scoped run re-reads a held 10-K whose ask names another `business_parser` (the Item 1 cut
//!   arrived after it was kept): the analysis coverage's catch-up, one scoped run; a market-wide run
//!   does not (every filer's 10-K again would be gigabytes).
//! * A filer of 20-F or 40-F (a foreign private issuer) files no 10-K: `NONE`.
//! * Caps per run: `max_calls` requests and `max_bytes` received (the index, submissions,
//!   documents, headers); a filer not reached waits for the next run, a filer the caps cut short
//!   leaves no ask.
//! * Pace: the shared [`crate::sec_facts::Throttle`]; a refusal ([`crate::sec_facts::refused`]) stops the run,
//!   and the run says what SEC answered: one stderr line `SEC_RATE_REFUSED <path> status=… body="…"`
//!   (the first [`crate::sec_facts::EXCERPT_BYTES`] bytes, [`crate::sec_facts::answer_excerpt`]) and
//!   the same in the summary's `refusal`.
//! * The daily form index ([`index_answer`]) is read as the other index readers read it
//!   (`sec_facts::recent_reports`, `sec_filings`): a 403 or a 404 is a day not published, never a
//!   refusal — only a 429 stops there. The run at 19:30 New York asks today's index, which is not
//!   published yet, and SEC answered it with a 403 that is not the archive's `AccessDenied`: every
//!   weekday run 2026-10-19..23 and 10-26..29 stopped at its first request (`SEC_RATE_REFUSED`,
//!   `calls` 1), while the weekend runs, which skip today, made 1,924 and 2,135 requests. Such a
//!   403 is logged once a run (`SEC_INDEX_403 <path> status=… body="…"`) — its body was never seen.
//!   A refusal on the index proper now surfaces at the first submissions request.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde_json::{Value, json};
use stock_analysis::business_us::{
    PARSER_REVISION as BUSINESS_PARSER, excerpts as business_excerpts,
};
use stock_analysis::customers_us::{
    PARSER_REVISION as CUSTOMER_FACTS_PARSER, concentration_facts, statements,
};
use stock_analysis::provider_cache::{CacheRow, entry, put};
use stock_analysis::risk_factors::{TENK_DAYS, item_1a};
use stock_analysis::segments_us::{PARSER_REVISION as SEGMENT_FACTS_PARSER, ixbrl_facts};

use crate::sec_facts::{Throttle, answer_excerpt, get, index_url, parse_index, refused};
use crate::sec_form4::{ARCHIVE_URL, Listed, SUBMISSIONS_URL, listed_forms, older_pages};

/// The forms read.
pub const FORMS: [&str; 2] = ["10-K", "10-K/A"];
/// The documents read per filer at most (the latest filings first).
pub const MAX_DOCUMENTS: usize = 3;
/// The cache entries written per commit.
pub const FLUSH: usize = 20;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_sec_10k";
/// The daily form index days read each market-wide run (New York dates, today included — a
/// day not yet published is a 403 or a 404, [`index_answer`]).
pub const INDEX_DAYS: i64 = crate::sec_facts::INDEX_DAYS;
/// A filer last asked this many days ago is asked again (a 10-K is yearly; the index catches a
/// new one sooner).
pub const STALE_DAYS: i64 = 180;
/// A primary document with contexts but fewer facts than this has its statements in another
/// document of the set.
pub const EXHIBIT_FACTS: usize = 50;

/// The kept 10-Ks an ask lists (module doc).
pub const KEPT_HISTORY: usize = 8;

/// `previous`'s kept list with `entry` first (an accession listed once), at most
/// [`KEPT_HISTORY`].
pub fn kept_history(previous: Option<&Value>, entry: Option<Value>) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for item in entry.into_iter().chain(
        previous
            .and_then(|p| p["kept"].as_array())
            .into_iter()
            .flatten()
            .cloned(),
    ) {
        let accession = item["accession"].as_str().map(str::to_owned);
        if accession.is_some()
            && !out
                .iter()
                .any(|held| held["accession"].as_str() == accession.as_deref())
        {
            out.push(item);
        }
    }
    out.truncate(KEPT_HISTORY);
    Value::Array(out)
}

/// The cache key of a kept 10-K.
pub fn key(cik: i64, accession: &str) -> String {
    format!("tenk_{cik}_{accession}")
}

/// The cache key of a filer's last ask (module doc).
pub fn asked_key(cik: i64) -> String {
    stock_analysis::customers_us::asked_key(cik)
}

/// What the cache holds: the kept 10-Ks' keys, and each filer's last ask.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// `tenk_<cik>_<accession>` keys.
    pub keys: HashSet<String>,
    /// The `tenkcik_` records by CIK.
    pub asked: HashMap<i64, Value>,
}

/// What the cache holds (keys only of the kept 10-Ks, a bucket at a time).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<Held, String> {
    let mut held = Held::default();
    for row in stock_analysis::provider_cache::entries(lake, "sec", "tenk") {
        held.keys.insert(
            row.map_err(|e| format!("provider_cache tenk: {e}"))?
                .cache_key,
        );
    }
    for row in stock_analysis::provider_cache::entries(lake, "sec", "tenkcik") {
        let row = row.map_err(|e| format!("provider_cache tenkcik: {e}"))?;
        let Some(cik) = row
            .cache_key
            .strip_prefix("tenkcik_")
            .and_then(|cik| cik.parse::<i64>().ok())
        else {
            continue;
        };
        if let Ok(record) = serde_json::from_str::<Value>(&row.record) {
            held.asked.insert(cik, record);
        }
    }
    Ok(held)
}

/// The 10-K filings of a column-array block filed on or after `floor`, latest first, and the
/// earliest filing day the block lists.
pub fn latest_first(block: &Value, floor: NaiveDate) -> (Vec<Listed>, Option<NaiveDate>) {
    let (mut filings, earliest) = listed_forms(block, floor, &FORMS);
    filings.sort_by(|a, b| {
        b.filed
            .cmp(&a.filed)
            .then_with(|| b.accession.cmp(&a.accession))
    });
    (filings, earliest)
}

/// Why a filer is asked, in the order they are asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    /// In the scope of a scoped run.
    Scope,
    /// A 10-K or 10-K/A received on or after the day of its last ask.
    NewTenK,
    /// Never asked.
    Never,
    /// Last asked [`STALE_DAYS`] ago or more.
    Stale,
}

impl Why {
    /// Its code in the run's summary.
    pub fn code(self) -> &'static str {
        match self {
            Why::Scope => "scope",
            Why::NewTenK => "new_10k",
            Why::Never => "never",
            Why::Stale => "stale",
        }
    }
}

/// The day a filer was last asked.
fn asked_day(record: &Value) -> Option<NaiveDate> {
    record["day"]
        .as_str()
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}

/// What a market-wide run asks (module doc): the filers of `ciks` by [`Why`], then CIK;
/// `filings` = the daily index's 10-K and 10-K/A `(cik, form, filed)`.
pub fn plan(
    ciks: &[i64],
    asked: &HashMap<i64, Value>,
    filings: &[(i64, String, NaiveDate)],
    today: NaiveDate,
) -> Vec<(i64, Why)> {
    let mut latest: HashMap<i64, NaiveDate> = HashMap::new();
    for (cik, form, filed) in filings {
        if FORMS.contains(&form.as_str()) {
            let day = latest.entry(*cik).or_insert(*filed);
            *day = (*day).max(*filed);
        }
    }
    let mut out: Vec<(i64, Why)> = ciks
        .iter()
        .filter_map(|cik| {
            let why = match asked.get(cik).and_then(asked_day) {
                None => Why::Never,
                Some(day) if latest.get(cik).is_some_and(|filed| day <= *filed) => Why::NewTenK,
                Some(day) if (today - day).num_days() >= STALE_DAYS => Why::Stale,
                Some(_) => return None,
            };
            Some((*cik, why))
        })
        .collect();
    out.sort_by_key(|(cik, why)| (*why, *cik));
    out
}

static DOCUMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<TYPE>([^\r\n<]+)\s*<SEQUENCE>[^\r\n<]*\s*<FILENAME>([^\r\n<]+)")
        .unwrap_or_else(|e| panic!("sec_tenk document regex: {e}"))
});

/// The other documents of `primary`'s inline XBRL set a filing's header names (module doc):
/// each `EX-13*` document and each whose name is the primary's stem and `_`, HTML only.
pub fn exhibits(headers: &str, primary: &str) -> Vec<String> {
    let text = headers.replace("&lt;", "<").replace("&gt;", ">");
    let stem = primary
        .rsplit_once('.')
        .map_or(primary, |(stem, _)| stem)
        .to_ascii_lowercase();
    let mut out: Vec<String> = Vec::new();
    for caps in DOCUMENT.captures_iter(&text) {
        let (kind, name) = (caps[1].trim().to_ascii_uppercase(), caps[2].trim());
        let lower = name.to_ascii_lowercase();
        if lower == primary.to_ascii_lowercase()
            || !(lower.ends_with(".htm") || lower.ends_with(".html"))
        {
            continue;
        }
        if (kind.starts_with("EX-13") || lower.starts_with(&format!("{stem}_")))
            && !out.iter().any(|n| n == name)
        {
            out.push(name.to_owned());
        }
    }
    out
}

/// A document carries contexts but fewer than [`EXHIBIT_FACTS`] facts.
fn statements_elsewhere(document: &str) -> bool {
    let lower = document.to_ascii_lowercase();
    lower.contains("<xbrli:context") && lower.matches("<ix:nonfraction").count() < EXHIBIT_FACTS
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Filers planned, by why.
    pub planned: BTreeMap<&'static str, usize>,
    /// Requests made.
    pub calls: usize,
    /// Bytes received.
    pub bytes: u64,
    /// Index days read (a day not published — a 403 or a 404 — is not counted).
    pub index_days: usize,
    /// Filers with no 10-K in the window.
    pub none: usize,
    /// Filers whose latest 10-K the cache already held.
    pub held: usize,
    /// 10-Ks kept.
    pub kept: usize,
    /// Kept 10-Ks whose statements were in other documents of the set.
    pub exhibits: usize,
    /// Documents with neither Item 1A nor segment or customer facts.
    pub no_content: usize,
    /// Kept 10-Ks without Item 1A.
    pub no_item_1a: usize,
    /// Failures, by why.
    pub failed: BTreeMap<&'static str, usize>,
    /// Why the run stopped early.
    pub stopped: Option<&'static str>,
    /// The refusal that stopped it: the path asked and SEC's answer
    /// ([`crate::sec_facts::answer_excerpt`]).
    pub refusal: Option<String>,
    /// Filers not reached.
    pub left: usize,
    /// Cache entries written.
    pub written: usize,
}

impl Run {
    /// The cap a next request would pass, if any.
    fn capped(&self, max_calls: usize, max_bytes: u64) -> Option<&'static str> {
        if self.calls >= max_calls {
            Some("MAX_CALLS")
        } else if self.bytes >= max_bytes {
            Some("MAX_BYTES")
        } else {
            None
        }
    }

    /// Stops on SEC's refusal of `url`: the stop, its line on stderr, its excerpt kept.
    fn refuse(&mut self, url: &str, excerpt: &str) {
        let path = sec_path(url);
        eprintln!("SEC_RATE_REFUSED {path} {excerpt}");
        self.stopped = Some("SEC_RATE_REFUSED");
        self.refusal = Some(format!("{path} {excerpt}"));
    }
}

/// `url` without SEC's host, for a log line.
fn sec_path(url: &str) -> &str {
    url.strip_prefix("https://www.sec.gov")
        .or_else(|| url.strip_prefix("https://data.sec.gov"))
        .unwrap_or(url)
}

/// What an answer for a daily form index is (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexAnswer {
    /// A 200: the day's index.
    Published,
    /// A 404, or a 403 with the archive's `AccessDenied`: the day is not published.
    Unpublished,
    /// A 403 without it — the 19:30 New York answer for today's index: not published either, its
    /// body logged once a run.
    Forbidden,
    /// A 429: SEC refuses the pace; the run stops.
    Refused,
    /// Another status: a failure (`index_status`).
    Failed,
}

/// [`IndexAnswer`] of an answer of `status` with `body` (module doc).
pub fn index_answer(status: u16, body: &[u8]) -> IndexAnswer {
    match status {
        200 => IndexAnswer::Published,
        404 => IndexAnswer::Unpublished,
        403 if crate::sec_facts::missing_object(body) => IndexAnswer::Unpublished,
        403 => IndexAnswer::Forbidden,
        429 => IndexAnswer::Refused,
        _ => IndexAnswer::Failed,
    }
}

/// One response, counted.
enum Fetched {
    /// A 200's body.
    Body(Vec<u8>),
    /// Another status, or a transport failure (counted).
    Failed,
    /// The run stops (a cap, a refusal).
    Stop,
}

/// Reads `ciks` (market-wide, or `scoped`: each of them) on `today` (New York), at most
/// `max_calls` requests and `max_bytes` received (module doc); `now_ns` stamps each entry.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    ciks: &[i64],
    scoped: bool,
    held: &Held,
    max_calls: usize,
    max_bytes: u64,
    today: NaiveDate,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let floor = today - chrono::Duration::days(i64::from(TENK_DAYS));
    let mut run = Run::default();
    // One request under the caps: its body, or why not.
    #[allow(clippy::too_many_arguments)]
    async fn fetch(
        run: &mut Run,
        client: &reqwest::Client,
        url: &str,
        user_agent: &str,
        throttle: &Throttle,
        max_calls: usize,
        max_bytes: u64,
        failed: &'static str,
    ) -> Fetched {
        if let Some(cap) = run.capped(max_calls, max_bytes) {
            run.stopped = Some(cap);
            return Fetched::Stop;
        }
        run.calls += 1;
        match get(client, url, user_agent, throttle).await {
            Ok((200, body)) => {
                run.bytes += body.len() as u64;
                Fetched::Body(body)
            }
            Ok((status, ref body)) if refused(status, body) => {
                run.refuse(url, &answer_excerpt(status, body, user_agent));
                Fetched::Stop
            }
            Ok(_) => {
                *run.failed.entry(failed).or_default() += 1;
                Fetched::Failed
            }
            Err(why) => {
                *run.failed.entry(why).or_default() += 1;
                Fetched::Failed
            }
        }
    }
    // What to ask.
    let asks: Vec<(i64, Why)> = if scoped {
        ciks.iter().map(|cik| (*cik, Why::Scope)).collect()
    } else {
        let mut filings = Vec::new();
        let mut forbidden_logged = false;
        for back in 0..INDEX_DAYS {
            let day = today - chrono::Duration::days(back);
            if matches!(day.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
                continue;
            }
            if let Some(cap) = run.capped(max_calls, max_bytes) {
                run.stopped = Some(cap);
                return Ok(run);
            }
            run.calls += 1;
            let url = index_url(day);
            match get(client, &url, user_agent, throttle).await {
                Ok((status, body)) => match index_answer(status, &body) {
                    IndexAnswer::Published => {
                        run.bytes += body.len() as u64;
                        run.index_days += 1;
                        filings.extend(parse_index(&String::from_utf8_lossy(&body)));
                    }
                    IndexAnswer::Unpublished => {}
                    IndexAnswer::Forbidden => {
                        if !forbidden_logged {
                            forbidden_logged = true;
                            eprintln!(
                                "SEC_INDEX_403 {} {}",
                                sec_path(&url),
                                answer_excerpt(status, &body, user_agent)
                            );
                        }
                    }
                    IndexAnswer::Refused => {
                        run.refuse(&url, &answer_excerpt(status, &body, user_agent));
                        return Ok(run);
                    }
                    IndexAnswer::Failed => {
                        *run.failed.entry("index_status").or_default() += 1;
                    }
                },
                Err(why) => *run.failed.entry(why).or_default() += 1,
            }
        }
        plan(ciks, &held.asked, &filings, today)
    };
    for (_, why) in &asks {
        *run.planned.entry(why.code()).or_default() += 1;
    }
    let mut pending: Vec<CacheRow> = Vec::new();
    let mut reached = 0;
    'filers: for (cik, _) in &asks {
        if run.stopped.is_some() {
            break;
        }
        reached += 1;
        let submissions = match fetch(
            &mut run,
            client,
            &format!("{SUBMISSIONS_URL}CIK{cik:010}.json"),
            user_agent,
            throttle,
            max_calls,
            max_bytes,
            "submissions_status",
        )
        .await
        {
            Fetched::Body(body) => match serde_json::from_slice::<Value>(&body) {
                Ok(value) => value,
                Err(_) => {
                    *run.failed.entry("submissions_json").or_default() += 1;
                    continue;
                }
            },
            Fetched::Failed => continue,
            Fetched::Stop => {
                reached -= 1;
                break;
            }
        };
        let (mut filings, earliest) = latest_first(&submissions["filings"]["recent"], floor);
        if filings.is_empty() && earliest.is_some_and(|day| day > floor) {
            for page in older_pages(&submissions, floor) {
                match fetch(
                    &mut run,
                    client,
                    &format!("{SUBMISSIONS_URL}{page}"),
                    user_agent,
                    throttle,
                    max_calls,
                    max_bytes,
                    "page_status",
                )
                .await
                {
                    Fetched::Body(body) => match serde_json::from_slice::<Value>(&body) {
                        Ok(value) => filings.extend(latest_first(&value, floor).0),
                        Err(_) => *run.failed.entry("page_json").or_default() += 1,
                    },
                    Fetched::Failed => {}
                    Fetched::Stop => break 'filers,
                }
                if !filings.is_empty() {
                    break;
                }
            }
        }
        let previous = held.asked.get(cik);
        let mut asked = json!({"cik": cik, "day": today.format("%Y-%m-%d").to_string(),
            "outcome": "NONE", "accession": null});
        // A document that could not be read leaves no ask: the next run asks again.
        let mut complete = true;
        if filings.is_empty() {
            run.none += 1;
            asked["kept"] = kept_history(previous, None);
        }
        for filing in filings.into_iter().take(MAX_DOCUMENTS) {
            let filed = filing.filed.format("%Y-%m-%d").to_string();
            let named = json!({"cik": cik, "day": today.format("%Y-%m-%d").to_string(),
                "accession": filing.accession, "form": filing.form, "filed": filed,
                "accepted": filing.accepted});
            let same =
                previous.filter(|p| p["accession"].as_str() == Some(filing.accession.as_str()));
            let catch_up = scoped
                && same.is_none_or(|p| p["business_parser"].as_str() != Some(BUSINESS_PARSER));
            if held.keys.contains(&key(*cik, &filing.accession)) && !catch_up {
                run.held += 1;
                asked = named;
                asked["outcome"] = json!("HELD");
                // What the ask that kept it counted.
                if let Some(previous) = same {
                    for field in [
                        "item_1a",
                        "business",
                        "business_parser",
                        "segment_facts",
                        "customer_facts",
                        "documents",
                    ] {
                        asked[field] = previous[field].clone();
                    }
                }
                asked["kept"] = kept_history(
                    previous,
                    Some(json!({"accession": filing.accession, "form": filing.form,
                        "accepted": filing.accepted})),
                );
                break;
            }
            let folder = filing.accession.replace('-', "");
            let base = format!("{ARCHIVE_URL}{cik}/{folder}/");
            let primary = match fetch(
                &mut run,
                client,
                &format!("{base}{}", filing.document),
                user_agent,
                throttle,
                max_calls,
                max_bytes,
                "document_status",
            )
            .await
            {
                Fetched::Body(body) => String::from_utf8_lossy(&body).into_owned(),
                Fetched::Failed => {
                    complete = false;
                    break;
                }
                Fetched::Stop => break 'filers,
            };
            let mut documents = vec![json!({"name": filing.document, "bytes": primary.len()})];
            let mut set = primary.clone();
            if statements_elsewhere(&primary) {
                let headers = match fetch(
                    &mut run,
                    client,
                    &format!("{base}{}-index-headers.html", filing.accession),
                    user_agent,
                    throttle,
                    max_calls,
                    max_bytes,
                    "headers_status",
                )
                .await
                {
                    Fetched::Body(body) => String::from_utf8_lossy(&body).into_owned(),
                    Fetched::Failed => String::new(),
                    Fetched::Stop => break 'filers,
                };
                for name in exhibits(&headers, &filing.document) {
                    match fetch(
                        &mut run,
                        client,
                        &format!("{base}{name}"),
                        user_agent,
                        throttle,
                        max_calls,
                        max_bytes,
                        "exhibit_status",
                    )
                    .await
                    {
                        Fetched::Body(body) => {
                            let text = String::from_utf8_lossy(&body).into_owned();
                            documents.push(json!({"name": name, "bytes": text.len()}));
                            set.push('\n');
                            set.push_str(&text);
                        }
                        Fetched::Failed => {}
                        Fetched::Stop => break 'filers,
                    }
                }
                if documents.len() > 1 {
                    run.exhibits += 1;
                }
            }
            let region = item_1a(&primary);
            let business = business_excerpts(&primary);
            let segment_facts = ixbrl_facts(&set);
            let customer_facts = concentration_facts(&set);
            // The sentences that may name a tagged share's party (the naming reads them).
            let customer_statements = if customer_facts.is_empty() {
                Vec::new()
            } else {
                statements(&set)
            };
            if region.is_none()
                && business.is_none()
                && segment_facts.is_empty()
                && customer_facts.is_empty()
            {
                // A 10-K/A of Part III only: the next filing.
                run.no_content += 1;
                asked = named;
                asked["outcome"] = json!("NO_CONTENT");
                asked["kept"] = kept_history(previous, None);
                continue;
            }
            run.no_item_1a += usize::from(region.is_none());
            asked = named;
            asked["outcome"] = json!("KEPT");
            asked["item_1a"] = json!(region.is_some());
            asked["business"] = json!(business.is_some());
            asked["business_parser"] = json!(BUSINESS_PARSER);
            asked["kept"] = kept_history(
                previous,
                Some(json!({"accession": filing.accession, "form": filing.form,
                    "accepted": filing.accepted})),
            );
            asked["segment_facts"] = json!(segment_facts.len());
            asked["customer_facts"] = json!(customer_facts.len());
            asked["documents"] = json!(documents);
            let record = json!({"cik": cik, "accession": filing.accession, "form": filing.form,
                "filed": filed, "accepted": filing.accepted,
                "primary_document": filing.document, "documents": documents, "region": region,
                "business": business, "business_parser": BUSINESS_PARSER,
                "segment_facts": segment_facts, "segment_facts_parser": SEGMENT_FACTS_PARSER,
                "customer_facts": customer_facts,
                "customer_statements": customer_statements,
                "customer_facts_parser": CUSTOMER_FACTS_PARSER});
            pending.push(
                entry(
                    "sec",
                    &key(*cik, &filing.accession),
                    record.to_string(),
                    WRITER,
                    now_ns(),
                )
                .map_err(|e| e.to_string())?,
            );
            run.kept += 1;
            break;
        }
        if !complete {
            continue;
        }
        pending.push(
            entry("sec", &asked_key(*cik), asked.to_string(), WRITER, now_ns())
                .map_err(|e| e.to_string())?,
        );
        if pending.len() >= FLUSH {
            let rows = std::mem::take(&mut pending);
            run.written += rows.len();
            put(lake, rows, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
        }
    }
    if !pending.is_empty() {
        run.written += pending.len();
        put(lake, pending, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
    }
    run.left = asks.len().saturating_sub(reached);
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use chrono::NaiveDate;
    use serde_json::json;

    use super::{
        IndexAnswer, Why, exhibits, index_answer, latest_first, plan, statements_elsewhere,
    };

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// The 10-K and 10-K/A filings within the floor, latest first; other forms and older
    /// filings not listed; the block's earliest day.
    #[test]
    fn the_submissions_list_the_10k_filings_latest_first() {
        let recent = json!({
            "accessionNumber": ["0000320193-26-000010", "0000320193-25-000079",
                "0000320193-25-000071", "0000320193-24-000123", "0000320193-23-000106"],
            "form": ["4", "10-K", "10-Q", "10-K/A", "10-K"],
            "filingDate": ["2026-01-30", "2025-10-31", "2025-08-01", "2024-11-15", "2023-11-03"],
            "acceptanceDateTime": ["", "2025-10-31T06:01:26.000Z", "", "", ""],
            "primaryDocument": ["xslF345X05/wk-form4.xml", "aapl-20250927.htm", "q.htm",
                "aapl-a.htm", "aapl-20230930.htm"]
        });
        let (filings, earliest) = latest_first(&recent, day("2024-04-30"));
        assert_eq!(
            filings
                .iter()
                .map(|f| (f.accession.as_str(), f.form.as_str(), f.document.as_str()))
                .collect::<Vec<_>>(),
            [
                ("0000320193-25-000079", "10-K", "aapl-20250927.htm"),
                ("0000320193-24-000123", "10-K/A", "aapl-a.htm"),
            ]
        );
        assert_eq!(
            filings[0].accepted.as_deref(),
            Some("2025-10-31T06:01:26.000Z")
        );
        assert_eq!(earliest, Some(day("2023-11-03")));
    }

    /// A new 10-K first, then the never asked, then the stale; a filer asked lately with nothing
    /// new is not asked; a 10-Q in the index is not a reason.
    #[test]
    fn the_plan_orders_new_never_stale() {
        let asked = HashMap::from([
            (1, json!({"day": "2026-10-01"})),
            (2, json!({"day": "2026-10-01"})),
            (3, json!({"day": "2026-03-01"})),
            (5, json!({"day": "2026-10-01"})),
        ]);
        let filings = vec![
            (2, "10-K".to_owned(), day("2026-10-10")),
            (5, "10-Q".to_owned(), day("2026-10-10")),
        ];
        assert_eq!(
            plan(&[1, 2, 3, 4, 5], &asked, &filings, day("2026-10-15")),
            [(2, Why::NewTenK), (4, Why::Never), (3, Why::Stale)]
        );
    }

    /// Clorox's FY2026 filing header: the annual report (EX-99.1, the primary's stem with `_`)
    /// holds the statements; certifications, the schema and the images are not read.
    #[test]
    fn the_inline_set_is_named_by_the_header() {
        let headers = "&lt;DOCUMENT&gt;\n&lt;TYPE&gt;10-K\n&lt;SEQUENCE&gt;1\n&lt;FILENAME&gt;clx-20260630.htm\n\
            &lt;DOCUMENT&gt;\n&lt;TYPE&gt;EX-31.1\n&lt;SEQUENCE&gt;4\n&lt;FILENAME&gt;fy26clxex311certificationo.htm\n\
            &lt;DOCUMENT&gt;\n&lt;TYPE&gt;EX-99.1\n&lt;SEQUENCE&gt;7\n&lt;FILENAME&gt;clx-20260630_d2.htm\n\
            &lt;DOCUMENT&gt;\n&lt;TYPE&gt;EX-101.SCH\n&lt;SEQUENCE&gt;9\n&lt;FILENAME&gt;clx-20260630.xsd\n\
            &lt;DOCUMENT&gt;\n&lt;TYPE&gt;GRAPHIC\n&lt;SEQUENCE&gt;14\n&lt;FILENAME&gt;clx-20260630_g1.jpg\n\
            &lt;DOCUMENT&gt;\n&lt;TYPE&gt;EX-13\n&lt;SEQUENCE&gt;15\n&lt;FILENAME&gt;annualreport.htm\n";
        assert_eq!(
            exhibits(headers, "clx-20260630.htm"),
            ["clx-20260630_d2.htm", "annualreport.htm"]
        );
        let header = "<xbrli:context id=\"c1\"></xbrli:context>";
        assert!(statements_elsewhere(&format!(
            "{header}<ix:nonFraction name=\"a\">1</ix:nonFraction>"
        )));
        assert!(!statements_elsewhere("<html>no inline XBRL</html>"));
        let many = "<ix:nonFraction name=\"a\">1</ix:nonFraction>".repeat(60);
        assert!(!statements_elsewhere(&format!("{header}{many}")));
    }

    /// A daily form index answer, as the other index readers read it: a 403 or a 404 is a day
    /// not published — the archive's `AccessDenied` or not (the 19:30 New York answer for today's
    /// index stopped every weekday run at its first request, 2026-10-19..29) — and only a 429
    /// stops the run.
    #[test]
    fn an_unpublished_index_is_no_refusal() {
        let missing = br#"<?xml version="1.0" encoding="UTF-8"?>
<Error><Code>AccessDenied</Code><Message>Access Denied</Message></Error>"#;
        let page =
            b"<!DOCTYPE html><html><head><title>SEC.gov | Access Denied</title></head></html>";
        assert_eq!(index_answer(200, b"Form Type"), IndexAnswer::Published);
        assert_eq!(index_answer(404, b""), IndexAnswer::Unpublished);
        assert_eq!(index_answer(403, missing), IndexAnswer::Unpublished);
        assert_eq!(index_answer(403, page), IndexAnswer::Forbidden);
        assert_eq!(index_answer(403, b""), IndexAnswer::Forbidden);
        assert_eq!(index_answer(429, missing), IndexAnswer::Refused);
        assert_eq!(index_answer(500, b""), IndexAnswer::Failed);
    }
}
