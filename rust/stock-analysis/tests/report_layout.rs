//! The report layout (`stock_analysis::report::layout`, `plan/impl/COMPANY-REPORT.md` §1-1): the
//! document the desk builds against is its golden, every cell of every table has a kind, shaping
//! puts every table in place with the cause of its blanks, conformance names each departure, and
//! the two example documents (KR, US) conform, re-check as stored and state a stance on every
//! view.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::{Value, json};
use stock_analysis::report::checker::check_sentence;
use stock_analysis::report::contract::{
    Bundle, Cell, Column, DraftSentence, Report, Role, Row, SECTIONS, Table,
};
use stock_analysis::report::layout::{
    self, Columns, Rows, TABLES, cell_kind, conform, fixed_columns, fixed_rows, shape, table_spec,
    tables_of,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/report")
        .join(name)
}

/// `STOCK_ANALYSIS_UPDATE_GOLDEN=report_layout` rewrites the golden (the desk's contract — tell
/// the desk, and bump `LAYOUT_REVISION`, with any change).
#[test]
fn the_layout_document_is_its_golden() {
    let path = fixture("report_layout.v1.json");
    let now = layout::document();
    if std::env::var("STOCK_ANALYSIS_UPDATE_GOLDEN")
        .is_ok_and(|names| names.split(',').any(|name| name == "report_layout"))
    {
        let text = serde_json::to_string_pretty(&now).expect("the document");
        std::fs::write(&path, format!("{text}\n")).expect("the golden");
    }
    let golden: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the golden")).expect("JSON");
    assert_eq!(now, golden, "the layout changed");
}

#[test]
fn every_table_is_well_formed_and_every_cell_has_a_kind() {
    let sections: Vec<&str> = SECTIONS.iter().map(|(id, _)| *id).collect();
    let mut ids = BTreeSet::new();
    let mut section_at = 0;
    for spec in TABLES {
        assert!(ids.insert(spec.id), "{} twice", spec.id);
        let at = sections
            .iter()
            .position(|s| *s == spec.section)
            .expect("a section of the report");
        assert!(at >= section_at, "{} out of section order", spec.id);
        section_at = at;
        assert!(!spec.inputs.is_empty(), "{} reads no input", spec.id);
        if let Columns::Grid { steps, .. } = spec.columns {
            assert_eq!(steps % 2, 1, "{}: the base in the middle", spec.id);
        }
        if let Rows::Grid { steps, .. } = spec.rows {
            assert_eq!(steps % 2, 1, "{}: the base in the middle", spec.id);
        }
        if let Rows::Keyed { max, .. } = spec.rows {
            assert!(max > 0, "{}", spec.id);
        }
        for market in ["KR", "US"] {
            if !spec.markets.includes(market) {
                continue;
            }
            let rows: Vec<String> = fixed_rows(spec, market)
                .map(|rows| rows.into_iter().map(|(id, _)| id).collect())
                .unwrap_or_else(|| vec!["item".to_owned()]);
            let columns: Vec<String> = fixed_columns(spec, market)
                .map(|columns| columns.into_iter().map(|(id, _)| id).collect())
                .unwrap_or_else(|| vec!["2025A".to_owned()]);
            assert!(!rows.is_empty() && !columns.is_empty(), "{}", spec.id);
            assert_eq!(
                rows.iter().collect::<BTreeSet<_>>().len(),
                rows.len(),
                "{}",
                spec.id
            );
            assert_eq!(
                columns.iter().collect::<BTreeSet<_>>().len(),
                columns.len(),
                "{}",
                spec.id
            );
            for row in &rows {
                for column in &columns {
                    assert!(
                        cell_kind(spec, row, column).is_some(),
                        "{}.{row}.{column} has no kind",
                        spec.id
                    );
                }
            }
        }
    }
    // Every section has a table; the market tables differ only where a source is the market's.
    assert!(
        sections
            .iter()
            .all(|s| TABLES.iter().any(|t| t.section == *s))
    );
    let only = |market: &str, other: &str| -> Vec<&str> {
        tables_of(market)
            .filter(|t| !t.markets.includes(other))
            .map(|t| t.id)
            .collect()
    };
    assert_eq!(only("KR", "US"), ["flows"]);
    assert_eq!(only("US", "KR"), ["institutional_holders", "fund_holders"]);
}

