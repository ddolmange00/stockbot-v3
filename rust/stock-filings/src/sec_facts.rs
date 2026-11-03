//! `stock-filings sec-facts` (RPT-N1 ③ — `docs/research/2026-10-14-report-gaps-design.md`): the
//! SEC XBRL `companyfacts` of the US filers, kept as `sec_facts.v1` rows
//! ([`stock_analysis::sec_facts`]) for the US statements producer (`stock-analysis statements
//! --market US`). Keyless: SEC asks only a User-Agent naming a contact (`SEC_USER_AGENT`, read by
//! name from the env file, never printed).
//!
//! * The filers ([`filers`]): each US instrument's CIK (`stock_analysis::statements::us::ciks` —
//!   the `sec_company_tickers` reference rows); a filer of two share classes is asked once.
//! * What is asked ([`plan`]), in order: a filer with a periodic report (10-K, 10-Q, 20-F, 40-F
//!   and their amendments) received on or after the day of its last read — SEC's daily form index
//!   of the last [`INDEX_DAYS`] days says so, one request a day ([`parse_index`]); a filer never
//!   read; one whose last read kept another tag set than
//!   [`stock_analysis::sec_facts::TAG_SET`] (a tag added to the kept set reaches every filer through
//!   the same runs — [`Why::TagSet`]); one last read [`STALE_DAYS`] ago or more; one SEC had no facts
//!   for, after [`RETRY_NO_DATA_DAYS`]; one whose answer was not its own, after as many days
//!   ([`Why::RetryMismatch`]). Every read leaves an `asked_companyfacts_<cik>` entry in the
//!   analysis provider cache (`source=sec`, kind `asked`) — the read's day, its answer and the tag
//!   set kept — so the next run knows it. (SB-54's fetch receipts and the 8-K poll's `events.v1` rows are not the trigger: on
//!   2026-10-14 the lake held neither receipts nor more than three 10-Q events.)
//! * An answer that states another CIK than the one asked, or none
//!   ([`stock_analysis::sec_facts::stated_cik`]), is kept nowhere: its filer's rows stay as they
//!   were, the entry's answer is `cik_mismatch` with what the body stated (`stated`, `entity`),
//!   and the run says so — one stderr line `SEC_CIK_MISMATCH cik=… stated=… entity="…"
//!   instruments=[…]`, the summary's `cik_mismatch` (this run) and `held_cik_mismatch` (the
//!   filers whose last answer it was). Before, such a filer left no entry and was asked again as
//!   never read every run, each run ending partial on it (11 filers every run since 2026-10-19:
//!   the John Hancock closed-end funds JHI · JHS · PDT · BTO · HPI · HPF · HPS · HTD · HEQ, Eaton
//!   Vance's ETB and ZeroStack's ZSTK — CIKs SEC's own submissions list those tickers under).
//! * One read ([`run`]) replaces the filer's rows in its instruments' buckets; the buckets are
//!   committed in order, each once per run (the other filers' rows of a bucket stay).
//! * Pace: SEC's fair-access 10 requests a second is one budget with the Python SEC client's —
//!   every request first takes [`Throttle`], the same lock and last-request file
//!   (`stockbot.markets.us.sources.sec_edgar_client._SecRequestThrottle`), so the two never
//!   together exceed it. A refusal ([`refused`]: a 429, or a 403 that is not the archive's
//!   missing-object answer) stops the run.

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};
use stock_analysis::sec_facts::{self, FactRow};
use stock_analysis::statements::bucket_of;

/// The `companyfacts` endpoint (`CIK##########.json` appended).
pub const COMPANYFACTS_URL: &str = "https://data.sec.gov/api/xbrl/companyfacts/";
/// The daily form index (`<year>/QTR<q>/form.<yyyymmdd>.idx` appended).
pub const INDEX_URL: &str = "https://www.sec.gov/Archives/edgar/daily-index/";
/// The index days read each run (New York dates, today included — a day not yet published is a
/// 404, read again next run).
pub const INDEX_DAYS: i64 = 10;
/// A filer last read this many days ago is read again.
pub const STALE_DAYS: i64 = 120;
/// A filer SEC had no facts for is asked again after this many days.
pub const RETRY_NO_DATA_DAYS: i64 = 30;
/// One response's limit (a large filer's facts run to tens of megabytes).
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// SEC's fair-access pace: one request start per 100 ms, shared ([`Throttle`]).
pub const MIN_INTERVAL: Duration = Duration::from_millis(100);
/// The forms of a periodic report.
pub const PERIODIC_FORMS: [&str; 12] = [
    "10-K", "10-K/A", "10-KT", "10-KT/A", "10-Q", "10-Q/A", "10-QT", "10-QT/A", "20-F", "20-F/A",
    "40-F", "40-F/A",
];
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_sec_facts";

/// The asked entry's key of a filer.
pub fn asked_key(cik: i64) -> String {
    format!("asked_companyfacts_{cik}")
}

/// Each filer (CIK) with its instruments, of the US instruments' CIKs.
pub fn filers(ciks: &BTreeMap<String, i64>) -> BTreeMap<i64, Vec<String>> {
    let mut out: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for (instrument, cik) in ciks {
        out.entry(*cik).or_default().push(instrument.clone());
    }
    out
}

