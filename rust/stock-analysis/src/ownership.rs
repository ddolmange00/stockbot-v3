//! Who holds and trades an instrument's shares (`ownership.v1`, RPT-N5 —
//! `docs/research/2026-10-14-report-gaps-design.md` "RPT-N3–N8"): one row per filing line — an
//! insider's report or trade (`INSIDER`), a 5 %+ holder's report (`MAJOR_HOLDER`), the largest
//! shareholder's or a related party's holding in a periodic report (`LARGEST`).
//!
//! * Sources — the provider cache the `stock-filings` fetchers keep for the instruments in scope
//!   (the runner's interest and the requested ones):
//!   - KR ([`dart`]): OpenDART `elestock` (임원·주요주주 특정증권등 소유상황보고, `elestock_<corp>`)
//!     and `majorstock` (주식등의 대량보유상황보고, `majorstock_<corp>`) — each the company's
//!     whole history in one answer, kept whole; `hyslrSttus` (최대주주 현황,
//!     `largest_<corp>_<year>_<reprt>`) per periodic report of the [`HISTORY_DAYS`] back.
//!   - US ([`form4`]): SEC Form 4 and 4/A (`form4_<cik>_<accession>`, the XML verbatim) of the
//!     [`HISTORY_DAYS`] back — one row per non-derivative transaction (a filing of derivative
//!     rows only gives none, counted).
//! * Field names: OpenDART's guide (DS004 2019021 `majorstock`, 2019022 `elestock`, DS002 2019007
//!   `hyslrSttus`, read 2026-10-14); SEC's `ownershipDocument`.
//! * Available: KR from the receipt's day (`rcept_no`'s first eight digits) the way the report
//!   reads a filing day — the next day's 00:00 UTC; US the acceptance instant (else the same day
//!   rule on the filing date).
//! * Every instrument of the filer (a preferred share beside its common) carries the filer's
//!   rows.
//! * A value the filing does not state is NULL — `-` included — never a 0.
//! * Partition `market=<M>/bucket=<NN>` ([`crate::statements::bucket_of`] of the instrument), the
//!   market's kept filings read into it each run (a partition replaced whole).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use arrow::array::{Date32Array, Float64Array, Int32Array, Int64Array, StringArray};
use arrow::record_batch::RecordBatch;
use serde_json::Value;
use stock_lake::analysis_schema::{OWNERSHIP_DATASET, OWNERSHIP_V1, ownership_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::statements::{BUCKETS, bucket_of, partition};
use crate::table::{Cell, Table, column, opt_date, opt_f64, opt_str};

/// The days of history the fetchers keep (Form 4 filings, the periodic reports' largest
/// shareholders) — one floor for every scoped source, a new instrument in scope included.
pub const HISTORY_DAYS: i64 = 730;

/// The producer's rule version.
pub const RULE_VERSION: &str = "ownership.2026-10-14.1";

/// The columns a row is one of (the commit's key).
const KEY_COLUMNS: [&str; 4] = ["instrument_id", "kind", "receipt_no", "line_no"];

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// An insider's holding report (KR) or trade (US Form 4).
    Insider,
    /// A 5 %+ holder's report (KR 대량보유).
    MajorHolder,
    /// The largest shareholder's or a related party's holding in a periodic report (KR).
    Largest,
}

impl Kind {
    /// Its `kind` code.
    pub fn code(self) -> &'static str {
        match self {
            Kind::Insider => "INSIDER",
            Kind::MajorHolder => "MAJOR_HOLDER",
            Kind::Largest => "LARGEST",
        }
    }

    /// The kind of a `kind` code.
    pub fn from_code(code: &str) -> Option<Kind> {
        [Kind::Insider, Kind::MajorHolder, Kind::Largest]
            .into_iter()
            .find(|kind| kind.code() == code)
    }
}

