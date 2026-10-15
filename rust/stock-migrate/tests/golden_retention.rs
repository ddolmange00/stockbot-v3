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
    ApplyRequest, ApplyStop, ApprovalToken, CandidateAction, DAY_NS, JOURNAL_FILE, REPORT_FILE,
    RULE_DART_TTL, RULE_ORPHAN_TMP, RULE_SEC_GENERATIONS, RULE_SURFACE_DUP, RetentionParams,
    RetentionPlan, apply_plan, apply_plan_with, build_plan, default_archive_root, read_approval,
    resume_apply, write_plan,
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

/// A tree with all four candidate kinds, plus the plan, approval and roots an
/// apply needs. Returned together because every apply test needs all of them.
struct ApplyFixture {
    root: TempRoot,
    out: TempRoot,
    archive: std::path::PathBuf,
    plan: RetentionPlan,
    plan_path: std::path::PathBuf,
    approval: ApprovalToken,
}

impl ApplyFixture {
    /// Two generations (R1 delete), one cache entry and one temp file
    /// (R2/R3 archive moves) — four candidates in a fixed order.
    fn new(tag: &str) -> ApplyFixture {
        let root = sec_tree(tag);
        root.write_at(
            "dart_analysis_cache/old.json",
            "{\"d\":1}",
            AS_OF_NS - 400 * DAY_NS,
        );
        let stale_tmp = root.write("tmpstale.tmp", "half-written");
        set_mtime(&stale_tmp, AS_OF_NS - 10 * DAY_NS);
        let out = TempRoot::new("retention-apply-out");
        let archive = root.join("archive");
        let plan = build_plan(root.path(), &archive, params()).expect("plan");
        let plan_path = write_plan(&plan, out.path()).expect("write plan");
        let approval_path = root.write("approval.txt", "APPROVED-BY-OWNER 2026-09-21\n");
        let approval = read_approval(&approval_path).expect("a well-formed token is accepted");
        ApplyFixture {
            root,
            out,
            archive,
            plan,
            plan_path,
            approval,
        }
    }

    fn request(&self) -> ApplyRequest<'_> {
        ApplyRequest {
            plan: &self.plan,
            plan_path: &self.plan_path,
            observe_root: self.root.path(),
            archive_root: &self.archive,
            approval: &self.approval,
            out_dir: self.out.path(),
        }
    }

    /// Every source path the plan proposes to remove or move.
    fn sources(&self) -> Vec<std::path::PathBuf> {
        self.plan
            .rules
            .iter()
            .flat_map(|rule| rule.candidates.iter())
            .map(|candidate| self.root.join(&candidate.path))
            .collect()
    }

    fn all_sources_present(&self) -> bool {
        self.sources().iter().all(|path| path.exists())
    }

    fn journal(&self) -> std::path::PathBuf {
        self.out.join(JOURNAL_FILE)
    }
}

#[test]
fn apply_with_an_owner_approval_deletes_generations_and_archives_caches() {
    let fixture = ApplyFixture::new("ftd_d");
    assert_eq!(
        fixture.plan.total_candidates, 4,
        "two generations, one cache, one tmp"
    );
    assert_eq!(fixture.approval.date.to_string(), "2026-09-21");
    assert!(
        fixture
            .plan
            .rules
            .iter()
            .flat_map(|rule| rule.candidates.iter())
            .all(|candidate| candidate.sha256.len() == 64),
        "every candidate carries a content digest, directories included"
    );

    let applied = apply_plan(&fixture.request()).expect("apply");
    assert_eq!(applied.applied.len(), 4);
    assert_eq!(applied.resumed, 0);
    assert_eq!(applied.bytes, fixture.plan.total_bytes);

    assert!(!fixture.root.join("sec_ftd/generations/ftd_a").exists());
    assert!(!fixture.root.join("sec_ftd/generations/ftd_b").exists());
    assert!(
        fixture
            .root
            .join("sec_ftd/generations/ftd_c/index.sqlite")
            .exists(),
        "a protected generation survives an apply"
    );
    assert!(!fixture.root.join("dart_analysis_cache/old.json").exists());
    assert!(
        fixture
            .archive
            .join("dart_analysis_cache")
            .join("old.json")
            .exists(),
        "an archive move is a move, not a delete: {:?}",
        list_files(&fixture.archive)
    );
    assert!(
        fixture
            .archive
            .join("orphan_tmp")
            .join("tmpstale.tmp")
            .exists()
    );

    // The journal accounts for every candidate twice plus its two bookends.
    let journal = std::fs::read_to_string(fixture.journal()).expect("journal on disk");
    let lines: Vec<&str> = journal.lines().collect();
    assert_eq!(lines.len(), 2 + 4 * 2);
    assert!(lines[0].contains("\"event\":\"begin\""));
    assert!(lines[1].contains("\"event\":\"planned\""));
    assert!(lines[2].contains("\"event\":\"done\""));
    assert!(lines[lines.len() - 1].contains("\"event\":\"complete\""));

    // The plan no longer describes the tree, so replaying it is refused whole.
    let err = apply_plan(&fixture.request()).expect_err("a stale plan must not be replayed");
    assert!(err.to_string().contains("not on disk"), "{err}");
}

