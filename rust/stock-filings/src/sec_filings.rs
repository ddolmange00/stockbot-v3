//! `stock-filings sec-filings` (FINAL-FORM T4.3 / T4.10 — `plan/impl/FLOW-1018.md` §1-1, §1-5,
//! §F): every US filer's filings list as SEC's submissions answer states it, into the analysis
//! lake's `sec_filings.v1` and `sec_filers.v1` ([`stock_analysis::sec_filings`]) — the junk
//! filter's US filings (J3 8-K 3.02 and the offering forms, J4 8-K 3.01, J5 4.02, J6 5.01), its
//! SIC code (J8 blank checks) and the company analysis's disclosures. The US twin of
//! `dart-filings`. Keyless: SEC asks only a User-Agent naming a contact (`SEC_USER_AGENT`, read
//! by name — the env file's, else this process's — never printed).
//!
//! * The filers: each US instrument's CIK (`stock_analysis::statements::us::ciks` — the
//!   `sec_company_tickers` reference rows; two share classes are one filer).
//! * What is asked ([`plan`]), in this order, then by CIK: a filer the daily form index of the
//!   last [`INDEX_DAYS`] days lists a filing of — any form but the insiders' [`QUIET_FORMS`] —
//!   filed on or after the New York day of its last read ([`Why::NewFiling`]: one request a day
//!   finds them, [`recent_index`]); a filer never read ([`Why::Never`] — the first run is the
//!   backfill); one whose last read does not hold the window back to the floor (`--days`,
//!   [`DAYS`] = 24 months and a day) and not the whole list ([`Why::Shallow`]: a page failed or
//!   the window grew); one read [`STALE_DAYS`] ago or more ([`Why::Stale`]: the name, the SIC and
//!   the coverage stay fresh — a reader takes a read older than
//!   `stock_analysis::sec_filings::MAX_READ_LAG_NS` as stale).
//! * One read ([`read_filer`]): the submissions answer (one request) — every filing of its
//!   `filings.recent` block — and, only while the lake does not yet hold the window, the older
//!   pages whose span reaches the floor, newest first (`stock_analysis::sec_filings::pages_needed`;
//!   a page is the recent block's columns at its top level). It writes the filer's read row: the
//!   identity as stated and the coverage the pages read reached.
//! * Writes: the rows wait in memory by bucket (CIK mod 64) and are committed — both datasets,
//!   each bucket once — whenever [`FLUSH_ROWS`] filings wait, and at the end (a stop included).
//! * Caps per run: `max_calls` requests and `max_bytes` received (the index too), no request
//!   started past the deadline; a filer a cap stops between its pages keeps what it read (its
//!   coverage says how far — the next run asks it again as shallow).
//! * Pace: the shared [`crate::sec_facts::Throttle`] (SEC's fair-access 10 requests a second,
//!   one budget with every SEC client of this user); a refusal
//!   ([`crate::sec_facts::refused`]) stops the run.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use stock_analysis::sec_filings::{
    Coverage, FilerRow, FilingRow, PageRead, bucket_of, commit, coverage, filer, listed, pages,
    pages_needed,
};

use crate::sec_facts::{Throttle, get, index_url, parse_index_forms, refused};
use crate::sec_form4::SUBMISSIONS_URL;

/// The window the list is read back to, in New York days (24 months and a day — FLOW-1018 §1-1
/// J3 · J5 · J6 count 24 months).
pub const DAYS: i64 = 731;
/// The daily form index days read each run (New York dates, today included — a day not yet
/// published is a 404, read again next run).
pub const INDEX_DAYS: i64 = crate::sec_facts::INDEX_DAYS;
/// A filer last read this many days ago is read again — defined once as
/// `stock_analysis::sec_filings::REREAD_DAYS`, which the readers' `MAX_READ_LAG_NS` follows from.
pub const STALE_DAYS: i64 = stock_analysis::sec_filings::REREAD_DAYS;
/// The insiders' forms: they do not make a filer's list worth reading again the next day (Form 4
/// rows still come with every read; `sec-form4` reads their documents).
pub const QUIET_FORMS: [&str; 8] = ["3", "3/A", "4", "4/A", "5", "5/A", "144", "144/A"];
/// Filing rows held in memory before the waiting buckets are committed.
pub const FLUSH_ROWS: usize = 250_000;