/// One row of `ownership.v1` (the schema's doc).
#[derive(Clone, Debug, PartialEq)]
pub struct OwnershipRow {
    /// Raw venue ticker (KR code, US ticker).
    pub instrument_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// What the row is.
    pub kind: Kind,
    /// The filing (DART `rcept_no`, SEC accession number).
    pub receipt_no: String,
    /// The line within the filing (a Form 4's transaction, a periodic report's holder), from 0.
    pub line_no: i32,
    /// Who reported (the holder).
    pub reporter: String,
    /// The reporter's relation to the issuer (an officer's title, 등기임원, 본인 · 친인척 …).
    pub role: Option<String>,
    /// The filing's own type (`4` · `4/A`, 대량보유 `일반` · `약식`, the periodic report).
    pub report_type: Option<String>,
    /// The security (Form 4's title, the periodic report's 주식 종류).
    pub security: Option<String>,
    /// Form 4's transaction code (`P`, `S`, `A`, `M`, `F`, `G` …).
    pub transaction_code: Option<String>,
    /// The day the line is of (the transaction day, the periodic report's 결산기준일).
    pub event_date: Option<i32>,
    /// The filing day.
    pub filed_on: i32,
    /// The change in shares the line states (a disposal negative).
    pub shares_change: Option<f64>,
    /// The shares held after it.
    pub shares_after: Option<f64>,
    /// The holding, % of the shares.
    pub holding_pct: Option<f64>,
    /// The change of the holding, percentage points.
    pub holding_pct_change: Option<f64>,
    /// The price per share (Form 4).
    pub price: Option<f64>,
    /// The filing's words (대량보유 보고사유, 비고, an indirect holding).
    pub text: Option<String>,
    /// When this system could know it (module doc).
    pub available_at_ns: i64,
    /// The source (`dart_elestock`, `dart_majorstock`, `dart_hyslr`, `sec_form4`).
    pub source_id: String,
    /// The cache entry it was read from.
    pub source_revision: String,
    /// [`RULE_VERSION`].
    pub rule_version: String,
    /// When the row was made.
    pub computed_at_ns: i64,
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses (no reporter, a non-finite number).
pub fn batch(rows: &[OwnershipRow]) -> Result<RecordBatch> {
    let table = Table::new(ownership_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        if r.reporter.trim().is_empty() {
            return Err(invalid(format!(
                "ownership: {} {} line {} has no reporter",
                r.instrument_id, r.receipt_no, r.line_no
            )));
        }
        let numbers = [
            r.shares_change,
            r.shares_after,
            r.holding_pct,
            r.holding_pct_change,
            r.price,
        ];
        if numbers.iter().flatten().any(|v| !v.is_finite()) {
            return Err(invalid(format!(
                "ownership: {} {} line {} states a non-finite number",
                r.instrument_id, r.receipt_no, r.line_no
            )));
        }
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "kind", s(r.kind.code()))?;
        table.set(&mut c, "receipt_no", s(&r.receipt_no))?;
        table.set(&mut c, "line_no", Cell::I32(r.line_no))?;
        table.set(&mut c, "reporter", s(&r.reporter))?;
        table.set(&mut c, "role", Cell::opt_str(r.role.clone()))?;
        table.set(&mut c, "report_type", Cell::opt_str(r.report_type.clone()))?;
        table.set(&mut c, "security", Cell::opt_str(r.security.clone()))?;
        table.set(
            &mut c,
            "transaction_code",
            Cell::opt_str(r.transaction_code.clone()),
        )?;
        table.set(&mut c, "event_date", Cell::opt_date(r.event_date))?;
        table.set(&mut c, "filed_on", Cell::Date(r.filed_on))?;
        table.set(&mut c, "shares_change", Cell::opt_f64(r.shares_change))?;
        table.set(&mut c, "shares_after", Cell::opt_f64(r.shares_after))?;
        table.set(&mut c, "holding_pct", Cell::opt_f64(r.holding_pct))?;
        table.set(
            &mut c,
            "holding_pct_change",
            Cell::opt_f64(r.holding_pct_change),
        )?;
        table.set(&mut c, "price", Cell::opt_f64(r.price))?;
        table.set(&mut c, "text", Cell::opt_str(r.text.clone()))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "source_id", s(&r.source_id))?;
        table.set(&mut c, "source_revision", s(&r.source_revision))?;
        table.set(&mut c, "rule_version", s(&r.rule_version))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(r.computed_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have, or a kind it does not know.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<OwnershipRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let (instrument, market, kind, receipt, reporter, role, report_type, security) = (
        s("instrument_id")?,
        s("market")?,
        s("kind")?,
        s("receipt_no")?,
        s("reporter")?,
        s("role")?,
        s("report_type")?,
        s("security")?,
    );
    let (code, text, source, revision, rule) = (
        s("transaction_code")?,
        s("text")?,
        s("source_id")?,
        s("source_revision")?,
        s("rule_version")?,
    );
    let line = column::<Int32Array>(batch, "line_no")?;
    let event = column::<Date32Array>(batch, "event_date")?;
    let filed = column::<Date32Array>(batch, "filed_on")?;
    let f = |name: &str| column::<Float64Array>(batch, name);
    let (change, after, pct, pct_change, price) = (
        f("shares_change")?,
        f("shares_after")?,
        f("holding_pct")?,
        f("holding_pct_change")?,
        f("price")?,
    );
    let available = column::<Int64Array>(batch, "available_at_ns")?;
    let computed = column::<Int64Array>(batch, "computed_at_ns")?;
    let owned = |array: &StringArray, i: usize| opt_str(array, i).map(str::to_owned);
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push(OwnershipRow {
            instrument_id: instrument.value(i).to_owned(),
            market: market.value(i).to_owned(),
            kind: Kind::from_code(kind.value(i))
                .ok_or_else(|| invalid(format!("ownership: unknown kind {:?}", kind.value(i))))?,
            receipt_no: receipt.value(i).to_owned(),
            line_no: line.value(i),
            reporter: reporter.value(i).to_owned(),
            role: owned(role, i),
            report_type: owned(report_type, i),
            security: owned(security, i),
            transaction_code: owned(code, i),
            event_date: opt_date(event, i),
            filed_on: filed.value(i),
            shares_change: opt_f64(change, i),
            shares_after: opt_f64(after, i),
            holding_pct: opt_f64(pct, i),
            holding_pct_change: opt_f64(pct_change, i),
            price: opt_f64(price, i),
            text: owned(text, i),
            available_at_ns: available.value(i),
            source_id: source.value(i).to_owned(),
            source_revision: revision.value(i).to_owned(),
            rule_version: rule.value(i).to_owned(),
            computed_at_ns: computed.value(i),
        });
    }
    Ok(out)
}

