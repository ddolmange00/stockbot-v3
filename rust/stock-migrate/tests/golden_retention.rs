//! Golden: the retention plan and its approval gate.
//!
//! Three properties are under test, and all three are about *not* deleting:
//! a generation a pointer document names is protected even when it is the
//! oldest; an age boundary is inclusive on the keep side; and `apply` without a
//! well-formed owner approval touches nothing. The happy path of `apply` runs
//! only against a synthetic tree in the system temp directory — this suite never
//! reads or writes the repository's `data/`.

mod common;

use std::path::Path;

use common::{TempRoot, list_files, set_mtime};
use stock_migrate::error::MigrateError;
use stock_migrate::retention::{
    CandidateAction, DAY_NS, REPORT_FILE, RULE_DART_TTL, RULE_ORPHAN_TMP, RULE_SEC_GENERATIONS,
    RULE_SURFACE_DUP, RetentionParams, RetentionPlan, apply_plan, build_plan, default_archive_root,
    read_approval, write_plan,
};

/// 2026-09-21T00:00:00Z, the instant every age in this suite is measured from.
const AS_OF_NS: i64 = 1_789_948_800_000_000_000;

fn params() -> RetentionParams {
    RetentionParams::new(AS_OF_NS)
}

fn rule<'a>(plan: &'a RetentionPlan, rule_id: &str) -> &'a stock_migrate::retention::RuleSection {
    plan.rules
        .iter()
        .find(|rule| rule.rule_id == rule_id)
        .expect("every rule has a section, even when it has no candidate")
}

fn candidates(plan: &RetentionPlan, rule_id: &str) -> Vec<String> {
    rule(plan, rule_id)
        .candidates
        .iter()
        .map(|candidate| candidate.path.clone())
        .collect()
}

/// Four generations, one day apart, with `current.json` naming `ftd_d`.
fn sec_tree(current: &str) -> TempRoot {
    let root = TempRoot::new("retention-sec");
    for (index, name) in ["ftd_a", "ftd_b", "ftd_c", "ftd_d"].into_iter().enumerate() {
        let age = AS_OF_NS - (4 - index as i64) * DAY_NS;
        root.write_at(
            &format!("sec_ftd/generations/{name}/index.sqlite"),
            &format!("sqlite-{name}"),
            age,
        );
        root.write_at(
            &format!("sec_ftd/generations/{name}/manifest.json"),
            "{\"rows\":1}",
            age,
        );
    }
    root.write(
        "sec_ftd/current.json",
        &format!("{{\"schema_version\":\"sec_ftd_index.v1\",\"generation\":\"{current}\"}}"),
    );
    root
}

#[test]
fn only_the_generations_outside_the_newest_two_are_candidates() {
    let root = sec_tree("ftd_d");
    let plan = build_plan(root.path(), &root.join("archive"), params()).expect("plan");

    assert_eq!(
        candidates(&plan, RULE_SEC_GENERATIONS),
        vec![
            "sec_ftd/generations/ftd_a".to_string(),
            "sec_ftd/generations/ftd_b".to_string(),
        ]
    );
    let section = rule(&plan, RULE_SEC_GENERATIONS);
    assert!(section.blockers.is_empty());
    let protected: Vec<&str> = section
        .protected
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(
        protected,
        vec!["sec_ftd/generations/ftd_c", "sec_ftd/generations/ftd_d"]
    );
    assert!(
        section
            .candidates
            .iter()
            .all(|candidate| candidate.action == CandidateAction::Delete && candidate.is_dir),
        "a regenerable index is deleted, not archived"
    );
    assert_eq!(
        section.bytes,
        section.candidates.iter().map(|c| c.bytes).sum::<u64>()
    );
    assert!(section.bytes > 0);
}

#[test]
fn a_generation_named_by_a_pointer_is_protected_even_when_it_is_the_oldest() {
    let root = sec_tree("ftd_a");
    let plan = build_plan(root.path(), &root.join("archive"), params()).expect("plan");

    assert_eq!(
        candidates(&plan, RULE_SEC_GENERATIONS),
        vec!["sec_ftd/generations/ftd_b".to_string()]
    );
    let reason = rule(&plan, RULE_SEC_GENERATIONS)
        .protected
        .iter()
        .find(|entry| entry.path.ends_with("ftd_a"))
        .map(|entry| entry.reason.clone())
        .expect("ftd_a is kept");
    assert!(reason.contains("pointer"), "{reason}");
}

