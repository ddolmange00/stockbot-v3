//! `stock-filings sec-documents` (FINAL-FORM T4.1 —
//! `docs/research/2026-10-15-company-analysis-v1-contract-map.md` §2.4–§2.6): the files of the
//! latest filings of the US filers in scope ([`crate::scope`]: the runner's interest, the requested
//! ones and the stored analyses) from SEC's archive, once each, into the analysis lake's
//! `sec_documents.v1` ([`stock_analysis::sec_documents`]), and each Schedule 13D/G XML parsed into
//! `sec_schedule13.v1` ([`stock_analysis::sec_schedule13`]) — what the Python company analysis
//! requested on every analysis. Keyless: SEC asks only a User-Agent naming a contact
//! (`SEC_USER_AGENT`, read by name — the env file's, else this process's — never printed).
//!
//! * The list is the lake's (`sec_filings.v1`, `stock-filings sec-filings` — no submissions request
//!   here): a filer with no `sec_filers.v1` read is `LIST_NOT_READ` (its record says so, nothing is
//!   asked). Per filer, [`stock_analysis::sec_documents::select`] names the filings whose files are
//!   wanted now (the 12 latest disclosures, 18 offering and proposed-sale notices, 4 periodic
//!   reports, 40 Schedule 13D/G).
//! * Per wanted filing not complete in the filer's record (`secdoc_<cik>`,
//!   [`stock_analysis::sec_documents::FilerRecord`]): its primary document; an 8-K's or 6-K's index
//!   page, then the `EX-99` exhibits it declares (≤ 2); a file kept is never asked again, a file over
//!   the size guard is not asked again, another failure is asked again next run. A Schedule 13D/G
//!   whose XML is kept and not parsed under the current parser revision is parsed (from the lake
//!   when kept by an earlier run — a parser revision re-parses without a request).
//! * Writes, in this order (a failed write leaves the next run to ask again, never a record that
//!   claims a file the lake lacks): the filer's documents (one append to its partition), then at
//!   the end of each `sec_filings` bucket of filers the bucket's `sec_schedule13.v1` rows and the
//!   filers' records.
//! * Caps per run: `max_calls` requests and `max_bytes` received, none started past the deadline;
//!   a filer a cap stops keeps what it read (its record says what is left).
//! * Pace: the shared [`crate::sec_facts::Throttle`] (SEC's fair-access 10 requests a second, one
//!   budget with every SEC client of this user); a refusal ([`crate::sec_facts::refused`])
//!   stops the run.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use stock_analysis::provider_cache::{self, CacheRow, entry};
use stock_analysis::sec_documents::{
    self as documents, CAUSE_HTTP_PREFIX, CAUSE_TOO_LARGE, CAUSE_TRANSPORT, EXHIBITS_PER_FILING,
    FilerRecord, FilingRecord, MAX_DOCUMENT_BYTES, RECORD_SOURCE, RULE_VERSION, Role, SecDocument,
    archive_url, document_row, exhibit_names, index_name, primary_name, reads_exhibits, record_key,
    select,
};
use stock_analysis::sec_filings::{
    FilerRow, FilingRow, bucket_of, filer_as_of, read_filers, read_filings,
};
use stock_analysis::sec_schedule13::{self, PARSER_REVISION, Schedule13Row, row_of};

use crate::sec_facts::{Throttle, get, refused};
use crate::sec_filings::Limits;

/// The provider-cache writer of the records.
pub const WRITER: &str = "stock_filings_sec_documents";
/// The statuses that say the file is not there (counted apart from the failures) — 403 being the
/// archive's missing-object answer once [`refused`] said it is no refusal.
pub const NOT_THERE: [u16; 3] = [403, 404, 410];
/// A record's outcome: every wanted file kept (and every Schedule 13D/G parsed).
pub const OUTCOME_COMPLETE: &str = "COMPLETE";
/// A record's outcome: a wanted file missing, or the run stopped before it.
pub const OUTCOME_PARTIAL: &str = "PARTIAL";
/// A record's outcome: `sec_filings.v1` holds no read of the filer.
pub const OUTCOME_LIST_NOT_READ: &str = "LIST_NOT_READ";