#[test]
fn later_archive_collision_leaves_every_source_untouched() {
    let fixture = ApplyFixture::new("ftd_d");
    // Occupy the archive destination of the *last* candidate in plan order.
    let occupied = fixture.archive.join("orphan_tmp").join("tmpstale.tmp");
    std::fs::create_dir_all(occupied.parent().expect("parent")).expect("mkdir");
    std::fs::write(&occupied, "something already here").expect("write");

    let err = apply_plan(&fixture.request()).expect_err("a collision must refuse the whole plan");
    let MigrateError::PreflightFailed { failures } = &err else {
        panic!("expected a preflight refusal, got {err}");
    };
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("already exists"), "{failures:?}");
    assert!(
        fixture.all_sources_present(),
        "the earlier candidates must not have been deleted first"
    );
    assert!(
        !fixture.journal().exists() || {
            let text = std::fs::read_to_string(fixture.journal()).expect("journal");
            !text.contains("\"event\":\"planned\"")
        },
        "no candidate may be announced when preflight refused"
    );
}

#[test]
fn an_identical_file_already_in_the_archive_is_still_a_collision() {
    let fixture = ApplyFixture::new("ftd_d");
    let occupied = fixture.archive.join("orphan_tmp").join("tmpstale.tmp");
    std::fs::create_dir_all(occupied.parent().expect("parent")).expect("mkdir");
    std::fs::write(&occupied, "half-written").expect("write the same bytes");

    let err = apply_plan(&fixture.request()).expect_err("identical bytes are not permission");
    assert!(err.to_string().contains("not a shortcut"), "{err}");
    assert!(fixture.all_sources_present());
}

#[test]
fn later_missing_source_leaves_every_source_untouched() {
    let fixture = ApplyFixture::new("ftd_d");
    // Remove the last candidate's source behind the plan's back.
    std::fs::remove_file(fixture.root.join("tmpstale.tmp")).expect("remove");
    let remaining: Vec<std::path::PathBuf> = fixture
        .sources()
        .into_iter()
        .filter(|path| path.file_name().and_then(|n| n.to_str()) != Some("tmpstale.tmp"))
        .collect();

    let err = apply_plan(&fixture.request()).expect_err("a missing source refuses the plan");
    assert!(err.to_string().contains("not on disk"), "{err}");
    assert!(
        remaining.iter().all(|path| path.exists()),
        "the three candidates that were still there must be untouched"
    );
}

