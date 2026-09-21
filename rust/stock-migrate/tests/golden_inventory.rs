//! Golden: the `data/observe` census.
//!
//! One synthetic tree covers all eight classes, and the assertions are on the
//! three things an operator acts on: the class a path lands in, the bytes behind
//! it, and the fact that the totals add up to the tree. The determinism check is
//! not decoration — the plan built from this report is compared across runs.

mod common;

use std::collections::BTreeMap;

use common::TempRoot;
use stock_migrate::inventory::{
    ClassRules, InventoryReport, MappingClass, build_report, glob_match, write_inventory,
};

/// Builds a tree with two files in every class, three bulk-index generations and
/// two orphaned temp files. Returns the number of files written.
fn tree() -> (TempRoot, usize) {
    let root = TempRoot::new("inventory");
    let files: [(&str, &str); 20] = [
        // BARS
        ("chart_series/KR_000100_1d.json", "{\"a\":1}"),
        ("chart_series/US_AAPL_1d.json", "{\"a\":22}"),
        // BARS (intraday, separate rules)
        ("chart_series/KR_000100_5m.json", "{\"a\":333}"),
        ("chart_series/KR_000100_15m.json", "{\"a\":4444}"),
        // RAW_ARCHIVE
        ("chart_series/by_id/bars_deadbeef.json", "{\"a\":55555}"),
        ("dart_analysis_cache/business_document_1.json", "{\"d\":1}"),
        ("company_analysis/KR_000100.json", "{\"c\":1}"),
        ("sec_ftd/cnsfails202609a.zip", "PK-not-really"),
        ("sec_ftd/current.json", "{\"generation\":\"ftd_a\"}"),
        ("surface_snapshot.json", "{\"s\":1}"),
        // FEATURES_CANDIDATE
        ("factor_snapshots/KR_2026-09-01.jsonl", "{\"f\":1}\n"),
        (
            "first5m_volume/first5m_volume-2026-09-01.jsonl",
            "{\"f\":2}\n",
        ),
        // DECISIONS_CANDIDATE
        ("candidates/KR_CLOSE_2026-09-01.json", "{\"k\":1}"),
        ("reject_records/KR_2026-09-01.jsonl", "{\"r\":1}\n"),
        // LOG
        ("stock_desk_server.log", "boot\n"),
        ("runner_watchdog.jsonl", "{\"w\":1}\n"),
        // GENERATIONAL_SQLITE
        ("sec_ftd/generations/ftd_a/index.sqlite", "sqlite-a"),
        ("sec_ftd/generations/ftd_b/index.sqlite", "sqlite-bb"),
        ("sec_ftd/generations/ftd_c/index.sqlite", "sqlite-ccc"),
        // UNMAPPED
        ("mystery_dir/thing.bin", "0123456789"),
    ];
    for (rel, body) in files {
        root.write(rel, body);
    }
    // ORPHAN_TMP + a second unmapped file at the root.
    root.write("tmpaaaaaaaa.tmp", "partial-1");
    root.write("tmpbbbbbbbb.tmp", "partial-22");
    root.write("unknown_root.txt", "?");
    (root, files.len() + 3)
}

fn by_class(report: &InventoryReport) -> BTreeMap<&'static str, (u64, u64)> {
    report
        .classes
        .iter()
        .map(|class| (class.class.code(), (class.files, class.bytes)))
        .collect()
}

#[test]
fn every_class_is_counted_and_the_totals_add_up() {
    let (root, file_count) = tree();
    let rules = ClassRules::embedded().expect("embedded rules parse");
    let report = build_report(root.path(), &rules).expect("scan");

    assert_eq!(report.total_files, file_count as u64);
    let counted: u64 = report.classes.iter().map(|class| class.files).sum();
    let bytes: u64 = report.classes.iter().map(|class| class.bytes).sum();
    assert_eq!(counted, report.total_files, "no file may be in two classes");
    assert_eq!(bytes, report.total_bytes);

    let classes = by_class(&report);
    assert_eq!(classes["BARS"].0, 4, "two daily + two intraday chart files");
    assert_eq!(classes["FEATURES_CANDIDATE"].0, 2);
    assert_eq!(classes["DECISIONS_CANDIDATE"].0, 2);
    assert_eq!(
        classes["RAW_ARCHIVE"].0, 6,
        "by_id revision, dart cache, company analysis, sec zip + pointer, surface snapshot"
    );
    assert_eq!(classes["LOG"].0, 2);
    assert_eq!(classes["GENERATIONAL_SQLITE"].0, 3);
    assert_eq!(classes["ORPHAN_TMP"].0, 2);
    assert_eq!(classes["UNMAPPED"].0, 2);
}

#[test]
fn bytes_and_mtimes_are_reported_per_rule() {
    let (root, _) = tree();
    let rules = ClassRules::embedded().expect("embedded rules parse");
    let report = build_report(root.path(), &rules).expect("scan");

    let bars = report
        .classes
        .iter()
        .find(|class| class.class == MappingClass::Bars)
        .expect("BARS class is always present");
    let daily = bars
        .rules
        .iter()
        .find(|rule| rule.rule_id == "chart_series_daily")
        .expect("daily rule");
    assert_eq!(daily.files, 2);
    assert_eq!(
        daily.bytes,
        "{\"a\":1}".len() as u64 + "{\"a\":22}".len() as u64
    );
    assert!(daily.newest_mtime_ns.is_some());
    assert!(daily.oldest_mtime_utc.is_some());

    let generations = report
        .classes
        .iter()
        .find(|class| class.class == MappingClass::GenerationalSqlite)
        .expect("generation class");
    assert_eq!(generations.bytes, 8 + 9 + 10);
}