/// What a run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Filers planned.
    pub filers: usize,
    /// Filers reached.
    pub reached: usize,
    /// Of them, with no `sec_filers.v1` read (nothing asked).
    pub list_not_read: usize,
    /// Wanted filings of the filers reached.
    pub filings: usize,
    /// Of them, complete before the run (no request).
    pub complete: usize,
    /// Requests made.
    pub calls: usize,
    /// Bytes received.
    pub bytes: u64,
    /// Files kept.
    pub kept: usize,
    /// Rows the dataset added (a file already stored adds none).
    pub added: usize,
    /// `sec_schedule13.v1` rows written.
    pub parsed: usize,
    /// Files SEC does not have (404 · 410) — recorded, asked again while wanted.
    pub not_found: usize,
    /// Files over [`MAX_DOCUMENT_BYTES`] — recorded, not asked again.
    pub too_large: usize,
    /// Other failures, by cause (asked again next run).
    pub failed: BTreeMap<String, usize>,
    /// Why the run stopped early (`SEC_RATE_REFUSED` · `MAX_CALLS` · `MAX_BYTES` · `DEADLINE`).
    pub stopped: Option<&'static str>,
    /// Filers not reached.
    pub left: usize,
    /// Records written.
    pub records: usize,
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

/// One request's outcome.
enum Fetched {
    /// A 200's body.
    Body(Vec<u8>),
    /// Not kept, with the cause recorded for it.
    Missing(String),
    /// The run stops (a cap, a refusal).
    Stop,
}

/// One request under the caps (module doc), counted in `run`.
async fn fetch(
    run: &mut Run,
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
    throttle: &Throttle,
    limits: &Limits,
    now_ns: &impl Fn() -> i64,
) -> Fetched {
    if let Some(cap) = run.capped(limits, now_ns()) {
        run.stopped = Some(cap);
        return Fetched::Stop;
    }
    run.calls += 1;
    match get(client, url, user_agent, throttle).await {
        Ok((200, body)) => {
            run.bytes += body.len() as u64;
            if body.len() as u64 > MAX_DOCUMENT_BYTES {
                run.too_large += 1;
                Fetched::Missing(CAUSE_TOO_LARGE.to_owned())
            } else {
                Fetched::Body(body)
            }
        }
        Ok((status, ref body)) if refused(status, body) => {
            run.stopped = Some("SEC_RATE_REFUSED");
            Fetched::Stop
        }
        Ok((status, body)) => {
            run.bytes += body.len() as u64;
            let cause = format!("{CAUSE_HTTP_PREFIX}{status}");
            if NOT_THERE.contains(&status) {
                run.not_found += 1;
            } else {
                *run.failed.entry(cause.clone()).or_default() += 1;
            }
            Fetched::Missing(cause)
        }
        Err(why) => {
            *run.failed
                .entry(format!("{CAUSE_TRANSPORT}:{why}"))
                .or_default() += 1;
            Fetched::Missing(CAUSE_TRANSPORT.to_owned())
        }
    }
}

/// Whether a filing's files are all kept and, for a Schedule 13D/G, parsed under
/// [`PARSER_REVISION`].
pub fn settled(record: &FilingRecord, primary: &str, form: &str, schedule13: bool) -> bool {
    record.complete(primary, form)
        && (!schedule13 || record.parsed.as_deref() == Some(PARSER_REVISION))
}

/// The record of one wanted filing to start from: the filer's previous record of it, else empty.
fn start_record(previous: Option<&FilerRecord>, filing: &FilingRow) -> FilingRecord {
    let mut record = previous
        .and_then(|p| p.filings.get(&filing.accession))
        .cloned()
        .unwrap_or_default();
    record.form = filing.form.clone();
    record
}

/// What a dry run would ask (module doc), from the lake alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Filers planned.
    pub filers: usize,
    /// Of them, with no `sec_filers.v1` read.
    pub list_not_read: usize,
    /// Their wanted filings.
    pub filings: usize,
    /// Of them, not complete in the filers' records.
    pub incomplete: usize,
    /// Filers never read by `sec-documents`.
    pub never: usize,
}

/// What `ciks` would ask at `now_ns` (each `sec_filings` bucket read once; `records` the filers'
/// records).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn plan(
    lake: &Path,
    ciks: &[i64],
    records: &HashMap<i64, FilerRecord>,
    now_ns: i64,
) -> Result<Plan, String> {
    let mut out = Plan {
        filers: ciks.len(),
        ..Plan::default()
    };
    for (bucket, filers_of) in by_bucket(ciks) {
        let listed =
            read_filings(lake, bucket).map_err(|e| format!("sec_filings {bucket}: {e}"))?;
        let filers = read_filers(lake, bucket).map_err(|e| format!("sec_filers {bucket}: {e}"))?;
        for cik in filers_of {
            let previous = records.get(&cik);
            out.never += usize::from(previous.is_none());
            if filer_as_of(&filers, cik, now_ns).is_none() {
                out.list_not_read += 1;
                continue;
            }
            for (filing, sets) in select(&listed, cik, now_ns) {
                out.filings += 1;
                let primary = primary_name(filing.primary_document.as_deref().unwrap_or_default());
                let record = start_record(previous, &filing);
                out.incomplete +=
                    usize::from(!settled(&record, primary, &filing.form, sets.schedule13));
            }
        }
    }
    Ok(out)
}