/// A filer's last read: its day (UTC), SEC's answer (`facts` · `no_data` · `ifrs_only` ·
/// `cik_mismatch`) and the tag set it kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    /// When it was read (the entry's write, UTC date).
    pub day: NaiveDate,
    /// The answer.
    pub answer: String,
    /// The tag set the read kept (`tags`; `None` = a read before the set was recorded).
    pub tags: Option<String>,
}

/// Every filer's last read (the `source=sec` asked partitions read once).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<HashMap<i64, Read>, String> {
    let mut out = HashMap::new();
    for bucket in 0..buckets_of("asked") {
        let partition = format!("source=sec/kind=asked/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        for row in rows {
            let Some(cik) = row
                .cache_key
                .strip_prefix("asked_companyfacts_")
                .and_then(|cik| cik.parse::<i64>().ok())
            else {
                continue;
            };
            let record = serde_json::from_str::<Value>(&row.record).ok();
            let text = |name: &str| {
                record
                    .as_ref()
                    .and_then(|record| record[name].as_str().map(str::to_owned))
            };
            let (answer, tags) = (text("answer").unwrap_or_default(), text("tags"));
            let day = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(row.written_at_ns)
                .date_naive();
            out.insert(cik, Read { day, answer, tags });
        }
    }
    Ok(out)
}

/// The index file of one New York day.
pub fn index_url(day: NaiveDate) -> String {
    let quarter = (day.month() - 1) / 3 + 1;
    format!(
        "{INDEX_URL}{}/QTR{quarter}/form.{}.idx",
        day.year(),
        day.format("%Y%m%d")
    )
}

/// The periodic reports of one daily form index: `(cik, form, date filed)`. The index is a
/// fixed-width table under a dashed rule: form type, company name, CIK, date filed (`YYYYMMDD`),
/// file name — the form read up to the first run of two spaces, the rest from the right.
pub fn parse_index(text: &str) -> Vec<(i64, String, NaiveDate)> {
    parse_index_forms(text, |form| PERIODIC_FORMS.contains(&form))
}

/// The filings of one daily form index whose form `keep` takes, read as [`parse_index`] reads
/// them: `(cik, form, date filed)` (`sec-filings` reads every form but the insiders').
pub fn parse_index_forms(text: &str, keep: impl Fn(&str) -> bool) -> Vec<(i64, String, NaiveDate)> {
    let mut out = Vec::new();
    let mut body = false;
    for line in text.lines() {
        if !body {
            body = line.starts_with("---");
            continue;
        }
        let Some(form) = line.split("  ").next().map(str::trim) else {
            continue;
        };
        if form.is_empty() || !keep(form) {
            continue;
        }
        let mut right = line.split_whitespace().rev();
        let (Some(_file), Some(filed), Some(cik)) = (right.next(), right.next(), right.next())
        else {
            continue;
        };
        let (Ok(cik), Ok(filed)) = (
            cik.parse::<i64>(),
            NaiveDate::parse_from_str(filed, "%Y%m%d"),
        ) else {
            continue;
        };
        out.push((cik, form.to_owned(), filed));
    }
    out
}

/// Why a filer is asked, in the order they are asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    /// A periodic report received on or after the day of its last read.
    NewReport,
    /// Never read.
    Never,
    /// Its last read (with facts) kept another tag set than
    /// [`stock_analysis::sec_facts::TAG_SET`].
    TagSet,
    /// Last read [`STALE_DAYS`] ago or more.
    Stale,
    /// SEC had no facts [`RETRY_NO_DATA_DAYS`] ago or more.
    Retry,
    /// SEC's answer stated another CIK, or none, [`RETRY_NO_DATA_DAYS`] ago or more
    /// (`cik_mismatch`, module doc).
    RetryMismatch,
}

impl Why {
    /// Its code in the run's summary.
    pub fn code(self) -> &'static str {
        match self {
            Why::NewReport => "new_report",
            Why::Never => "never",
            Why::TagSet => "tag_set",
            Why::Stale => "stale",
            Why::Retry => "retry_no_data",
            Why::RetryMismatch => "retry_cik_mismatch",
        }
    }
}

/// One filer to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The filer.
    pub cik: i64,
    /// Its instruments.
    pub instruments: Vec<String>,
    /// Why.
    pub why: Why,
}

