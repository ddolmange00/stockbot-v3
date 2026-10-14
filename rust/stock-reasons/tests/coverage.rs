//! The function-preservation table (registry design §6, architecture §4-1 ②): every string
//! of the reason-code inventory (`docs/research/2026-10-14-reason-code-inventory.csv`) is a
//! registered code, an old spelling kept as an alias, or out of scope with a reason
//! (`registry/_out_of_scope.toml`). The mapping it yields —
//! `docs/research/2026-10-14-reason-code-mapping.csv` (string · site · verdict · owner:CODE ·
//! why) — is what the lead's static comparison and the replay normalisation read; this test
//! keeps the committed file equal (`STOCK_REASONS_UPDATE=1` rewrites it).

use std::collections::BTreeMap;
use std::path::PathBuf;

use stock_reasons::{Reason, out_of_scope};

fn research(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/research")
        .join(name)
}

/// RFC 4180 records (quoted fields may hold commas, quotes and newlines).
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// The CSV field as Python's `csv.writer` (minimal quoting) writes it.
fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

#[test]
fn every_inventory_string_has_a_place() {
    let inventory = std::fs::read_to_string(research("2026-10-14-reason-code-inventory.csv"))
        .expect("inventory");
    let rows = parse_csv(&inventory);
    let header = &rows[0];
    let col = |name: &str| {
        header
            .iter()
            .position(|h| h == name)
            .unwrap_or_else(|| panic!("inventory column {name}"))
    };
    let (c_code, c_file, c_line) = (col("code"), col("file"), col("line"));

    let mut as_code: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut as_alias: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for r in Reason::all() {
        let canonical = format!("{}:{}", r.owner().id(), r.code());
        as_code.entry(r.code()).or_default().push(canonical.clone());
        for alias in r.entry().aliases {
            as_alias.entry(alias).or_default().push(canonical.clone());
        }
    }
    let oos: BTreeMap<&str, &str> = out_of_scope().iter().copied().collect();

    let mut mapping = String::from("code,site,verdict,canonical,why\n");
    let mut unmapped = Vec::new();
    for row in &rows[1..] {
        let code = row[c_code].as_str();
        let hits: Vec<String> = as_code
            .get(code)
            .into_iter()
            .flatten()
            .chain(as_alias.get(code).into_iter().flatten())
            .cloned()
            .collect();
        let verdict = if as_code.contains_key(code) {
            "code"
        } else if as_alias.contains_key(code) {
            "alias"
        } else if oos.contains_key(code) {
            "out_of_scope"
        } else {
            unmapped.push(code.to_owned());
            "unmapped"
        };
        let why = if verdict == "out_of_scope" {
            oos[code]
        } else {
            ""
        };
        let site = format!("{}:{}", row[c_file], row[c_line]);
        let fields = [code, site.as_str(), verdict, hits.join("|").as_str(), why].map(csv_field);
        mapping.push_str(&fields.join(","));
        mapping.push('\n');
    }

    let path = research("2026-10-14-reason-code-mapping.csv");
    if std::env::var_os("STOCK_REASONS_UPDATE").is_some() {
        std::fs::write(&path, &mapping).expect("write the mapping");
    } else {
        let committed = std::fs::read_to_string(&path)
            .expect("the mapping exists (STOCK_REASONS_UPDATE=1 writes it)");
        assert_eq!(
            committed.replace("\r\n", "\n"),
            mapping,
            "reason-code-mapping.csv is stale — rerun with STOCK_REASONS_UPDATE=1"
        );
    }
    unmapped.sort();
    unmapped.dedup();
    assert!(
        unmapped.is_empty(),
        "{} inventory strings have no place (code, alias or _out_of_scope.toml): {:?}",
        unmapped.len(),
        unmapped
    );
}

#[test]
fn csv_reader_reads_quoted_fields() {
    let rows = parse_csv("a,b\n\"x, y\",\"he said \"\"hi\"\"\"\n\"multi\nline\",z\n");
    assert_eq!(
        rows,
        vec![
            vec!["a", "b"],
            vec!["x, y", "he said \"hi\""],
            vec!["multi\nline", "z"]
        ]
    );
    assert_eq!(csv_field("x, y"), "\"x, y\"");
    assert_eq!(csv_field("plain"), "plain");
}