/// The filers by `sec_filings` bucket, each once, in order.
fn by_bucket(ciks: &[i64]) -> BTreeMap<u32, Vec<i64>> {
    let mut out: BTreeMap<u32, Vec<i64>> = BTreeMap::new();
    for cik in ciks {
        let slot = out.entry(bucket_of(*cik)).or_default();
        if !slot.contains(cik) {
            slot.push(*cik);
        }
    }
    for filers in out.values_mut() {
        filers.sort_unstable();
    }
    out
}

/// What reading one filer made.
struct FilerRead {
    documents: Vec<SecDocument>,
    schedule13: Vec<Schedule13Row>,
    record: FilerRecord,
}

/// The shared parts of every request of a run.
struct Http<'a> {
    client: &'a reqwest::Client,
    user_agent: &'a str,
    throttle: &'a Throttle,
    limits: &'a Limits,
}

/// Reads one filer (module doc): the wanted filings' missing files and the Schedule 13D/G parses.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn read_one(
    lake: &Path,
    http: &Http<'_>,
    cik: i64,
    listed: &[FilingRow],
    filers: &[FilerRow],
    previous: Option<&FilerRecord>,
    run: &mut Run,
    now_ns: &impl Fn() -> i64,
) -> Result<FilerRead, String> {
    let read_at = now_ns();
    let mut record = FilerRecord {
        cik,
        read_at_ns: read_at,
        rule_version: RULE_VERSION.to_owned(),
        outcome: OUTCOME_COMPLETE.to_owned(),
        filings: BTreeMap::new(),
    };
    let mut out = FilerRead {
        documents: Vec::new(),
        schedule13: Vec::new(),
        record: FilerRecord::default(),
    };
    if filer_as_of(filers, cik, read_at).is_none() {
        run.list_not_read += 1;
        record.outcome = OUTCOME_LIST_NOT_READ.to_owned();
        out.record = record;
        return Ok(out);
    }
    let wanted = select(listed, cik, read_at);
    run.filings += wanted.len();
    // The filer's documents of a year, read only when a kept XML of that year must be parsed again.
    let mut held: BTreeMap<i32, Vec<SecDocument>> = BTreeMap::new();
    for (filing, sets) in &wanted {
        let accession = filing.accession.as_str();
        let primary =
            primary_name(filing.primary_document.as_deref().unwrap_or_default()).to_owned();
        let mut rec = start_record(previous, filing);
        if settled(&rec, &primary, &filing.form, sets.schedule13) {
            run.complete += 1;
            record.filings.insert(accession.to_owned(), rec);
            continue;
        }
        let mut fetched_primary: Option<SecDocument> = None;
        // The primary document.
        if run.stopped.is_none()
            && !rec.keeps(&primary)
            && rec.missing.get(&primary).map(String::as_str) != Some(CAUSE_TOO_LARGE)
        {
            let url = archive_url(cik, accession, &primary);
            match fetch(
                run,
                http.client,
                &url,
                http.user_agent,
                http.throttle,
                http.limits,
                now_ns,
            )
            .await
            {
                Fetched::Body(bytes) => {
                    if let Some(doc) = document_row(
                        filing,
                        Role::Primary,
                        &primary,
                        Some(filing.form.as_str()),
                        &bytes,
                        now_ns(),
                    ) {
                        rec.missing.remove(&primary);
                        rec.kept.push(primary.clone());
                        run.kept += 1;
                        fetched_primary = Some(doc.clone());
                        out.documents.push(doc);
                    }
                }
                Fetched::Missing(cause) => {
                    rec.missing.insert(primary.clone(), cause);
                }
                Fetched::Stop => {}
            }
        }
        // An 8-K's or 6-K's index page, then the exhibits it declares.
        if reads_exhibits(&filing.form) {
            let name = index_name(accession);
            if run.stopped.is_none() && rec.exhibits.is_none() {
                let url = archive_url(cik, accession, &name);
                match fetch(
                    run,
                    http.client,
                    &url,
                    http.user_agent,
                    http.throttle,
                    http.limits,
                    now_ns,
                )
                .await
                {
                    Fetched::Body(bytes) => {
                        if let Some(doc) =
                            document_row(filing, Role::Index, &name, None, &bytes, now_ns())
                        {
                            rec.exhibits = Some(exhibit_names(
                                &doc.content,
                                cik,
                                accession,
                                &primary,
                                EXHIBITS_PER_FILING,
                            ));
                            rec.missing.remove(&name);
                            if !rec.keeps(&name) {
                                rec.kept.push(name.clone());
                            }
                            run.kept += 1;
                            out.documents.push(doc);
                        }
                    }
                    Fetched::Missing(cause) => {
                        rec.missing.insert(name.clone(), cause);
                    }
                    Fetched::Stop => {}
                }
            }
            for exhibit in rec.exhibits.clone().unwrap_or_default() {
                if run.stopped.is_some() {
                    break;
                }
                if rec.keeps(&exhibit.name)
                    || rec.missing.get(&exhibit.name).map(String::as_str) == Some(CAUSE_TOO_LARGE)
                {
                    continue;
                }
                let url = archive_url(cik, accession, &exhibit.name);
                match fetch(
                    run,
                    http.client,
                    &url,
                    http.user_agent,
                    http.throttle,
                    http.limits,
                    now_ns,
                )
                .await
                {
                    Fetched::Body(bytes) => {
                        if let Some(doc) = document_row(
                            filing,
                            Role::Exhibit,
                            &exhibit.name,
                            Some(exhibit.declared.as_str()),
                            &bytes,
                            now_ns(),
                        ) {
                            rec.missing.remove(&exhibit.name);
                            rec.kept.push(exhibit.name.clone());
                            run.kept += 1;
                            out.documents.push(doc);
                        }
                    }
                    Fetched::Missing(cause) => {
                        rec.missing.insert(exhibit.name.clone(), cause);
                    }
                    Fetched::Stop => {}
                }
            }
        }
        // A Schedule 13D/G's XML, parsed under the current revision.
        if sets.schedule13 && rec.keeps(&primary) && rec.parsed.as_deref() != Some(PARSER_REVISION)
        {
            let document = match fetched_primary {
                Some(doc) => Some(doc),
                None => {
                    let year = documents::year_of(filing.filing_date);
                    if let std::collections::btree_map::Entry::Vacant(slot) = held.entry(year) {
                        let docs = documents::read_filer_years(lake, cik, [year])
                            .map_err(|e| format!("sec_documents {cik} {year}: {e}"))?;
                        slot.insert(docs);
                    }
                    held.get(&year).and_then(|docs| {
                        docs.iter()
                            .find(|d| {
                                d.accession == accession
                                    && d.document == primary
                                    && d.role == Role::Primary
                            })
                            .cloned()
                    })
                }
            };
            match document {
                Some(doc) => {
                    out.schedule13.push(row_of(&doc, now_ns()));
                    rec.parsed = Some(PARSER_REVISION.to_owned());
                    run.parsed += 1;
                }
                // The record keeps it but the lake does not: ask for it again.
                None => rec.kept.retain(|k| *k != primary),
            }
        }
        if !settled(&rec, &primary, &filing.form, sets.schedule13) {
            record.outcome = OUTCOME_PARTIAL.to_owned();
        }
        record.filings.insert(accession.to_owned(), rec);
    }
    out.record = record;
    Ok(out)
}