fn evidence(id: &str, input: &str, value: Value, unit: &str) -> Value {
    json!({"id": id, "input": input, "label": id, "value": value, "unit": unit, "decimals": 0,
           "display": "-", "grade": "A", "source": "test",
           "available_at": "2026-10-01T00:00:00.000000Z"})
}

fn bundle(market: &str, inputs: Value, evidence: Value, tables: Value) -> Bundle {
    serde_json::from_value(json!({
        "schema": "company_report_bundle.v1", "builder_revision": "test", "market": market,
        "symbol": "T", "name": "시험", "as_of": "2026-10-14T00:00:00.000000Z", "bundle_id": "t",
        "inputs": inputs, "evidence": evidence, "tables": tables, "context": []
    }))
    .expect("a bundle")
}

fn table<'a>(b: &'a Bundle, id: &str) -> &'a Table {
    b.tables.iter().find(|t| t.id == id).expect(id)
}

fn table_mut<'a>(b: &'a mut Bundle, id: &str) -> &'a mut Table {
    b.tables.iter_mut().find(|t| t.id == id).expect(id)
}

fn blank_code(cell: &Cell) -> &str {
    match cell {
        Cell::Blank { blank } => &blank.code,
        Cell::Evidence { .. } => "EVIDENCE",
    }
}

#[test]
fn shaping_puts_every_table_in_place_with_the_cause_of_its_blanks() {
    let mut b = bundle(
        "KR",
        json!([
            {"id": "quote", "status": "OK"},
            {"id": "statements", "status": "MISSING",
             "cause": {"code": "STATEMENTS_NOT_PRODUCED", "detail": "N1"}},
            {"id": "dilution", "status": "MISSING",
             "cause": {"code": "DILUTION_NOT_PRODUCED", "detail": "N4"}}
        ]),
        json!([evidence("Q-CLOSE", "quote", json!(71300.0), "KRW")]),
        // Out of order: a table outside the layout first, then one row of the cover's.
        json!([
            {"id": "extra", "section": "market", "title": "-", "inputs": ["quote"],
             "columns": [], "rows": []},
            {"id": "cover_snapshot", "section": "cover", "title": "주가 정보",
             "inputs": ["quote", "valuation", "dividends", "shorting"],
             "columns": [{"id": "value", "label": "값"}],
             "rows": [{"id": "price", "label": "현재가",
                       "cells": [{"evidence_id": "Q-CLOSE"}]}]}
        ]),
    );
    shape(&mut b);
    let ids: Vec<&str> = b.tables.iter().map(|t| t.id.as_str()).collect();
    let layout: Vec<&str> = tables_of("KR").map(|t| t.id).collect();
    assert_eq!(&ids[..layout.len()], &layout[..]);
    assert_eq!(ids[layout.len()..], ["extra"], "kept for conform to name");
    assert!(!ids.contains(&"institutional_holders"), "a US table");

    // The built table keeps its row; a row it did not make is blank — the input of the row is
    // stated, the others not: the builder's gap, not a data gap.
    let cover = table(&b, "cover_snapshot");
    let spec = table_spec("cover_snapshot").unwrap();
    assert_eq!(cover.rows.len(), fixed_rows(spec, "KR").unwrap().len());
    assert_eq!(
        cover.rows[0].cells,
        [Cell::Evidence {
            evidence_id: "Q-CLOSE".into()
        }]
    );
    assert_eq!(blank_code(&cover.rows[1].cells[0]), "LAYOUT_NOT_BUILT");
    assert_eq!(cover.blank, None);

    // A table never built: present, its first missing input's cause on it and on every cell;
    // period columns are the bundle's, so none.
    let income = table(&b, "income_statement");
    assert_eq!(
        income.blank.as_ref().map(|c| c.code.as_str()),
        Some("STATEMENTS_NOT_PRODUCED")
    );
    assert!(income.columns.is_empty());
    assert_eq!(
        income.rows.len(),
        fixed_rows(table_spec("income_statement").unwrap(), "KR")
            .unwrap()
            .len()
    );
    // A sensitivity grid: its grid, every cell blank.
    let dcf = table(&b, "dcf_sensitivity");
    assert_eq!(dcf.rows.len(), 5);
    assert_eq!(dcf.columns.len(), 5);
    assert_eq!(dcf.rows[2].id, "r0");
    assert_eq!(dcf.columns[4].id, "c+2");
    // A keyed table: no rows, the cause.
    let convertibles = table(&b, "convertibles");
    assert!(convertibles.rows.is_empty());
    assert_eq!(
        convertibles.blank.as_ref().map(|c| c.code.as_str()),
        Some("DILUTION_NOT_PRODUCED")
    );

    // Conformance names the table outside the layout, nothing else.
    let departures = conform(&b);
    assert_eq!(departures.len(), 1, "{departures:?}");
    assert!(departures[0].detail.contains("\"extra\""));
    // Shaping again changes nothing.
    let once = b.clone();
    shape(&mut b);
    assert_eq!(b, once);
}