/// The New York day of an instant.
pub fn ny_day(ns: i64) -> NaiveDate {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive()
}

/// Why a filer is asked, in the order they are asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    /// The daily index lists a filing of it on or after the day of its last read.
    NewFiling,
    /// Never read.
    Never,
    /// Its last read does not hold the window and not the whole list.
    Shallow,
    /// Last read [`STALE_DAYS`] ago or more.
    Stale,
}

impl Why {
    /// Its code in the run's summary.
    pub fn code(self) -> &'static str {
        match self {
            Why::NewFiling => "new_filing",
            Why::Never => "never",
            Why::Shallow => "shallow",
            Why::Stale => "stale",
        }
    }
}

/// One filer to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The filer.
    pub cik: i64,
    /// Why.
    pub why: Why,
}

/// What to read (module doc): the filers of `filers` (CIK → instruments) by [`Why`], then bucket
/// (CIK mod 64), then CIK.
/// `held` = each filer's latest read; `filings` = the index's `(cik, form, date filed)` (the
/// quiet forms already left out); `floor` = the window's first New York day.
pub fn plan(
    filers: &BTreeMap<i64, Vec<String>>,
    held: &HashMap<i64, FilerRow>,
    filings: &[(i64, String, NaiveDate)],
    today: NaiveDate,
    floor: NaiveDate,
) -> Vec<Ask> {
    let floor32 = stock_analysis::time::date32(floor);
    let mut latest: HashMap<i64, NaiveDate> = HashMap::new();
    for (cik, _, filed) in filings {
        let day = latest.entry(*cik).or_insert(*filed);
        *day = (*day).max(*filed);
    }
    let mut out: Vec<Ask> = filers
        .keys()
        .filter_map(|cik| {
            let why = match held.get(cik) {
                None => Why::Never,
                Some(read) => {
                    let day = ny_day(read.read_at_ns);
                    let holds = read.history_complete
                        || read.covered_from.is_some_and(|from| from <= floor32);
                    if latest.get(cik).is_some_and(|filed| day <= *filed) {
                        Why::NewFiling
                    } else if !holds {
                        Why::Shallow
                    } else if (today - day).num_days() >= STALE_DAYS {
                        Why::Stale
                    } else {
                        return None;
                    }
                }
            };
            Some(Ask { cik: *cik, why })
        })
        .collect();
    // Within one why, bucket by bucket: a backfill fills the buckets in turn, so each commit
    // rewrites few of them.
    out.sort_by_key(|ask| (ask.why, bucket_of(ask.cik), ask.cik));
    out
}

/// The caps of one run (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Requests at most (the index's included).
    pub max_calls: usize,
    /// Bytes received at most.
    pub max_bytes: u64,
    /// No request started at or after this instant (UTC ns).
    pub deadline_ns: Option<i64>,
}

/// What a run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Filers planned.
    pub planned: usize,
    /// Requests made (the index's included).
    pub calls: usize,
    /// Bytes received.
    pub bytes: u64,
    /// The index's filings of the filers' kind (all filers, the quiet forms left out).
    pub index_filings: usize,
    /// Filers read (a read row written).
    pub read: usize,
    /// Older pages read.
    pub pages_read: usize,
    /// Filing rows listed (before merging).
    pub filings: usize,
    /// Entries SEC stated badly, by field.
    pub malformed: BTreeMap<&'static str, usize>,
    /// Filers SEC has no submissions for (404).
    pub not_found: usize,
    /// Reads that failed, by why (asked again next run).
    pub failed: BTreeMap<&'static str, usize>,
    /// Why the run stopped early (`SEC_RATE_REFUSED` · `MAX_CALLS` · `MAX_BYTES` · `DEADLINE`).
    pub stopped: Option<&'static str>,
    /// Filers not reached.
    pub left: usize,
    /// Buckets committed: `(bucket, filings written, reads written)`.
    pub commits: Vec<(u32, bool, bool)>,
}

impl Run {
    /// The cap a next request would pass, if any.
    fn capped(&self, limits: &Limits, now_ns: i64) -> Option<&'static str> {
        if self.calls >= limits.max_calls {
            Some("MAX_CALLS")
        } else if self.bytes >= limits.max_bytes {
            Some("MAX_BYTES")
        } else if limits
            .deadline_ns
            .is_some_and(|deadline| now_ns >= deadline)
        {
            Some("DEADLINE")
        } else {
            None
        }
    }
}