/// Reads `ciks` within `limits` (module doc), committing as it goes; `records` = the filers'
/// records (`stock_analysis::sec_documents::read_records`), `now_ns` stamps each read and write.
///
/// # Errors
///
/// A partition that cannot be read, or the lake refused a write (what was written stays).
#[allow(clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    ciks: &[i64],
    records: &HashMap<i64, FilerRecord>,
    limits: &Limits,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let http = Http {
        client,
        user_agent,
        throttle,
        limits,
    };
    let buckets = by_bucket(ciks);
    let mut run = Run {
        filers: buckets.values().map(Vec::len).sum(),
        ..Run::default()
    };
    for (bucket, filers_of) in buckets {
        if run.stopped.is_some() {
            break;
        }
        let listed =
            read_filings(lake, bucket).map_err(|e| format!("sec_filings {bucket}: {e}"))?;
        let filers = read_filers(lake, bucket).map_err(|e| format!("sec_filers {bucket}: {e}"))?;
        let mut parsed: Vec<Schedule13Row> = Vec::new();
        let mut written: Vec<CacheRow> = Vec::new();
        for cik in filers_of {
            if run.stopped.is_some() {
                break;
            }
            run.reached += 1;
            let read = read_one(
                lake,
                &http,
                cik,
                &listed,
                &filers,
                records.get(&cik),
                &mut run,
                &now_ns,
            )
            .await?;
            if !read.documents.is_empty() {
                let report = documents::put(lake, read.documents, now_ns())
                    .map_err(|e| format!("sec_documents {cik}: {e}"))?;
                run.added += report.added;
            }
            parsed.extend(read.schedule13);
            let text = serde_json::to_string(&read.record)
                .map_err(|e| format!("secdoc record {cik}: {e}"))?;
            written.push(
                entry(RECORD_SOURCE, &record_key(cik), text, WRITER, now_ns())
                    .map_err(|e| e.to_string())?,
            );
            if written.len() >= FLUSH_FILERS {
                flush(lake, bucket, &mut parsed, &mut written, &mut run, now_ns())?;
            }
        }
        flush(lake, bucket, &mut parsed, &mut written, &mut run, now_ns())?;
    }
    run.left = run.filers - run.reached;
    Ok(run)
}