/// What to read (module doc): the filers of `filers` by [`Why`], then CIK.
pub fn plan(
    filers: &BTreeMap<i64, Vec<String>>,
    held: &HashMap<i64, Read>,
    filings: &[(i64, String, NaiveDate)],
    today: NaiveDate,
) -> Vec<Ask> {
    let mut latest_report: HashMap<i64, NaiveDate> = HashMap::new();
    for (cik, _, filed) in filings {
        let day = latest_report.entry(*cik).or_insert(*filed);
        *day = (*day).max(*filed);
    }
    let mut out: Vec<Ask> = filers
        .iter()
        .filter_map(|(cik, instruments)| {
            let why = match held.get(cik) {
                None => Some(Why::Never),
                Some(read) => {
                    let age = (today - read.day).num_days();
                    if latest_report
                        .get(cik)
                        .is_some_and(|filed| read.day <= *filed)
                    {
                        Some(Why::NewReport)
                    } else if read.answer == "no_data" {
                        (age >= RETRY_NO_DATA_DAYS).then_some(Why::Retry)
                    } else if read.answer == "cik_mismatch" {
                        (age >= RETRY_NO_DATA_DAYS).then_some(Why::RetryMismatch)
                    } else if read.answer == "facts"
                        && read.tags.as_deref() != Some(sec_facts::TAG_SET)
                    {
                        // A read with facts only: an IFRS-only filer keeps no `us-gaap` tag, so
                        // another set would change nothing.
                        Some(Why::TagSet)
                    } else {
                        (age >= STALE_DAYS).then_some(Why::Stale)
                    }
                }
            }?;
            Some(Ask {
                cik: *cik,
                instruments: instruments.clone(),
                why,
            })
        })
        .collect();
    out.sort_by_key(|ask| (ask.why, ask.cik));
    out
}

/// The cross-process SEC request pace (module doc): the Python client's lock file and its
/// last-request record (`sec_request_throttle.v1`), under the temporary directory's
/// `stockbot-sec-edgar-user` (the scope Python names on Windows, where it has no uid).
#[derive(Clone, Debug)]
pub struct Throttle {
    lock: PathBuf,
    state: PathBuf,
    interval: Duration,
}

/// The last-request record's schema.
const THROTTLE_SCHEMA: &str = "sec_request_throttle.v1";

impl Throttle {
    /// The pace every SEC client of this user shares.
    pub fn shared() -> Throttle {
        let root = std::env::temp_dir().join("stockbot-sec-edgar-user");
        Throttle::at(&root, MIN_INTERVAL)
    }

    /// A pace kept in `root` (tests).
    pub fn at(root: &Path, interval: Duration) -> Throttle {
        Throttle {
            lock: root.join("request-rate.lock"),
            state: root.join("request-rate.json"),
            interval,
        }
    }

    /// Waits until a request may start, then records its start (blocking): under the lock (the
    /// whole file — Python locks its first byte, which this overlaps), the time since the last
    /// recorded start is waited out; an unreadable record waits one whole interval.
    ///
    /// # Errors
    ///
    /// The lock or the record cannot be written.
    pub fn wait(&self) -> std::io::Result<()> {
        if let Some(parent) = self.lock.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.lock)?;
        if file.metadata()?.len() == 0 {
            // Python's lock region is the first byte: make it exist, as Python does.
            (&file).write_all(&[0])?;
        }
        file.lock()?;
        let paced = self.pace();
        let unlocked = file.unlock();
        paced.and(unlocked)
    }

    fn pace(&self) -> std::io::Result<()> {
        let now = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64())
        };
        let last = match std::fs::read_to_string(&self.state) {
            Ok(text) => {
                let record: Option<Value> = serde_json::from_str(&text).ok();
                match record {
                    Some(r) if r["schema"] == THROTTLE_SCHEMA => {
                        r["last_request_epoch"].as_f64().filter(|v| v.is_finite())
                    }
                    _ => None,
                }
                .ok_or(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(f64::NEG_INFINITY),
            Err(_) => Err(()),
        };
        let wait = match last {
            Err(()) => self.interval,
            Ok(last) => {
                let elapsed = now() - last;
                if elapsed < 0.0 {
                    self.interval
                } else {
                    self.interval
                        .saturating_sub(Duration::from_secs_f64(elapsed.min(1e9)))
                }
            }
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
        let record = json!({"schema": THROTTLE_SCHEMA, "last_request_epoch": now()});
        let temporary = self
            .state
            .with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&temporary, format!("{record}\n"))?;
        std::fs::rename(&temporary, &self.state)
    }
}

