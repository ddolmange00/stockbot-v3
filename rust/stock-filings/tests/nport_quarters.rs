//! The sec_nport year partitions moved into filing-quarter partitions with per-year parity, then
//! retired (`stock_filings::nport_quarters`) — on two real legacy partitions copied from the live
//! lake on 2026-10-15 (`tests/fixtures/sec_nport/legacy_years`: period=2022 = 51 rows, period=2023
//! = 220 rows, every row filed in 2026q2).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use stock_domain::canonical::RELATIONS_DATASET;
use stock_filings::nport_quarters::{filing_quarter, migrate, pending_years, read_record, retire};
use stock_lake::LakeError;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};

const NOW: i64 = 1_791_700_000_000_000_000;
const Y2022: &str = "source=sec_nport/period=2022";
const Y2023: &str = "source=sec_nport/period=2023";
const Q2: &str = "source=sec_nport/period=2026q2";

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A scratch canonical lake holding the two legacy partitions; removed on drop.
struct Lake(PathBuf);

impl Lake {
    fn new(tag: &str) -> Lake {
        let root = std::env::temp_dir()
            .join("stock-filings-tests")
            .join(format!(
                "{tag}-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
        let from =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sec_nport/legacy_years");
        copy_tree(&from, &root.join(RELATIONS_DATASET));
        Lake(root)
    }
}

impl Drop for Lake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("dir");
    for entry in std::fs::read_dir(from).expect("fixture") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

#[test]
fn a_filing_quarter_is_read_from_the_attrs_filing_date() {
    assert_eq!(
        filing_quarter(r#"{"accession":"x","filing_date":"2026-04-28","sub_type":"NPORT-P"}"#),
        Some((2026, 2))
    );
    assert_eq!(filing_quarter(r#"{"accession":"x"}"#), None);
    assert_eq!(filing_quarter(r#"{"filing_date":"28-XYZ-2026"}"#), None);
}

#[test]
fn the_years_move_into_their_filing_quarter_with_parity_then_retire() {
    let lake = Lake::new("nport-migrate");
    assert_eq!(pending_years(&lake.0).expect("pending"), [Y2022, Y2023]);

    // A dry run counts and writes nothing.
    let dry = migrate(&lake.0, NOW, true).expect("dry run");
    assert_eq!((dry.rows, dry.undated), (271, 0));
    assert_eq!(dry.quarters.get(Q2), Some(&(271, 0, None)));
    assert!(!lake.0.join(RELATIONS_DATASET).join(Q2).exists());
    assert_eq!(pending_years(&lake.0).expect("pending").len(), 2);

    let report = migrate(&lake.0, NOW, false).expect("migrate");
    assert_eq!(report.rows, 271);
    assert_eq!(report.quarters.get(Q2), Some(&(271, 0, Some(1))));
    assert_eq!(
        report.parity.values().copied().collect::<Vec<_>>(),
        [true, true]
    );
    assert!(report.amendments.is_empty());
    let moved = read_partition(&lake.0, RELATIONS_DATASET, Q2, Verify::Sha256).expect("2026q2");
    assert_eq!(moved.num_rows(), 271);
    let lineage = read_manifest_at(&lake.0, RELATIONS_DATASET, Q2, 1).expect("manifest");
    for revision in [
        "sec_nport:2026q2:077cc836a978a593",
        "nport_quarter_migration:v1:source=sec_nport/period=2022@gen1",
        "nport_quarter_migration:v1:source=sec_nport/period=2023@gen1",
    ] {
        assert!(
            lineage.source_revisions().iter().any(|r| r == revision),
            "{revision} not in {:?}",
            lineage.source_revisions()
        );
    }
    let record = read_record(&lake.0).expect("record");
    let line = &record.years["period=2022"];
    assert!(line.parity);
    assert_eq!((line.generation, line.rows, line.after_rows), (1, 51, 51));
    assert_eq!(line.before_content, line.after_content);
    assert_eq!(line.before_source_edge_ids, line.after_source_edge_ids);
    assert_eq!(line.targets.get(Q2), Some(&51));
    assert_eq!(record.years["period=2023"].targets.get(Q2), Some(&220));
    assert!(pending_years(&lake.0).expect("pending").is_empty());

    // Moved is moved: nothing pending, nothing committed again.
    let again = migrate(&lake.0, NOW + 1, false).expect("again");
    assert!(again.years.is_empty() && again.quarters.is_empty());

    let retired = retire(&lake.0, NOW + 2).expect("retire");
    for year in ["period=2022", "period=2023"] {
        let done = retired[year].clone().expect("retired");
        assert_eq!((done.generation, done.retired_at_ns), (1, NOW + 2));
    }
    for year in [Y2022, Y2023] {
        let err =
            read_partition(&lake.0, RELATIONS_DATASET, year, Verify::Sha256).expect_err("retired");
        assert!(matches!(err, LakeError::Retired { .. }), "{err}");
    }
    let record = read_record(&lake.0).expect("record");
    assert!(record.years.values().all(|line| line.retired.is_some()));
    assert!(pending_years(&lake.0).expect("pending").is_empty());
    let still = read_partition(&lake.0, RELATIONS_DATASET, Q2, Verify::Sha256).expect("2026q2");
    assert_eq!(still.num_rows(), 271);
}

#[test]
fn nothing_is_retired_before_the_parity_is_proven() {
    let lake = Lake::new("nport-retire-early");
    let err = retire(&lake.0, NOW).expect_err("not proven");
    assert!(err.starts_with("parity not proven"), "{err}");
    for year in [Y2022, Y2023] {
        read_partition(&lake.0, RELATIONS_DATASET, year, Verify::Sha256).expect("still live");
    }
}
