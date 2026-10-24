//! Golden: every strategy package under `strategies/packages/` recompiles to the fingerprint and
//! package hash recorded for it (FIX-1025 C6(b) acceptance). The record
//! (`fixtures/package_fingerprints.v1.txt`) was written by the build before the score tables were
//! versioned (`playbook::score::ScoreTables`): a package that pins no table version reads the
//! frozen `V1` tables, and its fingerprint axis spells the same rule tokens, so a stored package
//! still verifies at boot (`registry/store.rs` `load_active`, `lower.rs` `load_spkg`). A drift
//! here is the failure — never a record to regenerate under a new build.
//!
//! The thirteen packages the install's registry stores (`runtime.sqlite` `package_record`, read
//! 2026-10-25 with `?mode=ro`) are asserted to the stored values as well.
//!
//! `STOCK_STRATEGY_RECORD_FINGERPRINTS=1` writes the record — only on the build before a table
//! version, to make it.

use std::fs;
use std::path::{Path, PathBuf};

use stock_strategy::ir::CompileContext;
use stock_strategy::playbook::score::{SCORE_RULE, SCORE_RULE_V2, ScoreTables};
use stock_strategy::playbook::story::{STORY_RULE, STORY_RULE_V2};
use stock_strategy::{COMPILER_VERSION, ENGINE_VERSION, compile};

const RECORD: &str = "tests/fixtures/package_fingerprints.v1.txt";

/// `(strategy@version, fingerprint)` the install's registry stores (2026-10-25).
const STORED: [(&str, &str); 13] = [
    (
        "HUMAN_MANUAL@1.0.0",
        "d7834d29703f57a521efa4a7b52c773a21d806cf673c00de35e7a8502a9a852d",
    ),
    (
        "S03S_SWING_PULLBACK_BUY@1.4.0",
        "9eb4b7c8b30696d517fce4e051315c748c6d162ff6de074e3c4ff707fab881ee",
    ),
    (
        "S04_SWING_BREAKOUT@1.8.0",
        "a9c0509212739c966bdb97ff093bfdd03fc849796d37b6150ba64a3477e56654",
    ),
    (
        "S04_SWING_RETEST@1.3.0",
        "375dc05be76c76ae04a0293ec524c4ab19087c89f5c58901c32da42f3278c67b",
    ),
    (
        "S06_SWING_TREND_FOLLOW@1.4.0",
        "7583cd21bb605da53952b251e59ca72ef60ccc021f09d13c4a0dc676f0d9b4b3",
    ),
    (
        "S07_EVENT_GAP_FILL@1.2.0",
        "e43daf3fed0ad4817364f8efecdbb2ad35b0a707c910536112ef09ed3d04a36b",
    ),
    (
        "S08_EVENT_CONTINUATION@1.2.0",
        "ea1f9fcfcdd76d09cb89aa3cd225b77d04fcd2dcbb617d716c18c784409aab86",
    ),
    (
        "S09_VALUE_PULLBACK_BUY@1.4.0",
        "86137b37495606c7911eb0852f93e87a152767f0d75e21069b6b71efce3f74ac",
    ),
    (
        "S10_WYCKOFF_SPRING@1.3.0",
        "52862dc760679f54cc0686d5b810b2836a13a0f6ecec1b34c3d7f289ea962a74",
    ),
    (
        "S11_INTRADAY_MOMENTUM@1.1.0",
        "9345f8e5d853b4f4a85c49502e60819c2013d7682f2b4f944f528849e288d6cb",
    ),
    (
        "S12_STRUCTURE_PULLBACK@1.1.0",
        "06a172494a482d0eac5cbfffdb75f256fefcebf552d1442ea28163a7580b0efc",
    ),
    (
        "S13_EARLY_UPTREND@1.0.0",
        "4593eabe9b8ccc2e2daf6684fafccee77bd4ddf82debb8ba7592f77729750494",
    ),
    (
        "S14_ADVERSE_ABSORB@1.0.0",
        "e3b8cd251afd869f9bfdc82def63fb5212660860cc72b9c82a663a2b968c2e9a",
    ),
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// One line per package file, sorted: `<strategy>@<version> <fingerprint> <package_hash>`, or
/// `<dir>/<version> ERR <code>` for a source the build refuses (kept, so the set is whole).
fn recompiled() -> Vec<String> {
    let context = CompileContext::builtin(COMPILER_VERSION, ENGINE_VERSION, 0)
        .expect("the builtin registries build");
    let packages = repo().join("strategies/packages");
    let mut lines = Vec::new();
    for strategy in fs::read_dir(&packages).expect("strategies/packages") {
        let strategy = strategy.expect("an entry").path();
        let Ok(versions) = fs::read_dir(&strategy) else {
            continue;
        };
        for version in versions {
            let file = version.expect("an entry").path().join("strategy.toml");
            let Ok(source) = fs::read_to_string(&file) else {
                continue;
            };
            let source = source.replace("\r\n", "\n");
            let name = file
                .strip_prefix(&packages)
                .expect("under the packages")
                .parent()
                .expect("a version dir")
                .to_string_lossy()
                .replace('\\', "/");
            lines.push(match compile(&source, &context) {
                Ok(compiled) => format!(
                    "{}@{} {} {}",
                    compiled.frozen.ir.identity.strategy_id,
                    compiled.frozen.ir.identity.version,
                    compiled.fingerprint,
                    compiled.package_hash
                ),
                Err(error) => format!("{name} ERR {}", error.code()),
            });
        }
    }
    lines.sort();
    lines
}

/// FIX-1025 C6(b): every package recompiles to its recorded fingerprint and package hash.
#[test]
fn every_package_recompiles_to_its_recorded_fingerprint() {
    let now = recompiled();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORD);
    if std::env::var_os("STOCK_STRATEGY_RECORD_FINGERPRINTS").is_some() {
        fs::write(&path, format!("{}\n", now.join("\n"))).expect("the record is written");
    }
    let recorded = fs::read_to_string(&path).expect("the record");
    let recorded: Vec<&str> = recorded.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(now.len(), recorded.len(), "the package set moved");
    for (now, recorded) in now.iter().zip(&recorded) {
        assert_eq!(now, recorded, "a package's fingerprint moved");
    }
}

