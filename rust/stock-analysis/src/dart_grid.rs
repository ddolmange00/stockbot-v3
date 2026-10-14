//! A DART document's tables as grids, with the heading and the paragraphs before each (RPT-N8):
//! the reader the KR relations rules read (`crate::relations_kr`). A port, rule for rule, of the
//! WIP Python oracle `stockbot_io/providers/kr/dart_business_tables.py` (`_Reader`, `_grid`,
//! `head_labels`, kr-relations 56c888ef9) — its outputs pin the tests.
//!
//! * Read: `TITLE` (the heading; it clears the paragraphs), `P` outside a table (the last three are
//!   the next table's context), and the outermost tables' `TR` / `TD` · `TH` · `TE` · `TU` (a
//!   nested table's words join the outer cell). A table of at most two rows is also a caption: its
//!   words join the context of the next table.
//! * A cell's text keeps its line breaks (`P` and `BR` inside it start a line; each line's spaces
//!   collapse, empty lines drop) — a line break separates names.
//! * Head rows: the leading rows that are all `TH`, or inside `THEAD`.
//! * `ROWSPAN` · `COLSPAN` (1–200) spread a cell over every position it covers, with its own
//!   ordinal (`origin`) so a reader can tell a spread cell from a repeated value.
//! * Entities decoded (a non-breaking space is a space); a `<` that opens no tag is text; comments
//!   and declarations are skipped.

use std::collections::HashMap;

use crate::dart_tables::unescape;

/// One table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridTable {
    /// Its ordinal in the document.
    pub index: usize,
    /// The last `TITLE` before it.
    pub heading: String,
    /// The last (at most three) paragraphs or captions after that title.
    pub context: Vec<String>,
    /// Its head rows.
    pub head_rows: usize,
    /// Rows × columns of (text, the cell's ordinal; -1 where no cell reaches).
    pub grid: Vec<Vec<(String, i64)>>,
}

impl GridTable {
    /// The text at `row`, `column` (empty outside the grid).
    pub fn text(&self, row: usize, column: usize) -> &str {
        self.grid
            .get(row)
            .and_then(|cells| cells.get(column))
            .map_or("", |(text, _)| text.as_str())
    }
}

/// `" ".join(text.replace("\xa0", " ").split())`.
pub fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A cell's text: each line cleaned, empty lines dropped.
pub fn clean_lines(text: &str) -> String {
    text.split('\n')
        .map(clean)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `ROWSPAN` / `COLSPAN`: 1–200, else 1.
fn span(value: Option<&str>) -> usize {
    value
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map_or(1, |n| usize::try_from(n.clamp(1, 200)).unwrap_or(1))
}

/// The value of attribute `name` (any case) in `attrs`, quoted or bare.
fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let lower = attrs.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(name).map(|i| from + i) {
        from = at + name.len();
        let before_ok = at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphanumeric();
        let Some(rest) = attrs[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        if !before_ok {
            continue;
        }
        let rest = rest.trim_start();
        return match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => rest[1..].find(quote).map(|end| &rest[1..=end]),
            _ => Some(
                rest.split(|c: char| c.is_whitespace() || c == '>')
                    .next()
                    .unwrap_or_default(),
            ),
        };
    }
    None
}

/// A raw cell of a row being read: (text, rowspan, colspan, head).
type RawCell = (String, usize, usize, bool);

#[derive(Default)]
struct Reader {
    tables: Vec<GridTable>,
    heading: String,
    context: Vec<String>,
    title: Option<String>,
    para: Option<String>,
    depth: usize,
    rows: Vec<Vec<RawCell>>,
    row: Option<Vec<RawCell>>,
    cell: Option<String>,
    cell_attrs: (usize, usize, bool),
    thead: bool,
    head_rows: usize,
}

impl Reader {
    fn push_context(&mut self, text: String) {
        let keep = self.context.len().saturating_sub(2);
        self.context.drain(..keep);
        self.context.push(text);
    }