/// A US bundle in the layout with two cells of the annual results filled.
fn conforming() -> Bundle {
    let mut b = bundle(
        "US",
        json!([
            {"id": "financials_annual", "status": "OK"},
            {"id": "consensus", "status": "OK"},
            {"id": "quote", "status": "OK"}
        ]),
        json!([
            evidence(
                "FIN-2025A-REVENUE",
                "financials_annual",
                json!(1.2e9),
                "USD"
            ),
            evidence("FIN-2025A-OPM", "financials_annual", json!(12.3), "pct"),
            evidence("Q-CLOSE", "quote", json!(45.2), "USD")
        ]),
        json!([
            {"id": "earnings_annual", "section": "earnings", "title": "연간 실적과 전망",
             "inputs": ["financials_annual", "consensus"],
             "columns": [{"id": "2025A", "label": "2025A"}],
             "rows": [
                {"id": "revenue", "label": "매출", "cells": [{"evidence_id": "FIN-2025A-REVENUE"}]},
                {"id": "opm", "label": "영업이익률", "cells": [{"evidence_id": "FIN-2025A-OPM"}]}
             ]}
        ]),
    );
    shape(&mut b);
    b
}

fn departures(edit: impl FnOnce(&mut Bundle)) -> Vec<String> {
    let mut b = conforming();
    edit(&mut b);
    conform(&b)
        .into_iter()
        .map(|v| format!("{}: {}", v.table, v.detail))
        .collect()
}

fn cell<'a>(b: &'a mut Bundle, table: &str, row: &str) -> &'a mut Cell {
    let t = table_mut(b, table);
    let row = t.rows.iter_mut().find(|r| r.id == row).expect(row);
    &mut row.cells[0]
}

