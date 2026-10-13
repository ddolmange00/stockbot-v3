//! Company reports in the lake (`company_report.v1`): sealed ids, append-only rows, the latest
//! report and the report of one bundle (the worker's reuse rule).

use std::path::PathBuf;

use serde_json::json;
use stock_analysis::report::contract::{CheckSummary, REPORT_SCHEMA, Report, Usage};
use stock_analysis::report::store::{self, report_row, seal};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!(
            "stock-analysis-report-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn lake(&self) -> PathBuf {
        self.0.join("data/lake/analysis")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn report(bundle_id: &str, as_of: &str, created_at: &str, model: &str) -> Report {
    seal(Report {
        schema: REPORT_SCHEMA.to_owned(),
        report_id: String::new(),
        market: "KR".to_owned(),
        symbol: "000001".to_owned(),
        name: "가상기업".to_owned(),
        as_of: as_of.to_owned(),
        bundle_id: bundle_id.to_owned(),
        model: model.to_owned(),
        prompt_revision: "p1".to_owned(),
        checker_revision: "c1".to_owned(),
        created_at: created_at.to_owned(),
        sections: Vec::new(),
        check: CheckSummary {
            status: "PASS".to_owned(),
            ..CheckSummary::default()
        },
        usage: Usage::default(),
        bundle: json!({"bundle_id": bundle_id}),
    })
}

const NOW: i64 = 1_760_000_000_000_000_000;

#[test]
fn stored_reports_are_found_by_latest_id_and_bundle() {
    let temp = Temp::new("put");
    let lake = temp.lake();
    let first = report("b1", "2026-10-12T06:00:00Z", "2026-10-12T07:00:00Z", "m");
    let second = report("b2", "2026-10-13T06:00:00Z", "2026-10-13T07:00:00Z", "m");
    assert_eq!(store::put(&lake, &first, NOW).unwrap().added, 1);
    assert_eq!(store::put(&lake, &second, NOW + 1).unwrap().added, 1);
    // The same report again adds nothing.
    assert_eq!(store::put(&lake, &first, NOW + 2).unwrap().added, 0);

    let latest = store::get(&lake, "KR", "000001", None)
        .unwrap()
        .expect("latest");
    assert_eq!(latest.report_id, second.report_id);
    assert_eq!(latest.report().unwrap(), second);
    let earlier = store::get(&lake, "KR", "000001", Some(&first.report_id))
        .unwrap()
        .expect("by id");
    assert_eq!(earlier.bundle_id, "b1");
    assert!(
        store::of_bundle(&lake, "KR", "000001", "b1", "m", "p1")
            .unwrap()
            .is_some()
    );
    assert!(
        store::of_bundle(&lake, "KR", "000001", "b1", "other-model", "p1")
            .unwrap()
            .is_none()
    );
    assert!(store::get(&lake, "KR", "000002", None).unwrap().is_none());
}

#[test]
fn a_report_whose_id_does_not_match_its_content_is_refused() {
    let mut tampered = report("b1", "2026-10-12T06:00:00Z", "2026-10-12T07:00:00Z", "m");
    tampered.name = "다른기업".to_owned();
    assert!(report_row(&tampered).is_err());
    let temp = Temp::new("tampered");
    assert!(store::put(&temp.lake(), &tampered, NOW).is_err());
}