/// What one read got.
#[derive(Debug)]
pub enum Answer {
    /// The facts.
    Facts(Value),
    /// SEC has no facts for the filer (404).
    NoData,
    /// SEC refused the client ([`refused`]): stop.
    Stop(&'static str),
    /// Anything else: not read (asked again next run).
    Failed(&'static str),
}

/// GETs `url` (after [`Throttle::wait`]).
pub async fn get(
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
    throttle: &Throttle,
) -> Result<(u16, Vec<u8>), &'static str> {
    throttle.wait().map_err(|_| "throttle")?;
    let response = client
        .get(url)
        .header("User-Agent", user_agent)
        .send()
        .await
        .map_err(|e| {
            let why = if e.is_timeout() {
                "timeout"
            } else {
                "transport"
            };
            crate::transport::log("SEC_TRANSPORT", e);
            why
        })?;
    let status = response.status().as_u16();
    let body = response.bytes().await.map_err(|e| {
        crate::transport::log("SEC_TRANSPORT", e);
        "body"
    })?;
    Ok((status, body.to_vec()))
}

/// Whether an answer of `status` with `body` is SEC refusing this client — its pace or its
/// User-Agent (the run stops): a 429, or a 403 other than the archive's answer for a file that is
/// not there. `www.sec.gov/Archives` answers a missing object — a daily form index not yet
/// published (the evening's), a weekend day, a document that is gone — with **403** and the
/// storage's XML `<Code>AccessDenied</Code>` (measured 2026-10-21: `form.20261021.idx` at 04:00
/// New York and `form.20261018.idx`, a Sunday, both 403 AccessDenied; `form.20261020.idx` 200),
/// while a refusal is SEC's HTML page ("Undeclared Automated Tool", "Request Rate Threshold
/// Exceeded"). Before this a market-wide `sec-10k` run at 19:30 New York asked today's index
/// first and stopped at its first request (`SEC_RATE_REFUSED`, 10-19 and 10-20).
pub fn refused(status: u16, body: &[u8]) -> bool {
    match status {
        429 => true,
        403 => !missing_object(body),
        _ => false,
    }
}

/// Whether a 403's `body` is the archive storage's answer for an object that is not there
/// (`<Code>AccessDenied</Code>`, [`refused`]) — read through [`readable`]: a compressed answer
/// is the same answer.
pub fn missing_object(body: &[u8]) -> bool {
    readable(body)
        .is_some_and(|text| String::from_utf8_lossy(&text).contains("<Code>AccessDenied</Code>"))
}

/// The two bytes a gzip stream starts with.
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
/// Bytes of an inflated answer [`readable`] reads at most (an error page is small).
const INFLATE_LIMIT: u64 = 1 << 20;

/// `body` as an answer to read: a gzip stream inflated (at most [`INFLATE_LIMIT`] bytes) — SEC's
/// archive storage answers a 403 compressed whatever the request asked (11-03 08:30 KST:
/// `SEC_INDEX_403 …/form.20261102.idx status=403 bytes=214 body="\u{1f}\u{8b}…"`, the raw
/// stream in the log and its `AccessDenied` unseen) — anything else as it is. `None` = a gzip
/// stream that does not inflate.
pub fn readable(body: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
    use std::io::Read as _;
    if !body.starts_with(&GZIP_MAGIC) {
        return Some(std::borrow::Cow::Borrowed(body));
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(body)
        .take(INFLATE_LIMIT)
        .read_to_end(&mut out)
        .ok()?;
    Some(std::borrow::Cow::Owned(out))
}

/// Bytes of an answer's body a log line keeps ([`answer_excerpt`]).
pub const EXCERPT_BYTES: usize = 300;

/// An answer for a log line: its status and the first [`EXCERPT_BYTES`] bytes of its body (lossy
/// UTF-8), white space and control characters as one space, and `user_agent` — the contact the
/// requests name, never printed — as `<user-agent>` should the page echo it. What SEC's refusal
/// page says is otherwise never seen: a run used to stop on it with `SEC_RATE_REFUSED` alone. A
/// gzip body is read inflated ([`readable`], `gzip` after the received size) and one that does not
/// inflate says so — never its raw bytes.
pub fn answer_excerpt(status: u16, body: &[u8], user_agent: &str) -> String {
    let compressed = body.starts_with(&GZIP_MAGIC);
    let Some(body_text) = readable(body) else {
        return format!(
            "status={status} bytes={} gzip body=<gzip stream that does not inflate>",
            body.len()
        );
    };
    let shown = &body_text[..body_text.len().min(EXCERPT_BYTES)];
    let head = String::from_utf8_lossy(shown);
    let mut text = String::with_capacity(head.len());
    let mut gap = false;
    for ch in head.chars() {
        if ch.is_whitespace() || ch.is_control() {
            gap = true;
            continue;
        }
        if gap && !text.is_empty() {
            text.push(' ');
        }
        gap = false;
        text.push(ch);
    }
    let user_agent = user_agent.trim();
    if !user_agent.is_empty() {
        text = text.replace(user_agent, "<user-agent>");
    }
    let gzip = if compressed { " gzip" } else { "" };
    format!("status={status} bytes={}{gzip} body={text:?}", body.len())
}

/// One filer's `companyfacts`.
pub async fn ask(
    client: &reqwest::Client,
    cik: i64,
    user_agent: &str,
    throttle: &Throttle,
) -> Answer {
    let url = format!("{COMPANYFACTS_URL}CIK{cik:010}.json");
    match get(client, &url, user_agent, throttle).await {
        Ok((200, body)) => match serde_json::from_slice::<Value>(&body) {
            Ok(value) => Answer::Facts(value),
            Err(_) => Answer::Failed("json"),
        },
        Ok((404, _)) => Answer::NoData,
        Ok((status, ref body)) if refused(status, body) => Answer::Stop("SEC_RATE_REFUSED"),
        Ok(_) => Answer::Failed("status"),
        Err(why) => Answer::Failed(why),
    }
}

/// The periodic reports of the last [`INDEX_DAYS`] New York days (module doc) and the requests
/// made. A day not published is no report.
pub async fn recent_reports(
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    today: NaiveDate,
) -> (
    Vec<(i64, String, NaiveDate)>,
    usize,
    BTreeMap<&'static str, usize>,
) {
    let mut out = Vec::new();
    let mut calls = 0;
    let mut failed: BTreeMap<&'static str, usize> = BTreeMap::new();
    for back in (0..INDEX_DAYS).rev() {
        let day = today - chrono::Duration::days(back);
        if matches!(day.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
            continue;
        }
        calls += 1;
        match get(client, &index_url(day), user_agent, throttle).await {
            Ok((200, body)) => out.extend(parse_index(&String::from_utf8_lossy(&body))),
            Ok((403 | 404, _)) => {}
            Ok(_) => *failed.entry("index_status").or_default() += 1,
            Err(why) => *failed.entry(why).or_default() += 1,
        }
    }
    (out, calls, failed)
}

/// Characters of a refused answer's `entityName` a [`Mismatch`] keeps.
pub const ENTITY_CHARS: usize = 120;

/// What an answer refused as not the asked filer's (`cik_mismatch`, module doc) stated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    /// The CIK it stated (`None` = none, [`stock_analysis::sec_facts::stated_cik`]).
    pub stated: Option<i64>,
    /// Its `entityName`, at most [`ENTITY_CHARS`] characters.
    pub entity: Option<String>,
}

impl Mismatch {
    /// What `body` states.
    pub fn of(body: &Value) -> Mismatch {
        Mismatch {
            stated: sec_facts::stated_cik(body),
            entity: body["entityName"]
                .as_str()
                .map(|name| name.chars().take(ENTITY_CHARS).collect()),
        }
    }