    fn start(&mut self, tag: &str, attrs: &str) {
        match tag {
            "TITLE" => self.title = Some(String::new()),
            "TABLE" => {
                self.depth += 1;
                if self.depth == 1 {
                    self.rows.clear();
                    self.head_rows = 0;
                    self.thead = false;
                }
            }
            "THEAD" if self.depth == 1 => self.thead = true,
            "TBODY" if self.depth == 1 => self.thead = false,
            "TR" if self.depth == 1 => self.row = Some(Vec::new()),
            "TD" | "TH" | "TE" | "TU" if self.depth == 1 => {
                self.cell = Some(String::new());
                self.cell_attrs = (
                    span(attr(attrs, "rowspan")),
                    span(attr(attrs, "colspan")),
                    tag == "TH" || self.thead,
                );
            }
            "P" | "BR" if self.cell.is_some() => {
                if let Some(cell) = self.cell.as_mut() {
                    cell.push('\n');
                }
            }
            "P" if self.depth == 0 => self.para = Some(String::new()),
            _ => {}
        }
    }

    fn end(&mut self, tag: &str) {
        if tag == "TITLE" && self.title.is_some() {
            self.heading = clean(&self.title.take().unwrap_or_default());
            self.context.clear();
        } else if tag == "P" && self.para.is_some() {
            let text = clean(&self.para.take().unwrap_or_default());
            if !text.is_empty() {
                self.push_context(text);
            }
        } else if self.depth == 1 && matches!(tag, "TD" | "TH" | "TE" | "TU") && self.cell.is_some()
        {
            let text = clean_lines(&self.cell.take().unwrap_or_default());
            if let Some(row) = self.row.as_mut() {
                let (rowspan, colspan, head) = self.cell_attrs;
                row.push((text, rowspan, colspan, head));
            }
        } else if self.depth == 1 && tag == "TR" && self.row.is_some() {
            let row = self.row.take().unwrap_or_default();
            if !row.is_empty() {
                if (self.thead || row.iter().all(|cell| cell.3))
                    && self.rows.len() == self.head_rows
                {
                    self.head_rows += 1;
                }
                self.rows.push(row);
            }
        } else if tag == "TABLE" && self.depth > 0 {
            self.depth -= 1;
            if self.depth == 0 {
                if !self.rows.is_empty() {
                    self.tables.push(GridTable {
                        index: self.tables.len(),
                        heading: self.heading.clone(),
                        context: self.context.clone(),
                        head_rows: self.head_rows,
                        grid: grid(&self.rows),
                    });
                    // A one- or two-row table ("[주요 매입처 현황]", "(단위: 천원)") reads as the
                    // next table's paragraph.
                    if self.rows.len() <= 2 {
                        let caption = self
                            .rows
                            .iter()
                            .flatten()
                            .map(|cell| cell.0.as_str())
                            .filter(|text| !text.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if !caption.is_empty() {
                            self.push_context(clean(&caption));
                        }
                    }
                }
                self.rows.clear();
            }
        }
    }

    fn data(&mut self, text: &str) {
        if let Some(cell) = self.cell.as_mut() {
            cell.push_str(text);
        } else if let Some(title) = self.title.as_mut() {
            title.push_str(text);
        } else if let Some(para) = self.para.as_mut() {
            para.push_str(text);
        }
    }
}

/// `ROWSPAN` · `COLSPAN` spread over the positions each cell covers, with the cell's ordinal.
fn grid(rows: &[Vec<RawCell>]) -> Vec<Vec<(String, i64)>> {
    let mut taken: HashMap<(usize, usize), (String, i64)> = HashMap::new();
    let mut width = 0;
    let mut origin: i64 = 0;
    for (r, row) in rows.iter().enumerate() {
        let mut c = 0;
        for (text, rowspan, colspan, _) in row {
            while taken.contains_key(&(r, c)) {
                c += 1;
            }
            for dr in 0..*rowspan {
                for dc in 0..*colspan {
                    taken.insert((r + dr, c + dc), (text.clone(), origin));
                }
            }
            origin += 1;
            c += colspan;
            width = width.max(c);
        }
    }
    (0..rows.len())
        .map(|r| {
            (0..width)
                .map(|c| {
                    taken
                        .get(&(r, c))
                        .cloned()
                        .unwrap_or_else(|| (String::new(), -1))
                })
                .collect()
        })
        .collect()
}

/// Every outermost table of `document` (module doc).
pub fn read_tables(document: &str) -> Vec<GridTable> {
    let mut reader = Reader::default();
    let mut pos = 0;
    let mut text = String::new();
    let flush = |reader: &mut Reader, text: &mut String| {
        if !text.is_empty() {
            let decoded = unescape(text).replace('\u{a0}', " ");
            reader.data(&decoded);
            text.clear();
        }
    };
    while pos < document.len() {
        let Some(lt) = document[pos..].find('<').map(|i| pos + i) else {
            text.push_str(&document[pos..]);
            break;
        };
        text.push_str(&document[pos..lt]);
        if document[lt..].starts_with("<!--") {
            match document[lt + 4..].find("-->") {
                Some(end) => {
                    pos = lt + 4 + end + 3;
                    continue;
                }
                None => break,
            }
        }
        let Some(gt) = document[lt + 1..].find('>').map(|i| lt + 1 + i) else {
            text.push_str(&document[lt..]);
            break;
        };
        let tag = &document[lt + 1..gt];
        if tag.starts_with('!') || tag.starts_with('?') {
            pos = gt + 1;
            continue;
        }
        let (closing, body) = match tag.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (false, tag),
        };
        let name_len = body
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-'))
            .count();
        if !body.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
            text.push('<');
            pos = lt + 1;
            continue;
        }
        flush(&mut reader, &mut text);
        let name = body[..name_len].to_ascii_uppercase();
        pos = gt + 1;
        if closing {
            reader.end(&name);
        } else {
            let attrs = &body[name_len..];
            reader.start(&name, attrs);
            if attrs.trim_end().ends_with('/') {
                reader.end(&name);
            }
        }
    }
    flush(&mut reader, &mut text);
    reader.tables
}

