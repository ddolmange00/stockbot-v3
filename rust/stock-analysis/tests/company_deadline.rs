//! `company-us` / `company-kr --deadline-ns` (F25 report 2026-10-25): past the deadline the batch starts no
//! further ticker and its receipt ends with the `stopped` line naming them — never `done` — so its caller
//! (`scripts/ops/data_jobs/company_analysis.py`) asks for them again instead of killing the batch mid-name
//! (10-20..10-24: the 1,800 s kill cut 13 US/KR batches, their output lost).

use std::path::PathBuf;

use serde_json::{Value, json};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn receipt_lines(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .expect("receipt")
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON object a line"))
        .collect()
}

#[test]
fn a_batch_past_its_deadline_starts_no_ticker_and_names_them_in_the_stopped_line() {
    for (command, market, names) in [
        ("company-us", "US", ["AAPL", "MSFT"]),
        ("company-kr", "KR", ["005930", "000660"]),
    ] {
        let tmp = TempDir::new(&format!("deadline-{market}"));
        let symbols = tmp.0.join("batch.txt");
        std::fs::write(&symbols, format!("{}\n{}\n", names[0], names[1])).expect("symbols");
        let receipt = tmp.0.join("batch.receipt.json");
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_stock-analysis"))
            .args([command, "--market", market, "--symbols-file"])
            .arg(&symbols)
            .arg("--data-root")
            .arg(tmp.0.join("data"))
            .arg("--lake-root")
            .arg(tmp.0.join("analysis"))
            .args(["--deadline-ns", "1", "--mode", "commit", "--json"])
            .arg(&receipt)
            .output()
            .expect("run the binary");
        let stdout = String::from_utf8(out.stdout).expect("stdout");
        assert_eq!(out.status.code(), Some(0), "{command}: {stdout}");
        assert!(
            stdout.contains(&format!(
                "{command} stopped at the deadline: 0 of 2 started, 2 left for the next run"
            )),
            "{stdout}"
        );
        let lines = receipt_lines(&receipt);
        assert_eq!(lines.len(), 2, "{command}: {lines:?}");
        assert_eq!(lines[0]["kind"], "start");
        assert_eq!(
            lines[1],
            json!({"kind": "stopped", "reason": "deadline", "documents": 0, "failed": 0,
                   "unreached": names})
        );
    }
}

#[test]
fn an_unparsable_deadline_is_a_usage_error() {
    let tmp = TempDir::new("deadline-usage");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_stock-analysis"))
        .args([
            "company-us",
            "--market",
            "US",
            "--symbol",
            "AAPL",
            "--deadline-ns",
            "soon",
        ])
        .arg("--data-root")
        .arg(tmp.0.join("data"))
        .output()
        .expect("run the binary");
    assert_eq!(out.status.code(), Some(1));
}
