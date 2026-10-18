//! `us_research.sector_official` — the official-sector records of the company the analysis lake
//! keeps (`us_official_records.v1`, [`crate::us_official_records`], read weekly by `stock-filings
//! official-records`) instead of the three live API calls of every analysis
//! (`OfficialSectorDataClient.fetch_component`, PUB:1414-1425 — the Python refused any cutoff more
//! than 300 s old; the lake answers a past cutoff with what was read by then).
//!
//! * The gate is the Python's ([`crate::us_official_records::gates`]) over the document's identity
//!   (sector, industry): neither gate → UNSUPPORTED with the Python's text.
//! * The health gate reads ClinicalTrials.gov and openFDA: every record of the ticker first listed
//!   by the cutoff (`available_at_ns ≤ cutoff`) whose day is not after the cutoff's New York day;
//!   each source's latest read by the cutoff states how the source answered (`FAILED:<code>` → the
//!   Python's failure part `ClinicalTrials.gov:HTTP_403`; no read yet → [`NOT_READ`]; a read older
//!   than [`STALE_DAYS`] → STALE).
//! * The federal gate opened USAspending, read no more (lead T4.1 2026-10-18, terms B7 unclear):
//!   the component states [`TERMS_STOPPED`] (a federal-only company → UNSUPPORTED with it) and
//!   shows none of its stored rows. The stop is both the [`TERMS_NOTE`] part of `blank_reason`
//!   (the sentence, as the Python contract reads it) and the [`STOPPED`] entry of
//!   `stopped_sources` (the structure the desk reads instead of splitting the sentence).
//! * Records, revision, coverage and health are the Python's: newest `(period, record_id)` first,
//!   [`LIMIT`] shown, `official_sector_` + sha256 of every record's id, period and metrics;
//!   coverage 1.0 with every gated source answered, 0.5 with records despite a gap, else 0.0;
//!   BROKEN = a failure and no record. Nothing read at all → OFFLINE.

use crate::py_compat::{PyValue, isoformat_utc};
use crate::us_official_records::{self as records, CTGOV, OPENFDA, OfficialRow};

use super::research::{Component, Stopped, metric, record};
use super::{Request, revision};

/// The component's key.
pub const KEY: &str = "sector_official";
/// The cause of the federal-awards part (USAspending read no more).
pub const TERMS_STOPPED: &str = "USASPENDING_TERMS_STOPPED";
macro_rules! terms_text {
    () => {
        concat!(
            "연방 Award(USAspending)는 약관 불명(B7 — D&B 데이터 체계적 수집 금지 조항)으로 ",
            "읽지 않음 — 저장된 행은 보존하되 표시하지 않음"
        )
    };
}
/// The sentence of the stop (after the code).
pub const TERMS_TEXT: &str = terms_text!();
/// The stop as `stopped_sources` names it.
pub const STOPPED: Stopped = Stopped {
    source: records::USASPENDING,
    code: TERMS_STOPPED,
    text: TERMS_TEXT,
};
/// The cause of a gated source with no read by the cutoff.
pub const NOT_READ: &str = "OFFICIAL_RECORDS_NOT_READ";
/// A source whose latest read is older than this (two read cycles) is STALE.
pub const STALE_DAYS: i64 = 14;
/// Records shown (`records[:30]`).
pub const LIMIT: usize = 30;
/// The component's source.
pub const SOURCE: &str = "ClinicalTrials.gov + openFDA";
/// The component's cadence.
pub const CADENCE: &str = "weekly lake read / event-driven";
/// The federal-awards part of `blank_reason` ([`Stopped::part`] of [`STOPPED`]).
pub const TERMS_NOTE: &str = concat!("USASPENDING_TERMS_STOPPED: ", terms_text!());
const NO_GATE: &str = "현재 산업은 ClinicalTrials/openFDA/USAspending 적용 게이트 대상이 아닙니다.";
const NO_MATCH: &str = "정규화 회사명이 정확히 일치하는 공식 행이 없습니다.";
const NS_PER_DAY: i64 = 86_400 * 1_000_000_000;

fn label(source: &str) -> &'static str {
    match source {
        CTGOV => "ClinicalTrials.gov",
        _ => "openFDA",
    }
}