#[test]
fn a_changed_candidate_is_refused_before_any_mutation() {
    /// A tamper case: what it is called, and how it changes the tree behind the
    /// plan's back.
    type Tamper = (&'static str, fn(&ApplyFixture));
    let cases: [Tamper; 3] = [
        ("size", |fixture| {
            let path = fixture.root.join("dart_analysis_cache/old.json");
            std::fs::write(&path, "{\"d\":1,\"grew\":true}").expect("write");
            set_mtime(&path, AS_OF_NS - 400 * DAY_NS);
        }),
        ("content", |fixture| {
            let path = fixture.root.join("dart_analysis_cache/old.json");
            // Same length, same stamp, different bytes: only the digest sees it.
            std::fs::write(&path, "{\"d\":2}").expect("write");
            set_mtime(&path, AS_OF_NS - 400 * DAY_NS);
        }),
        ("mtime", |fixture| {
            set_mtime(
                &fixture.root.join("dart_analysis_cache/old.json"),
                AS_OF_NS - 399 * DAY_NS,
            );
        }),
    ];
    for (label, tamper) in cases {
        let fixture = ApplyFixture::new("ftd_d");
        tamper(&fixture);
        let err = apply_plan(&fixture.request())
            .err()
            .unwrap_or_else(|| panic!("{label}: a changed candidate must be refused"));
        let MigrateError::PreflightFailed { failures } = &err else {
            panic!("{label}: expected a preflight refusal, got {err}");
        };
        assert!(
            failures
                .iter()
                .any(|reason| reason.contains("changed since the plan was built")),
            "{label}: {failures:?}"
        );
        assert!(
            fixture.all_sources_present(),
            "{label}: a refused apply mutates nothing"
        );
        assert!(
            !fixture.journal().exists()
                || !std::fs::read_to_string(fixture.journal())
                    .expect("journal")
                    .contains("\"event\":\"planned\""),
            "{label}: no candidate may be announced"
        );
    }
}

#[test]
fn preflight_failure_lists_every_reason() {
    let fixture = ApplyFixture::new("ftd_d");
    // Three independent problems at once.
    std::fs::remove_file(fixture.root.join("tmpstale.tmp")).expect("remove");
    let changed = fixture.root.join("dart_analysis_cache/old.json");
    std::fs::write(&changed, "{\"d\":9}").expect("write");
    set_mtime(&changed, AS_OF_NS - 400 * DAY_NS);
    std::fs::remove_dir_all(fixture.root.join("sec_ftd/generations/ftd_a")).expect("remove");

    let err = apply_plan(&fixture.request()).expect_err("three problems refuse the plan");
    let MigrateError::PreflightFailed { failures } = &err else {
        panic!("expected a preflight refusal, got {err}");
    };
    assert_eq!(failures.len(), 3, "{failures:?}");
    let rendered = err.to_string();
    for needle in [
        "sec_ftd/generations/ftd_a",
        "dart_analysis_cache/old.json",
        "tmpstale.tmp",
        "sha256 changed",
    ] {
        assert!(
            rendered.contains(needle),
            "{needle} missing from:\n{rendered}"
        );
    }
    assert!(
        fixture
            .root
            .join("sec_ftd/generations/ftd_b/index.sqlite")
            .exists(),
        "the one healthy candidate is still on disk"
    );
}

#[test]
fn a_blocked_rule_refuses_the_apply_even_though_the_plan_was_written() {
    let root = sec_tree("ftd_d");
    root.write("sec_ftd/broken.json", "{ not json");
    let out = TempRoot::new("retention-blocked-out");
    let archive = root.join("archive");
    let plan = build_plan(root.path(), &archive, params()).expect("plan");
    let plan_path = write_plan(&plan, out.path()).expect("write plan");
    let approval_path = root.write("approval.txt", "APPROVED-BY-OWNER 2026-09-21");
    let approval = read_approval(&approval_path).expect("token");

    let err = apply_plan(&ApplyRequest {
        plan: &plan,
        plan_path: &plan_path,
        observe_root: root.path(),
        archive_root: &archive,
        approval: &approval,
        out_dir: out.path(),
    })
    .expect_err("a knowingly incomplete judgement is not a licence to delete");
    assert!(err.to_string().contains("could not judge"), "{err}");
}

#[test]
fn a_refused_preflight_creates_nothing_at_all() {
    let fixture = ApplyFixture::new("ftd_d");
    let before = list_files(fixture.out.path());
    std::fs::remove_file(fixture.root.join("tmpstale.tmp")).expect("remove");

    apply_plan(&fixture.request()).expect_err("a missing source refuses the plan");
    assert_eq!(
        list_files(fixture.out.path()),
        before,
        "the out directory must not gain a journal — or anything else — from a refused apply"
    );
    assert!(!fixture.journal().exists());

    // The same holds when the out directory does not exist yet: a refused apply
    // does not even create it.
    let fresh = TempRoot::new("retention-no-out");
    let missing_out = fresh.join("never_created");
    let err = apply_plan(&ApplyRequest {
        out_dir: &missing_out,
        ..fixture.request()
    })
    .expect_err("still refused");
    assert!(matches!(err, MigrateError::PreflightFailed { .. }), "{err}");
    assert!(
        !missing_out.exists(),
        "the --out directory was created anyway"
    );
}

#[test]
fn an_archive_parent_that_is_a_file_is_caught_before_any_mutation() {
    let fixture = ApplyFixture::new("ftd_d");
    // `archive_root/orphan_tmp` is a regular file, so `create_dir_all` for the
    // last candidate would fail — after the first three had been applied.
    std::fs::create_dir_all(&fixture.archive).expect("mkdir archive root");
    std::fs::write(fixture.archive.join("orphan_tmp"), "not a directory").expect("write");

    let err = apply_plan(&fixture.request()).expect_err("an unbuildable target path is refused");
    let MigrateError::PreflightFailed { failures } = &err else {
        panic!("expected a preflight refusal, got {err}");
    };
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("is a file, not a directory"),
        "{failures:?}"
    );
    assert!(
        fixture.all_sources_present(),
        "the three candidates before it must be untouched"
    );
    assert!(!fixture.journal().exists());
}

