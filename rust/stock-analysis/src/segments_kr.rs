//! KR segment figures from the 사업보고서's XBRL-tagged notes (RPT-N8): `segments.v1` rows of
//! `source_id` [`SOURCE_ID`], basis `OPERATING_SEGMENT_NOTE` — the audited 영업부문 note, read by
//! its tags, not by its layout.
//!
//! * A DART document tags its notes' cells: `ACODE` the concept (`ifrs-full_Revenue`,
//!   `dart_OperatingIncomeLoss`), `ACONTEXT` the period and the dimensions
//!   (`CFY2025dFY_ifrs-full_ConsolidatedAndSeparateFinancialStatementsAxis_ifrs-full_ConsolidatedMember_ifrs-full_SegmentsAxis_<member>`),
//!   `ADECIMAL` the scale of the printed number (−6 = 백만원 — it agreed with the table's own
//!   `(단위 : …)` on every money table of the 42 stored 사업보고서), `ANEGATED="Y"` a number printed
//!   with its sign flipped (a cost shown in parentheses).
//! * Input — `stock-filings dart-business`' cache (`bizdoc_<rcept_no>`): the table groups of every
//!   file of the filing's archive that hold a `SegmentsAxis` fact ([`segment_tables`], the main
//!   report or an attached audit report).
//! * Read ([`facts`]): a numeric cell of [`METRICS`] whose context names the consolidated or
//!   separate statements, a `SegmentsAxis` member, and at most `SegmentConsolidationItemsAxis` =
//!   `OperatingSegmentsMember` (a reconciling or elimination column is not a segment's) — any
//!   other axis (a goodwill unit, an aging bucket) is not read. Current (`C…`) and prior (`P…`)
//!   fiscal years: the cover's period, and the same months a year earlier.
//! * The member's name is the table's own words: the head of its column when its facts share a
//!   column, else the label of its row; the member's local name when the table has neither.
//! * The amount is exact: the printed digits × 10^−ADECIMAL, sign from parentheses or `△`, then
//!   flipped when `ANEGATED`. A share is never computed. A figure the document states twice (a
//!   member repeated in two tables keeps its own member id per table) is kept once.
//! * Committed onto `segments/source=dart_note_xbrl/period=<fiscal_end year>` ([`commit`]): a
//!   figure the partition holds with the same value and name is not written again; a changed one
//!   is the next revision. Available: the receipt's Seoul date (`NEXT_SESSION`).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::RecordBatch;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_domain::canonical::{
    SEGMENTS_DATASET, SegmentRow, date32_year, segments_batch, validate_partition,
    validate_segments_batches, visit_segment_rows,
};
use stock_domain::lake::segments_partition_segment;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::schema::SEGMENTS_V1;

use crate::dart_grid::clean;
use crate::dart_tables::unescape;
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::relations_kr::DocumentMeta;

/// The `segments.v1` source.
pub const SOURCE_ID: &str = "dart_note_xbrl";

/// The rules' revision.
pub const PARSER_REVISION: &str = "dart-note-xbrl.2026-10-15.1";

/// The commit's writer.
pub const WRITER_ID: &str = "stock_analysis_segments_kr";

/// The concepts read (as tagged).
pub const METRICS: [&str; 11] = [
    "ifrs-full_Revenue",
    "ifrs-full_RevenueFromContractsWithCustomers",
    "dart_OperatingIncomeLoss",
    "ifrs-full_ProfitLossFromOperatingActivities",
    "ifrs-full_GrossProfit",
    "ifrs-full_CostOfSales",
    "ifrs-full_ProfitLossBeforeTax",
    "ifrs-full_ProfitLoss",
    "ifrs-full_DepreciationAndAmortisationExpense",
    "ifrs-full_Assets",
    "ifrs-full_Liabilities",
];

