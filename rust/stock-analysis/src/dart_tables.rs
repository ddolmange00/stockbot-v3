//! DART documents' tables, read as rows of cell texts (`stock-filings` IR notices, the dilution
//! ledger's exchange filings): OpenDART's `document.xml` (a DART XML form) and the viewer's HTML
//! alike — `TD`, `TH`, `TE`, `TU` cells, tags stripped, entities decoded, spaces collapsed. A
//! scanner, not an XML parser: a DART document is not always well-formed (unescaped `&`, unclosed
//! cells), and the viewer's HTML is not XML at all. A label is compared by its [`key`] (no
//! spaces, no punctuation), by containment, so a form's numbering and spacing do not matter.

use chrono::NaiveDate;

/// A label's key: no whitespace, no punctuation (`1. 일시 및 장소` → `1일시및장소`).
pub fn key(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '·' | 'ㆍ'
                        | '‧'
                        | '・'
                        | '∙'
                        | '•'
                        | '.'
                        | ','
                        | '、'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | '（'
                        | '）'
                        | '-'
                        | '/'
                        | ':'
                        | '%'
                )
        })
        .collect()
}

/// The document's table rows: each row's non-empty cell texts, in order; text outside a cell is
/// dropped.
pub fn table_rows(document: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Option<Vec<String>> = None;
    let mut cell: Option<String> = None;
    let mut rest = document;
    while let Some(open) = rest.find('<') {
        if let Some(text) = cell.as_mut() {
            text.push_str(&rest[..open]);
        }
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else {
            break;
        };
        let tag = after[..close].trim();
        rest = &after[close + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        match (name.as_str(), closing) {
            ("tr", false) => {
                finish_row(&mut rows, &mut row, &mut cell);
                row = Some(Vec::new());
            }
            ("tr", true) => finish_row(&mut rows, &mut row, &mut cell),
            ("td" | "th" | "te" | "tu", false) => {
                finish_cell(&mut row, &mut cell);
                cell = Some(String::new());
            }
            ("td" | "th" | "te" | "tu", true) => finish_cell(&mut row, &mut cell),
            _ => {
                // Any other tag inside a cell (`P`, `BR`, `SPAN` …) separates words.
                if let Some(text) = cell.as_mut() {
                    text.push(' ');
                }
            }
        }
    }
    finish_row(&mut rows, &mut row, &mut cell);
    rows
}

fn finish_cell(row: &mut Option<Vec<String>>, cell: &mut Option<String>) {
    if let Some(text) = cell.take() {
        let text = collapse(&unescape(&text));
        if !text.is_empty()
            && let Some(row) = row.as_mut()
        {
            row.push(text);
        }
    }
}

fn finish_row(
    rows: &mut Vec<Vec<String>>,
    row: &mut Option<Vec<String>>,
    cell: &mut Option<String>,
) {
    finish_cell(row, cell);
    if let Some(cells) = row.take()
        && !cells.is_empty()
    {
        rows.push(cells);
    }
}

pub(crate) fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The named and numeric character references a DART document uses.
pub(crate) fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let decoded = after.find(';').filter(|end| *end <= 10).and_then(|end| {
            let name = &after[..end];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                    .and_then(char::from_u32),
            }?;
            Some((ch, end))
        });
        match decoded {
            Some((ch, end)) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The first date in `text`: `YYYY` then month and day, separated by `-`, `.`, `/` or `년`/`월`
/// (`2026-10-30`, `2026.10.30`, `2026년 10월 30일`).
pub fn date_in(text: &str) -> Option<NaiveDate> {
    let numbers: Vec<(usize, u32)> = number_runs(text);
    numbers.windows(3).find_map(|window| {
        let [(year_len, year), (_, month), (_, day)] = [window[0], window[1], window[2]];
        (year_len == 4)
            .then(|| NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, month, day))
            .flatten()
    })
}

/// The runs of ASCII digits in `text`: `(digits, value)`.
pub fn number_runs(text: &str) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    let mut run = String::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() {
            run.push(c);
        } else if !run.is_empty() {
            if let Ok(value) = run.parse() {
                out.push((run.len(), value));
            }
            run.clear();
        }
    }
    out
}