#[test]
fn an_unreadable_pointer_blocks_the_whole_directory_instead_of_guessing() {
    let root = sec_tree("ftd_d");
    root.write("sec_ftd/broken.json", "{ not json");
    let plan = build_plan(root.path(), &root.join("archive"), params()).expect("plan");

    let section = rule(&plan, RULE_SEC_GENERATIONS);
    assert!(
        section.candidates.is_empty(),
        "protection that cannot be proven is not permission"
    );
    assert_eq!(section.blockers.len(), 1);
    assert!(
        section.blockers[0].contains("unparsable pointer document"),
        "{:?}",
        section.blockers
    );
}

#[test]
fn the_ttl_and_the_tmp_age_are_inclusive_on_the_keep_side() {
    let root = TempRoot::new("retention-age");
    let params = params();
    let dart_cutoff = AS_OF_NS - i64::from(params.dart_ttl_days) * DAY_NS;
    root.write_at("dart_analysis_cache/on_the_cutoff.json", "{}", dart_cutoff);
    root.write_at(
        "dart_analysis_cache/one_ns_older.json",
        "{}",
        dart_cutoff - 1,
    );
    root.write_at("dart_analysis_cache/fresh.json", "{}", AS_OF_NS - DAY_NS);

    let tmp_cutoff = AS_OF_NS - i64::from(params.tmp_age_days) * DAY_NS;
    root.write_at("tmp_on_cutoff.tmp", "x", tmp_cutoff);
    root.write_at("tmp_one_ns_older.tmp", "xy", tmp_cutoff - 1);

    let plan = build_plan(root.path(), &root.join("archive"), params).expect("plan");
    assert_eq!(
        candidates(&plan, RULE_DART_TTL),
        vec!["dart_analysis_cache/one_ns_older.json".to_string()]
    );
    assert_eq!(
        candidates(&plan, RULE_ORPHAN_TMP),
        vec!["tmp_one_ns_older.tmp".to_string()]
    );
    assert!(
        rule(&plan, RULE_DART_TTL)
            .candidates
            .iter()
            .all(|candidate| candidate.action == CandidateAction::ArchiveMove
                && candidate.archive_target.is_some()),
        "a cache entry is archived, not deleted"
    );
}

#[test]
fn a_duplicate_surface_snapshot_is_reported_and_never_a_candidate() {
    let root = TempRoot::new("retention-surface");
    root.write("surface_snapshot.json", "{\"same\":1}");
    root.write("surface_desk_snapshot.json", "{\"same\":1}");
    let plan = build_plan(root.path(), &root.join("archive"), params()).expect("plan");
    let section = rule(&plan, RULE_SURFACE_DUP);
    assert!(section.candidates.is_empty());
    assert_eq!(section.notes.len(), 1);
    assert!(
        section.notes[0].contains("byte-identical"),
        "{:?}",
        section.notes
    );

    root.write("surface_desk_snapshot.json", "{\"same\":2,\"extra\":true}");
    let plan = build_plan(root.path(), &root.join("archive"), params()).expect("plan");
    let section = rule(&plan, RULE_SURFACE_DUP);
    assert!(section.candidates.is_empty());
    assert!(
        section.notes[0].contains("differs from"),
        "{:?}",
        section.notes
    );
}

#[test]
fn two_runs_over_one_tree_produce_the_same_plan() {
    let root = sec_tree("ftd_d");
    root.write_at(
        "dart_analysis_cache/old.json",
        "{}",
        AS_OF_NS - 400 * DAY_NS,
    );
    let archive = root.join("archive");
    let first = build_plan(root.path(), &archive, params()).expect("plan");
    let second = build_plan(root.path(), &archive, params()).expect("plan");
    assert_eq!(
        serde_json::to_string_pretty(&first).expect("serialise"),
        serde_json::to_string_pretty(&second).expect("serialise")
    );

    let out = TempRoot::new("retention-out");
    let written = write_plan(&first, out.path()).expect("write");
    assert_eq!(
        written.file_name().and_then(|n| n.to_str()),
        Some(REPORT_FILE)
    );
    let text = std::fs::read_to_string(&written).expect("read");
    assert!(text.contains("\"schema_version\": \"retention_plan.v1\""));
}

#[test]
fn the_default_archive_root_is_the_sibling_legacy_json_tree() {
    let root = default_archive_root(Path::new("data/observe")).expect("derive");
    let rendered = root.to_string_lossy().replace('\\', "/");
    assert_eq!(rendered, "data/archive/legacy_json");
}