/// The record of a stored row (the Python's `UsResearchRecord`), with its revision text
/// (`record_id:period:key=value,…`); `None` for a row that is not a record of a health source.
fn record_of(row: &OfficialRow) -> Option<(String, String, PyValue, String)> {
    let period = crate::time::date_label(row.period?);
    let title = row.title.as_deref()?;
    let url = row.source_url.as_deref()?;
    // A field the record does not state is no metric — never a made-up value (G2-T4 LOW 10:
    // a product count of 0, a sponsor "None"); the note names it.
    let mut absent: Vec<&str> = Vec::new();
    let (metrics, note) = match row.source.as_str() {
        CTGOV => {
            let nct = row.record_id.strip_prefix("ctgov:")?;
            let mut metrics = vec![
                metric("nct_id", "NCT", PyValue::from(nct), None),
                metric(
                    "status",
                    "상태",
                    PyValue::from(
                        row.status
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("미표기"),
                    ),
                    None,
                ),
            ];
            if let Some(phases) = row.phases.as_deref().filter(|p| !p.is_empty()) {
                metrics.push(metric("phases", "임상 단계", PyValue::from(phases), None));
            }
            match row.sponsor.as_deref() {
                Some(sponsor) => {
                    metrics.push(metric(
                        "lead_sponsor",
                        "책임 스폰서",
                        PyValue::from(sponsor),
                        None,
                    ));
                }
                None => absent.push("책임 스폰서"),
            }
            (
                metrics,
                "책임 스폰서 정규화명이 회사명과 정확히 일치한 공개 임상시험입니다.",
            )
        }
        OPENFDA => {
            let mut metrics = vec![metric(
                "application_number",
                "신청번호",
                PyValue::from(row.application_number.as_deref()?),
                None,
            )];
            match row.sponsor.as_deref() {
                Some(sponsor) => {
                    metrics.push(metric("sponsor", "스폰서", PyValue::from(sponsor), None))
                }
                None => absent.push("스폰서"),
            }
            match row.product_count {
                Some(count) => {
                    metrics.push(metric(
                        "product_count",
                        "제품 수",
                        PyValue::Int(count),
                        None,
                    ));
                }
                None => absent.push("제품 수"),
            }
            (
                metrics,
                "openFDA Drugs@FDA 신청 기록이며 의료 판단 자료가 아닙니다.",
            )
        }
        _ => return None,
    };
    let fields: Vec<String> = metrics
        .iter()
        .filter_map(PyValue::as_dict)
        .map(|m| {
            format!(
                "{}={}",
                m.get("key").map(PyValue::py_str).unwrap_or_default(),
                m.get("value").map(PyValue::py_str).unwrap_or_default()
            )
        })
        .collect();
    let digest_text = format!("{}:{period}:{}", row.record_id, fields.join(","));
    let kind = row.kind.as_deref()?;
    let note = if absent.is_empty() {
        note.to_string()
    } else {
        format!("{note} 원문에 {} 항목이 없어 비움.", absent.join("·"))
    };
    Some((
        period.clone(),
        row.record_id.clone(),
        record(
            &row.record_id,
            kind,
            title,
            &period,
            url,
            metrics,
            Some(&note),
        ),
        digest_text,
    ))
}