/// Each column's head text: its head rows' texts top to bottom, a repeated spread text once.
pub fn head_labels(table: &GridTable) -> Vec<String> {
    let rows = &table.grid[..table.head_rows.max(1).min(table.grid.len())];
    let width = table.grid.first().map_or(0, Vec::len);
    (0..width)
        .map(|c| {
            let mut parts: Vec<String> = Vec::new();
            for row in rows {
                let text = row.get(c).map(|(t, _)| clean(t)).unwrap_or_default();
                if !text.is_empty() && parts.last() != Some(&text) {
                    parts.push(text);
                }
            }
            parts.join(" ")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{clean_lines, head_labels, read_tables};

    /// A heading, two paragraphs and a caption table become the context; a spread head and a
    /// ROWSPAN cell fill every position they cover with one origin; a nested table's words join
    /// the outer cell; a line break separates a cell's names.
    #[test]
    fn tables_read_as_grids_with_their_context() {
        let document = "<TITLE>4. 매출 및 수주상황</TITLE>
<P>가. 매출실적</P><P>나. 주요 매출처</P><P>당사의 주요 매출처는 다음과 같습니다.</P>
<TABLE><TR><TD>(단위 : 백만원)</TD></TR></TABLE>
<TABLE><THEAD><TR><TH ROWSPAN=\"2\">구분</TH><TH COLSPAN=\"2\">2025년</TH></TR>
<TR><TH>매출처</TH><TH>비율</TH></TR></THEAD>
<TBODY><TR><TD ROWSPAN=\"2\">국내</TD><TD><P>삼성전자㈜</P><P>LG전자㈜</P></TD><TD>40.5%</TD></TR>
<TR><TD>현대자동차㈜ &amp; 기아</TD><TD><TABLE><TR><TD>12%</TD></TR></TABLE></TD></TR></TBODY></TABLE>";
        let tables = read_tables(document);
        assert_eq!(tables.len(), 2);
        let table = &tables[1];
        assert_eq!(table.heading, "4. 매출 및 수주상황");
        assert_eq!(
            table.context,
            [
                "나. 주요 매출처",
                "당사의 주요 매출처는 다음과 같습니다.",
                "(단위 : 백만원)"
            ]
        );
        assert_eq!(table.head_rows, 2);
        assert_eq!(head_labels(table), ["구분", "2025년 매출처", "2025년 비율"]);
        assert_eq!(table.text(2, 1), "삼성전자㈜\nLG전자㈜");
        assert_eq!(
            table.grid[3][0], table.grid[2][0],
            "the ROWSPAN cell, one origin"
        );
        assert_eq!(table.text(3, 1), "현대자동차㈜ & 기아");
        assert_eq!(table.text(3, 2), "12%");
        assert_eq!(clean_lines(" a \n\n b  c "), "a\nb c");
    }
}
