//! `stock-filings official-records` (company_analysis US port, 8f handover 2026-10-15): the
//! official-sector records of the US company-analysis coverage — ClinicalTrials.gov studies,
//! openFDA Drugs@FDA applications and USAspending federal awards whose sponsor or recipient is the
//! company — into analysis `us_official_records.v1` (`stock_analysis::us_official_records`), a
//! port of `stockbot/markets/us/sources/official_sector_data.py` so the analysis reads the lake
//! instead of calling the three APIs live.
//!
//! * The coverage: the stored US analyses and the interest symbols (`--symbols-file`), as
//!   `finnhub-pass`. Each ticker's name, sector and industry: the assembler's own rule,
//!   `stock_analysis::company_us::identity::resolve` over the US `instrument_reference` rows of
//!   the run's New York day (`reference_rows_months`) as known at the run's start — the stage-1
//!   source order per column (8f 2026-10-15) — so the gate and the name are what the document
//!   states.
//! * The gate (the Python's words, a substring of `"<sector> <industry>"` case-folded):
//!   [`HEALTH_WORDS`] → ClinicalTrials.gov and openFDA; [`FEDERAL_WORDS`] → USAspending; both possible;
//!   neither = nothing read (the reader states the section unsupported).
//! * The match: the Python's `_normalized_name` and `_same_entity` exactly ([`normalized_name`],
//!   [`same_entity`]) — the normalized names equal, or one the other plus qualifier words; there is
//!   no CIK or ticker link.
//! * The reads (keyless; `User-Agent` = `SEC_USER_AGENT` by name — the contact inside it, never
//!   printed): [`CT_URL`] `query.spons=<normalized name>&pageSize=20`; [`FDA_URL`]
//!   `search=sponsor_name:"<NORMALIZED NAME>"&limit=20` (404 = none, as the Python);
//!   [`SPENDING_URL`] POST, the Python's body (awards A–D of the read day − 730 days … the read day,
//!   20 rows). A response that is not the shape, or another status, is a `FAILED:<code>` read — a
//!   ClinicalTrials.gov 403 (its TLS check answered the Python's httpx so) is `FAILED:HTTP_403`,
//!   never "no trials".
//! * Due: a (ticker, source) read again once [`EVERY_DAYS`] have passed since its last read; the
//!   oldest due first. One request start every [`SPACING`]; none past `--deadline-ns`.
//! * The ticker resolves through the US symbol master at the read (provider `kis`); an unresolved
//!   one gets `FAILED:UNRESOLVED` reads and nothing is asked.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::company_us::identity::resolve;
use stock_analysis::staging::ReferenceRow;
use stock_analysis::us_official_records::{
    self as records, CTGOV, EMPTY, OK, OPENFDA, OfficialRow, READ, RECORD, UNRESOLVED, USASPENDING,
};

/// ClinicalTrials.gov studies.
pub const CT_URL: &str = "https://clinicaltrials.gov/api/v2/studies";
/// openFDA Drugs@FDA.
pub const FDA_URL: &str = "https://api.fda.gov/drug/drugsfda.json";
/// USAspending award search.
pub const SPENDING_URL: &str = "https://api.usaspending.gov/api/v2/search/spending_by_award/";
/// The health gate.
pub const HEALTH_WORDS: [&str; 7] = [
    "health",
    "biotech",
    "biotechnology",
    "pharma",
    "pharmaceutical",
    "therapeutic",
    "medical",
];
/// The federal gate.
pub const FEDERAL_WORDS: [&str; 6] = [
    "aerospace",
    "defense",
    "defence",
    "industrial",
    "government",
    "contractor",
];
/// A (ticker, source) is read again after this many days.
pub const EVERY_DAYS: i64 = 7;
/// USAspending's window before the read day.
pub const SPENDING_DAYS: i64 = 730;
/// One request start per this.
pub const SPACING: Duration = Duration::from_millis(1_000);
/// One response's limit.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Python's `str.casefold` for what a company name holds: lower case, with the folds that turn a
/// character into ASCII letters (`ß` → `ss`, `ſ` → `s`, the `ﬀ`–`ﬆ` ligatures).
pub fn casefold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            'ß' | 'ẞ' => out.push_str("ss"),
            'ſ' => out.push('s'),
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' | 'ﬆ' => out.push_str("st"),
            other => out.extend(other.to_lowercase()),
        }
    }
    out
}