/// The filers whose records wait before the bucket's 13D/G rows and their records are written (a
/// run killed past its deadline loses at most these filers' records — their files stay stored; the
/// next run asks for them again and the append adds nothing).
pub const FLUSH_FILERS: usize = 25;

/// Writes one bucket's waiting 13D/G rows, then the waiting records (module doc's order), and
/// empties both.
fn flush(
    lake: &Path,
    bucket: u32,
    parsed: &mut Vec<Schedule13Row>,
    written: &mut Vec<CacheRow>,
    run: &mut Run,
    now_ns: i64,
) -> Result<(), String> {
    sec_schedule13::commit(lake, bucket, std::mem::take(parsed), now_ns)
        .map_err(|e| format!("sec_schedule13 bucket {bucket}: {e}"))?;
    if !written.is_empty() {
        let rows = std::mem::take(written);
        run.records += rows.len();
        provider_cache::put(lake, rows, now_ns).map_err(|e| format!("provider_cache put: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use stock_analysis::sec_documents::{Exhibit, FilingRecord};

    use super::{by_bucket, settled};

    /// A filing is settled when its files are kept — an 8-K's index read and each declared exhibit
    /// kept — and a Schedule 13D/G parsed under the current revision.
    #[test]
    fn a_filing_is_settled_when_kept_and_parsed() {
        let mut record = FilingRecord {
            form: "8-K".to_owned(),
            kept: vec!["a.htm".to_owned()],
            ..FilingRecord::default()
        };
        assert!(
            !settled(&record, "a.htm", "8-K", false),
            "the index not read"
        );
        record.exhibits = Some(vec![Exhibit {
            name: "ex99.htm".to_owned(),
            declared: "EX-99.1".to_owned(),
        }]);
        assert!(
            !settled(&record, "a.htm", "8-K", false),
            "the exhibit not kept"
        );
        record.kept.push("ex99.htm".to_owned());
        assert!(settled(&record, "a.htm", "8-K", false));
        let mut schedule = FilingRecord {
            form: "SCHEDULE 13G".to_owned(),
            kept: vec!["primary_doc.xml".to_owned()],
            ..FilingRecord::default()
        };
        assert!(!settled(&schedule, "primary_doc.xml", "SCHEDULE 13G", true));
        schedule.parsed = Some("sec_schedule13.older".to_owned());
        assert!(!settled(&schedule, "primary_doc.xml", "SCHEDULE 13G", true));
        schedule.parsed = Some(stock_analysis::sec_schedule13::PARSER_REVISION.to_owned());
        assert!(settled(&schedule, "primary_doc.xml", "SCHEDULE 13G", true));
        assert!(settled(&schedule, "primary_doc.xml", "10-Q", false));
    }

    /// Filers group by their `sec_filings` bucket (CIK mod 64), each once, in order.
    #[test]
    fn filers_group_by_bucket_once() {
        let buckets = by_bucket(&[130, 66, 2, 66, 320_193]);
        assert_eq!(buckets[&2], [2, 66, 130]);
        assert_eq!(buckets[&1], [320_193]);
        assert_eq!(buckets.len(), 2);
    }
}
