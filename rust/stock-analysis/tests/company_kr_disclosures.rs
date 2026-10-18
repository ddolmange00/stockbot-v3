//! The KR disclosures section (`stock_analysis::company_kr::disclosures` · `dart_metrics`) against
//! the retired Python's own outputs (`tests/fixtures/company_kr/disclosures_parity.json`, written by
//! `gen_disclosures_parity.py` beside it): the title reading of every title × sector, the sort
//! scores, the sector focus, the supply-contract and preliminary-results parsers over the three
//! live originals and synthetic tables, the structured audit and event facts, the provider-cache
//! key, and the whole section of 16 filings with a structured load. The module doc's deliberate
//! differences are checked as differences.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;
use stock_analysis::company_kr::Request;
use stock_analysis::company_kr::dart_metrics::{
    self, PreliminaryEarnings, SupplyContract, parse_preliminary_earnings_html,
    parse_supply_contract_html,
};
use stock_analysis::company_kr::disclosures::{
    self, Originals, Record, Structured, StructuredFact, audit_cache_key, audit_facts,
    audit_report, document_receipts, enrich, event_facts, kind_rank, resolve_sector_focus,
    sector_priority_score,
};
use stock_analysis::py_compat::{Dumps, PyValue};

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/company_kr/disclosures_parity.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("the parity fixture")).expect("json")
}

/// The original `tests/fixtures/<name>.html` as the generator read it: Python's
/// `Path.read_text` opens with universal newlines, so the committed file's CRLF reached the
/// fingerprint as LF (the fixture's `source_fingerprint`s are over that text). Production reads a
/// decoded `document.xml`, newlines as sent, on both sides.
fn original(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join(format!("{name}.html")))
        .expect("an original")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

fn opt_str(v: &Value) -> Option<&str> {
    v.as_str()
}

fn sector_of(v: &Value) -> Option<&str> {
    v.as_str()
}

fn json_of(value: &PyValue) -> Value {
    serde_json::from_str(&Dumps::WRITE_JSON.text(value)).expect("json")
}

const MERGER_CATEGORIES: [&str; 3] = [
    "delisting_merger",
    "merger_halt",
    "corporate_action_unfollowed",
];