/// The Python's `_normalized_name`: case-folded, every run of non-`[a-z0-9]` a space; trailing
/// security words (`stock`, `common`, `class A` …) then trailing company suffixes (`inc`, `corp` …)
/// dropped.
pub fn normalized_name(value: &str) -> String {
    const SUFFIXES: [&str; 10] = [
        "inc",
        "incorporated",
        "corp",
        "corporation",
        "company",
        "co",
        "ltd",
        "limited",
        "plc",
        "holdings",
    ];
    const SECURITY: [&str; 8] = [
        "stock",
        "common",
        "share",
        "shares",
        "ordinary",
        "depositary",
        "american",
        "ads",
    ];
    let folded: String = casefold(value)
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                ' '
            }
        })
        .collect();
    let mut parts: Vec<&str> = folded.split_whitespace().collect();
    while let Some(last) = parts.last() {
        if SECURITY.contains(last) {
            parts.pop();
            continue;
        }
        if parts.len() >= 2 && parts[parts.len() - 2] == "class" && last.len() == 1 {
            parts.truncate(parts.len() - 2);
            continue;
        }
        break;
    }
    while parts.last().is_some_and(|last| SUFFIXES.contains(last)) {
        parts.pop();
    }
    parts.join(" ")
}

/// The Python's `_same_entity`: both normalized names non-empty and equal, or one of them the other
/// followed only by qualifier words (or words of the shorter name).
pub fn same_entity(left: &str, right: &str) -> bool {
    const QUALIFIERS: [&str; 16] = [
        "laboratories",
        "laboratory",
        "labs",
        "pharmaceuticals",
        "pharmaceutical",
        "pharma",
        "therapeutics",
        "therapeutic",
        "research",
        "division",
        "div",
        "usa",
        "us",
        "north",
        "america",
        "llc",
    ];
    let (a, b) = (normalized_name(left), normalized_name(right));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let extension = |short: &str, long: &str| -> bool {
        let Some(rest) = long.strip_prefix(&format!("{short} ")) else {
            return false;
        };
        let words: Vec<&str> = short.split(' ').collect();
        let remainder: Vec<&str> = rest.split_whitespace().collect();
        !remainder.is_empty()
            && remainder
                .iter()
                .all(|token| QUALIFIERS.contains(token) || words.contains(token))
    };
    extension(&a, &b) || extension(&b, &a)
}

/// One ticker's identity (module doc).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// The company name.
    pub name: String,
    /// The sector stated.
    pub sector: Option<String>,
    /// The industry stated.
    pub industry: Option<String>,
}

/// Each of `tickers`' identity at `cutoff_ns` (module doc): the document's
/// [`resolve`] over `references` (the US rows of `read_references(lake, "US",
/// &reference_rows_months(<the cutoff's New York day>))`), keyed by the ticker as given. A ticker
/// no row names is absent — nothing to match a sponsor against.
pub fn identities(
    references: &[ReferenceRow],
    tickers: &[String],
    cutoff_ns: i64,
) -> HashMap<String, Identity> {
    tickers
        .iter()
        .filter_map(|ticker| {
            let found = resolve(references, ticker, cutoff_ns);
            Some((
                ticker.clone(),
                Identity {
                    name: found.name?,
                    sector: found.sector,
                    industry: found.industry,
                },
            ))
        })
        .collect()
}

/// The sources an identity's gate opens (module doc), in read order.
pub fn gate(identity: &Identity) -> Vec<&'static str> {
    let descriptor = casefold(&format!(
        "{} {}",
        identity.sector.as_deref().unwrap_or_default(),
        identity.industry.as_deref().unwrap_or_default()
    ));
    let mut out = Vec::new();
    if HEALTH_WORDS.iter().any(|word| descriptor.contains(word)) {
        out.extend([CTGOV, OPENFDA]);
    }
    if FEDERAL_WORDS.iter().any(|word| descriptor.contains(word)) {
        out.push(USASPENDING);
    }
    out
}