/// The install's stored packages recompile to the fingerprints its registry holds.
#[test]
fn the_installed_packages_recompile_to_their_stored_fingerprints() {
    let now = recompiled();
    for (package, stored) in STORED {
        let line = now
            .iter()
            .find(|line| line.split(' ').next() == Some(package))
            .unwrap_or_else(|| panic!("{package} does not compile: {now:?}"));
        assert_eq!(
            line.split(' ').nth(1),
            Some(stored),
            "{package}: recompiled {line}"
        );
    }
}

/// `dir/version`'s source with `[scenario] score_policy_ref = "PLAYBOOK_SCORE_V2"` (LF).
fn pinned_v2(package: &str) -> (String, String) {
    let file = repo()
        .join("strategies/packages")
        .join(package)
        .join("strategy.toml");
    let source = fs::read_to_string(&file)
        .expect("the package")
        .replace("\r\n", "\n");
    let pinned = source.replacen(
        "[scenario]\n",
        "[scenario]\nscore_policy_ref = \"PLAYBOOK_SCORE_V2\"\n",
        1,
    );
    assert_ne!(pinned, source, "{package} has a [scenario] section");
    (source, pinned)
}

/// FIX-1025 C6(b): a playbook package that pins `PLAYBOOK_SCORE_V2` is another fingerprint —
/// its axis spells the V2 score and story rules and the pin — and reads the V2 tables; the same
/// source without the pin spells V1's rules and reads V1. The pin beside a factory other than
/// `SETUP_SCENARIO_FACTORY_V2` (S07's V1 factory) is refused.
#[test]
fn a_package_pinning_the_v2_tables_is_another_fingerprint() {
    let context = CompileContext::builtin(COMPILER_VERSION, ENGINE_VERSION, 0)
        .expect("the builtin registries build");
    let (source, pinned) = pinned_v2("S04_SWING_BREAKOUT/1.8.0");
    let base = compile(&source, &context).expect("S04 1.8.0 compiles");
    let v2 = compile(&pinned, &context)
        .unwrap_or_else(|error| panic!("the pinned copy compiles: {}", error.code()));
    assert_ne!(base.fingerprint, v2.fingerprint);
    assert_eq!(ScoreTables::of(&base.frozen.ir), ScoreTables::V1);
    assert_eq!(ScoreTables::of(&v2.frozen.ir), ScoreTables::V2);
    let base_axis = &base.abi.scenario_factory_version;
    let v2_axis = &v2.abi.scenario_factory_version;
    assert!(
        base_axis.contains(&format!("+{SCORE_RULE}+{STORY_RULE}")),
        "{base_axis}"
    );
    assert!(!base_axis.contains("PLAYBOOK_SCORE_V2"), "{base_axis}");
    assert!(
        v2_axis.ends_with(&format!(
            "+{SCORE_RULE_V2}+{STORY_RULE_V2}+PLAYBOOK_SCORE_V2@1.0.0"
        )),
        "{v2_axis}"
    );
    assert_eq!(
        v2.frozen
            .dependency_versions
            .get("policy:PLAYBOOK_SCORE_V2")
            .map(String::as_str),
        Some("1.0.0"),
        "{:?}",
        v2.frozen.dependency_versions
    );

    let (_, beside_v1) = pinned_v2("S07_EVENT_GAP_FILL/1.2.0");
    match compile(&beside_v1, &context) {
        Ok(_) => panic!("a score pin beside the V1 factory compiled"),
        Err(error) => assert_eq!(error.code(), "POLICY_INCOMPATIBLE", "{error}"),
    }
}