/// The component of `request` from `rows` (the ticker's rows of the ClinicalTrials.gov and openFDA
/// partitions; another ticker's or USAspending's are ignored) under the document's `sector` and
/// `industry` (module doc).
pub fn from_rows(
    request: &Request,
    sector: Option<&str>,
    industry: Option<&str>,
    rows: &[OfficialRow],
) -> Component {
    let (health, federal) = records::gates(sector, industry);
    if !health && !federal {
        return Component::unavailable(KEY, NO_GATE, false);
    }
    if !health {
        return Component {
            stopped_sources: vec![STOPPED],
            ..Component::unavailable(KEY, TERMS_NOTE, false)
        };
    }
    let stopped_sources = if federal { vec![STOPPED] } else { Vec::new() };
    let day = request.et_day();
    let mut failures: Vec<String> = Vec::new();
    let mut unread: Vec<String> = Vec::new();
    let mut stale: Vec<String> = Vec::new();
    let mut newest_read: Option<i64> = None;
    let mut found: Vec<(String, String, PyValue, String)> = Vec::new();
    for source in [CTGOV, OPENFDA] {
        let known: Vec<&OfficialRow> = rows
            .iter()
            .filter(|r| {
                r.source == source
                    && r.ticker == request.symbol
                    && r.available_at_ns <= request.cutoff_ns
            })
            .collect();
        let latest = known.iter().filter(|r| r.is_read()).max_by(|a, b| {
            (a.available_at_ns, &a.record_id).cmp(&(b.available_at_ns, &b.record_id))
        });
        match latest {
            None => unread.push(format!(
                "{}:{NOT_READ}(이 시점까지 us_official_records.v1 읽기 없음 — stock-filings official-records)",
                label(source)
            )),
            Some(read) => {
                newest_read = Some(newest_read.map_or(read.available_at_ns, |n| n.max(read.available_at_ns)));
                if let Some(code) = read.status.as_deref().and_then(|s| s.strip_prefix("FAILED:")) {
                    failures.push(format!("{}:{code}", label(source)));
                }
                let age = (request.cutoff_ns - read.available_at_ns) / NS_PER_DAY;
                if age > STALE_DAYS {
                    stale.push(format!(
                        "{} 마지막 읽기 {} ({age}일 전)",
                        label(source),
                        &isoformat_utc(read.available_at_ns)[..10]
                    ));
                }
            }
        }
        found.extend(
            known
                .iter()
                .copied()
                .filter(|r| !r.is_read() && r.period.is_some_and(|p| p <= day))
                .filter_map(record_of),
        );
    }
    // Newest `(period, record_id)` first (`records.sort(..., reverse=True)`).
    found.sort_by(|a, b| (&b.0, &b.1).cmp(&(&a.0, &a.1)));
    let any = !found.is_empty();
    let short = !failures.is_empty() || !unread.is_empty();
    let mut parts: Vec<String> = failures.clone();
    if !any && failures.is_empty() && newest_read.is_some() {
        parts.push(NO_MATCH.to_string());
    }
    parts.extend(unread);
    parts.extend(stale.iter().cloned());
    if federal {
        parts.push(TERMS_NOTE.to_string());
    }
    let blank_reason = (!parts.is_empty()).then(|| parts.join("; "));
    let coverage = if !short {
        1.0
    } else if any {
        0.5
    } else {
        0.0
    };
    let unusable = |health: &'static str| Component {
        health,
        source: SOURCE.to_string(),
        cadence: CADENCE.to_string(),
        blank_reason: blank_reason.clone(),
        coverage: Some(coverage),
        stopped_sources: stopped_sources.clone(),
        ..Component::unavailable(KEY, "", false)
    };
    let Some(read_at) = newest_read else {
        return unusable("OFFLINE");
    };
    if !any && !failures.is_empty() {
        return unusable("BROKEN");
    }
    let digest: Vec<&str> = found.iter().map(|f| f.3.as_str()).collect();
    let shown: Vec<(String, String, PyValue, String)> = found.iter().take(LIMIT).cloned().collect();
    Component {
        key: KEY,
        label: super::research::labels(KEY).0.to_string(),
        source: SOURCE.to_string(),
        cadence: CADENCE.to_string(),
        health: if stale.is_empty() { "LIVE" } else { "STALE" },
        as_of: Some(isoformat_utc(read_at)),
        revision: Some(revision("official_sector_", &digest.join("|"))),
        record_ids: shown.iter().map(|f| f.1.clone()).collect(),
        records: shown.into_iter().map(|f| f.2).collect(),
        blank_reason,
        coverage: Some(coverage),
        stopped_sources,
    }
}

