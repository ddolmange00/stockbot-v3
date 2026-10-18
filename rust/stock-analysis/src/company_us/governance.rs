//! `governance` — the Python's `governance_loader` (PUB:1032-1138) from the analysis lake instead of
//! the submissions answer and the filing documents of every analysis, over the filer's view read once
//! ([`super::sec_list::FilerView`]):
//!
//! * `insider_trades` — SEC Form 4 / 4/A ([`insider_rows`], `parse_form4_filings` +
//!   `parse_form4_xml`): of the filer's filings accepted by the cutoff and filed by its New York day
//!   (`sec_filings.v1`), the newest [`MAX_FORM4`] by filing day; each one's XML verbatim from the
//!   provider cache `stock-filings sec-form4` keeps (`form4_<cik>_<accession>`, read with
//!   [`crate::ownership::form4::parse`]); of each, the **first** reporting owner (its name,
//!   `officerTitle`, 10 % flag) and the non-derivative open-market `P` / `S` transactions with an
//!   `A` / `D` code, a non-negative quantity and a transaction day. `ownership.v1` joins every
//!   owner's name and roles into one line and drops the direct / indirect code — the Python's row
//!   needs both, so the XML the dataset is built from is read (T4.1-B fidelity choice). A filing the
//!   cache does not hold is counted and stated ([`FORM4_NOT_KEPT`]), never read as "no trade".
//! * `major_holders` — the structured Schedule 13D/G of `sec_schedule13.v1` chained by T4.1-A's
//!   [`crate::sec_schedule13::chain`] (the Python `fetch_major_holders`); a filing of the window the
//!   dataset has no row for, or whose XML gave no holding, is stated with the fetcher's cause.
//! * `repurchase_periods`, `dilution_proxies` — [`super::companyfacts::capital_observations`]; a tag
//!   `sec_facts.v1` does not keep makes the section [`super::pending`].
//! * The revision, the axis reasons (`(axis, reason)` in the Python's order), the window (the year to
//!   the cutoff's New York day) and the sources are the Python's; the evidence also states the lists'
//!   read states and the filings not kept, its coverage the share of Form 4 XML held.

use serde_json::Value;

use crate::ownership::form4;
use crate::py_compat::{PyDict, PyValue};
use crate::sec_filings::WindowRead;
use crate::sec_schedule13::{Chained, Holder};
use crate::time::date_label;

use super::companyfacts::{self, CAPITAL_TAGS, Facts};
use super::sec_list::{self, FilerView, Filing, list_note, list_stale};
use super::{Evidence, Loaded, Request, pending, revision};

/// The evidence source.
pub const SOURCE: &str = "sec_governance";
/// The Form 4 forms.
pub const FORM4_FORMS: [&str; 2] = ["4", "4/A"];
/// Form 4 filings read (`max_filings=20`).
pub const MAX_FORM4: usize = 20;
/// The cause of a Form 4 filing whose XML the cache does not hold.
pub const FORM4_NOT_KEPT: &str = "SEC_FORM4_NOT_KEPT";
/// The cause of a 13D/G filing of the window `sec_schedule13.v1` has no row for.
pub const SCHEDULE13_NOT_READ: &str = "SEC_SCHEDULE13_NOT_READ";
/// `treasury_events`' reason (the Python's).
pub const TREASURY_REASON: &str =
    "자사주 매입 실적은 SEC 분기 집계로 따로 표시 · 이사회 매입 승인 공시는 아직 수집하지 않음.";
/// `dilution_events`' reason (the Python's).
pub const DILUTION_REASON: &str = "주당이익 분모 희석은 따로 표시 · 전환사채·워런트·RSU 전량 잠재 희석은 공시 주석 원문 없이 계산하지 않음.";
const NO_TRADES: &str = "최근 Form 4에서 비파생 공개시장 P/S 거래가 확인되지 않음.";
const NO_HOLDERS: &str = "PIT 이전 structured Schedule 13D/G 보유행이 확인되지 않음.";

/// A Form 4 filing's XML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Xml {
    /// Kept (the verbatim document).
    Kept(String),
    /// The cache holds no entry for it.
    NotKept,
}

/// The 13D/G the section reads.
#[derive(Clone, Debug)]
pub struct Holders {
    /// The chain over the window ([`crate::sec_schedule13::chain`]).
    pub chained: Chained,
    /// The window's filings (the latest 40 accepted by the cutoff).
    pub window: usize,
    /// Whether the list is held over the window.
    pub list: WindowRead,
    /// The fetcher's causes of the window's filings with no row (`accession: cause`).
    pub causes: Vec<String>,
}

