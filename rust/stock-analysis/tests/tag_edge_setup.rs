//! Tag edge of the scan-setup tags (lead decision 2026-10-06, `tag_edge` module doc "Scan-setup
//! tags"): their own FDR family, and both arms only on candidates whose setup facts were judged.

use stock_analysis::tag_edge::{
    FDR_FAMILY_BASE, FDR_FAMILY_SCAN_SETUP, Pair, decided_gate, edge_report, fdr_family,
    verdict_report,
};
use stock_strategy::candidate_tags::{SCAN_SETUP_SCANNED, registry, setup_tag_names};

/// A base tag (family `momentum`) and a fired setup tag.
fn tags() -> (&'static str, &'static str) {
    let base = registry()
        .into_iter()
        .find(|(_, family)| *family == "momentum")
        .expect("a momentum tag")
        .0;
    (base, setup_tag_names()[0].fired)
}

/// Candidate rows over three forward days: per day, instruments `0..n` with the given tags and
/// outcome.
struct Book {
    ids: Vec<String>,
    tags: Vec<Vec<String>>,
    rows: Vec<(usize, i32, Option<bool>)>,
}

impl Book {
    fn new() -> Book {
        Book {
            ids: Vec::new(),
            tags: Vec::new(),
            rows: Vec::new(),
        }
    }

    fn add(&mut self, day: i32, tags: &[&str], hit: bool) {
        let i = self.ids.len();
        self.ids.push(format!("I{i:04}"));
        self.tags
            .push(tags.iter().map(|t| (*t).to_owned()).collect());
        self.rows.push((i, day, Some(hit)));
    }

    fn pairs(&self) -> Vec<Pair<'_>> {
        self.rows
            .iter()
            .map(|(i, day, hit)| Pair {
                instrument_id: &self.ids[*i],
                forward_day: *day,
                tags: &self.tags[*i],
                hit: *hit,
            })
            .collect()
    }
}

/// Per day: the base tag on hitting names; scanned names, the setup tag on most of whose hit;
/// unscanned names (stale facts, or rows from before the setup tags) that all hit.
fn book() -> Book {
    let (base, setup) = tags();
    let mut b = Book::new();
    for day in 0..3 {
        for k in 0..6 {
            b.add(day, &[base], k < 5);
        }
        for k in 0..10 {
            b.add(day, &[], k < 1);
        }
        for k in 0..6 {
            b.add(day, &[SCAN_SETUP_SCANNED, setup], k < 4);
        }
        for k in 0..10 {
            b.add(day, &[SCAN_SETUP_SCANNED], k < 1);
        }
        for _ in 0..8 {
            b.add(day, &[], true); // undecided for the setup tag: never its control
        }
    }
    b
}

#[test]
fn the_setup_tags_are_their_own_fdr_family_and_gated_on_the_scan() {
    let (base, setup) = tags();
    assert_eq!(fdr_family(base), FDR_FAMILY_BASE);
    assert_eq!(fdr_family(setup), FDR_FAMILY_SCAN_SETUP);
    assert_eq!(fdr_family(SCAN_SETUP_SCANNED), FDR_FAMILY_SCAN_SETUP);
    assert_eq!(decided_gate(base), None);
    assert_eq!(decided_gate(setup), Some(SCAN_SETUP_SCANNED));
}

#[test]
fn adding_setup_tags_does_not_move_the_other_tags_q_values() {
    let (base, setup) = tags();
    let b = book();
    let pairs = b.pairs();
    let alone = edge_report(&pairs, &[(base, "momentum")]).expect("base alone");
    let with = edge_report(&pairs, &[(base, "momentum"), (setup, "scan_setup")]).expect("both");
    let q = |r: &stock_analysis::tag_edge::EdgeReport, tag: &str| {
        r.rows
            .iter()
            .find(|row| row.tag == tag)
            .and_then(|row| row.q_value)
    };
    assert!(q(&alone, base).is_some());
    assert_eq!(q(&alone, base), q(&with, base));
    assert_eq!(
        with.fdr_families.get(FDR_FAMILY_SCAN_SETUP).copied(),
        Some(1)
    );
    assert_eq!(with.fdr_families.get(FDR_FAMILY_BASE).copied(), Some(1));
    assert_eq!(with.n_tags_in_fdr_family, 2);

    // VERDICT: the base tag is alone in its family, so BHY leaves its p as is (m = 1); in one
    // family with the setup tags it would be inflated.
    let verdict = verdict_report(&pairs).expect("verdict");
    let row = verdict
        .per_tag
        .iter()
        .find(|r| r.tag == base)
        .expect("base row");
    assert!(row.p_value.is_some());
    assert_eq!(row.q_value, row.p_value.map(|p| p.min(1.0)));
    assert!(
        verdict
            .per_tag
            .iter()
            .any(|r| r.tag == setup && r.q_value.is_some())
    );
    // The gate is its own baseline: shown, never a test in the setup family (79 review).
    let scanned = verdict
        .per_tag
        .iter()
        .find(|r| r.tag == SCAN_SETUP_SCANNED)
        .expect("scanned row");
    assert_eq!((scanned.p_value, scanned.q_value), (None, None));
}

#[test]
fn a_setup_tags_control_is_scanned_candidates_only() {
    let (_, setup) = tags();
    let b = book();
    let report = edge_report(&b.pairs(), &[(setup, "scan_setup")]).expect("edge");
    let row = &report.rows[0];
    // 3 days × (6 treated, 10 scanned controls); the 8 unscanned hits are in neither arm.
    assert_eq!((row.treat_n, row.treat_hits), (18, 12));
    assert_eq!((row.control_n, row.control_hits), (30, 3));
    assert_eq!(row.n_informative, 3);

    // VERDICT: the baseline is the scanned candidates' rate (15 of 48), not every candidate's.
    let verdict = verdict_report(&b.pairs()).expect("verdict");
    let v = verdict
        .per_tag
        .iter()
        .find(|r| r.tag == setup)
        .expect("setup row");
    let scanned_rate = 15.0 / 48.0;
    let lift = v.lift.expect("lift");
    assert!(
        (lift - (12.0 / 18.0) / scanned_rate).abs() < 1e-12,
        "{lift}"
    );
}
