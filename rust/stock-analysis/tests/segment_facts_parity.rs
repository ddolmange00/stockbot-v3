//! `us_research.segment_facts` against the Python producer: `tests/fixtures/segment_facts/
//! expected.json` (`gen_segment_facts.py` — `HTMLParser`, `extract_segment_records`,
//! `build_segment_component`, `parse_sec_filings`, `decode_inline_number`, `date.fromisoformat`
//! on the fixture documents and the real SEC documents already in the repository). Equal = the
//! same compact JSON text: key order, `int`/`float`, float spelling and every string.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};
use stock_analysis::company_us::segment_facts::{
    Document, Filing, component, decode_inline_number, extract, fromisoformat_date, select,
};
use stock_analysis::ixbrl::html::{Handled, Handler, casefold, parse, unescape};
use stock_analysis::py_compat::{Dumps, Layout, PyValue, loads};

const COMPACT: Dumps = Dumps {
    layout: Layout::Compact,
    sort_keys: false,
    non_finite_null: false,
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn expected() -> Value {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/segment_facts/expected.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("expected.json")).expect("json")
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} in {value}"))
}

/// The document's bytes as the generator read them (a Windows checkout's CRLF undone when that
/// is what differs).
fn bytes_of(case: &Value) -> Vec<u8> {
    let path = text(case, "path");
    let bytes = std::fs::read(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    let want = text(case, "sha256");
    if sha(&bytes) == want {
        return bytes;
    }
    let text = String::from_utf8_lossy(&bytes)
        .replace("\r\n", "\n")
        .into_bytes();
    assert_eq!(
        sha(&text),
        want,
        "{path}: not the bytes the expected output was made from"
    );
    text
}

fn filing_of(meta: &Value) -> Filing {
    Filing {
        accession: text(meta, "accession_number").to_string(),
        form: text(meta, "form").to_string(),
        filed_date: text(meta, "filed_date").to_string(),
        accepted_at: text(meta, "accepted_at").to_string(),
        archive_url: text(meta, "archive_url").to_string(),
    }
}

#[derive(Default)]
struct Recorder(Vec<PyValue>);

impl Handler for Recorder {
    fn start(
        &mut self,
        tag: &str,
        attrs: &[(String, Option<String>)],
        line: usize,
        column: usize,
    ) -> Handled {
        let attrs: Vec<PyValue> = attrs
            .iter()
            .map(|(k, v)| {
                PyValue::List(vec![
                    PyValue::from(k.as_str()),
                    v.as_deref().map_or(PyValue::Null, PyValue::from),
                ])
            })
            .collect();
        self.0.push(PyValue::List(vec![
            PyValue::from("start"),
            PyValue::from(tag),
            PyValue::from(line),
            PyValue::from(column),
            PyValue::List(attrs),
        ]));
        Ok(())
    }

    fn end(&mut self, tag: &str) -> Handled {
        self.0.push(PyValue::List(vec![
            PyValue::from("end"),
            PyValue::from(tag),
        ]));
        Ok(())
    }

    fn data(&mut self, text: &str) -> Handled {
        if let Some(PyValue::List(last)) = self.0.last_mut()
            && last.first().and_then(PyValue::as_str) == Some("data")
            && let Some(PyValue::Str(held)) = last.get_mut(1)
        {
            held.push_str(text);
            return Ok(());
        }
        self.0.push(PyValue::List(vec![
            PyValue::from("data"),
            PyValue::from(text),
        ]));
        Ok(())
    }
}

fn event_lines(document: &str) -> Vec<String> {
    let mut recorder = Recorder::default();
    if let Err(raised) = parse(document, &mut recorder) {
        recorder.0.push(PyValue::List(vec![
            PyValue::from("raised"),
            PyValue::from(raised.class),
        ]));
    }
    recorder.0.iter().map(|event| COMPACT.text(event)).collect()
}

fn check_document(case: &Value) {
    let path = text(case, "path");
    let bytes = bytes_of(case);
    let document = Document::from_bytes(&bytes);
    let lines = event_lines(&document.text);
    assert_eq!(
        lines.len() as u64,
        case["events"].as_u64().expect("events"),
        "{path}: events"
    );
    assert_eq!(
        sha(lines.join("\n").as_bytes()),
        text(case, "events_sha256"),
        "{path}: event stream"
    );
    let filing = filing_of(&case["filing"]);
    let got = extract(&document, &filing);
    // The intentional divergence (iso4217 namespace exactly): the Python's own output differs.
    if let Some(python) = case["divergence"]["python"]["records"].as_str()
        && let Ok(rows) = &got
    {
        let ours = COMPACT.text(&PyValue::List(
            rows.iter().map(|r| r.record.clone()).collect(),
        ));
        assert_ne!(
            ours, python,
            "{path}: a divergence mark that changes nothing"
        );
    }
    match (got, case["records"].as_str()) {
        (Ok(rows), Some(want)) => {
            let want = loads(want).expect("records json");
            let want = want.as_list().expect("records list");
            assert_eq!(rows.len(), want.len(), "{path}: records");
            for (i, (row, want)) in rows.iter().zip(want).enumerate() {
                assert_eq!(
                    COMPACT.text(&row.record),
                    COMPACT.text(want),
                    "{path}: record {i}"
                );
            }
        }
        (Err(raised), None) => assert_eq!(raised.class, text(case, "raised"), "{path}: {raised:?}"),
        (got, _) => panic!("{path}: {got:?} vs raised {:?}", case["raised"]),
    }
}

#[test]
fn references_and_folds_are_pythons() {
    let all = expected();
    for case in all["unescape"].as_array().expect("unescape") {
        assert_eq!(unescape(text(case, "text")), text(case, "out"), "{case}");
    }
    for case in all["casefold"].as_array().expect("casefold") {
        assert_eq!(casefold(text(case, "text")), text(case, "out"), "{case}");
        assert_eq!(
            text(case, "text").to_lowercase(),
            text(case, "lower"),
            "{case}"
        );
    }
}

#[test]
fn fixture_documents_give_the_python_records() {
    for case in expected()["documents"].as_array().expect("documents") {
        check_document(case);
    }
}

#[test]
fn real_sec_documents_give_the_python_events_and_records() {
    for case in expected()["real_documents"].as_array().expect("real") {
        check_document(case);
    }
}

#[test]
fn components_are_the_python_components() {
    for case in expected()["components"].as_array().expect("components") {
        let name = text(case, "name");
        // A document the case does not hold carries the cause a reader would give.
        let read: Vec<(Filing, Result<Document, String>)> = case["filings"]
            .as_array()
            .expect("filings")
            .iter()
            .map(|item| {
                let document = match item["document"].as_str() {
                    Some(path) => Ok(Document::from_bytes(
                        &std::fs::read(root().join(path)).expect("document"),
                    )),
                    None => Err(text(item, "cause").to_string()),
                };
                (filing_of(&item["filing"]), document)
            })
            .collect();
        let cik = case["cik"].as_i64().expect("cik");
        let built = component(cik, text(case, "pit_cutoff"), read).to_py();
        let whole = COMPACT.text(&built);
        // The head: each record by its id.
        let mut head = built.as_dict().expect("dict").clone();
        let ids: Vec<PyValue> = head
            .get("records")
            .and_then(PyValue::as_list)
            .unwrap_or_default()
            .iter()
            .map(|r| {
                r.as_dict()
                    .and_then(|d| d.get("record_id"))
                    .cloned()
                    .unwrap_or(PyValue::Null)
            })
            .collect();
        head.set("records", PyValue::List(ids));
        assert_eq!(
            COMPACT.text(&PyValue::Dict(head)),
            text(case, "component_head"),
            "{name}: head"
        );
        assert_eq!(
            sha(whole.as_bytes()),
            text(case, "component_sha256"),
            "{name}: component"
        );
    }
}

#[test]
fn the_filings_are_the_python_selection() {
    let case = expected()["selection"].clone();
    let cik = case["cik"].as_i64().expect("cik");
    let (rows, _) = stock_analysis::sec_filings::listed(&case["block"], cik, 0, 0);
    let cutoff =
        stock_analysis::sec_filings::accepted_ns(text(&case, "pit_cutoff")).expect("cutoff");
    let got = select(&rows, cik, cutoff);
    let want: Vec<Filing> = case["filings"]
        .as_array()
        .expect("filings")
        .iter()
        .map(filing_of)
        .collect();
    assert_eq!(got, want);
}

#[test]
fn numbers_and_dates_decode_as_python() {
    let all = expected();
    let namespaces: HashMap<String, String> = all["decode_namespaces"]
        .as_object()
        .expect("namespaces")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
        .collect();
    for case in all["decode"].as_array().expect("decode") {
        let (value, reason) = decode_inline_number(
            text(case, "raw"),
            text(case, "scale"),
            text(case, "sign"),
            text(case, "format"),
            &namespaces,
            case["nil"].as_bool().unwrap_or(false),
        );
        let value = value.map(|v| COMPACT.text(&PyValue::Float(v)));
        assert_eq!(value.as_deref(), case["value"].as_str(), "{case}");
        assert_eq!(reason, case["reason"].as_str(), "{case}");
    }
    for case in all["dates"].as_array().expect("dates") {
        let got = fromisoformat_date(text(case, "text")).map(|d| d.format("%Y-%m-%d").to_string());
        assert_eq!(got.as_deref(), case["date"].as_str(), "{case}");
    }
}

#[test]
fn markup_cases_give_the_python_events() {
    for case in expected()["html"].as_array().expect("html") {
        let want: Vec<&str> = case["events"]
            .as_array()
            .expect("events")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(event_lines(text(case, "text")), want, "{:?}", case["text"]);
    }
}