/// macOS keeps every temp path under `/var`, a symlink to `/private/var`; the
/// ancestor check must follow links the way `create_dir_all` does, or every
/// archive target on that platform is refused as "a file, not a directory".
#[cfg(unix)]
#[test]
fn a_symlinked_archive_ancestor_is_a_directory_not_a_blocker() {
    let fixture = ApplyFixture::new("ftd_d");
    let real = fixture.root.join("real_archive");
    std::fs::create_dir_all(&real).expect("mkdir real archive root");
    std::os::unix::fs::symlink(&real, &fixture.archive).expect("symlink archive root");

    let applied = apply_plan(&fixture.request()).expect("a linked archive root is buildable");
    assert_eq!(applied.applied.len(), 4);
    assert!(
        real.join("dart_analysis_cache").join("old.json").exists(),
        "the move lands behind the link: {:?}",
        list_files(&real)
    );
    assert!(real.join("orphan_tmp").join("tmpstale.tmp").exists());
}

/// GPT-AUTO-CHECK A-0075 / B-0078: a link that resolves to nothing (dangling)
/// or to itself (a loop) is not a free path. `fs::metadata` answers both with
/// an error, and `create_dir_all` fails on both during the apply — after the
/// earlier candidates are gone — so the whole-plan preflight must refuse them
/// before anything moves. A dangling link sitting at the destination itself is
/// an occupied destination, not an absent one.
#[cfg(unix)]
#[test]
fn a_dangling_or_looping_archive_ancestor_is_refused_before_any_mutation() {
    let dangling = |fixture: &ApplyFixture| {
        std::fs::create_dir_all(&fixture.archive).expect("mkdir archive root");
        std::os::unix::fs::symlink(
            fixture.root.join("nowhere"),
            fixture.archive.join("orphan_tmp"),
        )
        .expect("dangling link");
    };
    let looping = |fixture: &ApplyFixture| {
        std::fs::create_dir_all(&fixture.archive).expect("mkdir archive root");
        let link = fixture.archive.join("orphan_tmp");
        std::os::unix::fs::symlink(&link, &link).expect("self loop");
    };
    let dangling_root = |fixture: &ApplyFixture| {
        std::os::unix::fs::symlink(fixture.root.join("nowhere"), &fixture.archive)
            .expect("dangling archive root");
    };
    let dangling_target = |fixture: &ApplyFixture| {
        let parent = fixture.archive.join("orphan_tmp");
        std::fs::create_dir_all(&parent).expect("mkdir target parent");
        std::os::unix::fs::symlink(fixture.root.join("nowhere"), parent.join("tmpstale.tmp"))
            .expect("dangling destination");
    };
    type Arrange<'a> = &'a dyn Fn(&ApplyFixture);
    let cases: [(&str, Arrange<'_>); 4] = [
        ("dangling ancestor", &dangling),
        ("looping ancestor", &looping),
        ("dangling archive root", &dangling_root),
        ("dangling destination", &dangling_target),
    ];
    for (label, arrange) in cases {
        let fixture = ApplyFixture::new("ftd_d");
        arrange(&fixture);
        let err = apply_plan(&fixture.request()).expect_err(label);
        let MigrateError::PreflightFailed { failures } = &err else {
            panic!("{label}: expected a preflight refusal, got {err}");
        };
        assert!(!failures.is_empty(), "{label}");
        assert!(
            fixture.all_sources_present(),
            "{label}: every source must be untouched"
        );
        assert!(!fixture.journal().exists(), "{label}: no journal is begun");
    }
}

#[test]
fn applying_a_plan_that_is_not_the_document_on_disk_is_refused() {
    let fixture = ApplyFixture::new("ftd_d");
    // A second, different plan document: same tree, a knob that changes the
    // candidate set.
    let mut other_params = params();
    other_params.keep_generations = 3;
    let other_plan = build_plan(fixture.root.path(), &fixture.archive, other_params).expect("plan");
    let other_out = TempRoot::new("retention-other-plan");
    let other_path = write_plan(&other_plan, other_out.path()).expect("write");
    assert_ne!(
        other_plan.total_candidates, fixture.plan.total_candidates,
        "the two plans must really differ"
    );

    // Execute plan A while pointing the journal at document B.
    let err = apply_plan(&ApplyRequest {
        plan_path: &other_path,
        ..fixture.request()
    })
    .expect_err("the journal's digest must bind the plan actually being applied");
    let MigrateError::PreflightFailed { failures } = &err else {
        panic!("expected a preflight refusal, got {err}");
    };
    assert!(
        failures
            .iter()
            .any(|reason| reason.contains("does not hold the plan being applied")),
        "{failures:?}"
    );
    assert!(fixture.all_sources_present());
    assert!(!fixture.journal().exists());
}

#[test]
fn a_journal_with_two_begin_records_is_ambiguous_and_refused() {
    // An apply never appends a second `begin`: the journal of an earlier apply
    // is refused outright, even when the plan itself is applicable.
    let blocked = ApplyFixture::new("ftd_d");
    std::fs::create_dir_all(blocked.out.path()).expect("mkdir");
    std::fs::write(blocked.journal(), "").expect("leave a journal behind");
    let err = apply_plan(&blocked.request())
        .expect_err("an existing journal belongs to an earlier apply");
    let MigrateError::JournalInvalid { reason, .. } = &err else {
        panic!("expected a journal refusal, got {err}");
    };
    assert!(reason.contains("--resume"), "{reason}");
    assert!(
        blocked.all_sources_present(),
        "a refused apply mutates nothing"
    );

    // A journal assembled by hand is refused rather than silently resolved to
    // whichever plan its first `begin` names.
    let fixture = ApplyFixture::new("ftd_d");
    apply_plan_with(&fixture.request(), ApplyStop::AfterCandidate(0))
        .expect_err("the stop point ends the run");
    let text = std::fs::read_to_string(fixture.journal()).expect("journal");
    let begin = text.lines().next().expect("begin line").to_string();
    std::fs::write(fixture.journal(), format!("{text}{begin}\n")).expect("rewrite");

    let err = resume_apply(&fixture.journal(), &fixture.approval)
        .expect_err("two begin records name two plans");
    let MigrateError::JournalInvalid { reason, .. } = &err else {
        panic!("expected a journal refusal, got {err}");
    };
    assert!(reason.contains("ambiguous"), "{reason}");
    assert!(
        fixture.sources()[1].exists(),
        "a refused resume mutates nothing"
    );
}

#[test]
fn a_journal_whose_last_record_is_torn_is_refused() {
    let fixture = ApplyFixture::new("ftd_d");
    apply_plan_with(&fixture.request(), ApplyStop::AfterCandidate(0))
        .expect_err("the stop point ends the run");

    // Chop the trailing newline: the last record never finished being written.
    let text = std::fs::read_to_string(fixture.journal()).expect("journal");
    let torn = text.trim_end_matches('\n');
    std::fs::write(fixture.journal(), torn).expect("rewrite");

    let err = resume_apply(&fixture.journal(), &fixture.approval)
        .expect_err("a torn tail is not a record");
    let MigrateError::JournalInvalid { reason, .. } = &err else {
        panic!("expected a journal refusal, got {err}");
    };
    assert!(reason.contains("torn"), "{reason}");
    assert!(fixture.sources()[1].exists());

    // Restoring the terminator makes it a record again.
    std::fs::write(fixture.journal(), format!("{torn}\n")).expect("rewrite");
    let resumed = resume_apply(&fixture.journal(), &fixture.approval).expect("resume");
    assert_eq!(resumed.applied.len(), 4);
}

#[test]
fn a_resumed_apply_skips_done_and_finishes_the_rest() {
    let fixture = ApplyFixture::new("ftd_d");
    let sources = fixture.sources();

    // Crash after the second candidate has been applied and journalled.
    let err = apply_plan_with(&fixture.request(), ApplyStop::AfterCandidate(1))
        .expect_err("the stop point ends the run");
    assert!(
        matches!(err, MigrateError::ApplyStopped { index: 1 }),
        "{err}"
    );
    assert!(!sources[0].exists() && !sources[1].exists());
    assert!(
        sources[2].exists() && sources[3].exists(),
        "the rest of the plan is untouched"
    );

    let resumed = resume_apply(&fixture.journal(), &fixture.approval).expect("resume");
    assert_eq!(resumed.applied.len(), 4, "every candidate is accounted for");
    assert_eq!(resumed.resumed, 2, "the first two were already done");
    assert!(
        resumed.applied[0].already_done && resumed.applied[1].already_done,
        "a resumed entry says so instead of claiming fresh work"
    );
    assert!(!resumed.applied[2].already_done && !resumed.applied[3].already_done);
    assert!(
        sources.iter().all(|path| !path.exists()),
        "the plan is finished"
    );
    assert!(
        fixture
            .archive
            .join("orphan_tmp")
            .join("tmpstale.tmp")
            .exists()
    );

    let journal = std::fs::read_to_string(fixture.journal()).expect("journal");
    assert_eq!(
        journal.matches("\"event\":\"done\"").count(),
        4,
        "each candidate is confirmed exactly once across both runs"
    );
    assert_eq!(journal.matches("\"event\":\"begin\"").count(), 1);
}

#[test]
fn a_resume_reconciles_a_candidate_that_was_announced_but_never_confirmed() {
    let fixture = ApplyFixture::new("ftd_d");
    let sources = fixture.sources();
    apply_plan_with(&fixture.request(), ApplyStop::AfterCandidate(0))
        .expect_err("the stop point ends the run");

    // Simulate the narrower crash: the mutation landed, the `done` line did not.
    let journal = std::fs::read_to_string(fixture.journal()).expect("journal");
    let truncated: Vec<&str> = journal
        .lines()
        .filter(|line| !line.contains("\"event\":\"done\""))
        .collect();
    std::fs::write(fixture.journal(), format!("{}\n", truncated.join("\n"))).expect("rewrite");
    assert!(!sources[0].exists(), "the first candidate really is gone");

    let resumed = resume_apply(&fixture.journal(), &fixture.approval).expect("resume");
    assert_eq!(
        resumed.resumed, 1,
        "the unconfirmed candidate is settled as done"
    );
    assert_eq!(resumed.applied.len(), 4);
    assert!(sources.iter().all(|path| !path.exists()));
}

#[test]
fn a_resume_refuses_a_different_approval_or_an_edited_plan() {
    let fixture = ApplyFixture::new("ftd_d");
    apply_plan_with(&fixture.request(), ApplyStop::AfterCandidate(0))
        .expect_err("the stop point ends the run");

    let other_path = fixture
        .root
        .write("approval2.txt", "APPROVED-BY-OWNER 2026-09-22");
    let other = read_approval(&other_path).expect("token");
    let err =
        resume_apply(&fixture.journal(), &other).expect_err("a different approval is refused");
    assert!(matches!(err, MigrateError::ApprovalRefused { .. }), "{err}");

    let mut text = std::fs::read_to_string(&fixture.plan_path).expect("plan");
    text.push(' ');
    std::fs::write(&fixture.plan_path, text).expect("edit the plan");
    let err =
        resume_apply(&fixture.journal(), &fixture.approval).expect_err("an edited plan is refused");
    assert!(matches!(err, MigrateError::JournalInvalid { .. }), "{err}");
    assert!(
        fixture.sources()[1].exists(),
        "a refused resume mutates nothing"
    );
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

/// `plan` with its `index`-th candidate (in plan order) renamed `path`.
fn with_candidate_path(plan: &RetentionPlan, index: usize, path: &str) -> RetentionPlan {
    let mut plan = plan.clone();
    let candidate = plan
        .rules
        .iter_mut()
        .flat_map(|rule| rule.candidates.iter_mut())
        .nth(index)
        .expect("candidate");
    candidate.path = path.to_string();
    plan
}

/// 8th audit part B (LOW): a plan path that could leave its root — `..`, absolute, a
/// drive, a `\`, an empty or `.` segment — is refused by the preflight before it is
/// joined onto the root, and nothing inside or outside the root is touched.
#[test]
fn a_plan_path_that_leaves_its_root_is_refused_by_the_preflight() {
    let fixture = ApplyFixture::new("ftd_d");
    let outside = TempRoot::new("retention-outside");
    let victim = outside.write("victim.txt", "keep me");
    for bad in [
        "../victim.txt",
        "sec_ftd/../../victim.txt",
        "/etc/passwd",
        "C:/Windows/win.ini",
        "sec_ftd\\generations",
        "",
        "./tmpstale.tmp",
        "sec_ftd//generations",
    ] {
        let plan = with_candidate_path(&fixture.plan, 0, bad);
        let out = TempRoot::new("retention-escape-out");
        let plan_path = write_plan(&plan, out.path()).expect("write plan");
        let err = apply_plan(&ApplyRequest {
            plan: &plan,
            plan_path: &plan_path,
            out_dir: out.path(),
            ..fixture.request()
        })
        .expect_err("a path that leaves its root refuses the plan");
        let MigrateError::PreflightFailed { failures } = &err else {
            panic!("{bad:?}: expected a preflight refusal, got {err}");
        };
        assert!(
            failures
                .iter()
                .any(|failure| failure.contains("the candidate path")),
            "{bad:?}: {failures:?}"
        );
        assert!(
            !out.join(JOURNAL_FILE).exists(),
            "{bad:?}: no journal is begun"
        );
        assert!(
            victim.exists(),
            "{bad:?}: nothing outside the root is touched"
        );
    }
    // An archive target is judged the same way.
    let mut plan = fixture.plan.clone();
    let moved = plan
        .rules
        .iter_mut()
        .flat_map(|rule| rule.candidates.iter_mut())
        .find(|candidate| candidate.action == CandidateAction::ArchiveMove)
        .expect("an archive move");
    moved.archive_target = Some("../outside/x.json".to_string());
    let out = TempRoot::new("retention-escape-target");
    let plan_path = write_plan(&plan, out.path()).expect("write plan");
    let err = apply_plan(&ApplyRequest {
        plan: &plan,
        plan_path: &plan_path,
        out_dir: out.path(),
        ..fixture.request()
    })
    .expect_err("a target that leaves the archive root refuses the plan");
    assert!(err.to_string().contains("the archive target"), "{err}");
    assert!(
        fixture.all_sources_present(),
        "a refused apply mutates nothing"
    );
}

/// 8th audit part B (LOW): `--resume` reloads the plan the journal names and joins its
/// paths onto the root to settle an unconfirmed candidate; a plan whose path could leave
/// the root is refused before that, even when the journal's digest binds it.
#[test]
fn a_resume_refuses_a_plan_path_that_leaves_its_root_before_settling_anything() {
    let fixture = ApplyFixture::new("ftd_d");
    apply_plan_with(&fixture.request(), ApplyStop::AfterCandidate(0))
        .expect_err("the stop point ends the run");
    let outside = TempRoot::new("retention-resume-outside");
    let victim = outside.write("victim.txt", "keep me");
    // The plan document rewritten with an escaping path, and the journal's digest
    // rewritten to bind it: only the path rule stands between it and the root.
    let old_digest = stock_migrate::bytes_sha256(&std::fs::read(&fixture.plan_path).expect("plan"));
    let tampered = with_candidate_path(&fixture.plan, 1, "../../victim.txt");
    write_plan(&tampered, fixture.out.path()).expect("rewrite plan");
    let new_digest = stock_migrate::bytes_sha256(&std::fs::read(&fixture.plan_path).expect("plan"));
    let journal = std::fs::read_to_string(fixture.journal()).expect("journal");
    assert!(
        journal.contains(&old_digest),
        "the journal binds the plan by digest"
    );
    std::fs::write(fixture.journal(), journal.replace(&old_digest, &new_digest)).expect("rewrite");

    let err = resume_apply(&fixture.journal(), &fixture.approval)
        .expect_err("an escaping path refuses the resume");
    let MigrateError::PreflightFailed { failures } = &err else {
        panic!("expected a preflight refusal, got {err}");
    };
    assert!(
        failures
            .iter()
            .any(|failure| failure.contains("../../victim.txt")),
        "{failures:?}"
    );
    assert!(victim.exists());
    assert!(
        fixture.sources().iter().skip(1).all(|path| path.exists()),
        "the rest of the plan is untouched"
    );
}