#[test]
fn conformance_names_each_departure() {
    assert_eq!(departures(|_| ()), Vec::<String>::new());
    let one = |edit: fn(&mut Bundle), wanted: &str| {
        let found = departures(edit);
        assert!(
            found.len() == 1 && found[0].contains(wanted),
            "{wanted}: {found:?}"
        );
    };
    // A percentage in a money cell.
    one(
        |b| {
            *cell(b, "earnings_annual", "revenue") = Cell::Evidence {
                evidence_id: "FIN-2025A-OPM".into(),
            }
        },
        "the cell holds Money",
    );
    // Evidence of an input the table does not read (the price is not a result).
    one(
        |b| {
            *cell(b, "earnings_annual", "revenue") = Cell::Evidence {
                evidence_id: "Q-CLOSE".into(),
            }
        },
        "of input quote",
    );
    one(
        |b| {
            *cell(b, "earnings_annual", "revenue") = Cell::Evidence {
                evidence_id: "FIN-NONE".into(),
            }
        },
        "not registered",
    );
    // Period columns out of order, or out of the grammar.
    for columns in [["2025A", "2024A"], ["2025A", "2026Q1E"]] {
        let found = departures(|b| {
            let t = table_mut(b, "earnings_annual");
            t.columns = columns
                .iter()
                .map(|id| Column {
                    id: (*id).into(),
                    label: (*id).into(),
                })
                .collect();
            for row in &mut t.rows {
                row.cells.push(row.cells[0].clone());
            }
        });
        assert!(
            found.len() == 1 && found[0].contains("period columns"),
            "{columns:?}: {found:?}"
        );
    }
    // A row outside the layout; a row short of a cell.
    one(
        |b| {
            let t = table_mut(b, "earnings_annual");
            let extra = Row {
                id: "ebitda".into(),
                label: "EBITDA".into(),
                cells: t.rows[0].cells.clone(),
            };
            t.rows.push(extra);
        },
        "rows [",
    );
    one(
        |b| table_mut(b, "earnings_annual").rows[0].cells.clear(),
        "0 cells for 1 columns",
    );
    // A keyed row twice.
    one(
        |b| {
            let t = table_mut(b, "peers");
            let width = t.columns.len();
            let row = Row {
                id: "AAPL".into(),
                label: "Apple".into(),
                cells: vec![
                    Cell::Blank {
                        blank: stock_analysis::report::contract::Cause {
                            code: "T".into(),
                            detail: "t".into(),
                        },
                    };
                    width
                ],
            };
            t.rows = vec![row.clone(), row];
        },
        "row AAPL twice",
    );
    // A table in another section, a table missing.
    one(
        |b| table_mut(b, "earnings_annual").section = "cover".into(),
        "section cover",
    );
    one(|b| b.tables.retain(|t| t.id != "calendar"), "-: tables");
}

fn example(name: &str) -> (Report, Bundle) {
    let text = std::fs::read_to_string(fixture(name)).expect(name);
    let report: Report = serde_json::from_str(&text).expect(name);
    let bundle: Bundle = serde_json::from_value(report.bundle.clone()).expect("its bundle");
    (report, bundle)
}

#[test]
fn the_examples_conform_recheck_and_state_a_stance_on_every_view() {
    for name in [
        "company_report.example.kr.json",
        "company_report.example.us.json",
    ] {
        let (report, bundle) = example(name);
        let departures = conform(&bundle);
        assert!(departures.is_empty(), "{name}: {departures:?}");
        let mut shaped = bundle.clone();
        shape(&mut shaped);
        assert_eq!(shaped, bundle, "{name}: already in the layout");
        // A blank table for every input a market lacks, never the builder's gap.
        let gaps: Vec<&str> = bundle
            .tables
            .iter()
            .flat_map(|t| t.rows.iter().flat_map(|r| r.cells.iter()))
            .map(blank_code)
            .filter(|code| *code == "LAYOUT_NOT_BUILT")
            .collect();
        assert!(gaps.is_empty(), "{name}");
        // Each section lists the layout's tables of its market, in order.
        for (section, (id, _)) in report.sections.iter().zip(SECTIONS) {
            assert_eq!(section.id, id, "{name}");
            let want: Vec<&str> = tables_of(&bundle.market)
                .filter(|t| t.section == id)
                .map(|t| t.id)
                .collect();
            assert_eq!(section.tables, want, "{name}");
        }
        // Every stored check is the checker's.
        let registry = bundle.registry();
        for section in &report.sections {
            for s in &section.sentences {
                let draft = DraftSentence {
                    section: section.id.clone(),
                    index: s.index,
                    role: s.role,
                    horizon: s.horizon,
                    stance: s.stance,
                    kind: s.kind,
                    text: s.text.clone(),
                    evidence_ids: s.evidence_ids.clone(),
                    needs: s.needs.clone(),
                };
                assert_eq!(
                    check_sentence(&draft, &registry),
                    s.check,
                    "{name}: {}",
                    s.text
                );
            }
        }
        // A stance on each of the three views, its words opening the text.
        let views: Vec<_> = report.sections[0]
            .sentences
            .iter()
            .filter(|s| s.role == Role::View)
            .collect();
        assert_eq!(views.len(), 3, "{name}");
        for view in views {
            let stance = view.stance.expect("a view's stance");
            assert!(
                view.text.starts_with(stance.phrase()),
                "{name}: {}",
                view.text
            );
        }
    }
}