/// The table groups of `document` that hold a `SegmentsAxis` fact, verbatim — the enclosing
/// `TABLE-GROUP` (it carries the `(단위 : …)` caption table) or the table itself; each once.
pub fn segment_tables(document: &str) -> Vec<&str> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    while let Some(at) = document[from..].find("SegmentsAxis").map(|i| from + i) {
        from = at + "SegmentsAxis".len();
        let group = document[..at].rfind("<TABLE-GROUP").and_then(|start| {
            let end = document[start..]
                .find("</TABLE-GROUP>")
                .map(|i| start + i)?;
            (end > at).then_some((start, end + "</TABLE-GROUP>".len()))
        });
        let span = group.or_else(|| {
            let start = document[..at].rfind("<TABLE")?;
            let end = document[at..].find("</TABLE>").map(|i| at + i)?;
            Some((start, end + "</TABLE>".len()))
        });
        if let Some(span) = span {
            if !spans.contains(&span) {
                spans.push(span);
            }
            from = from.max(span.1);
        }
    }
    spans
        .into_iter()
        .filter_map(|(start, end)| document.get(start..end))
        .filter(|markup| markup.contains("ADECIMAL"))
        .collect()
}

/// A cell of a tagged table.
#[derive(Clone, Debug, Default)]
struct Cell {
    text: String,
    attrs: String,
    head: bool,
    rowspan: usize,
    colspan: usize,
}

/// The value of attribute `name` (upper case as DART writes it), quoted.
fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let at = attrs.find(&format!("{name}=\""))?;
    let rest = &attrs[at + name.len() + 2..];
    rest.find('"').map(|end| &rest[..end])
}

/// The tables of a group: rows of cells (outermost tables; a nested table's words join the cell).
fn tables(markup: &str) -> Vec<Vec<Vec<Cell>>> {
    let mut out: Vec<Vec<Vec<Cell>>> = Vec::new();
    let mut depth = 0;
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut row: Option<Vec<Cell>> = None;
    let mut cell: Option<Cell> = None;
    let mut thead = false;
    let mut pos = 0;
    while let Some(lt) = markup[pos..].find('<').map(|i| pos + i) {
        if let Some(c) = cell.as_mut() {
            c.text.push_str(&markup[pos..lt]);
        }
        let Some(gt) = markup[lt..].find('>').map(|i| lt + i) else {
            break;
        };
        let tag = &markup[lt + 1..gt];
        pos = gt + 1;
        let (closing, body) = match tag.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (false, tag),
        };
        let name_len = body
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
            .count();
        let name = body[..name_len].to_ascii_uppercase();
        match (name.as_str(), closing) {
            ("TABLE", false) => {
                depth += 1;
                if depth == 1 {
                    rows = Vec::new();
                    thead = false;
                }
            }
            ("TABLE", true) if depth > 0 => {
                depth -= 1;
                if depth == 0 && !rows.is_empty() {
                    out.push(std::mem::take(&mut rows));
                }
            }
            ("THEAD", false) if depth == 1 => thead = true,
            ("TBODY", false) if depth == 1 => thead = false,
            ("TR", false) if depth == 1 => row = Some(Vec::new()),
            ("TR", true) if depth == 1 => {
                if let Some(r) = row.take()
                    && !r.is_empty()
                {
                    rows.push(r);
                }
            }
            ("TD" | "TH" | "TE" | "TU", false) if depth == 1 => {
                let attrs = &body[name_len..];
                let span = |key: &str| {
                    attr(attrs, key)
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .map_or(1, |n| n.clamp(1, 200))
                };
                cell = Some(Cell {
                    text: String::new(),
                    attrs: attrs.to_owned(),
                    head: name == "TH" || thead,
                    rowspan: span("ROWSPAN"),
                    colspan: span("COLSPAN"),
                });
            }
            ("TD" | "TH" | "TE" | "TU", true) if depth == 1 => {
                if let (Some(mut c), Some(r)) = (cell.take(), row.as_mut()) {
                    c.text = clean(&unescape(&c.text));
                    r.push(c);
                }
            }
            ("P" | "BR", false) => {
                if let Some(c) = cell.as_mut() {
                    c.text.push(' ');
                }
            }
            _ => {}
        }
    }
    out
}