    /// Its stderr line for `ask` (module doc).
    pub fn line(&self, ask: &Ask) -> String {
        let stated = self
            .stated
            .map_or_else(|| "none".to_owned(), |cik| cik.to_string());
        let entity = self
            .entity
            .as_deref()
            .map_or_else(|| "none".to_owned(), |name| format!("{name:?}"));
        format!(
            "SEC_CIK_MISMATCH cik={} stated={stated} entity={entity} instruments={:?}",
            ask.cik, ask.instruments
        )
    }
}

/// What [`run`] did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Filers planned.
    pub planned: usize,
    /// Requests made (the index days' too).
    pub calls: usize,
    /// Filers read with facts.
    pub facts: usize,
    /// Filers SEC had no facts for.
    pub no_data: usize,
    /// Filers whose answer stated another CIK, or none (module doc): recorded, not kept.
    pub cik_mismatch: usize,
    /// Filers whose facts are IFRS only (no statements rows).
    pub ifrs_only: usize,
    /// Facts kept (per instrument).
    pub rows: usize,
    /// Entries SEC stated badly, by field.
    pub malformed: BTreeMap<&'static str, usize>,
    /// Entries stated twice with two values.
    pub conflicts: usize,
    /// Reads that failed, by why (asked again next run).
    pub failed: BTreeMap<&'static str, usize>,
    /// Why the run stopped early.
    pub stopped: Option<&'static str>,
    /// Filers left for the next run.
    pub left: usize,
    /// Buckets committed (and whether each wrote).
    pub commits: Vec<(u32, bool)>,
    /// Asked entries written.
    pub recorded: usize,
}

