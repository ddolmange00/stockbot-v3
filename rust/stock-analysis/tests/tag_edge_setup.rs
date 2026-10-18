//! Tag edge of the gated tags (lead decisions 2026-10-06 · 2026-10-07, `tag_edge` module doc
//! "Gated tag families"): the scan-setup and selection-quality tags in their own FDR families, and
//! both arms only on candidates judged for the tag — the gate present and the tag itself not
//! undecided.

use stock_analysis::tag_edge::{
    FDR_FAMILY_BASE, FDR_FAMILY_D3_FILTER, FDR_FAMILY_FUNDAMENTALS, FDR_FAMILY_SCAN_SETUP,
    FDR_FAMILY_SELECT_QUALITY, FDR_FAMILY_SUPPLY_FLOW, Pair, decided_gate, edge_report, fdr_family,
    judged_tags, verdict_report,
};
use stock_strategy::candidate_tags::{
    CANDIDATE_TAGS_RULE, CandidateTagsDoc, D3_FILTER_JUDGED, D3_FILTER_TAGS, FUNDAMENTALS_JUDGED,
    FUNDAMENTALS_TAGS, SCAN_SETUP_SCANNED, SELECT_QUALITY_HIGH_VALUE, SELECT_QUALITY_JUDGED,
    SELECT_QUALITY_TAGS, SELECT_QUALITY_TREND_CASH, SUPPLY_FLOW_JUDGED, SUPPLY_FLOW_TAGS,
    ScreenTags, registry, setup_tag_names,
};

/// A row of this build's candidate-tags rule and the same row written under the `.3` setup rule's
/// (`candidate-tags.2026-10-11.1`): the old row keeps its base tag and loses its setup tags, the
/// gate included — so it is in neither arm of a setup tag and still in the base tag's.
#[test]
fn a_row_of_another_tags_rule_is_in_neither_arm_of_a_setup_tag() {
    let (base, setup) = tags();
    let shaped = setup_tag_names()
        .iter()
        .find_map(|n| n.shaped)
        .expect("a shaped setup tag");
    let screen = ScreenTags {
        present: vec![
            base.to_owned(),
            setup.to_owned(),
            shaped.to_owned(),
            SCAN_SETUP_SCANNED.to_owned(),
        ],
        undecided: Vec::new(),
    };
    let doc = CandidateTagsDoc::tagged("c1", "000001", "KR", "S", 1, 2, 3, &screen);
    assert_eq!(doc.rule, CANDIDATE_TAGS_RULE);
    let mut current = judged_tags(&doc);
    current.sort_unstable();
    let mut want = screen.present.clone();
    want.sort_unstable();
    assert_eq!(current, want);

    let old = CandidateTagsDoc {
        rule: "candidate-tags.2026-10-11.1".to_owned(),
        ..doc
    };
    let kept = judged_tags(&old);
    assert_eq!(kept, vec![base.to_owned()]);
    let pair = Pair {
        instrument_id: "000001",
        forward_day: 20_261_012,
        tags: &kept,
        undecided: &[],
        hit: Some(true),
    };
    assert!(pair.judged_for(base));
    assert!(!pair.judged_for(setup));
    assert!(!pair.judged_for(shaped));
}

/// SB-16: the D3 filter rule (`candidate-tags.2026-10-12.1`) pools with `2026-10-11.2` (it only
/// added tags); this build's rule (`2026-10-13.1`, setups `.7`) does not, so a `2026-10-11.2` row
/// keeps only its base tag here (as the `2026-10-11.1` row above). The D3 filter tags are their own
/// FDR family gated by `D3_FILTER_JUDGED`.
#[test]
fn the_d3_filter_rule_keeps_the_setup_rows_and_gates_its_own_family() {
    let (base, setup) = tags();
    let screen = ScreenTags {
        present: vec![
            base.to_owned(),
            setup.to_owned(),
            SCAN_SETUP_SCANNED.to_owned(),
        ],
        undecided: Vec::new(),
    };
    let doc = CandidateTagsDoc::tagged("c1", "000001", "KR", "S", 1, 2, 3, &screen);
    let prior = CandidateTagsDoc {
        rule: "candidate-tags.2026-10-11.2".to_owned(),
        ..doc
    };
    assert_eq!(judged_tags(&prior), vec![base.to_owned()]);
    // The table is an explicit list (lead 97): a rule it does not name never pools, whatever it
    // is called.
    for unknown in [
        "candidate-tags.2099-12-31.1",
        "candidate-tags.2026-10-12.2",
        "x",
    ] {
        let other = CandidateTagsDoc {
            rule: unknown.to_owned(),
            ..prior.clone()
        };
        assert_eq!(judged_tags(&other), vec![base.to_owned()], "{unknown}");
    }
    for tag in D3_FILTER_TAGS {
        assert_eq!(fdr_family(tag), FDR_FAMILY_D3_FILTER, "{tag}");
        assert_eq!(decided_gate(tag), Some(D3_FILTER_JUDGED), "{tag}");
    }
}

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
    undecided: Vec<Vec<String>>,
    rows: Vec<(usize, i32, Option<bool>)>,
}