/// Every title × sector reads as the Python read it; a merger-caused delisting or halt is the
/// kernel's merger category with the Python's kind (the deliberate difference).
#[test]
fn the_titles_read_as_the_python() {
    let f = fixture();
    for row in f["enrich"].as_array().expect("rows") {
        let title = row["title"].as_str().expect("title");
        let sector = sector_of(&row["sector"]);
        let e = enrich(title, sector);
        let at = format!("{title} / {sector:?}");
        assert_eq!(e.kind, row["kind"].as_str().expect("kind"), "{at}");
        if row["merger"].as_bool() == Some(true) {
            assert!(
                MERGER_CATEGORIES.contains(&e.category),
                "{at}: {}",
                e.category
            );
            continue;
        }
        assert_eq!(e.category, row["category"].as_str().expect("cat"), "{at}");
        assert_eq!(
            i64::from(e.severity),
            row["severity"].as_i64().expect("sev"),
            "{at}"
        );
        assert_eq!(
            e.risk_level,
            row["risk_level"].as_str().expect("risk"),
            "{at}"
        );
        assert_eq!(
            e.summary_line,
            row["summary_line"].as_str().expect("line"),
            "{at}"
        );
        assert_eq!(e.action, opt_str(&row["action"]), "{at}");
        assert_eq!(e.action_label, opt_str(&row["action_label"]), "{at}");
        let items: Vec<&str> = row["filing_items"]
            .as_array()
            .expect("items")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(e.filing_items, items, "{at}");
        assert_eq!(
            e.kind_label,
            row["kind_label"].as_str().expect("kl"),
            "{at}"
        );
        assert_eq!(
            e.category_label,
            row["category_label"].as_str().expect("cl"),
            "{at}"
        );
        assert_eq!(e.why_for_sector, opt_str(&row["why_for_sector"]), "{at}");
    }
    for row in f["scores"].as_array().expect("scores") {
        let title = row["title"].as_str().expect("title");
        let sector = sector_of(&row["sector"]);
        let e = enrich(title, sector);
        assert_eq!(
            sector_priority_score(e.kind, sector, e.action, e.category),
            row["score"].as_i64().expect("score"),
            "{title} / {sector:?}"
        );
        assert_eq!(
            kind_rank(e.kind) as i64,
            row["kind_rank"].as_i64().expect("rank"),
            "{title}"
        );
    }
    for (sector, focus) in f["focus"].as_object().expect("focus") {
        let sector = (sector != "None").then_some(sector.as_str());
        assert_eq!(
            resolve_sector_focus(sector),
            focus.as_str().expect("focus"),
            "{sector:?}"
        );
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn tags(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("tags")
        .iter()
        .filter_map(|t| t.as_str().map(str::to_string))
        .collect()
}

/// The parsers over the live originals and the synthetic tables: the same facts, lines and tags.
#[test]
fn the_parsers_read_as_the_python() {
    let f = fixture();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let synthetic = &f["metrics"]["synthetic"];
    for (name, expected) in f["metrics"]["parsed"].as_object().expect("parsed") {
        let html = match synthetic.get(name.as_str()).and_then(Value::as_str) {
            Some(html) => html.to_string(),
            None => original(&root, name),
        };
        let supply = parse_supply_contract_html(&html);
        match expected["supply"].as_object() {
            None => assert!(supply.is_none(), "{name}: supply"),
            Some(e) => {
                let s: SupplyContract = supply.unwrap_or_else(|| panic!("{name}: supply"));
                assert_eq!(
                    s.contract_amount_krw,
                    num(&e["contract_amount_krw"]),
                    "{name}"
                );
                assert_eq!(s.recent_sales_krw, num(&e["recent_sales_krw"]), "{name}");
                assert_eq!(s.sales_ratio_pct, num(&e["sales_ratio_pct"]), "{name}");
                assert_eq!(s.counterparty, text(&e["counterparty"]), "{name}");
                assert_eq!(s.region, text(&e["region"]), "{name}");
                assert_eq!(s.start_date, text(&e["start_date"]), "{name}");
                assert_eq!(s.end_date, text(&e["end_date"]), "{name}");
                assert_eq!(s.subject, text(&e["subject"]), "{name}");
                assert_eq!(s.currency_note, text(&e["currency_note"]), "{name}");
                assert_eq!(
                    s.summary_line(),
                    e["summary_line"].as_str().expect("line"),
                    "{name}"
                );
                assert_eq!(s.filing_tags(), tags(&e["filing_tags"]), "{name}");
            }
        }
        let earnings = parse_preliminary_earnings_html(&html);
        match expected["earnings"].as_object() {
            None => assert!(earnings.is_none(), "{name}: earnings"),
            Some(e) => {
                let p: PreliminaryEarnings = earnings.unwrap_or_else(|| panic!("{name}: earnings"));
                assert_eq!(p.unit, text(&e["unit"]), "{name}");
                assert_eq!(p.revenue, num(&e["revenue"]), "{name}");
                assert_eq!(p.operating_income, num(&e["operating_income"]), "{name}");
                assert_eq!(p.net_income, num(&e["net_income"]), "{name}");
                assert_eq!(p.revenue_yoy_pct, num(&e["revenue_yoy_pct"]), "{name}");
                assert_eq!(
                    p.operating_income_yoy_pct,
                    num(&e["operating_income_yoy_pct"]),
                    "{name}"
                );
                assert_eq!(
                    p.net_income_yoy_pct,
                    num(&e["net_income_yoy_pct"]),
                    "{name}"
                );
                assert_eq!(p.period_start, text(&e["period_start"]), "{name}");
                assert_eq!(p.period_end, text(&e["period_end"]), "{name}");
                assert_eq!(
                    p.summary_line(),
                    e["summary_line"].as_str().expect("line"),
                    "{name}"
                );
                assert_eq!(p.filing_tags(), tags(&e["filing_tags"]), "{name}");
            }
        }
    }
    for (title, wants) in f["metrics"]["wants"].as_object().expect("wants") {
        assert_eq!(
            dart_metrics::title_wants_supply_metrics(title),
            wants["supply"].as_bool().expect("bool"),
            "{title}"
        );
        assert_eq!(
            dart_metrics::title_wants_earnings_metrics(title),
            wants["earnings"].as_bool().expect("bool"),
            "{title}"
        );
    }
}

fn fact_json(fact: &StructuredFact) -> Value {
    serde_json::json!({
        "endpoint": fact.endpoint, "receipt_no": fact.receipt_no, "filed_date": fact.filed_date,
        "category": fact.category, "title": fact.title, "risk_level": fact.risk_level,
        "severity": fact.severity, "block_entry": fact.block_entry, "summary": fact.summary,
        "filing_items": fact.filing_items,
    })
}

fn fact_of(v: &Value) -> StructuredFact {
    StructuredFact {
        endpoint: v["endpoint"].as_str().expect("e").to_string(),
        receipt_no: v["receipt_no"].as_str().expect("r").to_string(),
        filed_date: v["filed_date"].as_str().expect("d").to_string(),
        category: v["category"].as_str().expect("c").to_string(),
        title: v["title"].as_str().expect("t").to_string(),
        risk_level: v["risk_level"].as_str().expect("l").to_string(),
        severity: v["severity"].as_i64().expect("s"),
        block_entry: v["block_entry"].as_bool().expect("b"),
        summary: v["summary"].as_str().expect("m").to_string(),
        filing_items: tags(&v["filing_items"]),
    }
}

fn records_of(rows: &Value) -> Vec<Record> {
    rows.as_array()
        .expect("records")
        .iter()
        .map(|r| Record {
            report_nm: r["report_nm"].as_str().expect("t").to_string(),
            rcept_dt: r["rcept_dt"].as_str().expect("d").to_string(),
            rcept_no: r["rcept_no"].as_str().expect("r").to_string(),
        })
        .collect()
}

/// The periodic report, the audit and event facts, the cache key: the Python's; a blank opinion
/// cell is tagged `BLANK_CELL` (the deliberate difference).
#[test]
fn the_structured_facts_are_the_pythons() {
    let f = fixture();
    let s = &f["structured"];
    let records = records_of(&s["records"]);
    let refs: Vec<&Record> = records.iter().collect();
    for (as_of, expected) in s["periodic"].as_object().expect("periodic") {
        let got = audit_report(&refs, as_of);
        match expected.as_object() {
            None => assert!(got.is_none(), "{as_of}"),
            Some(e) => {
                let got = got.unwrap_or_else(|| panic!("{as_of}"));
                assert_eq!(
                    got.receipt_no,
                    e["receipt_no"].as_str().expect("r"),
                    "{as_of}"
                );
                assert_eq!(got.business_year, e["business_year"].as_str().expect("y"));
                assert_eq!(got.report_code, e["report_code"].as_str().expect("c"));
                assert_eq!(got.report_name, e["report_name"].as_str().expect("n"));
            }
        }
    }
    let report = audit_report(&refs, "20260901").expect("the audit's report");
    let rows: Vec<Value> = s["audit_rows"].as_array().expect("rows").clone();
    let got: Vec<Value> = audit_facts(&rows, &report, "20260901")
        .iter()
        .map(fact_json)
        .collect();
    let mut expected: Vec<Value> = s["audit"].as_array().expect("audit").clone();
    for fact in &mut expected {
        for item in fact["filing_items"].as_array_mut().expect("items") {
            if item == "audit_opinion:UNKNOWN" {
                *item = Value::from("audit_opinion:BLANK_CELL");
            }
        }
    }
    assert_eq!(got, expected);
    for (endpoint, rows) in s["event_rows"].as_object().expect("events") {
        let got: Vec<Value> = event_facts(
            endpoint,
            rows.as_array().expect("rows"),
            "20260603",
            "20260901",
        )
        .iter()
        .map(fact_json)
        .collect();
        assert_eq!(&Value::from(got), &s["events"][endpoint], "{endpoint}");
    }
    let (key, request) = audit_cache_key("00126380", &report);
    assert_eq!(key, s["cache_key"].as_str().expect("key"));
    assert_eq!(json_of(&PyValue::Dict(request)), s["cache_request"]);
}

/// The whole section of 16 filings per sector: the same originals chosen, the same rows in the
/// same order (summary lines, findings, numbers, revisions, the structured merge) and the same
/// evidence.
#[test]
fn the_section_is_the_pythons() {
    let f = fixture();
    let a = &f["assembly"];
    let generic = a["generic"].as_str().expect("generic");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let mut records = Vec::new();
    let mut documents: HashMap<String, String> = HashMap::new();
    for filing in a["filings"].as_array().expect("filings") {
        let receipt = filing[0].as_str().expect("r");
        records.push(Record {
            report_nm: filing[2].as_str().expect("t").to_string(),
            rcept_dt: filing[1].as_str().expect("d").to_string(),
            rcept_no: receipt.to_string(),
        });
        let doc = match filing[3].as_str().expect("doc") {
            "empty" => String::new(),
            "generic" => generic.to_string(),
            name => original(&root, name),
        };
        documents.insert(receipt.to_string(), doc);
    }
    let structured = Structured {
        facts: a["structured_facts"]
            .as_array()
            .expect("facts")
            .iter()
            .map(fact_of)
            .collect(),
        statuses: a["statuses"]
            .as_array()
            .expect("statuses")
            .iter()
            .map(|p| {
                (
                    p[0].as_str().expect("e").to_string(),
                    p[1].as_str().expect("s").to_string(),
                )
            })
            .collect(),
        errors: tags(&a["errors"]),
    };
    let originals = Originals {
        documents,
        digests: HashMap::new(),
    };
    let request = Request::new("005930", 1_787_210_463_123_456_000);
    assert_eq!(request.pit_cutoff, "2026-08-20T07:21:03.123456+00:00");
    for (sector, expected) in a["by_sector"].as_object().expect("by sector") {
        let sector = (sector != "None").then_some(sector.as_str());
        let mut chosen = document_receipts(&records);
        chosen.sort();
        let fetched: Vec<String> = tags(&expected["fetched"]);
        assert_eq!(chosen, fetched, "{sector:?}: the originals chosen");
        let (rows, evidence) =
            disclosures::assemble(&request, &records, sector, &originals, Some(&structured));
        let rows: Vec<Value> = rows.iter().map(json_of).collect();
        let want = expected["facts"].as_array().expect("facts");
        assert_eq!(rows.len(), want.len(), "{sector:?}");
        for (got, want) in rows.iter().zip(want) {
            assert_eq!(got, want, "{sector:?}: {}", want["receipt_no"]);
        }
        let e = &expected["evidence"];
        assert_eq!(evidence.source, e["source"].as_str().expect("source"));
        assert_eq!(
            evidence.revision.as_deref(),
            e["revision"].as_str(),
            "{sector:?}"
        );
        assert_eq!(evidence.member_revisions, tags(&e["member_revisions"]));
        assert_eq!(evidence.coverage, e["coverage"].as_f64());
        assert_eq!(evidence.blank_reason.as_deref(), e["blank_reason"].as_str());
    }
}

/// The originals chosen over every title — merger causes among them (the kernel reads them as its
/// merger categories, the Python as a delisting or a halt: both CRITICAL, so the same choice).
#[test]
fn the_originals_chosen_are_the_pythons() {
    let f = fixture();
    let records = records_of(&f["selection"]["records"]);
    let mut chosen = document_receipts(&records);
    chosen.sort();
    assert_eq!(chosen, tags(&f["selection"]["chosen"]));
}