/// Reads `asks` (at most `max_calls` requests), one bucket after another (module doc).
/// `now_ns` stamps each row and entry.
///
/// # Errors
///
/// The lake refused a commit or a cache write (what was committed stays).
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    asks: &[Ask],
    max_calls: usize,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let mut run = Run {
        planned: asks.len(),
        ..Run::default()
    };
    let chosen = &asks[..asks.len().min(max_calls)];
    // The buckets of each filer's instruments, the filers in the order of their first bucket.
    let mut order: Vec<(u32, &Ask)> = chosen
        .iter()
        .map(|ask| {
            let first = ask
                .instruments
                .iter()
                .map(|instrument| bucket_of(instrument))
                .min()
                .unwrap_or(0);
            (first, ask)
        })
        .collect();
    order.sort_by_key(|(bucket, ask)| (*bucket, ask.cik));
    // Rows waiting for their bucket: bucket → filer → rows; the filers whose last bucket a
    // bucket is (their asked entry is written once it is committed).
    let mut waiting: BTreeMap<u32, HashMap<i64, Vec<FactRow>>> = BTreeMap::new();
    let mut settles: BTreeMap<u32, Vec<CacheRow>> = BTreeMap::new();
    let mut reached = 0;
    let mut next = 0;
    let record = |cik: i64, value: Value, at: i64| -> Result<CacheRow, String> {
        entry("sec", &asked_key(cik), value.to_string(), WRITER, at).map_err(|e| e.to_string())
    };
    for bucket in 0..stock_analysis::statements::BUCKETS {
        while next < order.len() && order[next].0 == bucket && run.stopped.is_none() {
            let ask_one = order[next].1;
            next += 1;
            reached += 1;
            run.calls += 1;
            match ask(client, ask_one.cik, user_agent, throttle).await {
                Answer::Facts(body) => {
                    match sec_facts::parse(&body, ask_one.cik, &ask_one.instruments, now_ns()) {
                        Ok((rows, parsed)) => {
                            run.facts += 1;
                            run.rows += rows.len();
                            run.conflicts += parsed.conflicts;
                            for (why, n) in parsed.malformed {
                                *run.malformed.entry(why).or_default() += n;
                            }
                            run.ifrs_only += usize::from(parsed.ifrs_only);
                            let answer = if parsed.ifrs_only {
                                "ifrs_only"
                            } else {
                                "facts"
                            };
                            // Every bucket of the filer's instruments is replaced, an empty read
                            // too (its old rows go).
                            let mut last = bucket;
                            for instrument in &ask_one.instruments {
                                let target = bucket_of(instrument);
                                last = last.max(target);
                                waiting
                                    .entry(target)
                                    .or_default()
                                    .entry(ask_one.cik)
                                    .or_default();
                            }
                            for row in rows {
                                waiting
                                    .entry(bucket_of(&row.instrument_id))
                                    .or_default()
                                    .entry(ask_one.cik)
                                    .or_default()
                                    .push(row);
                            }
                            settles.entry(last).or_default().push(record(
                                ask_one.cik,
                                json!({"answer": answer, "facts": parsed.facts,
                                    "instruments": ask_one.instruments, "why": ask_one.why.code(),
                                    "tags": sec_facts::TAG_SET}),
                                now_ns(),
                            )?);
                        }
                        Err("cik_mismatch") => {
                            let mismatch = Mismatch::of(&body);
                            eprintln!("{}", mismatch.line(ask_one));
                            run.cik_mismatch += 1;
                            settles.entry(bucket).or_default().push(record(
                                ask_one.cik,
                                json!({"answer": "cik_mismatch", "stated": mismatch.stated,
                                    "entity": mismatch.entity, "instruments": ask_one.instruments,
                                    "why": ask_one.why.code(), "tags": sec_facts::TAG_SET}),
                                now_ns(),
                            )?);
                        }
                        Err(why) => *run.failed.entry(why).or_default() += 1,
                    }
                }
                Answer::NoData => {
                    run.no_data += 1;
                    settles.entry(bucket).or_default().push(record(
                        ask_one.cik,
                        json!({"answer": "no_data", "instruments": ask_one.instruments,
                            "why": ask_one.why.code(), "tags": sec_facts::TAG_SET}),
                        now_ns(),
                    )?);
                }
                Answer::Stop(why) => run.stopped = Some(why),
                Answer::Failed(why) => *run.failed.entry(why).or_default() += 1,
            }
        }
        if let Some(fetched) = waiting.remove(&bucket) {
            let held = sec_facts::read(lake, bucket)
                .map_err(|e| format!("sec_facts bucket {bucket}: {e}"))?
                .unwrap_or_default();
            let rows = sec_facts::replace_filers(held, &fetched);
            let report = sec_facts::commit(lake, bucket, rows)
                .map_err(|e| format!("sec_facts bucket {bucket}: {e}"))?;
            run.commits.push((bucket, report.written));
        }
        if let Some(rows) = settles.remove(&bucket) {
            run.recorded += rows.len();
            put(lake, rows, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
        }
    }
    run.left = asks.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::time::Duration;

    use chrono::NaiveDate;

    use super::{
        Ask, EXCERPT_BYTES, GZIP_MAGIC, Mismatch, Read, Throttle, Why, answer_excerpt, filers,
        index_url, missing_object, parse_index, plan, refused,
    };

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// The daily form index's periodic reports, read from its fixed-width rows; other forms and
    /// the header are not.
    #[test]
    fn the_daily_index_names_the_periodic_reports() {
        let text = "Description:           Daily Index of EDGAR Dissemination Feed by Form Type\n\
Last Data Received:    October 13, 2026\n\
\n\
Form Type   Company Name                                                  CIK         Date Filed  File Name\n\
---------------------------------------------------------------------------------------------------------------------------------------------\n\
10-Q        APPLE INC                                                     320193      20261013    edgar/data/320193/0000320193-26-000101.txt\n\
10-K/A      SMALL CO  INC                                                 1234567     20261013    edgar/data/1234567/0001234567-26-000002.txt\n\
8-K         APPLE INC                                                     320193      20261013    edgar/data/320193/0000320193-26-000102.txt\n\
SC 13G      SOME HOLDER                                                   7654321     20261013    edgar/data/7654321/0007654321-26-000001.txt\n";
        assert_eq!(
            parse_index(text),
            [
                (320_193, "10-Q".to_owned(), day("2026-10-13")),
                (1_234_567, "10-K/A".to_owned(), day("2026-10-13")),
            ]
        );
        assert_eq!(
            index_url(day("2026-10-13")),
            "https://www.sec.gov/Archives/edgar/daily-index/2026/QTR4/form.20261013.idx"
        );
    }

    /// The archive's missing-object answer (an unpublished or weekend daily index — the storage's
    /// XML, as measured 2026-10-21) is no refusal; SEC's refusal page and a 429 are; other
    /// statuses are not.
    #[test]
    fn only_a_refusal_stops_a_run() {
        let missing = br#"<?xml version="1.0" encoding="UTF-8"?>
<Error><Code>AccessDenied</Code><Message>Access Denied</Message><RequestId>PS01M8X8016T299Y</RequestId></Error>"#;
        let page = b"<!DOCTYPE html><html><head><title>SEC.gov | Your Request Originates from an             Undeclared Automated Tool</title></head></html>";
        assert!(!refused(403, missing));
        assert!(refused(403, page));
        assert!(refused(403, b""));
        assert!(refused(429, missing));
        assert!(!refused(404, b""));
        assert!(!refused(200, page));
        assert!(missing_object(missing));
        assert!(!missing_object(page));
    }

    /// A refusal's log line: the status, the body's size and its first bytes on one line, the
    /// contact the requests name never printed.
    #[test]
    fn an_answer_excerpt_is_one_bounded_line_without_the_contact() {
        let page = b"<html>\n  <title>SEC.gov | Request Rate Threshold Exceeded</title>\r\n\t<p>ops@example.com Mozilla</p></html>";
        assert_eq!(
            answer_excerpt(403, page, "ops@example.com Mozilla"),
            "status=403 bytes=105 body=\"<html> <title>SEC.gov | Request Rate Threshold \
             Exceeded</title> <p><user-agent></p></html>\""
        );
        let long = vec![b'x'; EXCERPT_BYTES * 3];
        let line = answer_excerpt(429, &long, "");
        assert!(line.starts_with("status=429 bytes=900 body=\"xxx"));
        assert_eq!(line.matches('x').count(), EXCERPT_BYTES);
        assert_eq!(
            answer_excerpt(403, b"", "ua"),
            "status=403 bytes=0 body=\"\""
        );
    }

    /// 11-03: the archive storage's 403 came gzip-compressed — the log printed the raw stream and
    /// `missing_object` never saw its `AccessDenied` (a gone document would then read as SEC
    /// refusing the client). Inflated, it is the storage's answer; a stream that does not inflate
    /// is said so, never printed raw, and is no `AccessDenied`.
    #[test]
    fn a_gzip_answer_is_read_inflated() {
        use std::io::Write as _;
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<Error><Code>AccessDenied</Code><Message>Access Denied</Message></Error>"#;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(xml).expect("gzip");
        let gz = encoder.finish().expect("gzip");
        assert!(gz.starts_with(&GZIP_MAGIC));
        assert!(missing_object(&gz));
        assert!(!refused(403, &gz));
        let line = answer_excerpt(403, &gz, "ua");
        assert!(
            line.starts_with(&format!("status=403 bytes={} gzip body=\"<?xml", gz.len())),
            "{line}"
        );
        assert!(line.contains("<Code>AccessDenied</Code>"), "{line}");
        assert!(!line.contains('\u{1f}'), "{line}");
        let broken = [0x1f, 0x8b, 0x08, 0x00, 0xde, 0xad];
        assert_eq!(
            answer_excerpt(403, &broken, "ua"),
            "status=403 bytes=6 gzip body=<gzip stream that does not inflate>"
        );
        assert!(!missing_object(&broken));
        assert!(refused(403, &broken));
    }

    /// New reports first, then the never read, the stale and the no-data retries; a read on the
    /// day of a report asks again (the facts may not have held it yet), a read after it does not.
    #[test]
    fn the_plan_orders_new_reports_first() {
        let ciks: BTreeMap<String, i64> = [
            ("AAPL", 1),
            ("GOOG", 2),
            ("GOOGL", 2),
            ("NEW", 3),
            ("OLD", 4),
            ("NONE", 5),
            ("FRESH", 6),
            ("SAMEDAY", 7),
        ]
        .into_iter()
        .map(|(t, c)| (t.to_owned(), c))
        .collect();
        let filers = filers(&ciks);
        assert_eq!(filers[&2], ["GOOG", "GOOGL"]);
        let read = |at: &str, answer: &str| Read {
            day: day(at),
            answer: answer.to_owned(),
            tags: Some(stock_analysis::sec_facts::TAG_SET.to_owned()),
        };
        let held: HashMap<i64, Read> = HashMap::from([
            (1, read("2026-10-01", "facts")),
            (2, read("2026-10-12", "facts")),
            (4, read("2026-05-01", "facts")),
            (5, read("2026-09-01", "no_data")),
            (6, read("2026-10-14", "facts")),
            (7, read("2026-10-13", "facts")),
        ]);
        let filings = vec![
            (1, "10-Q".to_owned(), day("2026-10-13")),
            (2, "10-Q".to_owned(), day("2026-10-01")),
            (6, "10-Q".to_owned(), day("2026-10-13")),
            (7, "10-K".to_owned(), day("2026-10-13")),
        ];
        let asks = plan(&filers, &held, &filings, day("2026-10-14"));
        let order: Vec<(i64, Why)> = asks.iter().map(|ask: &Ask| (ask.cik, ask.why)).collect();
        assert_eq!(
            order,
            [
                (1, Why::NewReport),
                (7, Why::NewReport),
                (3, Why::Never),
                (4, Why::Stale),
                (5, Why::Retry),
            ]
        );
    }

    /// A filer whose last read with facts kept another tag set (or none recorded) is read again
    /// after the new reports and the never read, before the stale; a no-data or IFRS-only read is
    /// not (the set changes nothing for it).
    #[test]
    fn a_read_of_another_tag_set_is_read_again() {
        let ciks: BTreeMap<String, i64> = [("OLDSET", 1), ("NOSET", 2), ("NODATA", 3), ("IFRS", 4)]
            .into_iter()
            .map(|(t, c)| (t.to_owned(), c))
            .collect();
        let read = |answer: &str, tags: Option<&str>| Read {
            day: day("2026-10-10"),
            answer: answer.to_owned(),
            tags: tags.map(str::to_owned),
        };
        let held: HashMap<i64, Read> = HashMap::from([
            (1, read("facts", Some("sec_facts_tags.older"))),
            (2, read("facts", None)),
            (3, read("no_data", None)),
            (4, read("ifrs_only", None)),
        ]);
        let asks = plan(&filers(&ciks), &held, &[], day("2026-10-14"));
        let order: Vec<(i64, Why)> = asks.iter().map(|ask| (ask.cik, ask.why)).collect();
        assert_eq!(order, [(1, Why::TagSet), (2, Why::TagSet)]);
        assert_eq!(Why::TagSet.code(), "tag_set");
        assert!(Why::Never < Why::TagSet && Why::TagSet < Why::Stale);
    }

    /// A filer whose answer was not its own (`cik_mismatch`) is not asked again every run as never
    /// read (11 filers, every run 2026-10-19..11-01): it waits [`super::RETRY_NO_DATA_DAYS`] as a
    /// no-data filer does, unless a new report arrives; the tag set does not ask it again.
    #[test]
    fn a_mismatched_answer_waits_for_its_retry() {
        let ciks: BTreeMap<String, i64> = [
            ("JHI", 759_828),
            ("BTO", 925_683),
            ("ZSTK", 1_790_169),
        ]
        .into_iter()
        .map(|(t, c)| (t.to_owned(), c))
        .collect();
        let read = |at: &str| Read {
            day: day(at),
            answer: "cik_mismatch".to_owned(),
            tags: Some("sec_facts_tags.older".to_owned()),
        };
        let held: HashMap<i64, Read> = HashMap::from([
            (759_828, read("2026-10-02")),
            (925_683, read("2026-10-03")),
            (1_790_169, read("2026-10-30")),
        ]);
        let filings = vec![(1_790_169, "10-Q".to_owned(), day("2026-10-31"))];
        let asks = plan(&filers(&ciks), &held, &filings, day("2026-11-01"));
        let order: Vec<(i64, Why)> = asks.iter().map(|ask| (ask.cik, ask.why)).collect();
        assert_eq!(order, [(1_790_169, Why::NewReport), (759_828, Why::RetryMismatch)]);
        assert_eq!(Why::RetryMismatch.code(), "retry_cik_mismatch");
        let later = plan(&filers(&ciks), &held, &[], day("2026-11-01"));
        assert_eq!(later.len(), 1);
        assert_eq!((later[0].cik, later[0].why), (759_828, Why::RetryMismatch));
    }

    /// A refused answer's line names the CIK asked, what the body stated (a CIK or none, its
    /// entity bounded and quoted) and the instruments.
    #[test]
    fn a_mismatch_says_what_the_answer_stated() {
        let ask = Ask {
            cik: 759_828,
            instruments: vec!["JHI".to_owned()],
            why: Why::Never,
        };
        let other = Mismatch::of(&serde_json::json!({"cik": 1_234, "entityName": "A \"FUND\""}));
        assert_eq!(other.stated, Some(1_234));
        assert_eq!(
            other.line(&ask),
            r#"SEC_CIK_MISMATCH cik=759828 stated=1234 entity="A \"FUND\"" instruments=["JHI"]"#
        );
        let none = Mismatch::of(&serde_json::json!({"facts": {}}));
        assert_eq!(none, Mismatch { stated: None, entity: None });
        assert_eq!(
            none.line(&ask),
            r#"SEC_CIK_MISMATCH cik=759828 stated=none entity=none instruments=["JHI"]"#
        );
        let long = Mismatch::of(&serde_json::json!({"entityName": "x".repeat(500)}));
        assert_eq!(long.entity.map(|name| name.chars().count()), Some(super::ENTITY_CHARS));
    }

    /// The pace waits out the interval since the last recorded start (another process's too),
    /// and an unreadable record waits a whole interval.
    #[test]
    fn the_pace_spaces_requests_through_the_shared_record() {
        let root = std::env::temp_dir().join(format!(
            "sf-throttle-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let throttle = Throttle::at(&root, Duration::from_millis(200));
        let started = std::time::Instant::now();
        throttle.wait().expect("first");
        throttle.wait().expect("second");
        assert!(started.elapsed() >= Duration::from_millis(200));
        let record: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("request-rate.json")).expect("record"),
        )
        .expect("json");
        assert_eq!(record["schema"], "sec_request_throttle.v1");
        assert!(record["last_request_epoch"].as_f64().is_some());
        std::fs::write(root.join("request-rate.json"), "not json").expect("corrupt");
        let started = std::time::Instant::now();
        throttle.wait().expect("after corruption");
        assert!(started.elapsed() >= Duration::from_millis(200));
        let _ = std::fs::remove_dir_all(&root);
    }
}