impl Book {
    fn new() -> Book {
        Book {
            ids: Vec::new(),
            tags: Vec::new(),
            undecided: Vec::new(),
            rows: Vec::new(),
        }
    }

    fn add(&mut self, day: i32, tags: &[&str], hit: bool) {
        self.add_undecided(day, tags, &[], hit);
    }

    fn add_undecided(&mut self, day: i32, tags: &[&str], undecided: &[&str], hit: bool) {
        let i = self.ids.len();
        self.ids.push(format!("I{i:04}"));
        self.tags
            .push(tags.iter().map(|t| (*t).to_owned()).collect());
        self.undecided
            .push(undecided.iter().map(|t| (*t).to_owned()).collect());
        self.rows.push((i, day, Some(hit)));
    }

    fn pairs(&self) -> Vec<Pair<'_>> {
        self.rows
            .iter()
            .map(|(i, day, hit)| Pair {
                instrument_id: &self.ids[*i],
                forward_day: *day,
                tags: &self.tags[*i],
                undecided: &self.undecided[*i],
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
    for tag in SELECT_QUALITY_TAGS {
        assert_eq!(fdr_family(tag), FDR_FAMILY_SELECT_QUALITY, "{tag}");
        assert_eq!(decided_gate(tag), Some(SELECT_QUALITY_JUDGED), "{tag}");
    }
    for tag in SUPPLY_FLOW_TAGS.into_iter().chain([SUPPLY_FLOW_JUDGED]) {
        assert_eq!(fdr_family(tag), FDR_FAMILY_SUPPLY_FLOW, "{tag}");
        assert_eq!(decided_gate(tag), Some(SUPPLY_FLOW_JUDGED), "{tag}");
    }
    for tag in FUNDAMENTALS_TAGS.into_iter().chain([FUNDAMENTALS_JUDGED]) {
        assert_eq!(fdr_family(tag), FDR_FAMILY_FUNDAMENTALS, "{tag}");
        assert_eq!(decided_gate(tag), Some(FUNDAMENTALS_JUDGED), "{tag}");
    }
    // The registry splits 57 base · 77 scan-setup (setup rule `.8` appended five pairs to `.7`'s
    // 67, candidate-tags.2026-10-18.1) · 3 selection-quality · 3 supply-flow · 3 fundamentals ·
    // 4 D3 filter (SB-16): adding a gated family left the others as they were.
    let mut count = std::collections::BTreeMap::new();
    for (tag, _) in registry() {
        *count.entry(fdr_family(tag)).or_insert(0) += 1;
    }
    assert_eq!(count[FDR_FAMILY_BASE], 57);
    assert_eq!(count[FDR_FAMILY_SCAN_SETUP], 77);
    assert_eq!(count[FDR_FAMILY_SELECT_QUALITY], 3);
    assert_eq!(count[FDR_FAMILY_SUPPLY_FLOW], 3);
    assert_eq!(count[FDR_FAMILY_FUNDAMENTALS], 3);
    assert_eq!(count[FDR_FAMILY_D3_FILTER], 4);
    assert_eq!(count.len(), 6);
}

#[test]
fn adding_gated_tags_does_not_move_the_other_tags_q_values() {
    let (base, setup) = tags();
    let mut b = book();
    for day in 0..3 {
        for k in 0..4 {
            b.add(
                day,
                &[SELECT_QUALITY_JUDGED, SELECT_QUALITY_TREND_CASH],
                k < 3,
            );
        }
        for k in 0..6 {
            b.add(day, &[SELECT_QUALITY_JUDGED], k < 1);
        }
    }
    let pairs = b.pairs();
    let alone = edge_report(&pairs, &[(base, "momentum")]).expect("base alone");
    let with = edge_report(
        &pairs,
        &[
            (base, "momentum"),
            (setup, "scan_setup"),
            (SELECT_QUALITY_TREND_CASH, "select_quality"),
        ],
    )
    .expect("all three");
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
    assert_eq!(
        with.fdr_families.get(FDR_FAMILY_SELECT_QUALITY).copied(),
        Some(1)
    );
    assert_eq!(with.fdr_families.get(FDR_FAMILY_BASE).copied(), Some(1));
    assert_eq!(with.n_tags_in_fdr_family, 3);

    // VERDICT: the base tag is alone in its family, so BHY leaves its p as is (m = 1); in one
    // family with the gated tags it would be inflated.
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
    let judged = verdict
        .per_tag
        .iter()
        .find(|r| r.tag == SELECT_QUALITY_JUDGED)
        .expect("judged row");
    assert_eq!((judged.p_value, judged.q_value), (None, None));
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

/// Per day: rule ⓐ on 4 judged names (3 hit), rule ⓑ on 2 (1 hit), 6 judged with neither (1 hit),
/// 5 judged whose rule ⓐ is undecided (cash input missing; all hit), 3 not judged at all (all
/// hit).
fn select_book() -> Book {
    let (j, a, b) = (
        SELECT_QUALITY_JUDGED,
        SELECT_QUALITY_TREND_CASH,
        SELECT_QUALITY_HIGH_VALUE,
    );
    let mut book = Book::new();
    for day in 0..3 {
        for k in 0..4 {
            book.add(day, &[j, a], k < 3);
        }
        for k in 0..2 {
            book.add(day, &[j, b], k < 1);
        }
        for k in 0..6 {
            book.add(day, &[j], k < 1);
        }
        for _ in 0..5 {
            book.add_undecided(day, &[j], &[a], true);
        }
        for _ in 0..3 {
            book.add_undecided(day, &[], &[j, a, b], true);
        }
    }
    book
}

#[test]
fn a_selection_rules_arms_are_the_candidates_judged_for_that_rule() {
    let book = select_book();
    let pairs = book.pairs();
    let report = edge_report(
        &pairs,
        &[
            (SELECT_QUALITY_TREND_CASH, "select_quality"),
            (SELECT_QUALITY_HIGH_VALUE, "select_quality"),
        ],
    )
    .expect("edge");
    let row = |tag: &str| report.rows.iter().find(|r| r.tag == tag).expect("row");
    // Rule ⓐ: its 5 undecided names per day are in neither arm (nor are the 3 unjudged).
    let a = row(SELECT_QUALITY_TREND_CASH);
    assert_eq!((a.treat_n, a.treat_hits), (12, 9));
    assert_eq!((a.control_n, a.control_hits), (24, 6));
    // Rule ⓑ was decided on them: they are its control.
    let b = row(SELECT_QUALITY_HIGH_VALUE);
    assert_eq!((b.treat_n, b.treat_hits), (6, 3));
    assert_eq!((b.control_n, b.control_hits), (45, 27));
    assert_eq!(
        report.fdr_families.get(FDR_FAMILY_SELECT_QUALITY).copied(),
        Some(2)
    );

    // VERDICT: each rule's baseline is the rate of the candidates judged for that rule.
    let verdict = verdict_report(&pairs).expect("verdict");
    let lift = |tag: &str| {
        verdict
            .per_tag
            .iter()
            .find(|r| r.tag == tag)
            .and_then(|r| r.lift)
            .expect("lift")
    };
    let close = |got: f64, want: f64| assert!((got - want).abs() < 1e-12, "{got} {want}");
    close(
        lift(SELECT_QUALITY_TREND_CASH),
        (9.0 / 12.0) / (15.0 / 36.0),
    );
    close(lift(SELECT_QUALITY_HIGH_VALUE), (3.0 / 6.0) / (30.0 / 51.0));
}