/// What the section reads (module doc).
#[derive(Clone, Debug)]
pub struct Sources {
    /// The filer.
    pub cik: i64,
    /// Whether the list is held over the Form 4 window.
    pub form4_list: WindowRead,
    /// The Form 4 filings ([`form4_filings`]) and their XML.
    pub form4: Vec<(Filing, Xml)>,
    /// The 13D/G.
    pub holders: Holders,
    /// The filer's companyfacts as of the cutoff; `None` = `sec_facts.v1` holds no row of it.
    pub facts: Option<Facts>,
}

/// `parse_form4_xml(xml, accession_number=…, filed_date=…)` of `filing`: `InsiderTrade.to_dict()`
/// rows (module doc).
///
/// # Errors
///
/// XML the reader cannot read.
pub fn insider_rows(filing: &Filing, xml: &str) -> Result<Vec<PyValue>, String> {
    let parsed = form4::parse(xml)?;
    let Some(owner) = parsed.owners.first().filter(|o| !o.name.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for t in &parsed.transactions {
        let code = t.code.as_deref().unwrap_or_default().to_uppercase();
        let side = t
            .acquired_disposed
            .as_deref()
            .unwrap_or_default()
            .to_uppercase();
        let Some(quantity) = t.shares.filter(|q| *q >= 0.0) else {
            continue;
        };
        let Some(day) = t
            .date
            .as_deref()
            .filter(|d| crate::time::parse_date(d).is_ok())
        else {
            continue;
        };
        if !matches!(code.as_str(), "P" | "S") || !matches!(side.as_str(), "A" | "D") {
            continue;
        }
        let direction = if side == "A" { 1.0 } else { -1.0 };
        let text = |v: Option<&str>| v.map_or(PyValue::Null, PyValue::from);
        let mut d = PyDict::new();
        d.set("filed_date", filing.filed_date.as_str());
        d.set("receipt_no", filing.accession.as_str());
        d.set("reporter", owner.name.as_str());
        d.set("officer_role", text(owner.officer_title.as_deref()));
        d.set("registration", PyValue::Null);
        d.set(
            "major_shareholder",
            if owner.ten_percent_owner {
                PyValue::from("Y")
            } else {
                PyValue::Null
            },
        );
        d.set("shares_after", PyValue::from(t.after));
        d.set("shares_change", direction * quantity);
        d.set("ownership_pct", PyValue::Null);
        d.set("ownership_change_pct", PyValue::Null);
        d.set("transaction_date", day);
        d.set("transaction_code", code.as_str());
        d.set("transaction_price", PyValue::from(t.price));
        d.set("security_title", text(t.security.as_deref()));
        d.set(
            "ownership_nature",
            match t
                .direct_indirect
                .as_deref()
                .map(str::to_uppercase)
                .as_deref()
            {
                Some("D") => PyValue::from("DIRECT"),
                Some("I") => PyValue::from("INDIRECT"),
                _ => PyValue::Null,
            },
        );
        d.set("derivative", false);
        out.push(PyValue::Dict(d));
    }
    Ok(out)
}

/// `MajorHolderChange.to_dict()` of a chained holder (`Schedule13Holding.to_major_holder`).
pub fn holder_py(holder: &Holder) -> PyValue {
    let h = &holder.holding;
    let text = |v: &Option<String>| v.as_deref().map_or(PyValue::Null, PyValue::from);
    let mut d = PyDict::new();
    d.set("filed_date", date_label(holder.filing_date));
    d.set("receipt_no", holder.accession.as_str());
    d.set("reporter", holder.reporter.as_str());
    d.set("report_type", holder.form.as_str());
    d.set("shares", PyValue::from(h.shares));
    d.set("shares_change", PyValue::Null);
    d.set("holding_pct", PyValue::from(h.holding_pct));
    d.set("holding_pct_change", PyValue::Null);
    d.set("contract_shares", PyValue::Null);
    d.set("contract_pct", PyValue::Null);
    d.set("reason", PyValue::Null);
    d.set(
        "event_date",
        h.event_date
            .map_or(PyValue::Null, |day| PyValue::from(date_label(day))),
    );
    d.set(
        "issuer_cik",
        h.issuer_cik.map_or(PyValue::Null, PyValue::Int),
    );
    d.set("cusip", text(&h.cusip));
    d.set("security_title", text(&h.security_title));
    d.set("previous_accession", text(&h.previous_accession));
    d.set("rule", text(&h.rule));
    d.set("sole_voting_power", PyValue::from(h.sole_voting_power));
    d.set("shared_voting_power", PyValue::from(h.shared_voting_power));
    d.set(
        "sole_dispositive_power",
        PyValue::from(h.sole_dispositive_power),
    );
    d.set(
        "shared_dispositive_power",
        PyValue::from(h.shared_dispositive_power),
    );
    PyValue::Dict(d)
}

/// The Form 4 filings of `view` the Python read (module doc): accepted by the cutoff with a primary
/// document, filed by the New York day `et_day`, the newest [`MAX_FORM4`] by filing day; and
/// whether the list is held over them.
pub fn form4_filings(view: &FilerView, et_day: i32) -> (Vec<Filing>, WindowRead) {
    let rows: Vec<_> = view
        .latest(&FORM4_FORMS, usize::MAX)
        .into_iter()
        .filter(|r| r.filing_date <= et_day)
        .collect();
    let mut chosen = rows.clone();
    // `sorted(key=filed_date, reverse=True)`, stable over the latest-acceptance order.
    chosen.sort_by_key(|r| std::cmp::Reverse(r.filing_date));
    chosen.truncate(MAX_FORM4);
    let list = view.list(&chosen, MAX_FORM4);
    let out = chosen
        .iter()
        .filter_map(|r| sec_list::filing_of(view.cik, r))
        .collect();
    (out, list)
}

/// The 13D/G of `view` (module doc).
pub fn holders_of(view: &FilerView) -> Holders {
    let read = view.holders();
    let (chained, window, list) = (read.chained, read.window.len(), read.list);
    let causes: Vec<String> = chained
        .not_read
        .iter()
        .map(|accession| {
            let causes = view.record_causes(accession);
            format!(
                "{accession}: {}",
                if causes.is_empty() {
                    crate::sec_documents::CAUSE_NOT_FETCHED.to_string()
                } else {
                    causes.join(", ")
                }
            )
        })
        .collect();
    Holders {
        chained,
        window,
        list,
        causes,
    }
}

fn field(row: &PyValue, name: &str) -> PyValue {
    row.as_dict()
        .and_then(|d| d.get(name))
        .cloned()
        .unwrap_or(PyValue::Null)
}

/// The section of `request` from `sources` (module doc).
pub fn section(request: &Request, sources: &Sources) -> Loaded {
    let cik = sources.cik;
    let et_day = request.et_day();
    // Form 4.
    let mut trades: Vec<PyValue> = Vec::new();
    let (mut not_kept, mut unreadable) = (0_usize, 0_usize);
    for (filing, xml) in &sources.form4 {
        match xml {
            Xml::Kept(text) => match insider_rows(filing, text) {
                Ok(rows) => trades.extend(rows),
                Err(_) => unreadable += 1,
            },
            Xml::NotKept => not_kept += 1,
        }
    }
    // `sorted(key=(filed_date, transaction_date or ""), reverse=True)`, stable.
    let key = |row: &PyValue| {
        (
            field(row, "filed_date").py_str(),
            field(row, "transaction_date").py_str(),
        )
    };
    trades.sort_by_key(|row| std::cmp::Reverse(key(row)));
    let read = sources.form4.len() - not_kept - unreadable;
    // 13D/G and the capital observations.
    let chained = &sources.holders.chained;
    let holders: Vec<PyValue> = chained.holders.iter().map(holder_py).collect();
    let (repurchases, proxies) = sources
        .facts
        .as_ref()
        .map(companyfacts::capital_observations)
        .unwrap_or_default();
    // The revision (`sec_governance_` + the Python's text).
    let joined = |rows: &[PyValue], fields: &[&str]| -> String {
        rows.iter()
            .map(|row| {
                fields
                    .iter()
                    .map(|f| field(row, f).py_str())
                    .collect::<Vec<_>>()
                    .join(":")
            })
            .collect::<Vec<_>>()
            .join("|")
    };
    let rev = revision(
        "sec_governance_",
        &format!(
            "{}|{cik}|{}|{}|{}|{}|{}",
            request.symbol,
            date_label(et_day),
            joined(
                &trades,
                &[
                    "receipt_no",
                    "transaction_date",
                    "transaction_code",
                    "shares_change"
                ]
            ),
            joined(
                &holders,
                &["receipt_no", "reporter", "shares", "holding_pct"]
            ),
            joined(&repurchases, &["accession_number"]),
            joined(&proxies, &["accession_number"]),
        ),
    );
    // The axis reasons, the Python's order.
    let mut reasons: Vec<(String, String)> = vec![
        ("treasury_events".into(), TREASURY_REASON.into()),
        ("dilution_events".into(), DILUTION_REASON.into()),
    ];
    if trades.is_empty() {
        let why = if let Some(note) =
            list_note(&sources.form4_list).filter(|_| sources.form4_list == WindowRead::NotRead)
        {
            note
        } else if sources.form4.is_empty() || (read > 0 && not_kept + unreadable == 0) {
            NO_TRADES.to_string()
        } else if read == 0 {
            format!(
                "{FORM4_NOT_KEPT}: 최근 Form 4 {}건의 원문이 lake(provider_cache sec form4 — stock-filings sec-form4)에 \
                 없음{} — 거래 유무를 판정하지 않음",
                sources.form4.len(),
                if unreadable > 0 {
                    format!(", {unreadable}건 해석 실패")
                } else {
                    String::new()
                }
            )
        } else {
            format!(
                "보관된 Form 4 원문 {read}건에서 비파생 공개시장 P/S 거래가 확인되지 않음 — {FORM4_NOT_KEPT} {}건 원문 미보관",
                not_kept + unreadable
            )
        };
        reasons.insert(0, ("insider_trades".into(), why));
    }
    if holders.is_empty() {
        let unseen = chained.not_read.len() + chained.unreadable.len();
        let why = if sources.holders.list == WindowRead::NotRead {
            list_note(&sources.holders.list).unwrap_or_else(|| NO_HOLDERS.to_string())
        } else if unseen > 0 && unseen == sources.holders.window {
            format!(
                "{SCHEDULE13_NOT_READ}: 최근 Schedule 13D/G {}건의 구조화 XML 이 아직 판독되지 않음 \
                 (sec_schedule13.v1 — stock-filings sec-documents) — 보유 유무를 판정하지 않음",
                sources.holders.window
            )
        } else {
            NO_HOLDERS.to_string()
        };
        reasons.insert(
            usize::from(trades.is_empty()),
            ("major_holders".into(), why),
        );
    }
    let mut sources_named: Vec<&str> = vec!["sec_form4", "sec_schedule13"];
    if !repurchases.is_empty() || !proxies.is_empty() {
        sources_named.push("sec_companyfacts_capital");
    }
    // The evidence: still-collected parts first ([`pending`]), the Python's reasons, then the gaps.
    let waiting: Vec<String> = companyfacts::not_kept_note(&CAPITAL_TAGS)
        .map(|note| format!("repurchase_periods·dilution_proxies {note}"))
        .into_iter()
        .collect();
    let mut notes: Vec<String> = reasons
        .iter()
        .map(|(axis, reason)| format!("{axis}: {reason}"))
        .collect();
    if let Some(note) = list_note(&sources.form4_list) {
        notes.push(format!("insider_trades 목록: {note}"));
    }
    if let Some(note) = list_note(&sources.holders.list) {
        notes.push(format!("major_holders 목록: {note}"));
    }
    if !trades.is_empty() && not_kept + unreadable > 0 {
        notes.push(format!(
            "insider_trades 원문: 최근 Form 4 {}건 중 {} {not_kept}건 원문 미보관 · 해석 실패 {unreadable}건",
            sources.form4.len(),
            FORM4_NOT_KEPT
        ));
    }
    if !sources.holders.causes.is_empty() || !chained.unreadable.is_empty() {
        let unreadable: Vec<String> = chained
            .unreadable
            .iter()
            .map(|(accession, status)| format!("{accession}: {status}"))
            .collect();
        notes.push(format!(
            "major_holders 원문: 13D/G 창 {}건 중 미판독 {}건 · 보유 없음 판독 {}건 ({})",
            sources.holders.window,
            sources.holders.causes.len(),
            unreadable.len(),
            sources
                .holders
                .causes
                .iter()
                .chain(&unreadable)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    if sources.facts.is_none() {
        notes.push(
            "repurchase_periods·dilution_proxies: sec_facts.v1 에 이 종목 행 없음 (stock-filings sec-facts)"
                .to_string(),
        );
    }
    let mut blank = notes.join("; ");
    if !waiting.is_empty() {
        blank = format!("{}; {blank}", pending(&waiting.join(" · ")));
    }
    let coverage = if sources.form4.is_empty() {
        1.0
    } else {
        read as f64 / sources.form4.len() as f64
    };
    let evidence = Evidence::usable(
        "governance",
        SOURCE,
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        list_stale(&sources.form4_list) || list_stale(&sources.holders.list),
        Some(coverage),
        Some(blank),
    );
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("insider_trades", PyValue::List(trades));
    d.set("major_holders", PyValue::List(holders));
    d.set("treasury_events", PyValue::List(Vec::new()));
    d.set("dilution_events", PyValue::List(Vec::new()));
    d.set("repurchase_periods", PyValue::List(repurchases));
    d.set("dilution_proxies", PyValue::List(proxies));
    d.set("window_start", date_label(et_day - 365));
    d.set("window_end", date_label(et_day));
    d.set("sources", PyValue::str_list(&sources_named));
    d.set(
        "blank_reasons",
        PyValue::List(
            reasons
                .iter()
                .map(|(axis, reason)| PyValue::str_list(&[axis.as_str(), reason.as_str()]))
                .collect(),
        ),
    );
    Loaded {
        evidence,
        payload: PyValue::Dict(d),
    }
}

/// The section of `request` from the filer's `view` (module doc): its Form 4 XML (the provider
/// cache), its 13D/G, its companyfacts.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
    view: &FilerView,
) -> crate::error::Result<Loaded> {
    let cik = view.cik;
    let (filings, form4_list) = form4_filings(view, request.et_day());
    let keys: Vec<String> = filings
        .iter()
        .map(|f| format!("form4_{cik}_{}", f.accession))
        .collect();
    let cached = if keys.is_empty() {
        std::collections::HashMap::new()
    } else {
        crate::provider_cache::get(lakes.analysis, "sec", &keys)?
    };
    let form4: Vec<(Filing, Xml)> = filings
        .into_iter()
        .zip(&keys)
        .map(|(filing, key)| {
            let xml = cached
                .get(key)
                .and_then(|row| serde_json::from_str::<Value>(&row.record).ok())
                .and_then(|record| record["xml"].as_str().map(str::to_string))
                .map_or(Xml::NotKept, Xml::Kept);
            (filing, xml)
        })
        .collect();
    let facts = companyfacts::read(lakes.analysis, &request.symbol)?
        .and_then(|rows| Facts::of_rows(&rows, &request.symbol, request.cutoff_ns));
    Ok(section(
        request,
        &Sources {
            cik,
            form4_list,
            form4,
            holders: holders_of(view),
            facts,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filing(accession: &str, filed: &str) -> Filing {
        Filing {
            accession: accession.into(),
            form: "4".into(),
            filed_date: filed.into(),
            filing_day: crate::time::parse_date(filed).expect("a date"),
            accepted_ns: 1,
            accepted_at: format!("{filed}T21:30:00+00:00"),
            report_date: None,
            primary_document: "form4.xml".into(),
            items: Vec::new(),
            archive_url: format!("https://www.sec.gov/Archives/edgar/data/1/{accession}/form4.xml"),
        }
    }

    const XML: &str = r#"<?xml version="1.0"?><ownershipDocument>
<reportingOwner><reportingOwnerId><rptOwnerName>DOE JOHN</rptOwnerName></reportingOwnerId>
<reportingOwnerRelationship><isDirector>1</isDirector><isTenPercentOwner>1</isTenPercentOwner><officerTitle>Chief Executive Officer</officerTitle></reportingOwnerRelationship></reportingOwner>
<reportingOwner><reportingOwnerId><rptOwnerName>DOE TRUST</rptOwnerName></reportingOwnerId></reportingOwner>
<nonDerivativeTable>
<nonDerivativeTransaction><securityTitle><value>Common Stock</value></securityTitle><transactionDate><value>2026-01-29</value></transactionDate>
<transactionCoding><transactionCode>s</transactionCode></transactionCoding>
<transactionAmounts><transactionShares><value>1000</value></transactionShares><transactionPricePerShare><value>237.5</value></transactionPricePerShare>
<transactionAcquiredDisposedCode><value>D</value></transactionAcquiredDisposedCode></transactionAmounts>
<postTransactionAmounts><sharesOwnedFollowingTransaction><value>5000</value></sharesOwnedFollowingTransaction></postTransactionAmounts>
<ownershipNature><directOrIndirectOwnership><value>I</value></directOrIndirectOwnership></ownershipNature></nonDerivativeTransaction>
<nonDerivativeTransaction><transactionDate><value>2026-01-29</value></transactionDate><transactionCoding><transactionCode>A</transactionCode></transactionCoding>
<transactionAmounts><transactionShares><value>200</value></transactionShares><transactionAcquiredDisposedCode><value>A</value></transactionAcquiredDisposedCode></transactionAmounts></nonDerivativeTransaction>
</nonDerivativeTable></ownershipDocument>"#;

    /// The first owner's name, title and 10 % flag; only the open-market sale; the Python's dict
    /// (`parse_form4_xml` on the same XML gives this exact row).
    #[test]
    fn a_form_4_gives_the_pythons_insider_rows() {
        let rows = insider_rows(&filing("0000320193-26-000010", "2026-01-30"), XML).expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            crate::company_us::compact_sorted(&rows[0]),
            r#"{"derivative":false,"filed_date":"2026-01-30","major_shareholder":"Y","officer_role":"Chief Executive Officer","ownership_change_pct":null,"ownership_nature":"INDIRECT","ownership_pct":null,"receipt_no":"0000320193-26-000010","registration":null,"reporter":"DOE JOHN","security_title":"Common Stock","shares_after":5000.0,"shares_change":-1000.0,"transaction_code":"S","transaction_date":"2026-01-29","transaction_price":237.5}"#
        );
    }

    fn no_holders(window: usize, not_read: &[&str]) -> Holders {
        Holders {
            chained: Chained {
                not_read: not_read.iter().map(|s| (*s).to_string()).collect(),
                ..Chained::default()
            },
            window,
            list: WindowRead::Read { read_at_ns: 1 },
            causes: not_read
                .iter()
                .map(|s| format!("{s}: SEC_DOCUMENT_NOT_FETCHED"))
                .collect(),
        }
    }

    /// Axis reasons in the Python's order; a Form 4 the cache does not hold is no "no trade"; a
    /// 13D/G window not read yet is no "no holder".
    #[test]
    fn the_axes_say_why_they_are_empty() {
        let request = Request::new("AAPL", 1_792_048_863_123_456_000);
        let sources = Sources {
            cik: 320_193,
            form4_list: WindowRead::Read { read_at_ns: 1 },
            form4: vec![(filing("a1", "2026-10-01"), Xml::NotKept)],
            holders: no_holders(1, &["h1"]),
            facts: None,
        };
        let loaded = section(&request, &sources);
        let reasons = field(&loaded.payload, "blank_reasons");
        let pairs: Vec<(String, String)> = reasons
            .as_list()
            .expect("list")
            .iter()
            .map(|pair| {
                let pair = pair.as_list().expect("pair");
                (pair[0].py_str(), pair[1].py_str())
            })
            .collect();
        let axes: Vec<&str> = pairs.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(
            axes,
            [
                "insider_trades",
                "major_holders",
                "treasury_events",
                "dilution_events"
            ]
        );
        assert!(pairs[0].1.starts_with(FORM4_NOT_KEPT), "{}", pairs[0].1);
        assert!(
            pairs[1].1.starts_with(SCHEDULE13_NOT_READ),
            "{}",
            pairs[1].1
        );
        let blank = loaded.evidence.blank_reason.clone().expect("blank");
        assert!(blank.contains("h1: SEC_DOCUMENT_NOT_FETCHED"), "{blank}");
        assert_eq!(loaded.evidence.coverage, Some(0.0));
        assert_eq!(
            field(&loaded.payload, "window_start").py_str(),
            "2025-10-15"
        );
        let read = Sources {
            form4: vec![(filing("a1", "2026-10-01"), Xml::Kept(XML.into()))],
            holders: no_holders(1, &[]),
            ..sources
        };
        let loaded = section(&request, &read);
        let reasons = field(&loaded.payload, "blank_reasons");
        let first = reasons.as_list().expect("list")[0].as_list().expect("pair");
        assert_eq!(
            first[0].py_str(),
            "major_holders",
            "trades found: insider_trades has no reason"
        );
        assert_eq!(first[1].py_str(), NO_HOLDERS);
    }
}