/// The filings of the last [`INDEX_DAYS`] New York days' daily form indexes, the quiet forms left
/// out (module doc), into `run`'s counts. A day not published (403 · 404) is no filing; another
/// answer is a failure (`index_status`).
pub async fn recent_index(
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    today: NaiveDate,
    limits: &Limits,
    run: &mut Run,
    now_ns: &impl Fn() -> i64,
) -> Vec<(i64, String, NaiveDate)> {
    let mut out = Vec::new();
    for back in (0..INDEX_DAYS).rev() {
        let day = today - chrono::Duration::days(back);
        if matches!(day.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
            continue;
        }
        if let Some(cap) = run.capped(limits, now_ns()) {
            run.stopped = Some(cap);
            break;
        }
        run.calls += 1;
        match get(client, &index_url(day), user_agent, throttle).await {
            Ok((200, body)) => {
                run.bytes += body.len() as u64;
                out.extend(parse_index_forms(&String::from_utf8_lossy(&body), |form| {
                    !QUIET_FORMS.contains(&form)
                }));
            }
            Ok((403 | 404, _)) => {}
            Ok(_) => *run.failed.entry("index_status").or_default() += 1,
            Err(why) => *run.failed.entry(why).or_default() += 1,
        }
    }
    run.index_filings = out.len();
    out
}