/// The component of `request` (module doc) for the document's `identity` (`CompanyIdentity`).
pub fn component(lakes: super::Lakes<'_>, request: &Request, identity: &PyValue) -> Component {
    let field = |name: &str| {
        identity
            .as_dict()
            .and_then(|d| d.get(name))
            .and_then(PyValue::as_str)
            .map(str::to_string)
    };
    let (sector, industry) = (field("sector"), field("industry"));
    let (health, _) = records::gates(sector.as_deref(), industry.as_deref());
    let mut rows: Vec<OfficialRow> = Vec::new();
    if health {
        for source in [CTGOV, OPENFDA] {
            match records::read_source(lakes.analysis, source) {
                Ok(read) => rows.extend(read.into_iter().filter(|r| r.ticker == request.symbol)),
                Err(_) => {
                    return Component::unavailable(
                        KEY,
                        "sector_official provider failed (LakeReadError)",
                        true,
                    );
                }
            }
        }
    }
    from_rows(request, sector.as_deref(), industry.as_deref(), &rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::us_official_records::{EMPTY, OK, READ, RECORD, blank, read_key};

    // 2026-10-15T07:21:03Z.
    const CUTOFF: i64 = 1_792_048_863_000_000_000;

    fn day(text: &str) -> i32 {
        crate::time::parse_date(text).expect("a date")
    }

    fn study(id: &str, period: &str, at: i64) -> OfficialRow {
        OfficialRow {
            kind: Some("CLINICAL_TRIAL".into()),
            title: Some(format!("Trial {id}")),
            period: Some(day(period)),
            source_url: Some(format!("https://clinicaltrials.gov/study/{id}")),
            status: Some("RECRUITING".into()),
            phases: Some("PHASE2".into()),
            sponsor: Some("Acme Therapeutics, Inc.".into()),
            ..blank(
                CTGOV,
                RECORD,
                Some("US-1"),
                "ACME",
                "acme",
                format!("ctgov:{id}"),
                "e",
                at,
                at,
            )
        }
    }

    fn application(id: &str, period: &str, at: i64) -> OfficialRow {
        OfficialRow {
            kind: Some("FDA_APPLICATION".into()),
            title: Some("ZETA".into()),
            period: Some(day(period)),
            source_url: Some("https://www.accessdata.fda.gov/x".into()),
            sponsor: Some("ACME".into()),
            application_number: Some(id.into()),
            product_count: Some(2),
            ..blank(
                OPENFDA,
                RECORD,
                Some("US-1"),
                "ACME",
                "ACME",
                format!("openfda:{id}"),
                "e",
                at,
                at,
            )
        }
    }

    fn read(source: &str, status: &str, at: i64) -> OfficialRow {
        OfficialRow {
            status: Some(status.into()),
            ..blank(
                source,
                READ,
                Some("US-1"),
                "ACME",
                "acme",
                read_key(chrono::NaiveDate::from_ymd_opt(2026, 10, 12).expect("a day")),
                "e",
                at,
                at,
            )
        }
    }

    /// Records first listed by the cutoff, newest first, the Python's metrics and revision text;
    /// a record seen only after the cutoff or dated after it is not shown.
    #[test]
    fn records_known_by_the_cutoff_are_shown() {
        let request = Request::new("ACME", CUTOFF);
        let before = CUTOFF - 3 * NS_PER_DAY;
        let rows = vec![
            study("NCT01", "2026-09-30", before),
            study("NCT02", "2026-10-01", before),
            study("NCT03", "2026-10-01", CUTOFF + 1),
            study("NCT04", "2026-10-20", before),
            application("NDA1", "2026-03-10", before),
            read(CTGOV, OK, before),
            read(OPENFDA, OK, before),
        ];
        let c = from_rows(&request, Some("Health Care"), Some("Biotechnology"), &rows);
        assert_eq!(c.health, "LIVE");
        assert_eq!(c.record_ids, ["ctgov:NCT02", "ctgov:NCT01", "openfda:NDA1"]);
        assert_eq!(c.coverage, Some(1.0));
        assert_eq!(c.blank_reason, None);
        assert_eq!(c.as_of.as_deref(), Some(isoformat_utc(before).as_str()));
        let text = crate::company_us::compact_sorted(&c.records[2]);
        assert!(
            text.contains(r#""key":"product_count","label":"제품 수","value":2"#),
            "{text}"
        );
        let expected = [
            "ctgov:NCT02:2026-10-01:nct_id=NCT02,status=RECRUITING,phases=PHASE2,lead_sponsor=Acme Therapeutics, Inc.",
            "ctgov:NCT01:2026-09-30:nct_id=NCT01,status=RECRUITING,phases=PHASE2,lead_sponsor=Acme Therapeutics, Inc.",
            "openfda:NDA1:2026-03-10:application_number=NDA1,sponsor=ACME,product_count=2",
        ]
        .join("|");
        assert_eq!(c.revision, Some(revision("official_sector_", &expected)));
    }

    /// A field the record does not state is no metric (never a product count of 0 or a sponsor
    /// "None" — G2-T4 LOW 10); the record's note names it.
    #[test]
    fn a_field_not_stated_is_no_metric_and_the_note_says_so() {
        let request = Request::new("ACME", CUTOFF);
        let before = CUTOFF - 3 * NS_PER_DAY;
        let mut bare = application("NDA2", "2026-03-11", before);
        bare.product_count = None;
        bare.sponsor = None;
        let rows = vec![bare, read(OPENFDA, OK, before)];
        let c = from_rows(&request, Some("Health Care"), Some("Biotechnology"), &rows);
        let text = crate::company_us::compact_sorted(&c.records[0]);
        assert!(
            !text.contains("product_count") && !text.contains("\"None\""),
            "{text}"
        );
        assert!(
            text.contains("원문에 스폰서·제품 수 항목이 없어 비움."),
            "{text}"
        );
        let expected = "openfda:NDA2:2026-03-11:application_number=NDA2";
        assert_eq!(c.revision, Some(revision("official_sector_", expected)));
    }

    /// The Python's gaps: a failed source with no record is BROKEN; a failed source beside records
    /// is LIVE at 0.5; an empty read is the no-match text; nothing read is OFFLINE; no gate is the
    /// Python's UNSUPPORTED text; the federal gate states the stopped USAspending part.
    #[test]
    fn gaps_have_their_causes() {
        let request = Request::new("ACME", CUTOFF);
        let before = CUTOFF - NS_PER_DAY;
        let health = (Some("Health Care"), Some("Biotechnology"));
        let failed = vec![
            read(CTGOV, "FAILED:HTTP_403", before),
            read(OPENFDA, EMPTY, before),
        ];
        let c = from_rows(&request, health.0, health.1, &failed);
        assert_eq!((c.health, c.coverage), ("BROKEN", Some(0.0)));
        assert_eq!(
            c.blank_reason.as_deref(),
            Some("ClinicalTrials.gov:HTTP_403")
        );
        let mut partial = failed.clone();
        partial.push(application("NDA1", "2026-03-10", before));
        let c = from_rows(&request, health.0, health.1, &partial);
        assert_eq!((c.health, c.coverage), ("LIVE", Some(0.5)));
        let empty = vec![read(CTGOV, EMPTY, before), read(OPENFDA, EMPTY, before)];
        let c = from_rows(&request, health.0, health.1, &empty);
        assert_eq!(
            (c.health, c.blank_reason.as_deref()),
            ("LIVE", Some(NO_MATCH))
        );
        let c = from_rows(&request, health.0, health.1, &[]);
        assert_eq!(c.health, "OFFLINE");
        assert!(
            c.blank_reason
                .as_deref()
                .is_some_and(|b| b.contains(NOT_READ))
        );
        let c = from_rows(&request, Some("Technology"), Some("Software"), &empty);
        assert_eq!(
            (c.health, c.blank_reason.as_deref()),
            ("UNSUPPORTED", Some(NO_GATE))
        );
        let c = from_rows(
            &request,
            Some("Industrials"),
            Some("Aerospace & Defense"),
            &empty,
        );
        assert_eq!(c.health, "UNSUPPORTED");
        assert!(
            c.blank_reason
                .as_deref()
                .is_some_and(|b| b.starts_with(TERMS_STOPPED))
        );
        let c = from_rows(
            &request,
            Some("Health Care"),
            Some("Government Services"),
            &empty,
        );
        assert!(
            c.blank_reason
                .as_deref()
                .is_some_and(|b| b.ends_with(TERMS_NOTE))
        );
        let old = vec![
            read(CTGOV, EMPTY, CUTOFF - 20 * NS_PER_DAY),
            read(OPENFDA, EMPTY, before),
        ];
        assert_eq!(
            from_rows(&request, health.0, health.1, &old).health,
            "STALE"
        );
    }

    /// The stop is one `stopped_sources` entry whose part is the sentence's; a component without
    /// the federal gate has none and writes no key.
    #[test]
    fn the_stop_is_a_structure_beside_its_sentence() {
        assert_eq!(STOPPED.part(), TERMS_NOTE);
        assert_eq!(TERMS_NOTE, format!("{TERMS_STOPPED}: {TERMS_TEXT}"));
        let request = Request::new("ACME", CUTOFF);
        let before = CUTOFF - NS_PER_DAY;
        let empty = vec![read(CTGOV, EMPTY, before), read(OPENFDA, EMPTY, before)];
        let federal_only = from_rows(
            &request,
            Some("Industrials"),
            Some("Aerospace & Defense"),
            &empty,
        );
        let both = from_rows(
            &request,
            Some("Health Care"),
            Some("Government Services"),
            &empty,
        );
        for c in [&federal_only, &both] {
            assert_eq!(c.stopped_sources, [STOPPED]);
            let reason = c.blank_reason.as_deref().expect("a reason");
            assert!(
                reason.split("; ").any(|part| part == STOPPED.part()),
                "{reason}"
            );
            let text = crate::company_us::compact_sorted(&c.to_py());
            assert!(
                text.ends_with(&format!(
                    r#""stopped_sources":[{{"code":"{TERMS_STOPPED}","source":"usaspending","text":"{TERMS_TEXT}"}}]}}"#
                )),
                "{text}"
            );
        }
        let health_only = from_rows(&request, Some("Health Care"), Some("Biotechnology"), &empty);
        assert!(health_only.stopped_sources.is_empty());
        assert!(
            !crate::company_us::compact_sorted(&health_only.to_py()).contains("stopped_sources")
        );
    }
}