/// The tickers with a due read and their due sources, the oldest due first (never read first).
pub fn plan(
    tickers: &[String],
    identities: &HashMap<String, Identity>,
    held: &HashMap<(String, String), NaiveDate>,
    today: NaiveDate,
) -> Vec<(String, Vec<&'static str>)> {
    let mut out: Vec<(Option<NaiveDate>, String, Vec<&'static str>)> = Vec::new();
    for ticker in tickers {
        let Some(identity) = identities.get(ticker) else {
            continue;
        };
        let mut due = Vec::new();
        let mut oldest: Option<Option<NaiveDate>> = None;
        for source in gate(identity) {
            let last = held.get(&(ticker.clone(), source.to_owned())).copied();
            if last.is_none_or(|day| (today - day).num_days() >= EVERY_DAYS) {
                due.push(source);
                oldest = Some(match oldest {
                    None => last,
                    Some(earlier) => earlier.min(last),
                });
            }
        }
        if let Some(oldest) = oldest {
            out.push((oldest, ticker.clone(), due));
        }
    }
    out.sort();
    out.into_iter()
        .map(|(_, ticker, sources)| (ticker, sources))
        .collect()
}

/// The text the read sends for `name` to `source` (the Python's query).
pub fn query_text(source: &str, name: &str) -> String {
    match source {
        OPENFDA => normalized_name(name).to_uppercase(),
        USASPENDING => name.to_owned(),
        _ => normalized_name(name),
    }
}

/// The endpoint a source's rows name (`source_revision`).
pub fn endpoint(source: &str) -> &'static str {
    match source {
        CTGOV => "clinicaltrials.gov:/api/v2/studies",
        OPENFDA => "api.fda.gov:/drug/drugsfda.json",
        _ => "api.usaspending.gov:/api/v2/search/spending_by_award/",
    }
}

fn day_of(text: &str, format: &str) -> Option<i32> {
    NaiveDate::parse_from_str(text, format)
        .ok()
        .map(stock_analysis::time::date32)
}

fn str_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut at = value;
    for key in path {
        at = at.get(key)?;
    }
    at.as_str()
}

/// Where a record row goes: its row with what every row of the read states filled.
pub struct Read<'a> {
    /// The source.
    pub source: &'static str,
    /// The permanent id.
    pub instrument: &'a str,
    /// The ticker.
    pub ticker: &'a str,
    /// The company name (matched against the sponsor / recipient).
    pub name: &'a str,
    /// The receipt, UTC ns.
    pub received_ns: i64,
    /// The run, UTC ns.
    pub collected_ns: i64,
}

impl Read<'_> {
    fn record(&self, record_id: String, kind: &str) -> OfficialRow {
        OfficialRow {
            kind: Some(kind.to_owned()),
            ..records::blank(
                self.source,
                RECORD,
                Some(self.instrument),
                self.ticker,
                &query_text(self.source, self.name),
                record_id,
                endpoint(self.source),
                self.received_ns,
                self.collected_ns,
            )
        }
    }
}

