//! AGENTS §3 for the company report (`plan/impl/COMPANY-REPORT.md` §0) and the desk's AI insight
//! (`report::insight`): both are the owner's LLM opinion and never an input of the runner. No
//! source of the runner's composition (`stock-host/src/composition/`), of `stock-runtime`, of
//! `stock-execution` or of `stock-strategy` names the report's module, dataset, queue or store, or
//! the insight's.

use std::path::{Path, PathBuf};

const FORBIDDEN: [&str; 7] = [
    "company_report",
    "entry_opinion",
    "ai_insight",
    "crate::report",
    "stock_host::report",
    "report_requests",
    "report::store",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn the_runner_never_reads_the_report() {
    let rust = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for dir in [
        "stock-host/src/composition",
        "stock-runtime/src",
        "stock-execution/src",
        "stock-strategy/src",
    ] {
        rust_files(&rust.join(dir), &mut files);
    }
    assert!(
        files.len() > 20,
        "the scan found the sources: {}",
        files.len()
    );
    let mut hits = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        for token in FORBIDDEN {
            if text.contains(token) {
                hits.push(format!("{} names {token}", file.display()));
            }
        }
    }
    assert!(hits.is_empty(), "{hits:#?}");
}
