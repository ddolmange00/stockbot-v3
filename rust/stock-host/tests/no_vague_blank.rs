//! No blanket "unknown" in what the surfaces say (정민님 2026-10-13: "모르는 값이 없게 하라 —
//! 없으면 원인을 정확히 적어라"; lead 46 SB-62): the Rust twin of the desk's
//! `ui/desk/src/lib/noVagueBlank.test.ts`, which reads the screen code only and so let the server's
//! sentences through.
//!
//! Every string literal of every workspace crate's `src/` (comments are not read — a doc may name
//! the words it forbids) and every JSON golden under a crate's `tests/` (a path naming `golden`) is
//! searched for [`FORBIDDEN`] (SB-62b widened it from this crate to the workspace). A blank says
//! what is missing and where — the field, the file, the calendar's range, the code it could not
//! read — or, when its producer left no reason, `REASON_NOT_RECORDED: <the path that left none>`.
//! Contract codes (`UNKNOWN_RECOVERY`, `CALENDAR_UNKNOWN`, …) are names, not sentences, and are
//! not searched for.
//!
//! [`ALLOW`] holds an exact sentence fragment a definition needs, each with why — never a file.

use std::path::{Path, PathBuf};

/// The words that state nothing but that a value is missing.
const FORBIDDEN: [&str; 4] = ["모름", "알 수 없음", "미상", "사유 미제공"];

/// `(file, fragment, why)` — a literal holding the fragment is not an offence in that file.
const ALLOW: [(&str, &str, &str); 0] = [];

fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, ext, out);
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
}

/// The contents of every string literal of Rust source `src` (plain, byte and raw strings), in
/// order; comments and char literals skipped.
fn literals(src: &str) -> Vec<String> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                let mut depth = 0;
                while i < c.len() {
                    if c[i] == '/' && c.get(i + 1) == Some(&'*') {
                        depth += 1;
                        i += 2;
                    } else if c[i] == '*' && c.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
            }
            'r' if matches!(c.get(i + 1), Some('"' | '#')) && raw_prefix(&c, i) => {
                let mut j = i + 1;
                let mut hashes = 0;
                while c.get(j) == Some(&'#') {
                    hashes += 1;
                    j += 1;
                }
                if c.get(j) != Some(&'"') {
                    i += 1;
                    continue;
                }
                j += 1;
                let start = j;
                loop {
                    if j >= c.len() {
                        break;
                    }
                    if c[j] == '"' && (0..hashes).all(|k| c.get(j + 1 + k) == Some(&'#')) {
                        break;
                    }
                    j += 1;
                }
                out.push(c[start..j.min(c.len())].iter().collect());
                i = j + 1 + hashes;
            }
            '"' => {
                let mut j = i + 1;
                let mut text = String::new();
                while j < c.len() && c[j] != '"' {
                    if c[j] == '\\' {
                        // `\` + newline continues the line: the newline and the next line's
                        // indentation are not in the string.
                        if matches!(c.get(j + 1), Some('\n' | '\r')) {
                            j += 1;
                            while j < c.len() && c[j].is_whitespace() {
                                j += 1;
                            }
                            continue;
                        }
                        text.push(c[j]);
                        j += 1;
                    }
                    if j < c.len() {
                        text.push(c[j]);
                    }
                    j += 1;
                }
                out.push(text);
                i = j + 1;
            }
            '\'' => {
                // A char literal (`'x'`, `'\n'`, `'\u{..}'`) or a lifetime / label (`'a`).
                if c.get(i + 1) == Some(&'\\') {
                    // past the escaped character itself (`'\''`)
                    let mut j = i + 3;
                    while j < c.len() && c[j] != '\'' {
                        j += 1;
                    }
                    i = j + 1;
                } else if c.get(i + 2) == Some(&'\'') {
                    i += 3;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    out
}

/// `r` at `i` opens a raw string: no identifier before it, or a `b` (`br"…"`) that has none.
fn raw_prefix(c: &[char], i: usize) -> bool {
    let ident = |k: usize| c[k].is_alphanumeric() || c[k] == '_';
    i == 0 || !ident(i - 1) || (c[i - 1] == 'b' && (i == 1 || !ident(i - 2)))
}

fn allowed(file: &str, text: &str) -> bool {
    ALLOW
        .iter()
        .any(|(f, fragment, _)| file.ends_with(f) && text.contains(fragment))
}

#[test]
fn the_literal_reader_skips_comments_and_reads_every_string_form() {
    let src = "// 모름\n/* 미상 /* 안 */ 바깥 */ let a = \"하나\"; let b = r#\"둘 \"인용\"\"#;\n\
               let c = '\"'; let d = \"셋 \\\n    이어짐\"; fn f<'a>(x: &'a str) {}";
    assert_eq!(
        literals(src),
        vec!["하나", "둘 \"인용\"", "셋 이어짐"],
        "comments, a quote char literal and a lifetime are no strings"
    );
}

#[test]
fn surface_sentences_say_what_is_missing() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let crates: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|dir| dir.join("Cargo.toml").is_file() && dir.join("src").is_dir())
        .collect();
    assert!(crates.len() > 10, "read the workspace's crates");
    let mut offenders = Vec::new();

    let mut sources = Vec::new();
    for krate in &crates {
        files(&krate.join("src"), "rs", &mut sources);
    }
    assert!(sources.len() > 300, "read the crates' sources");
    for path in &sources {
        let file = path.strip_prefix(root).unwrap().display().to_string();
        let src = std::fs::read_to_string(path).unwrap();
        for text in literals(&src) {
            for word in FORBIDDEN {
                if text.contains(word) && !allowed(&file, &text) {
                    offenders.push(format!("{file} :: {word} :: {text}"));
                }
            }
        }
    }

    let mut goldens = Vec::new();
    for krate in &crates {
        if krate.join("tests").is_dir() {
            files(&krate.join("tests"), "json", &mut goldens);
        }
    }
    goldens.retain(|p| {
        p.strip_prefix(root)
            .unwrap()
            .components()
            .any(|c| c.as_os_str().to_string_lossy().contains("golden"))
    });
    assert!(!goldens.is_empty(), "read the goldens");
    for path in &goldens {
        let file = path.strip_prefix(root).unwrap().display().to_string();
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut strings = Vec::new();
        collect(&json, &mut strings);
        for text in strings {
            for word in FORBIDDEN {
                if text.contains(word) && !allowed(&file, &text) {
                    offenders.push(format!("{file} :: {word} :: {text}"));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "say what is missing and where (module doc):\n{}",
        offenders.join("\n")
    );
}

fn collect(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(items) => items.iter().for_each(|v| collect(v, out)),
        serde_json::Value::Object(map) => map.values().for_each(|v| collect(v, out)),
        _ => {}
    }
}