#[test]
fn apply_refuses_without_a_well_formed_approval() {
    let root = sec_tree("ftd_d");
    let archive = root.join("archive");
    let plan = build_plan(root.path(), &archive, params()).expect("plan");
    let before = list_files(root.path());

    let missing = read_approval(&root.join("nope.txt")).expect_err("a missing file is a refusal");
    assert!(matches!(missing, MigrateError::ApprovalRefused { .. }));

    for (name, body) in [
        ("empty.txt", ""),
        ("wrong_phrase.txt", "APPROVED BY OWNER 2026-09-21"),
        ("no_date.txt", "APPROVED-BY-OWNER"),
        ("bad_date.txt", "APPROVED-BY-OWNER 21-09-2026"),
        ("impossible_date.txt", "APPROVED-BY-OWNER 2026-02-30"),
        (
            "extra_line.txt",
            "APPROVED-BY-OWNER 2026-09-21\nand also delete everything else",
        ),
    ] {
        let path = root.write(name, body);
        let err = read_approval(&path)
            .err()
            .unwrap_or_else(|| panic!("{name} must be refused, it was accepted"));
        assert!(
            matches!(err, MigrateError::ApprovalRefused { .. }),
            "{name}: {err}"
        );
    }

    assert_eq!(
        list_files(root.path()).len(),
        before.len() + 6,
        "only the approval fixtures were added; nothing was deleted"
    );
    // The plan itself is still executable input — it was never consumed.
    assert_eq!(plan.total_candidates, 2);
}

#[test]
fn apply_with_an_owner_approval_deletes_generations_and_archives_caches() {
    let root = sec_tree("ftd_d");
    root.write_at(
        "dart_analysis_cache/old.json",
        "{\"d\":1}",
        AS_OF_NS - 400 * DAY_NS,
    );
    let stale_tmp = root.write("tmpstale.tmp", "half-written");
    set_mtime(&stale_tmp, AS_OF_NS - 10 * DAY_NS);
    let archive = root.join("archive");

    let plan = build_plan(root.path(), &archive, params()).expect("plan");
    assert_eq!(
        plan.total_candidates, 4,
        "two generations, one cache, one tmp"
    );

    let approval_path = root.write("approval.txt", "APPROVED-BY-OWNER 2026-09-21\n");
    let approval = read_approval(&approval_path).expect("a well-formed token is accepted");
    assert_eq!(approval.date.to_string(), "2026-09-21");

    let applied = apply_plan(&plan, root.path(), &archive, &approval).expect("apply");
    assert_eq!(applied.applied.len(), 4);
    assert_eq!(applied.bytes, plan.total_bytes);

    assert!(!root.join("sec_ftd/generations/ftd_a").exists());
    assert!(!root.join("sec_ftd/generations/ftd_b").exists());
    assert!(
        root.join("sec_ftd/generations/ftd_c/index.sqlite").exists(),
        "a protected generation survives an apply"
    );
    assert!(!root.join("dart_analysis_cache/old.json").exists());
    assert!(
        archive
            .join("dart_analysis_cache")
            .join("old.json")
            .exists(),
        "an archive move is a move, not a delete: {:?}",
        list_files(&archive)
    );
    assert!(archive.join("orphan_tmp").join("tmpstale.tmp").exists());

    // The plan no longer describes the tree, so replaying it is refused rather
    // than half-executed.
    let err = apply_plan(&plan, root.path(), &archive, &approval)
        .expect_err("a stale plan must not be replayed");
    assert!(err.to_string().contains("no longer on disk"), "{err}");
}

#[test]
fn the_binary_refuses_apply_without_an_approval_file() {
    let root = sec_tree("ftd_d");
    let out = TempRoot::new("retention-bin-out");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_stock-migrate"))
        .args([
            "retention",
            "--observe-root",
            &root.path().to_string_lossy(),
            "--out",
            &out.path().to_string_lossy(),
            "--as-of",
            "2026-09-21T00:00:00Z",
            "--apply",
        ])
        .output()
        .expect("run the binary");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--approval-file"), "{stderr}");
    assert!(
        root.join("sec_ftd/generations/ftd_a/index.sqlite").exists(),
        "a refused apply touches nothing"
    );
    assert!(
        out.join(REPORT_FILE).exists(),
        "the plan is still written — refusing to apply is not refusing to report"
    );
}

#[test]
fn the_binary_writes_a_plan_on_a_dry_run() {
    let root = sec_tree("ftd_d");
    let out = TempRoot::new("retention-bin-dry");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_stock-migrate"))
        .args([
            "retention",
            "--observe-root",
            &root.path().to_string_lossy(),
            "--out",
            &out.path().to_string_lossy(),
            "--as-of",
            "2026-09-21T00:00:00Z",
        ])
        .output()
        .expect("run the binary");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::fs::read_to_string(out.join(REPORT_FILE)).expect("plan on disk");
    assert!(text.contains("R1_SEC_GENERATION_KEEP_2"));
    assert!(root.join("sec_ftd/generations/ftd_a/index.sqlite").exists());
}