fn sort_key(row: &OwnershipRow) -> (&str, Kind, &str, i32) {
    (&row.instrument_id, row.kind, &row.receipt_no, row.line_no)
}

/// Commits one bucket's rows (the partition replaced whole; unchanged content, clock aside,
/// writes nothing). A line stated twice keeps the first.
///
/// # Errors
///
/// The lake refused the commit.
pub fn commit(
    lake: &Path,
    market: &str,
    bucket: u32,
    mut rows: Vec<OwnershipRow>,
) -> Result<CommitReport> {
    rows.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    rows.dedup_by(|next, kept| sort_key(next) == sort_key(kept));
    commit_one(
        lake,
        OWNERSHIP_DATASET,
        OWNERSHIP_V1,
        &partition(market, bucket),
        batch(&rows)?,
        &KEY_COLUMNS,
        &[format!("rule:{RULE_VERSION}")],
    )
}

/// Every row of `instrument` in `market`; `None` when its bucket has none.
///
/// # Errors
///
/// The bucket cannot be read.
pub fn read(lake: &Path, market: &str, instrument: &str) -> Result<Option<Vec<OwnershipRow>>> {
    let Some((_, batches)) = read_committed(
        lake,
        OWNERSHIP_DATASET,
        &partition(market, bucket_of(instrument)),
    )?
    else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for batch in &batches {
        let ids = column::<StringArray>(batch, "instrument_id")?;
        for i in 0..batch.num_rows() {
            if ids.value(i) == instrument {
                out.extend(rows_of(&batch.slice(i, 1))?);
            }
        }
    }
    Ok(Some(out))
}

/// The instant a filing of `day` (Date32) is available from when no instant is stated: the next
/// day's 00:00 UTC (the report's filing-day rule).
pub fn day_after_ns(day: i32) -> i64 {
    (i64::from(day) + 1) * 86_400_000_000_000
}

pub mod dart {
    //! OpenDART's ownership answers (module doc of [`super`]): `elestock`, `majorstock` and
    //! `hyslrSttus` rows, numbers as text with thousands separators, `-` = not stated.

    use serde_json::Value;

    use super::{Kind, OwnershipRow, RULE_VERSION, day_after_ns};
    use crate::time::parse_date;