#[test]
fn unmapped_paths_are_grouped_not_dropped() {
    let (root, _) = tree();
    let rules = ClassRules::embedded().expect("embedded rules parse");
    let report = build_report(root.path(), &rules).expect("scan");

    let unmapped = report
        .classes
        .iter()
        .find(|class| class.class == MappingClass::Unmapped)
        .expect("unmapped class");
    let prefixes: Vec<&str> = unmapped
        .unmapped_groups
        .iter()
        .map(|group| group.prefix.as_str())
        .collect();
    assert_eq!(prefixes, vec!["mystery_dir", "unknown_root.txt"]);
    let grouped: u64 = unmapped.unmapped_groups.iter().map(|g| g.files).sum();
    assert_eq!(grouped, unmapped.files);
    assert_eq!(unmapped.unmapped_groups[0].example, "mystery_dir/thing.bin");
}

#[test]
fn two_runs_over_one_tree_are_byte_identical() {
    let (root, _) = tree();
    let rules = ClassRules::embedded().expect("embedded rules parse");
    let first = build_report(root.path(), &rules).expect("scan");
    let second = build_report(root.path(), &rules).expect("scan");
    let first = serde_json::to_string_pretty(&first).expect("serialise");
    let second = serde_json::to_string_pretty(&second).expect("serialise");
    assert_eq!(first, second);

    let out = TempRoot::new("inventory-out");
    let written = write_inventory(
        &build_report(root.path(), &rules).expect("scan"),
        out.path(),
    )
    .expect("write report");
    let on_disk = std::fs::read_to_string(&written).expect("read report");
    assert_eq!(on_disk, format!("{first}\n"));
    assert!(
        !out.join("observe_inventory.v1.json.tmp").exists(),
        "the staging file is renamed, never left behind"
    );
}

#[test]
fn an_empty_class_is_reported_as_zero_not_omitted() {
    let root = TempRoot::new("inventory-empty");
    root.write("stock_desk_server.log", "only a log\n");
    let rules = ClassRules::embedded().expect("embedded rules parse");
    let report = build_report(root.path(), &rules).expect("scan");

    assert_eq!(report.classes.len(), MappingClass::ALL.len());
    let bars = report
        .classes
        .iter()
        .find(|class| class.class == MappingClass::Bars)
        .expect("BARS is still listed");
    assert_eq!((bars.files, bars.bytes), (0, 0));
    assert!(bars.oldest_mtime_ns.is_none());
    assert!(
        bars.rules.iter().all(|rule| rule.files == 0),
        "every rule of an empty class reports zero rather than disappearing"
    );
}

#[test]
fn a_missing_root_is_an_empty_census_not_a_crash() {
    let root = TempRoot::new("inventory-missing");
    let rules = ClassRules::embedded().expect("embedded rules parse");
    let report = build_report(&root.join("never_created"), &rules).expect("scan");
    assert_eq!((report.total_files, report.total_bytes), (0, 0));
}

#[test]
fn rule_documents_are_validated() {
    let duplicate = "schema_version = \"observe_class_rules.v1\"\n\
                     [[rule]]\nid = \"a\"\npattern = \"x\"\nclass = \"LOG\"\n\
                     [[rule]]\nid = \"a\"\npattern = \"y\"\nclass = \"LOG\"\n";
    let err = ClassRules::parse(duplicate, "<test>").expect_err("duplicate id is refused");
    assert!(err.to_string().contains("appears at index"), "{err}");

    let unknown = "schema_version = \"observe_class_rules.v1\"\n\
                   [[rule]]\nid = \"a\"\npattern = \"x\"\nclass = \"WHATEVER\"\n";
    let err = ClassRules::parse(unknown, "<test>").expect_err("unknown class is refused");
    assert!(err.to_string().contains("WHATEVER"), "{err}");

    let wrong_schema = "schema_version = \"observe_class_rules.v2\"\n";
    let err = ClassRules::parse(wrong_schema, "<test>").expect_err("wrong schema is refused");
    assert!(err.to_string().contains("observe_class_rules.v1"), "{err}");

    let empty_pattern = "schema_version = \"observe_class_rules.v1\"\n\
                         [[rule]]\nid = \"a\"\npattern = \"\"\nclass = \"LOG\"\n";
    ClassRules::parse(empty_pattern, "<test>").expect_err("an empty pattern is refused");
}

#[test]
fn the_glob_is_exactly_as_documented() {
    assert!(glob_match(
        "chart_series/*_1d.json",
        "chart_series/KR_000100_1d.json"
    ));
    assert!(!glob_match(
        "chart_series/*_1d.json",
        "chart_series/by_id/KR_000100_1d.json"
    ));
    assert!(glob_match(
        "sec_*/generations/**",
        "sec_ftd/generations/ftd_a/index.sqlite"
    ));
    assert!(glob_match("sec_*/generations/**", "sec_ftd/generations/x"));
    assert!(!glob_match("sec_*/generations/**", "sec_ftd/current.json"));
    assert!(glob_match("*.log.*", "stock_analysis_worker.log.5"));
    assert!(!glob_match("*.log.*", "stock_analysis_worker.log"));
    assert!(glob_match("tmp*.tmp", "tmpabc.tmp"));
    assert!(!glob_match("tmp*.tmp", "tmp"));
    assert!(glob_match("mem_watch.csv", "mem_watch.csv"));
    assert!(!glob_match("mem_watch.csv", "sub/mem_watch.csv"));
}
