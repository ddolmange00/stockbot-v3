use super::{FigureDraft, NoteFact, drafts, facts, metric_id, printed, segment_tables};
use crate::relations_kr::DocumentMeta;

/// `tests/fixtures/segments_kr`: the tagged segment table groups of two real 사업보고서 (롯데정밀화학,
/// 샘표 — 2026-08 receipts, the lake's `filing_documents`), cut by the mirror of
/// [`segment_tables`], and the mirror's facts of each group (`mirror_segments.py`, the same rules
/// in Python), one line per fact and the skipped counts per group.
fn fixture(name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/segments_kr/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    // A Windows checkout may turn the fixtures' line ends into CRLF; the groups are cut on LF.
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path}: {e}"))
        .replace("\r\n", "\n")
}

fn line(f: &NoteFact) -> String {
    let (table, row, column) = f.place;
    [
        f.concept.clone(),
        if f.current { "C" } else { "P" }.to_owned(),
        if f.duration { "D" } else { "I" }.to_owned(),
        f.scope.to_owned(),
        f.member.clone(),
        f.segment_name.clone(),
        f.value.0.to_string(),
        f.value.1.to_string(),
        f.displayed.clone(),
        f.decimals.clone(),
        if f.negated { "True" } else { "False" }.to_owned(),
        format!("{table}/{row}/{column}"),
    ]
    .join("\t")
}

/// Each group's facts are the mirror's: concept, current or prior, flow or instant, scope, member
/// and its name in the table's own words, the exact amount in won, as printed; reconciling
/// columns, other axes and untracked concepts skipped and counted.
#[test]
fn the_tagged_segment_facts_are_read() {
    for receipt in ["20260814002211", "20260814000439"] {
        let document = fixture(&format!("{receipt}.segments.xml"));
        let groups: Vec<&str> = document.split("\n<!-- group -->\n").collect();
        assert_eq!(segment_tables(&document), groups, "{receipt}: the cut");
        let mut got = Vec::new();
        for group in &groups {
            let (facts, skipped) = facts(group);
            got.extend(facts.iter().map(line));
            got.push(format!(
                "SKIPPED\t{}",
                skipped
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        let pins = fixture(&format!("{receipt}.facts.tsv"));
        let want: Vec<&str> = pins.lines().collect();
        assert_eq!(got.len(), want.len(), "{receipt}: {got:#?}");
        for (g, w) in got.iter().zip(&want) {
            assert_eq!(g, w, "{receipt}");
        }
    }
}

/// The 롯데정밀화학 figures a reader checks by eye: 케미칼부문 revenue 1,233,042,647 천원, the
/// 공통 및 기타부문's operating loss in parentheses.
#[test]
fn a_segments_revenue_and_operating_loss() {
    let document = fixture("20260814002211.segments.xml");
    let all: Vec<NoteFact> = segment_tables(&document)
        .iter()
        .flat_map(|g| facts(g).0)
        .filter(|f| f.current && f.scope == "CONSOLIDATED")
        .collect();
    let find = |concept: &str, name: &str| {
        all.iter()
            .find(|f| f.concept == concept && f.segment_name == name)
            .map(|f| f.value)
    };
    assert_eq!(
        find("ifrs-full_Revenue", "케미칼부문"),
        Some((1_233_042_647_000, 0))
    );
    assert_eq!(
        find("dart_OperatingIncomeLoss", "공통 및 기타부문"),
        Some((-1_796_996_000, 0))
    );
}

/// Numbers as printed; the period of a prior-year fact is the cover's a year earlier, an instant's
/// start is its end; a fact stated twice is kept once.
#[test]
fn printed_numbers_periods_and_repeats() {
    assert_eq!(printed("26,125,945"), Some((26_125_945, 0, false)));
    assert_eq!(printed("(750,856)"), Some((750_856, 0, true)));
    assert_eq!(printed("△1,234"), Some((1_234, 0, true)));
    assert_eq!(printed("12.50"), Some((1_250, 2, false)));
    assert_eq!(printed("-"), None);
    assert_eq!(printed("보고부문"), None);
    assert_eq!(
        metric_id("dart_OperatingIncomeLoss"),
        "dart:OperatingIncomeLoss"
    );
    let day = |iso: &str| crate::time::parse_date(iso).expect("day");
    let meta = DocumentMeta {
        receipt_no: "20260814002211".to_owned(),
        receipt_day: day("2026-08-14"),
        form: "사업보고서".to_owned(),
        fiscal_kind: "FY".to_owned(),
        period_from: Some(day("2025-01-01")),
        period_to: day("2025-12-31"),
        corp_code: "00157681".to_owned(),
        corp_name: "롯데정밀화학".to_owned(),
    };
    let document = fixture("20260814002211.segments.xml");
    let groups = segment_tables(&document);
    let twice: Vec<&str> = groups.iter().chain(groups.iter()).copied().collect();
    let (figures, skipped) = drafts(&meta, &twice, "KR-000000009", "abcdef0123456789", 7);
    let (once, _) = drafts(&meta, &groups, "KR-000000009", "abcdef0123456789", 7);
    assert_eq!(figures.len(), once.len(), "the repeat kept once");
    assert!(skipped.get("REPEATED").is_some_and(|n| *n >= once.len()));
    let prior: Vec<&FigureDraft> = figures.iter().filter(|f| !f.fact.current).collect();
    assert!(!prior.is_empty());
    for f in &prior {
        assert_eq!(f.fiscal_end, day("2024-12-31"));
        let start = if f.fact.duration {
            day("2024-01-01")
        } else {
            day("2024-12-31")
        };
        assert_eq!(f.fiscal_start, start);
    }
    assert!(
        figures
            .iter()
            .all(|f| f.source_revision == "dart:document:20260814002211:abcdef012345")
    );
}