/// A table's grid: each position's cell index (`-1` where none reaches).
fn spread(rows: &[Vec<Cell>]) -> (Vec<Vec<i64>>, Vec<&Cell>) {
    let mut taken: HashMap<(usize, usize), i64> = HashMap::new();
    let mut cells: Vec<&Cell> = Vec::new();
    let mut width = 0;
    for (r, row) in rows.iter().enumerate() {
        let mut c = 0;
        for cell in row {
            while taken.contains_key(&(r, c)) {
                c += 1;
            }
            let index = i64::try_from(cells.len()).unwrap_or(i64::MAX);
            for dr in 0..cell.rowspan {
                for dc in 0..cell.colspan {
                    taken.insert((r + dr, c + dc), index);
                }
            }
            cells.push(cell);
            c += cell.colspan;
            width = width.max(c);
        }
    }
    let grid = (0..rows.len())
        .map(|r| {
            (0..width)
                .map(|c| taken.get(&(r, c)).copied().unwrap_or(-1))
                .collect()
        })
        .collect();
    (grid, cells)
}

/// A printed number, exact: `26,125,945` · `(750,856)` · `△1,234` · `12.5`; `None` for `-` or
/// words.
pub fn printed(text: &str) -> Option<(i128, u32, bool)> {
    let mut t: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();
    let mut negative = false;
    if let Some(inner) = t.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        negative = true;
        t = inner.to_owned();
    }
    for mark in ['△', '▲', '-'] {
        if let Some(rest) = t.strip_prefix(mark)
            && !rest.is_empty()
        {
            negative = !negative;
            t = rest.to_owned();
            break;
        }
    }
    let (whole, fraction) = t.split_once('.').unwrap_or((t.as_str(), ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let digits: i128 = format!("{whole}{fraction}").parse().ok()?;
    Some((digits, u32::try_from(fraction.len()).ok()?, negative))
}

/// One tagged segment figure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteFact {
    /// The concept as tagged (`ifrs-full_Revenue`).
    pub concept: String,
    /// The context as tagged.
    pub context: String,
    /// `true` = the cover's year, `false` = the year before.
    pub current: bool,
    /// `true` = a period's flow (`…d…`), `false` = an instant at its end (`…e…`).
    pub duration: bool,
    /// `CONSOLIDATED` | `SEPARATE`.
    pub scope: &'static str,
    /// The member's QName (`entity00401731:HomeApplianceSolution…Member`).
    pub member: String,
    /// The member's name in the table's own words.
    pub segment_name: String,
    /// The amount in won, exact: (raw, scale).
    pub value: (i64, u8),
    /// The cell as printed.
    pub displayed: String,
    /// `ADECIMAL`.
    pub decimals: String,
    /// `ANEGATED = "Y"`.
    pub negated: bool,
    /// The group's table and the cell's row and column.
    pub place: (usize, usize, usize),
}

/// Words, not a number: a head or a row label.
fn wordy(text: &str) -> bool {
    !text.is_empty() && printed(text).is_none()
}

