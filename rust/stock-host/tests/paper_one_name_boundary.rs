//! The one-name paper test stays out of every release and out of execd
//! (lead 46, 2026-10-13): its bin needs the order-sender feature, the
//! release builds never name it, and the CLI submit authority
//! (`PaperCredentials::with_cli_submit`) has exactly one caller. Runs in the
//! default build — where the tool itself does not exist.

use std::path::{Path, PathBuf};

fn rust_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the workspace")
        .to_path_buf()
}

/// Every `.rs` file under `dir`, build output and hidden folders skipped.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if !name.starts_with("target") && !name.starts_with('.') {
                sources(&path, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

fn relative(path: &Path) -> String {
    path.strip_prefix(rust_root())
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[test]
fn the_tool_bin_needs_the_order_feature() {
    let manifest =
        std::fs::read_to_string(rust_root().join("stock-host/Cargo.toml")).expect("manifest");
    let block = manifest
        .split("[[bin]]")
        .find(|block| block.contains("name = \"kis-paper-one-name\""))
        .expect("the kis-paper-one-name bin is declared");
    let block = block.split("\n[").next().unwrap_or(block);
    assert!(
        block.contains("required-features = [\"kis-paper-order\"]"),
        "the tool must need kis-paper-order, so the default --bins build skips it:\n{block}"
    );
}

#[test]
fn the_release_builds_never_name_the_tool() {
    // The execd build names stock-execd alone.
    let execd = stock_host::deploy::PAPER_EXECD_BUILD;
    assert_eq!(execd.matches("--bin ").count(), 1, "{execd}");
    assert!(execd.contains("--bin stock-execd"), "{execd}");
    assert!(!execd.contains("--bins"), "{execd}");
    // The deploy scripts and the release manifest producer do not name it.
    let repo = rust_root().parent().expect("the repository").to_path_buf();
    let mut checked = 0;
    for dir in [
        repo.join("scripts/ops/deploy"),
        rust_root().join("stock-host/src"),
    ] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if !(name.ends_with(".ps1") || name == "deploy.rs" || name == "release.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            checked += 1;
            assert!(
                !text.contains("kis-paper-one-name"),
                "{} names the tool",
                path.display()
            );
        }
    }
    let bundle = std::fs::read_to_string(rust_root().join("stock-host/src/bin/release_bundle.rs"))
        .expect("release_bundle");
    assert!(!bundle.contains("kis-paper-one-name"));
    assert!(checked > 0, "no deploy script was read");
}

#[test]
fn only_the_tool_calls_the_cli_submit_authority() {
    let call = concat!("with_cli_", "submit(");
    let mut files = Vec::new();
    sources(&rust_root(), &mut files);
    let mut callers: Vec<String> = files
        .iter()
        .filter(|path| std::fs::read_to_string(path).is_ok_and(|text| text.contains(call)))
        .map(|path| relative(path))
        .collect();
    callers.sort();
    assert_eq!(
        callers,
        vec![
            "stock-broker-kis/src/config.rs".to_string(),
            "stock-host/src/bin/kis-paper-one-name.rs".to_string(),
        ],
        "with_cli_submit: its definition and test, and the one tool"
    );
}

#[test]
fn execd_and_the_runner_do_not_reach_the_tool() {
    let mut files = Vec::new();
    sources(&rust_root().join("stock-host/src"), &mut files);
    let allowed = [
        "stock-host/src/execution.rs",
        "stock-host/src/execution/paper_one_name.rs",
        "stock-host/src/execution/paper_one_name/tests.rs",
        "stock-host/src/bin/kis-paper-one-name.rs",
        "stock-host/src/shadow_config.rs",
    ];
    for path in &files {
        let name = relative(path);
        if allowed.contains(&name.as_str()) {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            !text.contains("paper_one_name"),
            "{name} reaches the one-name paper test"
        );
    }
}