/// One answer: its JSON, or why not (a stop ends the run).
enum Answer {
    Json(Value),
    NotFound,
    Failed(&'static str),
    Stop(&'static str),
}

async fn answer(
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
    throttle: &Throttle,
    run: &mut Run,
) -> Answer {
    run.calls += 1;
    match get(client, url, user_agent, throttle).await {
        Ok((200, body)) => {
            run.bytes += body.len() as u64;
            match serde_json::from_slice::<Value>(&body) {
                Ok(value) => Answer::Json(value),
                Err(_) => Answer::Failed("json"),
            }
        }
        Ok((404, _)) => Answer::NotFound,
        Ok((status, ref body)) if refused(status, body) => Answer::Stop("SEC_RATE_REFUSED"),
        Ok(_) => Answer::Failed("status"),
        Err(why) => Answer::Failed(why),
    }
}

/// What reading one filer gave.
pub struct Read {
    /// Its filings, as listed.
    pub filings: Vec<FilingRow>,
    /// Its read row.
    pub filer: FilerRow,
}

/// Reads one filer (module doc): its submissions answer, then the older pages the window needs
/// while the caps allow; `None` when the answer was not read (counted in `run`). `previous` = its
/// latest read; `floor32` = the window's first day (Date32); `collected_ns` = the run.
#[allow(clippy::too_many_arguments)]
pub async fn read_filer(
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    cik: i64,
    previous: Option<&FilerRow>,
    floor32: i32,
    limits: &Limits,
    run: &mut Run,
    now_ns: &impl Fn() -> i64,
    collected_ns: i64,
) -> Option<Read> {
    let url = format!("{SUBMISSIONS_URL}CIK{cik:010}.json");
    let body = match answer(client, &url, user_agent, throttle, run).await {
        Answer::Json(body) => body,
        Answer::NotFound => {
            run.not_found += 1;
            return None;
        }
        Answer::Failed(why) => {
            *run.failed.entry(why).or_default() += 1;
            return None;
        }
        Answer::Stop(why) => {
            run.stopped = Some(why);
            return None;
        }
    };
    let read_at = now_ns();
    // Another filer's answer is refused before anything of it is kept.
    let empty = Coverage {
        covered_from: None,
        history_complete: false,
    };
    let identity = match filer(&body, cik, read_at, (0, 0, 0), empty, collected_ns) {
        Ok(identity) => identity,
        Err(why) => {
            *run.failed.entry(why).or_default() += 1;
            return None;
        }
    };
    let (mut rows, recent) = listed(&body["filings"]["recent"], cik, read_at, collected_ns);
    let mut malformed = !recent.malformed.is_empty();
    for (why, n) in recent.malformed {
        *run.malformed.entry(why).or_default() += n;
    }
    let named = pages(&body);
    let held = previous.map(|read| {
        (
            Coverage {
                covered_from: read.covered_from,
                history_complete: read.history_complete,
            },
            stock_analysis::time::date32(ny_day(read.read_at_ns)),
        )
    });
    let needed = pages_needed(&named, recent.earliest, held, floor32);
    let mut reads: Vec<PageRead> = named
        .iter()
        .map(|page| PageRead {
            page: page.clone(),
            read: None,
        })
        .collect();
    for page in &needed {
        if let Some(cap) = run.capped(limits, now_ns()) {
            run.stopped = Some(cap);
            break;
        }
        let url = format!("{SUBMISSIONS_URL}{}", page.name);
        match answer(client, &url, user_agent, throttle, run).await {
            Answer::Json(value) => {
                let (more, listing) = listed(&value, cik, read_at, collected_ns);
                malformed |= !listing.malformed.is_empty();
                for (why, n) in listing.malformed {
                    *run.malformed.entry(why).or_default() += n;
                }
                rows.extend(more);
                run.pages_read += 1;
                if let Some(slot) = reads.iter_mut().find(|r| r.page == *page) {
                    slot.read = Some(listing.earliest);
                }
            }
            Answer::NotFound => {
                *run.failed.entry("page_not_found").or_default() += 1;
                break;
            }
            Answer::Failed(why) => {
                *run.failed.entry(why).or_default() += 1;
                break;
            }
            Answer::Stop(why) => {
                run.stopped = Some(why);
                break;
            }
        }
    }
    let pages_read = reads.iter().filter(|r| r.read.is_some()).count();
    let cover = coverage(recent.earliest, &reads, malformed, held);
    run.read += 1;
    run.filings += rows.len();
    let to_i64 = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    Some(Read {
        filings: rows,
        filer: FilerRow {
            recent_count: to_i64(recent.entries),
            pages: to_i64(named.len()),
            pages_read: to_i64(pages_read),
            covered_from: cover.covered_from,
            history_complete: cover.history_complete,
            ..identity
        },
    })
}

/// The rows waiting for their bucket.
type Waiting = BTreeMap<u32, (Vec<FilingRow>, Vec<FilerRow>)>;

/// Commits every waiting bucket (both datasets, each once) and empties `waiting`; `now_ns` =
/// the clock of the old generations' grace.
fn flush(lake: &Path, waiting: &mut Waiting, run: &mut Run, now_ns: i64) -> Result<(), String> {
    for (bucket, (filings, filers)) in std::mem::take(waiting) {
        let (filed, read) = commit(lake, bucket, filings, filers, now_ns)
            .map_err(|e| format!("sec_filings bucket {bucket}: {e}"))?;
        run.commits.push((
            bucket,
            filed.is_some_and(|c| c.written),
            read.is_some_and(|c| c.written),
        ));
    }
    Ok(())
}

/// Reads `asks` in order within `limits` (module doc), committing as it goes; `held` = each
/// filer's latest read; `floor` = the window's first New York day; `now_ns` stamps each read,
/// `collected_ns` the run.
///
/// # Errors
///
/// The lake refused a commit (what was committed stays).
#[allow(clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    asks: &[Ask],
    held: &HashMap<i64, FilerRow>,
    floor: NaiveDate,
    limits: &Limits,
    mut run: Run,
    now_ns: impl Fn() -> i64,
    collected_ns: i64,
) -> Result<Run, String> {
    run.planned = asks.len();
    let floor32 = stock_analysis::time::date32(floor);
    let mut waiting: Waiting = BTreeMap::new();
    let mut buffered = 0_usize;
    let mut reached = 0_usize;
    for ask in asks {
        if run.stopped.is_some() {
            break;
        }
        if let Some(cap) = run.capped(limits, now_ns()) {
            run.stopped = Some(cap);
            break;
        }
        reached += 1;
        let Some(read) = read_filer(
            client,
            user_agent,
            throttle,
            ask.cik,
            held.get(&ask.cik),
            floor32,
            limits,
            &mut run,
            &now_ns,
            collected_ns,
        )
        .await
        else {
            continue;
        };
        buffered += read.filings.len();
        let slot = waiting.entry(bucket_of(ask.cik)).or_default();
        slot.0.extend(read.filings);
        slot.1.push(read.filer);
        if buffered >= FLUSH_ROWS {
            flush(lake, &mut waiting, &mut run, now_ns())?;
            buffered = 0;
        }
    }
    flush(lake, &mut waiting, &mut run, now_ns())?;
    run.left = asks.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use chrono::NaiveDate;
    use stock_analysis::sec_filings::FilerRow;

    use super::{Ask, QUIET_FORMS, Why, plan};
    use crate::sec_facts::parse_index_forms;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// Noon UTC of a day, ns.
    fn noon(text: &str) -> i64 {
        day(text)
            .and_hms_opt(12, 0, 0)
            .expect("noon")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("in range")
    }

    fn read(cik: i64, at: &str, covered: Option<&str>, complete: bool) -> FilerRow {
        FilerRow {
            cik,
            read_at_ns: noon(at),
            name: None,
            sic: None,
            sic_description: None,
            entity_type: None,
            category: None,
            fiscal_year_end: None,
            state_of_incorporation: None,
            tickers: Vec::new(),
            exchanges: Vec::new(),
            recent_count: 0,
            pages: 0,
            pages_read: 0,
            covered_from: covered.map(|d| stock_analysis::time::date32(day(d))),
            history_complete: complete,
            collected_at_ns: noon(at),
        }
    }

    /// Every form of the daily index but the insiders' is read; the form is read up to its first
    /// double space (`SC 13D/A` keeps its single one).
    #[test]
    fn the_index_lists_every_form_but_the_insiders() {
        let text = "Form Type   Company Name                                                  CIK         Date Filed  File Name\n\
---------------------------------------------------------------------------------------------------------------------------------------------\n\
8-K         APPLE INC                                                     320193      20261013    edgar/data/320193/0000320193-26-000102.txt\n\
424B5       SMALL CO  INC                                                 1234567     20261013    edgar/data/1234567/0001234567-26-000002.txt\n\
4           APPLE INC                                                     320193      20261013    edgar/data/320193/0000320193-26-000103.txt\n\
SC 13D/A    SOME HOLDER                                                   7654321     20261013    edgar/data/7654321/0007654321-26-000001.txt\n";
        let filings = parse_index_forms(text, |form| !QUIET_FORMS.contains(&form));
        assert_eq!(
            filings,
            [
                (320_193, "8-K".to_owned(), day("2026-10-13")),
                (1_234_567, "424B5".to_owned(), day("2026-10-13")),
                (7_654_321, "SC 13D/A".to_owned(), day("2026-10-13")),
            ]
        );
    }

    /// New filings first, then the never read, the shallow and the stale; a filer read after its
    /// latest filing, holding the window and read this week is not asked.
    #[test]
    fn the_plan_orders_new_filings_first() {
        let filers: BTreeMap<i64, Vec<String>> =
            (1..=6).map(|cik| (cik, vec![format!("T{cik}")])).collect();
        let held: HashMap<i64, FilerRow> = HashMap::from([
            // Read on the 12th, a filing on the 13th: new.
            (1, read(1, "2026-10-12", Some("2024-01-01"), false)),
            // Holds only since 2025: shallow.
            (3, read(3, "2026-10-17", Some("2025-06-01"), false)),
            // Read 10 days ago, holds the window: stale.
            (4, read(4, "2026-10-08", Some("2024-01-01"), false)),
            // Fresh and whole: not asked.
            (5, read(5, "2026-10-17", None, true)),
            // Read the day after its filing: not asked.
            (6, read(6, "2026-10-14", Some("2024-01-01"), false)),
        ]);
        let filings = vec![
            (1, "8-K".to_owned(), day("2026-10-13")),
            (6, "8-K".to_owned(), day("2026-10-13")),
        ];
        let asks = plan(
            &filers,
            &held,
            &filings,
            day("2026-10-18"),
            day("2024-10-17"),
        );
        let order: Vec<(i64, Why)> = asks.iter().map(|ask: &Ask| (ask.cik, ask.why)).collect();
        assert_eq!(
            order,
            [
                (1, Why::NewFiling),
                (2, Why::Never),
                (3, Why::Shallow),
                (4, Why::Stale),
            ]
        );
    }
}