    /// A text field; `None` when empty or `-`.
    fn text<'a>(row: &'a Value, name: &str) -> Option<&'a str> {
        row[name]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "-")
    }

    /// A number field (thousands separators read); `None` when not stated.
    fn number(row: &Value, name: &str) -> Option<f64> {
        text(row, name)
            .and_then(|t| t.replace(',', "").parse::<f64>().ok())
            .filter(|v| v.is_finite())
    }

    /// The receipt's day (Date32) — `rcept_no`'s first eight digits.
    pub fn receipt_day(receipt: &str) -> Option<i32> {
        let digits = receipt.get(..8)?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parse_date(&format!(
            "{}-{}-{}",
            &digits[..4],
            &digits[4..6],
            &digits[6..8]
        ))
        .ok()
    }

    /// A periodic report's name of its `reprt_code`.
    pub fn report_name(reprt: &str) -> Option<&'static str> {
        match reprt {
            "11011" => Some("사업보고서"),
            "11012" => Some("반기보고서"),
            "11013" => Some("1분기보고서"),
            "11014" => Some("3분기보고서"),
            _ => None,
        }
    }

    /// The rows of one answer's `list`: (receipt, line, row) of each row with a receipt and a
    /// reporter.
    fn lines<'a>(
        payload: &'a Value,
        reporter_field: &'a str,
    ) -> impl Iterator<Item = (&'a str, i32, i32, &'a str, &'a Value)> + 'a {
        payload["list"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(move |(index, row)| {
                let receipt = text(row, "rcept_no")?;
                let day = receipt_day(receipt)?;
                let reporter = text(row, reporter_field)?;
                Some((
                    receipt,
                    i32::try_from(index).unwrap_or(i32::MAX),
                    day,
                    reporter,
                    row,
                ))
            })
    }

    /// A row of the given parts (the rest stated by the caller).
    #[allow(clippy::too_many_arguments)]
    fn base(
        instrument: &str,
        kind: Kind,
        receipt: &str,
        line_no: i32,
        reporter: &str,
        day: i32,
        source: &str,
        revision: &str,
        computed_at_ns: i64,
    ) -> OwnershipRow {
        OwnershipRow {
            instrument_id: instrument.to_owned(),
            market: "KR".to_owned(),
            kind,
            receipt_no: receipt.to_owned(),
            line_no,
            reporter: reporter.to_owned(),
            role: None,
            report_type: None,
            security: None,
            transaction_code: None,
            event_date: None,
            filed_on: day,
            shares_change: None,
            shares_after: None,
            holding_pct: None,
            holding_pct_change: None,
            price: None,
            text: None,
            available_at_ns: day_after_ns(day),
            source_id: source.to_owned(),
            source_revision: revision.to_owned(),
            rule_version: RULE_VERSION.to_owned(),
            computed_at_ns,
        }
    }

    /// `elestock` (임원·주요주주 특정증권등 소유상황보고): one row per report — the holding
    /// (`sp_stock_lmp_cnt`, `_rate`) and its change (`_irds_cnt`, `_irds_rate`); the role from
    /// 등기여부 · 직위 · 주요주주.
    pub fn elestock_rows(
        payload: &Value,
        instrument: &str,
        revision: &str,
        computed_at_ns: i64,
    ) -> Vec<OwnershipRow> {
        lines(payload, "repror")
            .map(|(receipt, _, day, reporter, row)| {
                let role: Vec<&str> =
                    ["isu_exctv_rgist_at", "isu_exctv_ofcps", "isu_main_shrholdr"]
                        .into_iter()
                        .filter_map(|name| text(row, name))
                        .collect();
                OwnershipRow {
                    role: (!role.is_empty()).then(|| role.join(" · ")),
                    shares_change: number(row, "sp_stock_lmp_irds_cnt"),
                    shares_after: number(row, "sp_stock_lmp_cnt"),
                    holding_pct: number(row, "sp_stock_lmp_rate"),
                    holding_pct_change: number(row, "sp_stock_lmp_irds_rate"),
                    ..base(
                        instrument,
                        Kind::Insider,
                        receipt,
                        0,
                        reporter,
                        day,
                        "dart_elestock",
                        revision,
                        computed_at_ns,
                    )
                }
            })
            .collect()
    }

    /// `majorstock` (주식등의 대량보유상황보고): one row per report — the holding (`stkqy`,
    /// `stkrt`), its change (`stkqy_irds`, `stkrt_irds`), the report's type (`report_tp`) and
    /// reason (`report_resn`).
    pub fn majorstock_rows(
        payload: &Value,
        instrument: &str,
        revision: &str,
        computed_at_ns: i64,
    ) -> Vec<OwnershipRow> {
        lines(payload, "repror")
            .map(|(receipt, _, day, reporter, row)| OwnershipRow {
                report_type: text(row, "report_tp").map(str::to_owned),
                shares_change: number(row, "stkqy_irds"),
                shares_after: number(row, "stkqy"),
                holding_pct: number(row, "stkrt"),
                holding_pct_change: number(row, "stkrt_irds"),
                text: text(row, "report_resn").map(str::to_owned),
                ..base(
                    instrument,
                    Kind::MajorHolder,
                    receipt,
                    0,
                    reporter,
                    day,
                    "dart_majorstock",
                    revision,
                    computed_at_ns,
                )
            })
            .collect()
    }

    /// `hyslrSttus` (최대주주 현황) of the periodic report `reprt`: one row per holder line (the
    /// group's total line, as the report states it, included) — the period-end holding
    /// (`trmend_posesn_stock_co`, `_qota_rt`), its change over the period (against `bsis_…`),
    /// the relation (`relate`), the share kind (`stock_knd`), 결산기준일 (`stlm_dt`), 비고 (`rm`).
    pub fn largest_rows(
        payload: &Value,
        reprt: &str,
        instrument: &str,
        revision: &str,
        computed_at_ns: i64,
    ) -> Vec<OwnershipRow> {
        lines(payload, "nm")
            .map(|(receipt, line, day, reporter, row)| {
                let (start, end) = (
                    number(row, "bsis_posesn_stock_co"),
                    number(row, "trmend_posesn_stock_co"),
                );
                let (start_pct, end_pct) = (
                    number(row, "bsis_posesn_stock_qota_rt"),
                    number(row, "trmend_posesn_stock_qota_rt"),
                );
                OwnershipRow {
                    role: text(row, "relate").map(str::to_owned),
                    report_type: report_name(reprt).map(str::to_owned),
                    security: text(row, "stock_knd").map(str::to_owned),
                    event_date: text(row, "stlm_dt").and_then(|d| parse_date(d).ok()),
                    shares_change: start.zip(end).map(|(s, e)| e - s),
                    shares_after: end,
                    holding_pct: end_pct,
                    holding_pct_change: start_pct.zip(end_pct).map(|(s, e)| e - s),
                    text: text(row, "rm").map(str::to_owned),
                    ..base(
                        instrument,
                        Kind::Largest,
                        receipt,
                        line,
                        reporter,
                        day,
                        "dart_hyslr",
                        revision,
                        computed_at_ns,
                    )
                }
            })
            .collect()
    }
}

pub mod form4 {
    //! SEC Form 4 / 4/A (`ownershipDocument`, module doc of [`super`]): the reporting owners and
    //! the non-derivative transactions; the derivative table is not read.

    use quick_xml::Reader;
    use quick_xml::events::Event;

    use super::{Kind, OwnershipRow, RULE_VERSION, day_after_ns};
    use crate::time::parse_date;

    /// A reporting owner.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct Owner {
        /// `rptOwnerName`.
        pub name: String,
        /// Director · officer (its title) · 10 % owner · other (its text), as stated.
        pub roles: Vec<String>,
        /// `officerTitle` as stated, whatever the officer flag (`None` when empty) — the company
        /// analysis's insider row reads it (`parse_form4_xml`'s `officer_role`).
        pub officer_title: Option<String>,
        /// `isTenPercentOwner` set.
        pub ten_percent_owner: bool,
    }

    /// A non-derivative transaction.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Transaction {
        /// `securityTitle`.
        pub security: Option<String>,
        /// `transactionDate` (YYYY-MM-DD).
        pub date: Option<String>,
        /// `transactionCode`.
        pub code: Option<String>,
        /// `transactionShares`.
        pub shares: Option<f64>,
        /// `transactionPricePerShare`.
        pub price: Option<f64>,
        /// `transactionAcquiredDisposedCode` (`A` | `D`).
        pub acquired_disposed: Option<String>,
        /// `sharesOwnedFollowingTransaction`.
        pub after: Option<f64>,
        /// `directOrIndirectOwnership` (`D` | `I`).
        pub direct_indirect: Option<String>,
    }

    /// What a filing states.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Filing {
        /// The reporting owners.
        pub owners: Vec<Owner>,
        /// The non-derivative transactions, in the document's order.
        pub transactions: Vec<Transaction>,
    }

    fn flag(text: &str) -> bool {
        matches!(text.trim(), "1" | "true" | "TRUE" | "True")
    }

    fn number(text: &str) -> Option<f64> {
        text.trim()
            .replace(',', "")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
    }

    /// Reads an `ownershipDocument` (entities resolved, each value trimmed).
    ///
    /// # Errors
    ///
    /// XML the reader cannot read.
    pub fn parse(xml: &str) -> Result<Filing, String> {
        let mut reader = Reader::from_str(xml);
        let mut path: Vec<String> = Vec::new();
        let mut text = String::new();
        let mut filing = Filing::default();
        // The owner's relationship flags, until the owner closes.
        let mut flags: Vec<(String, bool)> = Vec::new();
        let mut title = String::new();
        let mut other = String::new();
        loop {
            match reader.read_event() {
                Err(error) => return Err(format!("form 4 XML: {error}")),
                Ok(Event::Eof) => break,
                Ok(Event::Start(start)) => {
                    let name = String::from_utf8_lossy(start.local_name().as_ref()).into_owned();
                    text.clear();
                    let parent = path.last().map(String::as_str);
                    match (parent, name.as_str()) {
                        (_, "reportingOwner") => {
                            filing.owners.push(Owner::default());
                            flags.clear();
                            title.clear();
                            other.clear();
                        }
                        (Some("nonDerivativeTable"), "nonDerivativeTransaction") => {
                            filing.transactions.push(Transaction::default());
                        }
                        _ => {}
                    }
                    path.push(name);
                }
                Ok(Event::Text(chunk)) => {
                    text.push_str(&chunk.decode().map_err(|e| format!("form 4 XML: {e}"))?);
                }
                Ok(Event::CData(chunk)) => {
                    text.push_str(&chunk.decode().map_err(|e| format!("form 4 XML: {e}"))?);
                }
                Ok(Event::GeneralRef(entity)) => {
                    if let Ok(Some(c)) = entity.resolve_char_ref() {
                        text.push(c);
                    } else {
                        let name = entity.decode().map_err(|e| format!("form 4 XML: {e}"))?;
                        match quick_xml::escape::resolve_xml_entity(&name) {
                            Some(resolved) => text.push_str(resolved),
                            None => {
                                text.push('&');
                                text.push_str(&name);
                                text.push(';');
                            }
                        }
                    }
                }
                Ok(Event::End(_)) => {
                    let value = text.trim().to_owned();
                    let names: Vec<&str> = path.iter().map(String::as_str).collect();
                    let within = |name: &str| names.contains(&name);
                    match names.as_slice() {
                        [.., "reportingOwnerId", "rptOwnerName"] => {
                            if let Some(owner) = filing.owners.last_mut() {
                                owner.name = value.clone();
                            }
                        }
                        [.., "reportingOwnerRelationship", field] => match *field {
                            "isDirector" | "isOfficer" | "isTenPercentOwner" | "isOther" => {
                                flags.push(((*field).to_owned(), flag(&value)));
                            }
                            "officerTitle" => title = value.clone(),
                            "otherText" => other = value.clone(),
                            _ => {}
                        },
                        [.., "reportingOwner"] => {
                            if let Some(owner) = filing.owners.last_mut() {
                                owner.officer_title = (!title.is_empty()).then(|| title.clone());
                                owner.ten_percent_owner = flags
                                    .iter()
                                    .any(|(field, on)| *on && field == "isTenPercentOwner");
                                for (field, on) in &flags {
                                    if !on {
                                        continue;
                                    }
                                    owner.roles.push(match field.as_str() {
                                        "isDirector" => "Director".to_owned(),
                                        "isOfficer" if !title.is_empty() => title.clone(),
                                        "isOfficer" => "Officer".to_owned(),
                                        "isTenPercentOwner" => "10% Owner".to_owned(),
                                        _ if !other.is_empty() => other.clone(),
                                        _ => "Other".to_owned(),
                                    });
                                }
                            }
                        }
                        _ if within("nonDerivativeTransaction") => {
                            if let Some(row) = filing.transactions.last_mut() {
                                let stated = (!value.is_empty()).then(|| value.clone());
                                match names.as_slice() {
                                    [.., "securityTitle", "value"] => row.security = stated,
                                    [.., "transactionDate", "value"] => {
                                        row.date = stated.map(|d| d.chars().take(10).collect());
                                    }
                                    [.., "transactionCoding", "transactionCode"] => {
                                        row.code = stated;
                                    }
                                    [.., "transactionShares", "value"] => {
                                        row.shares = number(&value);
                                    }
                                    [.., "transactionPricePerShare", "value"] => {
                                        row.price = number(&value);
                                    }
                                    [.., "transactionAcquiredDisposedCode", "value"] => {
                                        row.acquired_disposed = stated;
                                    }
                                    [.., "sharesOwnedFollowingTransaction", "value"] => {
                                        row.after = number(&value);
                                    }
                                    [.., "directOrIndirectOwnership", "value"] => {
                                        row.direct_indirect = stated;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                    path.pop();
                    text.clear();
                }
                Ok(_) => {}
            }
        }
        Ok(filing)
    }

    /// The rows of one kept filing (`record` = the cache entry's JSON: `accession`, `form`,
    /// `filed` (YYYY-MM-DD), `accepted` (RFC 3339, may be absent), `xml`) for `instrument`: one
    /// per non-derivative transaction — a disposal's shares negative.
    ///
    /// # Errors
    ///
    /// A record without its accession, its filing day or its XML, or XML the reader cannot read.
    pub fn rows(
        record: &serde_json::Value,
        instrument: &str,
        revision: &str,
        computed_at_ns: i64,
    ) -> Result<Vec<OwnershipRow>, String> {
        let field = |name: &str| {
            record[name]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
        };
        let (Some(accession), Some(filed), Some(xml)) =
            (field("accession"), field("filed"), field("xml"))
        else {
            return Err("form 4 record without accession, filed or xml".to_owned());
        };
        let filed_on = parse_date(filed.get(..10).unwrap_or(filed))
            .map_err(|e| format!("form 4 {accession}: {e}"))?;
        let available_at_ns = field("accepted")
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .and_then(|t| t.timestamp_nanos_opt())
            .unwrap_or_else(|| day_after_ns(filed_on));
        let filing = parse(xml).map_err(|e| format!("{accession}: {e}"))?;
        let reporter = filing
            .owners
            .iter()
            .map(|owner| owner.name.as_str())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if reporter.is_empty() {
            return Err(format!("form 4 {accession}: no reporting owner"));
        }
        let mut roles: Vec<String> = filing
            .owners
            .iter()
            .map(|owner| owner.roles.join(", "))
            .filter(|roles| !roles.is_empty())
            .collect();
        roles.dedup();
        let role = (!roles.is_empty()).then(|| roles.join("; "));
        Ok(filing
            .transactions
            .iter()
            .enumerate()
            .map(|(index, t)| OwnershipRow {
                instrument_id: instrument.to_owned(),
                market: "US".to_owned(),
                kind: Kind::Insider,
                receipt_no: accession.to_owned(),
                line_no: i32::try_from(index).unwrap_or(i32::MAX),
                reporter: reporter.clone(),
                role: role.clone(),
                report_type: field("form").map(str::to_owned),
                security: t.security.clone(),
                transaction_code: t.code.clone(),
                event_date: t.date.as_deref().and_then(|d| parse_date(d).ok()),
                filed_on,
                shares_change: match (t.shares, t.acquired_disposed.as_deref()) {
                    (Some(shares), Some("A")) => Some(shares),
                    (Some(shares), Some("D")) => Some(-shares),
                    _ => None,
                },
                shares_after: t.after,
                holding_pct: None,
                holding_pct_change: None,
                price: t.price,
                text: (t.direct_indirect.as_deref() == Some("I")).then(|| "간접 보유".to_owned()),
                available_at_ns,
                source_id: "sec_form4".to_owned(),
                source_revision: revision.to_owned(),
                rule_version: RULE_VERSION.to_owned(),
                computed_at_ns,
            })
            .collect())
    }
}

/// What [`produce`] did.
#[derive(Clone, Debug, Default)]
pub struct OwnershipRun {
    /// Cache entries read.
    pub entries: usize,
    /// Entries of a filer no instrument names.
    pub unmapped: usize,
    /// Entries that could not be read (not JSON, a Form 4 the reader refused), by why.
    pub unreadable: BTreeMap<String, usize>,
    /// Form 4 filings with no non-derivative transaction.
    pub derivative_only: usize,
    /// Instruments written.
    pub instruments: usize,
    /// Rows made.
    pub rows: usize,
    /// The bucket commits (empty on a dry run).
    pub commits: Vec<CommitReport>,
}

/// Every cache entry of `source` / `kind` of the analysis lake `lake`.
fn cached(lake: &Path, source: &str, kind: &str) -> Result<Vec<crate::provider_cache::CacheRow>> {
    let mut out = Vec::new();
    for bucket in 0..crate::provider_cache::buckets_of(kind) {
        let partition = format!("source={source}/kind={kind}/bucket={bucket:04}");
        let (_, rows) = crate::docstore::read::<crate::provider_cache::CacheRow>(
            lake,
            &crate::provider_cache::CACHE_SPEC,
            &partition,
        )?;
        out.extend(rows);
    }
    Ok(out)
}

/// The run of `market` (module doc): the kept filings of the analysis lake `lake`, each at every
/// instrument of its filer (KR the `opendart_corp_code` references, US the SEC CIK references, as
/// of `now_ns`), committed one bucket at a time when `commit_rows`.
///
/// # Errors
///
/// A market other than KR or US, a partition that cannot be read, or a commit the lake refused.
pub fn produce(market: &str, lake: &Path, now_ns: i64, commit_rows: bool) -> Result<OwnershipRun> {
    let mut run = OwnershipRun::default();
    let mut by_bucket: BTreeMap<u32, Vec<OwnershipRow>> = BTreeMap::new();
    let mut instruments: BTreeSet<String> = BTreeSet::new();
    let mut take = |rows: Vec<OwnershipRow>, by_bucket: &mut BTreeMap<u32, Vec<OwnershipRow>>| {
        for row in rows {
            instruments.insert(row.instrument_id.clone());
            by_bucket
                .entry(bucket_of(&row.instrument_id))
                .or_default()
                .push(row);
        }
    };
    match market {
        "KR" => {
            let mut of_corp: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (instrument, corp) in crate::statements::kr::corp_codes(lake, now_ns)? {
                of_corp.entry(corp).or_default().push(instrument);
            }
            for kind in ["elestock", "majorstock", "largest"] {
                for entry in cached(lake, "dart", kind)? {
                    run.entries += 1;
                    let mut parts = entry.cache_key.split('_').skip(1);
                    let Some(targets) = parts.next().and_then(|corp| of_corp.get(corp)) else {
                        run.unmapped += 1;
                        continue;
                    };
                    let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
                        *run.unreadable.entry("JSON".to_owned()).or_default() += 1;
                        continue;
                    };
                    let reprt = parts.nth(1).unwrap_or_default();
                    for instrument in targets {
                        let rows = match kind {
                            "elestock" => dart::elestock_rows(
                                &record["payload"],
                                instrument,
                                &entry.cache_key,
                                now_ns,
                            ),
                            "majorstock" => dart::majorstock_rows(
                                &record["payload"],
                                instrument,
                                &entry.cache_key,
                                now_ns,
                            ),
                            _ => dart::largest_rows(
                                &record["payload"],
                                reprt,
                                instrument,
                                &entry.cache_key,
                                now_ns,
                            ),
                        };
                        take(rows, &mut by_bucket);
                    }
                }
            }
        }
        "US" => {
            let mut of_cik: BTreeMap<i64, Vec<String>> = BTreeMap::new();
            for (instrument, cik) in crate::statements::us::ciks(lake, now_ns)? {
                of_cik.entry(cik).or_default().push(instrument);
            }
            for entry in cached(lake, "sec", "form4")? {
                run.entries += 1;
                let Some(targets) = entry
                    .cache_key
                    .split('_')
                    .nth(1)
                    .and_then(|cik| cik.parse::<i64>().ok())
                    .and_then(|cik| of_cik.get(&cik))
                else {
                    run.unmapped += 1;
                    continue;
                };
                let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
                    *run.unreadable.entry("JSON".to_owned()).or_default() += 1;
                    continue;
                };
                for (i, instrument) in targets.iter().enumerate() {
                    match form4::rows(&record, instrument, &entry.cache_key, now_ns) {
                        Ok(rows) => {
                            run.derivative_only += usize::from(i == 0 && rows.is_empty());
                            take(rows, &mut by_bucket);
                        }
                        Err(_) => {
                            if i == 0 {
                                *run.unreadable.entry("FORM4".to_owned()).or_default() += 1;
                            }
                            break;
                        }
                    }
                }
            }
        }
        other => return Err(invalid(format!("ownership: market {other:?} is KR or US"))),
    }
    run.instruments = instruments.len();
    for bucket in 0..BUCKETS {
        let Some(rows) = by_bucket.remove(&bucket) else {
            continue;
        };
        run.rows += rows.len();
        if commit_rows && !rows.is_empty() {
            run.commits.push(commit(lake, market, bucket, rows)?);
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests;
