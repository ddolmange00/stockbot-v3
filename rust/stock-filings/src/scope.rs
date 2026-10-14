//! The instruments a scoped fetcher reads (`--symbols-file`, RPT-N5): one venue symbol per line,
//! as `stock-surface interest-symbols` writes it (held, open candidates, the analysis and report
//! requests) or one requested symbol — blank lines and `#` lines skipped, each symbol once, in
//! the file's order.

use std::path::Path;

/// The symbols of `text` (module doc).
pub fn symbols(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let symbol = line.trim().trim_start_matches('\u{feff}');
        if symbol.is_empty() || symbol.starts_with('#') || out.iter().any(|s| s == symbol) {
            continue;
        }
        out.push(symbol.to_owned());
    }
    out
}

/// The symbols of the file at `path` (module doc).
///
/// # Errors
///
/// The file cannot be read as UTF-8.
pub fn read_symbols(path: &Path) -> Result<Vec<String>, String> {
    std::fs::read_to_string(path)
        .map(|text| symbols(&text))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    /// One symbol a line, in order, each once; blanks, comments and a BOM skipped.
    #[test]
    fn a_symbols_file_reads_each_symbol_once_in_order() {
        assert_eq!(
            super::symbols("\u{feff}005930\r\n\n# held\n000660\n 005930 \nBRK.B\n"),
            ["005930", "000660", "BRK.B"]
        );
        assert!(super::symbols("").is_empty());
    }
}