/// A context's period token and its (axis, member) pairs as QNames; `None` when malformed.
fn dimensions(context: &str) -> Option<(&str, Vec<(String, String)>)> {
    let tokens: Vec<&str> = context.split('_').collect();
    let (period, rest) = tokens.split_first()?;
    if rest.len() % 4 != 0 {
        return None;
    }
    let pairs = rest
        .chunks(4)
        .map(|q| {
            (q[1].ends_with("Axis") && q[3].ends_with("Member"))
                .then(|| (format!("{}:{}", q[0], q[1]), format!("{}:{}", q[2], q[3])))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((*period, pairs))
}

/// The tagged segment figures of one group (module doc), and why the other tagged cells were not
/// read (counted by reason).
pub fn facts(group: &str) -> (Vec<NoteFact>, BTreeMap<&'static str, usize>) {
    let mut out = Vec::new();
    let mut skipped: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (t, rows) in tables(group).iter().enumerate() {
        let (grid, cells) = spread(rows);
        let head_rows = rows
            .iter()
            .take_while(|row| row.iter().all(|cell| cell.head))
            .count();
        // Every read cell: (row, column, member, fact without its name).
        let mut read: Vec<(usize, usize, NoteFact)> = Vec::new();
        for (r, line) in grid.iter().enumerate() {
            for (c, &index) in line.iter().enumerate() {
                let Some(cell) = usize::try_from(index).ok().map(|i| cells[i]) else {
                    continue;
                };
                // A spread cell is read at its first position only.
                if (r > 0 && grid[r - 1][c] == index) || (c > 0 && line[c - 1] == index) {
                    continue;
                }
                let (Some(concept), Some(context), Some(decimals)) = (
                    attr(&cell.attrs, "ACODE"),
                    attr(&cell.attrs, "ACONTEXT"),
                    attr(&cell.attrs, "ADECIMAL"),
                ) else {
                    continue;
                };
                if !context.contains("SegmentsAxis") {
                    continue;
                }
                if !METRICS.contains(&concept) {
                    *skipped.entry("METRIC").or_default() += 1;
                    continue;
                }
                let Some((period, pairs)) = dimensions(context) else {
                    *skipped.entry("CONTEXT").or_default() += 1;
                    continue;
                };
                let (current, duration) = match period {
                    p if p.starts_with("CFY") && p.ends_with("dFY") => (true, true),
                    p if p.starts_with("CFY") && p.ends_with("eFY") => (true, false),
                    p if p.starts_with("PFY") && p.ends_with("dFY") => (false, true),
                    p if p.starts_with("PFY") && p.ends_with("eFY") => (false, false),
                    _ => {
                        *skipped.entry("PERIOD").or_default() += 1;
                        continue;
                    }
                };
                let mut scope = None;
                let mut member = None;
                let mut other = false;
                for (axis, value) in &pairs {
                    match axis.as_str() {
                        "ifrs-full:ConsolidatedAndSeparateFinancialStatementsAxis" => {
                            scope = match value.as_str() {
                                "ifrs-full:ConsolidatedMember" => Some("CONSOLIDATED"),
                                "ifrs-full:SeparateMember" => Some("SEPARATE"),
                                _ => None,
                            };
                        }
                        "ifrs-full:SegmentsAxis" => member = Some(value.clone()),
                        "ifrs-full:SegmentConsolidationItemsAxis"
                            if value == "ifrs-full:OperatingSegmentsMember" => {}
                        _ => other = true,
                    }
                }
                let (Some(scope), Some(member), false) = (scope, member, other) else {
                    *skipped.entry("DIMENSIONS").or_default() += 1;
                    continue;
                };
                let Some((digits, places, negative)) = printed(&cell.text) else {
                    *skipped.entry("NOT_A_NUMBER").or_default() += 1;
                    continue;
                };
                let negated = attr(&cell.attrs, "ANEGATED") == Some("Y");
                let sign: i128 = if negative != negated { -1 } else { 1 };
                // The printed digits × 10^−ADECIMAL when it scales (≤ 0), as printed otherwise.
                let value = match decimals.parse::<i32>() {
                    Ok(d) if d <= 0 => {
                        let shift = d.unsigned_abs();
                        10_i128
                            .checked_pow(shift)
                            .and_then(|p| digits.checked_mul(p))
                            .map(|v| (v * sign, places))
                    }
                    _ => Some((digits * sign, places)),
                };
                let Some((raw, places)) = value.and_then(|(raw, places)| {
                    Some((i64::try_from(raw).ok()?, u8::try_from(places).ok()?))
                }) else {
                    *skipped.entry("OUT_OF_RANGE").or_default() += 1;
                    continue;
                };
                read.push((
                    r,
                    c,
                    NoteFact {
                        concept: concept.to_owned(),
                        context: context.to_owned(),
                        current,
                        duration,
                        scope,
                        member,
                        segment_name: String::new(),
                        value: (raw, places),
                        displayed: cell.text.clone(),
                        decimals: decimals.to_owned(),
                        negated,
                        place: (t, r, c),
                    },
                ));
            }
        }
        // The member's name: its column's head when its facts share one column, else its row's
        // label, else its local name.
        let mut columns: HashMap<String, Vec<usize>> = HashMap::new();
        let mut lines: HashMap<String, Vec<usize>> = HashMap::new();
        for (r, c, fact) in &read {
            columns.entry(fact.member.clone()).or_default().push(*c);
            lines.entry(fact.member.clone()).or_default().push(*r);
        }
        let text_at = |r: usize, c: usize| {
            usize::try_from(grid[r][c])
                .ok()
                .map(|i| cells[i].text.as_str())
                .unwrap_or_default()
        };
        for (r, c, mut fact) in read {
            let same_column = columns[&fact.member].iter().all(|x| *x == c);
            let same_row = lines[&fact.member].iter().all(|x| *x == r);
            let head = (0..head_rows.min(r))
                .rev()
                .map(|h| text_at(h, c))
                .find(|text| wordy(text));
            let label = (0..c).map(|x| text_at(r, x)).find(|text| wordy(text));
            let local = fact
                .member
                .split_once(':')
                .map_or(fact.member.as_str(), |(_, l)| l)
                .to_owned();
            fact.segment_name = match (same_column, same_row) {
                (true, _) if head.is_some() => head.unwrap_or_default().to_owned(),
                (_, true) if label.is_some() => label.unwrap_or_default().to_owned(),
                _ => head.or(label).map_or(local, str::to_owned),
            };
            out.push(fact);
        }
    }
    (out, skipped)
}

/// One figure before its revision is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigureDraft {
    /// The filer's symbol-master id.
    pub instrument_id: String,
    /// `rcept_no`.
    pub filing_id: String,
    /// `dart:document:<rcept_no>:<sha256 prefix>`.
    pub source_revision: String,
    /// The form's name.
    pub form: String,
    /// Fiscal period (Date32).
    pub fiscal_start: i32,
    /// Fiscal period end (Date32).
    pub fiscal_end: i32,
    /// The fact.
    pub fact: NoteFact,
    /// The receipt's day.
    pub available_date: i32,
    /// When the document was received.
    pub ingested_at_ns: i64,
}

impl FigureDraft {
    /// The logical key's parts (`segment_logical_key`, without the source).
    fn key(&self) -> (String, i32, i32, &'static str, String, String) {
        (
            self.instrument_id.clone(),
            self.fiscal_start,
            self.fiscal_end,
            self.fact.scope,
            self.fact.member.clone(),
            metric_id(&self.fact.concept),
        )
    }

    /// The canonical attrs JSON.
    fn attrs(&self) -> String {
        let (table, row, column) = self.fact.place;
        json!({
            "concept": self.fact.concept,
            "context": self.fact.context,
            "decimals": self.fact.decimals,
            "negated": self.fact.negated,
            "displayed": self.fact.displayed,
            "duration": self.fact.duration,
            "locator": {"table": table, "row": row, "column": column},
            "parser_revision": PARSER_REVISION,
        })
        .to_string()
    }
}

/// `ifrs-full_Revenue` → `ifrs-full:Revenue`.
pub fn metric_id(concept: &str) -> String {
    concept
        .split_once('_')
        .map_or_else(|| concept.to_owned(), |(p, l)| format!("{p}:{l}"))
}

/// The same months a year earlier.
fn year_before(day: i32) -> Option<i32> {
    let date = crate::time::date_of(day)?.checked_sub_months(chrono::Months::new(12))?;
    Some(crate::time::date32(date))
}

/// The figures of one kept document (`groups` = its segment table groups) for `instrument`.
pub fn drafts(
    meta: &DocumentMeta,
    groups: &[&str],
    instrument: &str,
    document_sha256: &str,
    ingested_at_ns: i64,
) -> (Vec<FigureDraft>, BTreeMap<&'static str, usize>) {
    let mut out: Vec<FigureDraft> = Vec::new();
    let mut skipped: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut seen: HashMap<(String, i32, i32, &'static str, String, String), (i64, u8)> =
        HashMap::new();
    let start = meta.period_from.unwrap_or(meta.period_to);
    for group in groups {
        let (facts, why) = facts(group);
        for (reason, n) in why {
            *skipped.entry(reason).or_default() += n;
        }
        for fact in facts {
            let (fiscal_start, fiscal_end) = if fact.current {
                (start, meta.period_to)
            } else {
                match (year_before(start), year_before(meta.period_to)) {
                    (Some(s), Some(e)) => (s, e),
                    _ => {
                        *skipped.entry("PERIOD").or_default() += 1;
                        continue;
                    }
                }
            };
            let fiscal_start = if fact.duration {
                fiscal_start
            } else {
                fiscal_end
            };
            let draft = FigureDraft {
                instrument_id: instrument.to_owned(),
                filing_id: meta.receipt_no.clone(),
                source_revision: format!(
                    "dart:document:{}:{}",
                    meta.receipt_no,
                    document_sha256.get(..12).unwrap_or(document_sha256)
                ),
                form: meta.form.clone(),
                fiscal_start,
                fiscal_end,
                fact,
                available_date: meta.receipt_day,
                ingested_at_ns,
            };
            match seen.get(&draft.key()) {
                Some(value) if *value == draft.fact.value => {
                    *skipped.entry("REPEATED").or_default() += 1;
                }
                Some(_) => *skipped.entry("CONFLICTING_REPEAT").or_default() += 1,
                None => {
                    seen.insert(draft.key(), draft.fact.value);
                    out.push(draft);
                }
            }
        }
    }
    (out, skipped)
}

/// The id of a figure's revision.
fn segment_row_id(key: &str, revision: u32) -> String {
    let digest = hex::encode(Sha256::digest(key.as_bytes()));
    format!("{SOURCE_ID}:{}:{revision}", &digest[..24])
}

/// One partition's write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FigureWrite {
    /// The partition below `segments/`.
    pub partition: String,
    /// Figures offered.
    pub offered: usize,
    /// First revisions written.
    pub added: usize,
    /// Changed figures written as their next revision.
    pub revised: usize,
    /// Figures held unchanged.
    pub held: usize,
    /// The committed generation (0 on a dry run or with nothing written).
    pub generation: u64,
}

/// Commits `figures` onto their partitions of the canonical lake `root` (module doc); `dry_run`
/// counts only.
///
/// # Errors
///
/// A partition that cannot be read, a figure the contract refuses, or a commit the lake refused.
pub fn commit(root: &Path, figures: &[FigureDraft], dry_run: bool) -> Result<Vec<FigureWrite>> {
    let mut groups: BTreeMap<String, Vec<&FigureDraft>> = BTreeMap::new();
    for figure in figures {
        let year = date32_year(figure.fiscal_end).map_err(|e| invalid(e.to_string()))?;
        let segment =
            segments_partition_segment(SOURCE_ID, year).map_err(|e| invalid(e.to_string()))?;
        groups.entry(segment).or_default().push(figure);
    }
    let mut out = Vec::new();
    for (segment, incoming) in groups {
        let committed = read_committed(root, SEGMENTS_DATASET, &segment)?;
        let (prev, batches): (u64, Vec<RecordBatch>) = committed.unwrap_or((0, Vec::new()));
        // The latest revision of each logical figure: (revision, row id, value, name).
        let mut latest: HashMap<String, (u32, String, Option<i64>, Option<u8>, String)> =
            HashMap::new();
        for batch in &batches {
            visit_segment_rows(batch, |row| {
                let key = logical(
                    row.instrument_id,
                    row.fiscal_start,
                    row.fiscal_end,
                    row.scope,
                    row.member_raw,
                    row.metric_id,
                );
                if latest.get(&key).is_none_or(|held| row.revision > held.0) {
                    latest.insert(
                        key,
                        (
                            row.revision,
                            row.segment_row_id.to_owned(),
                            row.value_raw,
                            row.value_scale,
                            row.segment_name.to_owned(),
                        ),
                    );
                }
                Ok(())
            })
            .map_err(|e| invalid(format!("{segment}: {e}")))?;
        }
        let mut write = FigureWrite {
            partition: segment.clone(),
            offered: incoming.len(),
            ..FigureWrite::default()
        };
        let mut rows: Vec<(
            &FigureDraft,
            u32,
            String,
            Option<String>,
            String,
            String,
            [u8; 32],
        )> = Vec::new();
        for figure in incoming {
            let metric = metric_id(&figure.fact.concept);
            let key = logical(
                &figure.instrument_id,
                figure.fiscal_start,
                figure.fiscal_end,
                figure.fact.scope,
                &figure.fact.member,
                &metric,
            );
            let attrs = figure.attrs();
            let digest: [u8; 32] = Sha256::digest(attrs.as_bytes()).into();
            let value = (Some(figure.fact.value.0), Some(figure.fact.value.1));
            match latest.get(&key) {
                Some((_, _, raw, scale, name))
                    if (*raw, *scale) == value && *name == figure.fact.segment_name =>
                {
                    write.held += 1;
                }
                Some((revision, prior, ..)) => {
                    write.revised += 1;
                    let next = revision + 1;
                    rows.push((
                        figure,
                        next,
                        segment_row_id(&key, next),
                        Some(prior.clone()),
                        metric,
                        attrs,
                        digest,
                    ));
                }
                None => {
                    write.added += 1;
                    rows.push((
                        figure,
                        0,
                        segment_row_id(&key, 0),
                        None,
                        metric,
                        attrs,
                        digest,
                    ));
                }
            }
        }
        if rows.is_empty() || dry_run {
            out.push(write);
            continue;
        }
        let segment_rows: Vec<SegmentRow<'_>> = rows
            .iter()
            .map(
                |(figure, revision, id, supersedes, metric, attrs, digest)| SegmentRow {
                    segment_row_id: id,
                    source_id: SOURCE_ID,
                    source_revision: &figure.source_revision,
                    instrument_id: &figure.instrument_id,
                    filing_id: &figure.filing_id,
                    form: &figure.form,
                    fiscal_kind: "FY",
                    fiscal_start: figure.fiscal_start,
                    fiscal_end: figure.fiscal_end,
                    scope: figure.fact.scope,
                    basis: "OPERATING_SEGMENT_NOTE",
                    axis: "ifrs-full:SegmentsAxis",
                    member_raw: &figure.fact.member,
                    segment_name: &figure.fact.segment_name,
                    metric_id: metric,
                    value_raw: Some(figure.fact.value.0),
                    value_scale: Some(figure.fact.value.1),
                    currency: Some("KRW"),
                    share_raw: None,
                    share_scale: None,
                    available_at_ns: None,
                    available_date: Some(figure.available_date),
                    availability_policy: "NEXT_SESSION",
                    ingested_at_ns: figure.ingested_at_ns,
                    revision: *revision,
                    supersedes: supersedes.as_deref(),
                    attrs_json: attrs,
                    attrs_sha256: digest,
                    quality: "HEALTHY",
                },
            )
            .collect();
        let batch =
            segments_batch(&segment_rows).map_err(|e| invalid(format!("{segment}: {e}")))?;
        let mut next = batches;
        next.push(batch);
        validate_segments_batches(&next).map_err(|e| invalid(format!("{segment}: {e}")))?;
        validate_partition(SEGMENTS_DATASET, &segment, &next)
            .map_err(|e| invalid(format!("{segment}: {e}")))?;
        let source_revisions = vec![
            format!("parser:{PARSER_REVISION}"),
            "source:opendart document.xml".to_owned(),
        ];
        let manifest = commit_partition(&CommitRequest {
            root,
            dataset: SEGMENTS_DATASET,
            partition: &segment,
            batches: &next,
            schema_version: SEGMENTS_V1,
            key_columns: &["segment_row_id"],
            expected_prev: prev,
            writer_id: WRITER_ID,
            source_revisions: &source_revisions,
            heartbeat_rows: None,
        })
        .map_err(|e| invalid(format!("{segment}: {e}")))?;
        write.generation = manifest.generation();
        out.push(write);
    }
    Ok(out)
}

/// The logical key (`segment_logical_key`'s parts after the source).
fn logical(
    instrument: &str,
    start: i32,
    end: i32,
    scope: &str,
    member: &str,
    metric: &str,
) -> String {
    format!(
        "{SOURCE_ID}|{instrument}|{start}|{end}|{scope}|ifrs-full:SegmentsAxis|{member}|{metric}"
    )
}

/// What [`produce`] did.
#[derive(Clone, Debug, Default)]
pub struct SegmentsRun {
    /// Documents in the cache.
    pub documents: usize,
    /// Documents not read, by why.
    pub unreadable: BTreeMap<String, usize>,
    /// Documents with no tagged segment table (a single-segment company, or untagged notes).
    pub untagged: usize,
    /// Documents whose filer the symbol master does not resolve.
    pub filers_unresolved: usize,
    /// Tagged cells not read, by why.
    pub skipped: BTreeMap<String, usize>,
    /// Figures made.
    pub figures: usize,
    /// The partitions' writes.
    pub writes: Vec<FigureWrite>,
}

/// The KR run (module doc): every kept 사업보고서 of the analysis lake `analysis`, its figures
/// committed onto the canonical lake `canonical` when `commit_rows`.
///
/// # Errors
///
/// No registry, an unreadable partition or symbol master, or a commit the lake refused.
pub fn produce(analysis: &Path, canonical: &Path, commit_rows: bool) -> Result<SegmentsRun> {
    use stock_domain::market::MarketId;
    use stock_symbol::{ResolveQuery, Resolver};

    let registry = crate::relations_kr::registry(analysis)?;
    let master = stock_symbol::arrow_io::load_committed(canonical, MarketId::Kr)
        .map_err(|e| invalid(format!("KR symbol master: {e}")))?;
    let mut run = SegmentsRun::default();
    let mut figures = Vec::new();
    for entry in crate::relations_kr::cached(analysis, "dart", "bizdoc")? {
        run.documents += 1;
        let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
            *run.unreadable.entry("JSON".to_owned()).or_default() += 1;
            continue;
        };
        let Some(meta) = crate::relations_kr::meta_of(&record) else {
            *run.unreadable.entry("COVER".to_owned()).or_default() += 1;
            continue;
        };
        let groups: Vec<&str> = record["segment_tables"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|table| table["table"].as_str())
            .collect();
        if groups.is_empty() {
            run.untagged += 1;
            continue;
        }
        let at_ns = crate::relations_kr::resolve_ns(meta.receipt_day, entry.written_at_ns);
        let Some(instrument) = registry
            .by_code
            .get(&meta.corp_code)
            .and_then(|e| e.stock_code.as_deref())
            .and_then(|code| {
                master
                    .resolve(&ResolveQuery::any_venue("kis", code, at_ns))
                    .instrument()
                    .map(|id| id.as_str().to_owned())
            })
        else {
            run.filers_unresolved += 1;
            continue;
        };
        let sha = record["document_sha256"].as_str().unwrap_or_default();
        let (made, skipped) = drafts(&meta, &groups, &instrument, sha, entry.written_at_ns);
        for (reason, n) in skipped {
            *run.skipped.entry(reason.to_owned()).or_default() += n;
        }
        run.figures += made.len();
        figures.extend(made);
    }
    run.writes = commit(canonical, &figures, !commit_rows)?;
    Ok(run)
}

#[cfg(test)]
mod tests;