/// The records of a ClinicalTrials.gov answer (the Python's `_clinical_trials`); `Err` = not the
/// shape (no `studies` list).
///
/// # Errors
///
/// The answer has no `studies` list.
pub fn ct_records(payload: &Value, read: &Read<'_>) -> Result<Vec<OfficialRow>, &'static str> {
    let studies = payload["studies"].as_array().ok_or("SHAPE")?;
    let mut out = Vec::new();
    for study in studies {
        let protocol = &study["protocolSection"];
        if !protocol.is_object() {
            continue;
        }
        let Some(sponsor) = str_at(
            protocol,
            &["sponsorCollaboratorsModule", "leadSponsor", "name"],
        ) else {
            continue;
        };
        if !same_entity(read.name, sponsor) {
            continue;
        }
        let nct = str_at(protocol, &["identificationModule", "nctId"])
            .unwrap_or_default()
            .trim();
        let title = str_at(protocol, &["identificationModule", "briefTitle"])
            .unwrap_or_default()
            .trim();
        let status = &protocol["statusModule"];
        let updated: String = [
            "lastUpdatePostDateStruct",
            "studyFirstPostDateStruct",
            "startDateStruct",
        ]
        .into_iter()
        .find_map(|field| str_at(status, &[field, "date"]).filter(|d| !d.is_empty()))
        .unwrap_or_default()
        .trim()
        .chars()
        .take(10)
        .collect();
        if nct.is_empty() || title.is_empty() || updated.chars().count() != 10 {
            continue;
        }
        let Some(period) = day_of(&updated, "%Y-%m-%d") else {
            continue;
        };
        let phases: Vec<String> = protocol["designModule"]["phases"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|phase| match phase {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect();
        out.push(OfficialRow {
            title: Some(title.to_owned()),
            period: Some(period),
            source_url: Some(format!("https://clinicaltrials.gov/study/{nct}")),
            status: str_at(status, &["overallStatus"]).map(str::to_owned),
            phases: (!phases.is_empty()).then(|| phases.join(", ")),
            sponsor: Some(sponsor.to_owned()),
            ..read.record(format!("ctgov:{nct}"), "CLINICAL_TRIAL")
        });
    }
    Ok(out)
}

/// The records of an openFDA answer (the Python's `_open_fda`).
///
/// # Errors
///
/// The answer has no `results` list.
pub fn fda_records(payload: &Value, read: &Read<'_>) -> Result<Vec<OfficialRow>, &'static str> {
    let results = payload["results"].as_array().ok_or("SHAPE")?;
    let mut out = Vec::new();
    for item in results {
        let Some(sponsor) = item["sponsor_name"].as_str() else {
            continue;
        };
        if !same_entity(read.name, sponsor) {
            continue;
        }
        let application = item["application_number"]
            .as_str()
            .unwrap_or_default()
            .trim();
        let latest: String = item["submissions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["submission_status_date"].as_str())
            .max()
            .unwrap_or_default()
            .chars()
            .take(8)
            .collect();
        if latest.len() != 8
            || !latest.bytes().all(|b| b.is_ascii_digit())
            || application.is_empty()
        {
            continue;
        }
        let Some(period) = day_of(&latest, "%Y%m%d") else {
            continue;
        };
        let products = item["products"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let names: BTreeSet<String> = products
            .iter()
            .map(|product| {
                product["brand_name"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .or_else(|| product["generic_name"].as_str())
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            })
            .filter(|name| !name.is_empty())
            .collect();
        let title = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        let digits: String = application.chars().filter(char::is_ascii_digit).collect();
        out.push(OfficialRow {
            title: Some(if title.is_empty() { application.to_owned() } else { title }),
            period: Some(period),
            source_url: Some(format!(
                "https://www.accessdata.fda.gov/scripts/cder/daf/index.cfm?event=overview.process&ApplNo={digits}"
            )),
            sponsor: Some(sponsor.to_owned()),
            application_number: Some(application.to_owned()),
            product_count: Some(i64::try_from(products.len()).unwrap_or(i64::MAX)),
            ..read.record(format!("openfda:{application}"), "FDA_APPLICATION")
        });
    }
    Ok(out)
}

/// The Python's USAspending request body for `name` over `from` … `to`.
pub fn spending_body(name: &str, from: NaiveDate, to: NaiveDate) -> Value {
    json!({
        "filters": {
            "time_period": [{"start_date": from.format("%Y-%m-%d").to_string(),
                             "end_date": to.format("%Y-%m-%d").to_string()}],
            "recipient_search_text": [name],
            "award_type_codes": ["A", "B", "C", "D"],
        },
        "fields": ["Award ID", "Recipient Name", "Award Amount", "Start Date", "End Date",
                   "Awarding Agency", "Description"],
        "page": 1, "limit": 20, "subawards": false,
    })
}

/// The records of a USAspending answer (the Python's `_usaspending`).
///
/// # Errors
///
/// The answer has no `results` list.
pub fn spending_records(
    payload: &Value,
    read: &Read<'_>,
) -> Result<Vec<OfficialRow>, &'static str> {
    let results = payload["results"].as_array().ok_or("SHAPE")?;
    let mut out = Vec::new();
    for item in results {
        let Some(recipient) = item["Recipient Name"].as_str() else {
            continue;
        };
        if !same_entity(read.name, recipient) {
            continue;
        }
        let award = match &item["Award ID"] {
            Value::String(text) => text.trim().to_owned(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let start: String = item["Start Date"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .chars()
            .take(10)
            .collect();
        if award.is_empty() || start.chars().count() != 10 {
            continue;
        }
        let Some(period) = day_of(&start, "%Y-%m-%d") else {
            continue;
        };
        let description = match &item["Description"] {
            Value::String(text) if !text.is_empty() => text.clone(),
            Value::Null | Value::String(_) | Value::Bool(false) => award.clone(),
            other => other.to_string(),
        };
        out.push(OfficialRow {
            title: Some(description.chars().take(240).collect()),
            period: Some(period),
            source_url: Some(format!("https://www.usaspending.gov/award/{award}")),
            sponsor: Some(recipient.to_owned()),
            award_amount: item["Award Amount"].as_f64().filter(|v| v.is_finite()),
            agency: item["Awarding Agency"]
                .as_str()
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            ..read.record(format!("usaspending:{award}"), "FEDERAL_AWARD")
        });
    }
    Ok(out)
}

/// What [`run`] did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Tickers planned.
    pub planned: usize,
    /// Reads planned.
    pub reads: usize,
    /// Requests made.
    pub calls: usize,
    /// Records listed, by source.
    pub records: std::collections::BTreeMap<&'static str, usize>,
    /// Reads that failed, by why.
    pub failed: std::collections::BTreeMap<String, usize>,
    /// Why the run stopped early (`DEADLINE` · `MAX_CALLS`).
    pub stopped: Option<&'static str>,
    /// Reads left for the next run.
    pub left: usize,
    /// The rows (records and reads) for the caller's commit.
    pub rows: Vec<OfficialRow>,
}

async fn ask(
    client: &reqwest::Client,
    source: &str,
    query: &str,
    name: &str,
    today: NaiveDate,
) -> Result<Value, String> {
    let request = match source {
        CTGOV => client
            .get(CT_URL)
            .header("Accept", "application/json")
            .query(&[
                ("query.spons", query),
                ("pageSize", "20"),
                ("format", "json"),
            ]),
        OPENFDA => {
            let search = format!("sponsor_name:\"{query}\"");
            client
                .get(FDA_URL)
                .query(&[("search", search.as_str()), ("limit", "20")])
        }
        _ => client.post(SPENDING_URL).json(&spending_body(
            name,
            today - chrono::Duration::days(SPENDING_DAYS),
            today,
        )),
    };
    let response = request.send().await.map_err(|e| {
        if e.is_timeout() {
            "FAILED:TIMEOUT".to_owned()
        } else {
            "FAILED:TRANSPORT".to_owned()
        }
    })?;
    let status = response.status().as_u16();
    if source == OPENFDA && status == 404 {
        return Ok(json!({"results": []}));
    }
    if status != 200 {
        return Err(format!("FAILED:HTTP_{status}"));
    }
    response
        .json::<Value>()
        .await
        .map_err(|_| "FAILED:JSON".to_owned())
}

/// Reads `plan` (at most `max_calls` requests, none started past `deadline_ns`) with `client`
/// (its `User-Agent` set), each ticker resolved by `resolve` (`(ticker, instant)` → permanent id)
/// at its read; returns the rows for the caller's commit (module doc).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn run(
    client: &reqwest::Client,
    plan: &[(String, Vec<&'static str>)],
    identities: &HashMap<String, Identity>,
    max_calls: usize,
    deadline_ns: Option<i64>,
    today: NaiveDate,
    collected_ns: i64,
    resolve: impl Fn(&str, i64) -> Result<String, String>,
    now_ns: impl Fn() -> i64,
) -> Run {
    let mut run = Run {
        planned: plan.len(),
        reads: plan.iter().map(|(_, sources)| sources.len()).sum(),
        ..Run::default()
    };
    let mut attempted = 0;
    let read_row = |source: &'static str,
                    instrument: Option<&str>,
                    ticker: &str,
                    name: &str,
                    status: &str,
                    items: Option<i64>,
                    received: i64| {
        let window = (source == USASPENDING).then(|| {
            (
                stock_analysis::time::date32(today - chrono::Duration::days(SPENDING_DAYS)),
                stock_analysis::time::date32(today),
            )
        });
        OfficialRow {
            status: Some(status.to_owned()),
            items,
            query_from: window.map(|(from, _)| from),
            query_to: window.map(|(_, to)| to),
            ..records::blank(
                source,
                READ,
                instrument,
                ticker,
                &query_text(source, name),
                records::read_key(today),
                endpoint(source),
                received,
                collected_ns,
            )
        }
    };
    'run: for (ticker, sources) in plan {
        let Some(identity) = identities.get(ticker) else {
            continue;
        };
        let instrument = match resolve(ticker, now_ns()) {
            Ok(id) => id,
            Err(_) => {
                for &source in sources {
                    attempted += 1;
                    run.rows.push(read_row(
                        source,
                        None,
                        ticker,
                        &identity.name,
                        UNRESOLVED,
                        None,
                        now_ns(),
                    ));
                    *run.failed.entry(UNRESOLVED.to_owned()).or_default() += 1;
                }
                continue;
            }
        };
        for &source in sources {
            if run.calls >= max_calls {
                run.stopped = Some("MAX_CALLS");
                break 'run;
            }
            let spacing = if run.calls > 0 {
                SPACING
            } else {
                Duration::ZERO
            };
            let start_at = now_ns().saturating_add(i64::try_from(spacing.as_nanos()).unwrap_or(0));
            if deadline_ns.is_some_and(|deadline| start_at >= deadline) {
                run.stopped = Some("DEADLINE");
                break 'run;
            }
            tokio::time::sleep(spacing).await;
            attempted += 1;
            run.calls += 1;
            let query = query_text(source, &identity.name);
            let answer = ask(client, source, &query, &identity.name, today).await;
            let received = now_ns();
            let read = Read {
                source,
                instrument: &instrument,
                ticker,
                name: &identity.name,
                received_ns: received,
                collected_ns,
            };
            let rows = answer.and_then(|payload| {
                match source {
                    CTGOV => ct_records(&payload, &read),
                    OPENFDA => fda_records(&payload, &read),
                    _ => spending_records(&payload, &read),
                }
                .map_err(|why| format!("FAILED:{why}"))
            });
            match rows {
                Ok(rows) => {
                    let mut seen = std::collections::HashSet::new();
                    let rows: Vec<OfficialRow> = rows
                        .into_iter()
                        .filter(|row| seen.insert(row.record_id.clone()))
                        .collect();
                    let items = rows.len();
                    *run.records.entry(source).or_default() += items;
                    run.rows.extend(rows);
                    run.rows.push(read_row(
                        source,
                        Some(&instrument),
                        ticker,
                        &identity.name,
                        if items > 0 { OK } else { EMPTY },
                        Some(i64::try_from(items).unwrap_or(i64::MAX)),
                        received,
                    ));
                }
                Err(status) => {
                    *run.failed.entry(status.clone()).or_default() += 1;
                    run.rows.push(read_row(
                        source,
                        Some(&instrument),
                        ticker,
                        &identity.name,
                        &status,
                        None,
                        received,
                    ));
                }
            }
        }
    }
    run.left = run.reads - attempted;
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// A US reference row of `source` as of `as_of`, received at `at_ns`: name, sector, industry.
    fn reference(
        ticker: &str,
        source: &str,
        as_of: &str,
        texts: [Option<&str>; 3],
        at_ns: i64,
    ) -> ReferenceRow {
        let mut row_texts = vec![None; 9];
        row_texts[0] = texts[0].map(str::to_owned);
        row_texts[2] = texts[1].map(str::to_owned);
        row_texts[4] = texts[2].map(str::to_owned);
        ReferenceRow {
            instrument_id: ticker.to_owned(),
            market: "US".to_owned(),
            as_of_date: stock_analysis::time::date32(day(as_of)),
            source_id: source.to_owned(),
            source_revision: format!("{source}:{as_of}"),
            texts: row_texts,
            numbers: vec![None; 10],
            shares_basis: None,
            shares_as_of: None,
            equity_as_of: None,
            fiscal_month: None,
            available_at_ns: Some(at_ns),
            ingested_at_ns: at_ns,
            quality: "HEALTHY".to_owned(),
            revision: 0,
        }
    }

    /// The identity is the document's (`company_us::identity::resolve`): the name from the
    /// directory, sector and industry from the screener, a row as of a later New York day or
    /// received after the cutoff unseen, the ticker kept as given, an unnamed ticker absent.
    #[test]
    fn identities_are_the_documents() {
        // 2026-10-15 14:00 UTC = 10:00 New York.
        let cutoff = 1_792_072_800_000_000_000;
        let before = cutoff - 3_600_000_000_000;
        let rows = vec![
            reference(
                "MRNA",
                "nasdaq_symbol_directory",
                "2026-10-15",
                [Some(" Moderna, Inc. "), None, None],
                before,
            ),
            reference(
                "MRNA",
                "nasdaq_screener",
                "2026-10-14",
                [
                    Some("MODERNA INC"),
                    Some("Health Care"),
                    Some("Biotechnology: Pharmaceutical Preparations"),
                ],
                before,
            ),
            // A later as-of day and a later receipt: neither is known at the cutoff.
            reference(
                "MRNA",
                "nasdaq_screener",
                "2026-10-16",
                [None, Some("Technology"), Some("Software")],
                before,
            ),
            reference(
                "MRNA",
                "nasdaq_symbol_directory",
                "2026-10-15",
                [Some("Renamed Co"), None, None],
                cutoff + 1,
            ),
            reference(
                "ZZZZ",
                "nasdaq_screener",
                "2026-10-14",
                [None, Some("Industrials"), None],
                before,
            ),
        ];
        let tickers = vec!["mrna".to_owned(), "ZZZZ".to_owned(), "NONE".to_owned()];
        let found = identities(&rows, &tickers, cutoff);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found.get("mrna"),
            Some(&Identity {
                name: "Moderna, Inc.".to_owned(),
                sector: Some("Health Care".to_owned()),
                industry: Some("Biotechnology: Pharmaceutical Preparations".to_owned()),
            })
        );
    }

    /// The Python's normalization: security words, then company suffixes; a class letter.
    #[test]
    fn names_normalize_as_the_python() {
        assert_eq!(normalized_name("Pfizer Inc."), "pfizer");
        assert_eq!(
            normalized_name("Alphabet Inc. Class A Common Stock"),
            "alphabet"
        );
        assert_eq!(
            normalized_name("Novo-Nordisk A/S American Depositary Shares"),
            "novo nordisk a s"
        );
        assert_eq!(normalized_name("Straße Holdings Co"), "strasse");
        assert_eq!(normalized_name(""), "");
    }

    /// Equal normalized names, or one plus qualifier words; a different company never.
    #[test]
    fn entities_match_as_the_python() {
        assert!(same_entity("Pfizer Inc.", "PFIZER INC"));
        assert!(same_entity(
            "Merck & Co., Inc.",
            "Merck Research Laboratories"
        ));
        assert!(same_entity("Vertex Pharmaceuticals Incorporated", "Vertex"));
        assert!(!same_entity(
            "Pfizer Inc.",
            "Pfizer Pfizer Biotech Ventures"
        ));
        assert!(!same_entity("Amgen", "Gilead"));
        assert!(!same_entity("", "Amgen"));
    }

    /// The gate opens by the Python's words; both gates can open.
    #[test]
    fn the_gate_reads_sector_and_industry() {
        let identity = |sector: &str, industry: &str| Identity {
            name: "X".into(),
            sector: Some(sector.into()),
            industry: Some(industry.into()),
        };
        assert_eq!(
            gate(&identity("Health Care", "Biotechnology")),
            [CTGOV, OPENFDA]
        );
        assert_eq!(
            gate(&identity("Industrials", "Aerospace & Defense")),
            [USASPENDING]
        );
        assert!(gate(&identity("Technology", "Software")).is_empty());
        assert_eq!(
            gate(&identity("Health Care", "Government Services")),
            [CTGOV, OPENFDA, USASPENDING]
        );
    }

    fn read<'a>(source: &'static str, name: &'a str) -> Read<'a> {
        Read {
            source,
            instrument: "US-000000001",
            ticker: "ACME",
            name,
            received_ns: 10,
            collected_ns: 9,
        }
    }

    /// A study of the company becomes a record; another sponsor's, or one without a full date,
    /// does not; an answer without `studies` is a failed read.
    #[test]
    fn studies_become_records() {
        let payload = json!({"studies": [
            {"protocolSection": {
                "identificationModule": {"nctId": "NCT01", "briefTitle": " A trial "},
                "statusModule": {"overallStatus": "RECRUITING",
                                 "lastUpdatePostDateStruct": {"date": "2026-09-30"}},
                "designModule": {"phases": ["PHASE2", "PHASE3"]},
                "sponsorCollaboratorsModule": {"leadSponsor": {"name": "Acme Therapeutics, Inc."}}}},
            {"protocolSection": {
                "identificationModule": {"nctId": "NCT02", "briefTitle": "Other"},
                "statusModule": {"startDateStruct": {"date": "2026-09"}},
                "sponsorCollaboratorsModule": {"leadSponsor": {"name": "Acme"}}}},
            {"protocolSection": {
                "identificationModule": {"nctId": "NCT03", "briefTitle": "Theirs"},
                "statusModule": {"lastUpdatePostDateStruct": {"date": "2026-09-30"}},
                "sponsorCollaboratorsModule": {"leadSponsor": {"name": "Other Corp"}}}}
        ]});
        let rows = ct_records(&payload, &read(CTGOV, "Acme Inc")).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.record_id, "ctgov:NCT01");
        assert_eq!(row.title.as_deref(), Some("A trial"));
        assert_eq!(row.phases.as_deref(), Some("PHASE2, PHASE3"));
        assert_eq!(
            row.period,
            Some(stock_analysis::time::date32(day("2026-09-30")))
        );
        assert_eq!(row.name_queried, "acme");
        assert!(ct_records(&json!({}), &read(CTGOV, "Acme")).is_err());
    }

    /// An application's latest submission status day, its products (up to three), its page.
    #[test]
    fn applications_become_records() {
        let payload = json!({"results": [
            {"sponsor_name": "ACME", "application_number": "NDA021234",
             "submissions": [{"submission_status_date": "20240105"}, {"submission_status_date": "20260310"}],
             "products": [{"brand_name": "ZETA"}, {"brand_name": ""}, {"generic_name": "alpha"}]}
        ]});
        let rows = fda_records(&payload, &read(OPENFDA, "Acme Inc")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title.as_deref(), Some("ZETA, alpha"));
        assert_eq!(rows[0].product_count, Some(3));
        assert_eq!(
            rows[0].period,
            Some(stock_analysis::time::date32(day("2026-03-10")))
        );
        assert!(
            rows[0]
                .source_url
                .as_deref()
                .unwrap()
                .ends_with("ApplNo=021234")
        );
        assert_eq!(rows[0].name_queried, "ACME");
    }

    /// An award of the company: amount, agency, a description cut to 240 characters.
    #[test]
    fn awards_become_records() {
        let payload = json!({"results": [
            {"Award ID": "W911", "Recipient Name": "ACME CORP", "Award Amount": 1250000.5,
             "Start Date": "2025-11-02", "Awarding Agency": "Department of Defense",
             "Description": "x".repeat(300)}
        ]});
        let rows = spending_records(&payload, &read(USASPENDING, "Acme Corp")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].award_amount, Some(1_250_000.5));
        assert_eq!(rows[0].title.as_deref().map(str::len), Some(240));
        assert_eq!(rows[0].name_queried, "Acme Corp");
        let body = spending_body("Acme Corp", day("2024-10-15"), day("2026-10-15"));
        assert_eq!(
            body["filters"]["time_period"][0]["start_date"],
            "2024-10-15"
        );
        assert_eq!(body["limit"], 20);
    }

    /// A due source a week after its last read; never read first.
    #[test]
    fn the_plan_reads_weekly_oldest_first() {
        let identities = HashMap::from([
            (
                "BIO".to_owned(),
                Identity {
                    name: "Bio".into(),
                    sector: Some("Health Care".into()),
                    industry: None,
                },
            ),
            (
                "DEF".to_owned(),
                Identity {
                    name: "Def".into(),
                    sector: Some("Industrials".into()),
                    industry: Some("Aerospace".into()),
                },
            ),
            (
                "SW".to_owned(),
                Identity {
                    name: "Sw".into(),
                    sector: Some("Software".into()),
                    industry: None,
                },
            ),
        ]);
        let held = HashMap::from([
            (("BIO".to_owned(), CTGOV.to_owned()), day("2026-10-10")),
            (("BIO".to_owned(), OPENFDA.to_owned()), day("2026-10-01")),
        ]);
        let tickers: Vec<String> = ["BIO", "DEF", "SW", "NONE"].map(str::to_owned).to_vec();
        assert_eq!(
            plan(&tickers, &identities, &held, day("2026-10-15")),
            [
                ("DEF".to_owned(), vec![USASPENDING]),
                ("BIO".to_owned(), vec![OPENFDA]),
            ]
        );
    }
}
