//! Golden: the public surface of this crate, pinned.
//!
//! One rule carries the whole identity contract — **only the master mints**
//! (GPT-PROPOSAL-0003 §1: *"Opaque ids should be minted only by the
//! symbol-master ingestion/registry owner … Otherwise two processes can assign
//! different permanent ids to the same security"*). That rule is not enforced
//! by any runtime check; it is enforced by what is reachable from outside the
//! crate. So the reachable set is a golden, read straight out of the sources,
//! and widening it has to be a deliberate edit here rather than a `pub` someone
//! added in passing.
//!
//! A `trybuild` compile-fail case would state it more directly and is
//! deliberately not used: it is a new dependency for one assertion, and the
//! question "what can an outside crate call" is answerable from the text.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn src_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn read(file: &str) -> String {
    let path = src_dir().join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

fn source_files() -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(src_dir())
        .expect("src is readable")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .to_string()
        })
        .filter(|name| name.ends_with(".rs"))
        .collect();
    files.sort();
    files
}

/// Every `pub fn` name declared in `file`, in source order.
///
/// `pub(crate) fn` is deliberately **not** matched: the space after `pub` is
/// what tells the two apart, and that is exactly the distinction under test.
fn public_fns(file: &str) -> Vec<String> {
    read(file)
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let rest = line
                .strip_prefix("pub fn ")
                .or_else(|| line.strip_prefix("pub const fn "))?;
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

/// The crate's whole public function surface, file by file.
///
/// Adding an entry point is fine; adding it **silently** is not. A new name
/// fails here and the author has to say, in this list, that an outside crate
/// may now call it.
#[test]
fn the_public_function_surface_is_pinned() {
    let expected: BTreeMap<&str, Vec<&str>> = BTreeMap::from([
        (
            "arrow_io.rs",
            vec![
                "partition",
                "to_batch",
                "from_batch",
                "commit",
                "current_generation",
                "read",
                "committed_periods",
                "load_master",
                "load_committed_cached",
                "cached_loads",
                "load_committed",
            ],
        ),
        // The instrument-class vocabulary: a stock scan asks `is_stock` of a
        // stated class only.
        ("class.rs", vec!["is_stock"]),
        ("error.rs", vec!["code", "field"]),
        (
            "event.rs",
            vec![
                "record_kind",
                "requires_supersedes",
                "closes_window",
                "record_kind",
                "namespace",
                "value",
                "venue",
                "class",
                "security_scheme",
                "from_wire",
                "new",
                "event_id",
                "revision",
                "kind",
                "record_kind",
                "instrument",
                "provider_id",
                "alias",
                "valid_from_ns",
                "valid_to_ns",
                "source_id",
                "source_revision",
                "pit",
                "supersedes",
                "lineage",
                "is_valid_at",
                "to_wire",
                "ledger_key",
            ],
        ),
        (
            "id.rs",
            vec![
                "parse",
                "as_str",
                "market",
                "sequence",
                "to_instrument_id",
                "into_instrument_id",
            ],
        ),
        // `code`/`from_code` are the `symbol_enum!` template, not items of
        // `lib.rs`; they become the public surface of every enum the macro
        // declares, which the per-file lists below already cover.
        ("lib.rs", vec!["code", "from_code", "id_scheme_marker"]),
        (
            "master.rs",
            vec![
                "instrument",
                "provider_id",
                "alias",
                "venue",
                "symbol",
                "valid_from_ns",
                "valid_to_ns",
                "event_id",
                "revision",
                "is_valid_at",
                "new",
                "replay",
                "append",
                "mint",
                "highest_issued",
                "events",
                "mints",
                "is_superseded",
                "records",
                "listings_of",
                "issuer_instruments",
                "security_instruments",
                "instrument_classes",
                "instruments_of_class",
                "venue_symbol_at",
            ],
        ),
        (
            "resolver.rs",
            vec![
                "at_venue",
                "any_venue",
                "code",
                "instrument",
                "listing",
                "alias",
                "reason",
            ],
        ),
        // The listing state as known at an instant (T4.6, 2026-10-18): a read of the ledger,
        // no id is issued here.
        (
            "state.rs",
            vec![
                "code",
                "is_closed",
                "window",
                "evidence",
                "reason",
                "ends_listing",
                "listings_known_at",
                "state",
            ],
        ),
        ("venue.rs", vec!["market", "from_universe_code"]),
    ]);

    let files = source_files();
    assert_eq!(
        files,
        expected
            .keys()
            .map(|name| (*name).to_string())
            .collect::<Vec<_>>(),
        "a new module changes the public surface; list it here"
    );
    for (file, want) in &expected {
        assert_eq!(
            &public_fns(file),
            &want
                .iter()
                .map(|name| (*name).to_string())
                .collect::<Vec<_>>(),
            "{file}: the public function list moved"
        );
    }
}

/// The one rule that matters: outside this crate there is **no** way to turn a
/// number into an id.
///
/// `CanonicalId::mint(market, sequence)` would be exactly that capability, so
/// it is `pub(crate)`. What is left to an outside caller is
/// `CanonicalId::parse` (restores an id that was already issued, and refuses
/// anything that is not the canonical shape) and `SymbolMaster::mint` (the
/// single issuer, which owns the per-market counter and records why).
#[test]
fn only_the_master_can_issue_an_id() {
    let id_rs = read("id.rs");
    assert!(
        id_rs.contains("pub(crate) fn mint(market: MarketId, sequence: u32)"),
        "the numeric constructor must stay crate-private"
    );
    assert!(
        !public_fns("id.rs").contains(&"mint".to_string()),
        "CanonicalId::mint must not be in the public surface"
    );
    // The counter reading is crate-private for the same reason: published
    // beside a numeric constructor it would reassemble the allocator.
    let master_rs = read("master.rs");
    assert!(
        master_rs.contains("pub(crate) fn next_sequence(&self, market: MarketId) -> u32"),
        "the raw counter must stay crate-private"
    );
    assert!(!public_fns("master.rs").contains(&"next_sequence".to_string()));

    // Exactly one public `mint`, and it is the master's.
    let issuers: Vec<&str> = source_files()
        .iter()
        .filter(|file| public_fns(file).contains(&"mint".to_string()))
        .map(|file| match file.as_str() {
            "master.rs" => "master.rs",
            other => panic!("{other} exposes a public `mint`"),
        })
        .collect();
    assert_eq!(issuers, vec!["master.rs"]);
    // The issuer takes `&mut self`: it is the counter's owner, not a helper
    // that formats a number someone else chose.
    let mint_at = master_rs
        .find("pub fn mint(")
        .expect("the master declares the public issuer");
    assert!(
        master_rs[mint_at..].contains("&mut self"),
        "the public issuer has to own the counter"
    );

    // Nothing is hidden from the documented surface either: a `#[doc(hidden)]`
    // entry point is reachable but unreviewed, which is the same hole with the
    // sign flipped.
    for file in source_files() {
        assert!(
            !read(&file).contains("doc(hidden)"),
            "{file}: the public surface is the documented surface"
        );
    }
}
