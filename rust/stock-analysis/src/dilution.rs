//! The dilution ledger (`dilution.v1`, RPT-N4 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): per KR convertible, warrant and exchangeable bond series, its issue terms and
//! every later state a filing states — one row per filing × series.
//!
//! * `ISSUE` ([`decisions`]): OpenDART DS005 `cvbdIsDecsn` · `bdwtIsDecsn` · `exbdIsDecsn` (the
//!   field names of the guide, apiId 2020033–35, read 2026-10-14), as the provider cache keeps
//!   them (`governance_<corp>_<endpoint>_<from>_<to>`, `request` + `payload`; the Python governance
//!   loader's windows and `stock-filings dart-dilution`'s whole history alike, a decision stated
//!   twice kept once): series (`bd_tm`), face (`bd_fta`), price (`cv_prc` / `ex_prc`), the shares
//!   it converts into, the refix floor, the conversion window, the maturity, the payment day.
//! * `REFIX` and `EXERCISE` ([`documents`]): the exchange filings `stock-filings dart-dilution`
//!   keeps (`dilutiondoc_<rcept_no>`, the document as filed) — 전환가액·신주인수권행사가액·교환가액의
//!   조정 (the before and after price, the unexercised face and the convertible shares after,
//!   the day it applies from) and 전환청구권·신주인수권·교환청구권 행사 (the claims' shares; the
//!   series' balance as of the filing: the face at issue, the unconverted balance, the price and
//!   the convertible shares — the balance row is the state, prior conversions included; the claims
//!   are not summed into it). Read by label, not position ([`crate::dart_tables`]).
//! * `ACQUIRE` ([`documents`]): the exchange filing 사채(…)발행후만기전사채취득 — the issuer's
//!   acquisition of its own bonds before maturity (the same `pblntf_ty=I` listing): the face
//!   acquired, the day, the price, and the face left after it (취득후 권면총액·잔액) — the
//!   series' outstanding from that day. The issuer's resale of acquired bonds (a voluntary
//!   filing, 만기전취득후재매각) is not read: until the next adjustment or claims filing a
//!   resold face is not in the balance.
//! * A series is (bond, 회차); its state at an instant is its latest filing's. A filing of a kind
//!   the parser does not read is counted with its title, never guessed.
//! * Available: from the receipt's day (`rcept_no`'s first eight digits) — the next day's 00:00 UTC.
//! * Partition `market=KR/bucket=<NN>` ([`crate::statements::bucket_of`] of the instrument), every
//!   kept filing read into it each run (replaced whole); each instrument of the filer carries its
//!   rows.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use arrow::array::{Date32Array, Float64Array, Int32Array, Int64Array, StringArray};
use arrow::record_batch::RecordBatch;
use serde_json::Value;
use stock_lake::analysis_schema::{DILUTION_DATASET, DILUTION_V1, dilution_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::dart_tables::{date_in, key};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::ownership::day_after_ns;
use crate::statements::{BUCKETS, bucket_of, partition};
use crate::table::{Cell, Table, column, opt_date, opt_f64, opt_str};

/// The producer's rule version.
pub const RULE_VERSION: &str = "dilution.2026-10-14.1";

/// The columns a row is one of (the commit's key).
const KEY_COLUMNS: [&str; 6] = [
    "instrument_id",
    "bond",
    "series",
    "event",
    "receipt_no",
    "line_no",
];

/// The bond.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Bond {
    /// 전환사채.
    Cb,
    /// 신주인수권부사채.
    Bw,
    /// 교환사채.
    Eb,
}

impl Bond {
    /// Its `bond` code.
    pub fn code(self) -> &'static str {
        match self {
            Bond::Cb => "CB",
            Bond::Bw => "BW",
            Bond::Eb => "EB",
        }
    }

    /// The bond of a `bond` code.
    pub fn from_code(code: &str) -> Option<Bond> {
        [Bond::Cb, Bond::Bw, Bond::Eb]
            .into_iter()
            .find(|bond| bond.code() == code)
    }

    /// The bond a text names (`전환사채`, `신주인수권`, `교환사채` / `교환가액` …), if one.
    pub fn named_in(text: &str) -> Option<Bond> {
        let k = key(text);
        if k.contains("신주인수권") {
            Some(Bond::Bw)
        } else if k.contains("교환") {
            Some(Bond::Eb)
        } else if k.contains("전환") {
            Some(Bond::Cb)
        } else {
            None
        }
    }
}

/// What a row records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Event {
    /// The issue decision (its terms).
    Issue,
    /// A price adjustment (refixing).
    Refix,
    /// Claims (conversions, exercises, exchanges) and the balance after them.
    Exercise,
    /// The issuer's acquisition before maturity and the face left after it.
    Acquire,
}

impl Event {
    /// Its `event` code.
    pub fn code(self) -> &'static str {
        match self {
            Event::Issue => "ISSUE",
            Event::Refix => "REFIX",
            Event::Exercise => "EXERCISE",
            Event::Acquire => "ACQUIRE",
        }
    }

    /// The event of an `event` code.
    pub fn from_code(code: &str) -> Option<Event> {
        [Event::Issue, Event::Refix, Event::Exercise, Event::Acquire]
            .into_iter()
            .find(|event| event.code() == code)
    }
}

/// One row of `dilution.v1` (the schema's doc).
#[derive(Clone, Debug, PartialEq)]
pub struct DilutionRow {
    /// The KR code.
    pub instrument_id: String,
    /// `KR`.
    pub market: String,
    /// The bond.
    pub bond: Bond,
    /// The series (회차), as filed.
    pub series: String,
    /// What the row records.
    pub event: Event,
    /// The filing.
    pub receipt_no: String,
    /// The series' place in the filing, from 0.
    pub line_no: i32,
    /// The day it is of (the decision, the day a price applies from, the last claim).
    pub event_date: Option<i32>,
    /// The filing day.
    pub filed_on: i32,
    /// The face at issue (won).
    pub face_amount: Option<f64>,
    /// The face not yet converted / exercised / exchanged (won).
    pub outstanding: Option<f64>,
    /// The conversion / exercise / exchange price (won per share).
    pub price: Option<f64>,
    /// The price before a refixing.
    pub price_before: Option<f64>,
    /// The refix floor (won).
    pub refix_floor: Option<f64>,
    /// The shares claimed in the filing (an exercise); the shares the issue converts into (an
    /// issue).
    pub shares: Option<f64>,
    /// The shares the outstanding face converts into, after the filing.
    pub convertible_shares: Option<f64>,
    /// The face the issuer acquired before maturity (an acquisition).
    pub acquired_face: Option<f64>,
    /// The conversion window's first day.
    pub convertible_from: Option<i32>,
    /// Its last day.
    pub convertible_to: Option<i32>,
    /// The maturity.
    pub matures_on: Option<i32>,
    /// The payment (issue) day.
    pub paid_on: Option<i32>,
    /// The filing's words (the bond's kind, the exchange target, the reason).
    pub text: Option<String>,
    /// When this system could know it.
    pub available_at_ns: i64,
    /// `dart_ds005`, `dart_exchange_filing`.
    pub source_id: String,
    /// The cache entry it was read from.
    pub source_revision: String,
    /// [`RULE_VERSION`].
    pub rule_version: String,
    /// When the row was made.
    pub computed_at_ns: i64,
}

impl DilutionRow {
    /// A row of the parts every row has (the rest not stated).
    #[allow(clippy::too_many_arguments)]
    fn new(
        instrument: &str,
        bond: Bond,
        series: &str,
        event: Event,
        receipt: &str,
        line_no: i32,
        filed_on: i32,
        source: &str,
        revision: &str,
        computed_at_ns: i64,
    ) -> DilutionRow {
        DilutionRow {
            instrument_id: instrument.to_owned(),
            market: "KR".to_owned(),
            bond,
            series: series.to_owned(),
            event,
            receipt_no: receipt.to_owned(),
            line_no,
            event_date: None,
            filed_on,
            face_amount: None,
            outstanding: None,
            price: None,
            price_before: None,
            refix_floor: None,
            shares: None,
            convertible_shares: None,
            acquired_face: None,
            convertible_from: None,
            convertible_to: None,
            matures_on: None,
            paid_on: None,
            text: None,
            available_at_ns: day_after_ns(filed_on),
            source_id: source.to_owned(),
            source_revision: revision.to_owned(),
            rule_version: RULE_VERSION.to_owned(),
            computed_at_ns,
        }
    }
}

/// A DART number (`1,000,000,000`, `2,000,000,000원`, `-0.31`); `None` for `-`, empty or text.
pub fn number(text: &str) -> Option<f64> {
    let cleaned: String = text
        .trim()
        .trim_end_matches('원')
        .chars()
        .filter(|c| *c != ',' && !c.is_whitespace())
        .collect();
    if cleaned.is_empty() || cleaned == "-" {
        return None;
    }
    cleaned.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The day (Date32) of a text stating one (`2026-07-28`, `2026년 04월 01일`).
fn day(text: &str) -> Option<i32> {
    date_in(text).map(crate::time::date32)
}

/// The receipt's day (Date32) — `rcept_no`'s first eight digits.
fn receipt_day(receipt: &str) -> Option<i32> {
    let digits = receipt.get(..8)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    crate::time::parse_date(&format!(
        "{}-{}-{}",
        &digits[..4],
        &digits[4..6],
        &digits[6..8]
    ))
    .ok()
}

pub mod decisions {
    //! DS005 issue decisions (module doc of [`super`]).

    use serde_json::Value;

    use super::{Bond, DilutionRow, Event, day, number, receipt_day};

    /// The endpoints read, and their bond.
    pub const ENDPOINTS: [(&str, Bond); 3] = [
        ("cvbdIsDecsn", Bond::Cb),
        ("bdwtIsDecsn", Bond::Bw),
        ("exbdIsDecsn", Bond::Eb),
    ];

    /// The `ISSUE` rows of one answer of `endpoint` for `instrument`.
    pub fn rows(
        endpoint: &str,
        payload: &Value,
        instrument: &str,
        revision: &str,
        computed_at_ns: i64,
    ) -> Vec<DilutionRow> {
        let Some(bond) = ENDPOINTS
            .iter()
            .find(|(name, _)| *name == endpoint)
            .map(|(_, bond)| *bond)
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for row in payload["list"].as_array().into_iter().flatten() {
            let text = |name: &str| {
                row[name]
                    .as_str()
                    .map(str::trim)
                    .filter(|t| !t.is_empty() && *t != "-")
            };
            let num = |name: &str| text(name).and_then(number);
            let date = |name: &str| text(name).and_then(day);
            let (Some(receipt), Some(series)) = (text("rcept_no"), text("bd_tm")) else {
                continue;
            };
            let Some(filed_on) = receipt_day(receipt) else {
                continue;
            };
            let (price, shares, from, to, words) = match bond {
                Bond::Cb => (
                    num("cv_prc"),
                    num("cvisstk_cnt"),
                    date("cvrqpd_bgd"),
                    date("cvrqpd_edd"),
                    text("bd_knd").map(str::to_owned),
                ),
                Bond::Bw => (
                    num("ex_prc"),
                    num("nstk_isstk_cnt"),
                    date("expd_bgd"),
                    date("expd_edd"),
                    match (text("bd_knd"), text("bdwt_div_atn")) {
                        (Some(kind), Some(split)) => Some(format!("{kind} ({split})")),
                        (kind, split) => kind.or(split).map(str::to_owned),
                    },
                ),
                Bond::Eb => (
                    num("ex_prc"),
                    num("extg_stkcnt"),
                    date("exrqpd_bgd"),
                    date("exrqpd_edd"),
                    match (text("bd_knd"), text("extg")) {
                        (Some(kind), Some(target)) => Some(format!("{kind} — 교환대상 {target}")),
                        (kind, target) => kind.or(target).map(str::to_owned),
                    },
                ),
            };
            let face = num("bd_fta");
            out.push(DilutionRow {
                event_date: date("bddd"),
                face_amount: face,
                outstanding: face,
                price,
                refix_floor: num("act_mktprcfl_cvprc_lwtrsprc"),
                shares,
                convertible_shares: shares,
                convertible_from: from,
                convertible_to: to,
                matures_on: date("bd_mtd"),
                paid_on: date("pymd"),
                text: words,
                ..DilutionRow::new(
                    instrument,
                    bond,
                    series,
                    Event::Issue,
                    receipt,
                    0,
                    filed_on,
                    "dart_ds005",
                    revision,
                    computed_at_ns,
                )
            });
        }
        out
    }
}

pub mod documents {
    //! The exchange filings (module doc of [`super`]): a price adjustment or claims, read by
    //! label from the form's tables.

    use std::collections::BTreeMap;

    use super::{Bond, Event, day, number};
    use crate::dart_tables::{key, table_rows};

    /// What one filing states about one series.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Stated {
        /// The series (회차).
        pub series: String,
        /// The price before (an adjustment).
        pub price_before: Option<f64>,
        /// The price (after an adjustment; the series' price in a claims filing).
        pub price: Option<f64>,
        /// The face at issue (a claims filing's balance row).
        pub face: Option<f64>,
        /// The face not yet converted.
        pub outstanding: Option<f64>,
        /// The shares claimed in the filing.
        pub shares: Option<f64>,
        /// The convertible shares after the filing.
        pub convertible_shares: Option<f64>,
        /// The face acquired before maturity (an acquisition).
        pub acquired_face: Option<f64>,
        /// The last claim day (claims), the day the price applies from (an adjustment), the
        /// acquisition day.
        pub day: Option<i32>,
    }

    /// One filing read: its bond, what it records and the series it states.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Read {
        /// The bond.
        pub bond: Bond,
        /// An adjustment or claims.
        pub event: Event,
        /// The series, in the filing's order.
        pub series: Vec<Stated>,
    }

    /// Whether a filing name is one this parser reads (an adjustment, claims or an acquisition
    /// before maturity of a bond — a convertible preferred share's is not).
    pub fn is_read(report_name: &str) -> bool {
        let k = key(report_name);
        !k.contains("전환주식")
            && (k.contains("가액의조정")
                || k.contains("가액조정")
                || k.contains("청구권행사")
                || k.contains("신주인수권행사")
                || k.contains("만기전사채취득"))
    }

    /// The second cell of the first row whose first cell's key holds every one of `parts`.
    fn labelled<'a>(rows: &'a [Vec<String>], parts: &[&str]) -> Option<&'a String> {
        rows.iter()
            .find(|cells| {
                cells
                    .first()
                    .is_some_and(|c| parts.iter().all(|part| key(c).contains(part)))
            })
            .and_then(|cells| cells.get(1))
    }

    /// The numbers of `cells` (texts skipped), in order.
    fn numbers(cells: &[String]) -> Vec<f64> {
        cells.iter().filter_map(|cell| number(cell)).collect()
    }

    /// Whether a cell is a series (회차): digits only.
    fn is_series(cell: &str) -> bool {
        !cell.is_empty() && cell.chars().all(|c| c.is_ascii_digit())
    }

    /// The data rows after the header row at `at`: rows whose first cell is a series (a claims
    /// row's second), up to the first that is not.
    fn data_rows(rows: &[Vec<String>], at: usize, series_at: usize) -> &[Vec<String>] {
        let start = at + 1;
        let mut end = start;
        while end < rows.len() && rows[end].get(series_at).is_some_and(|c| is_series(c)) {
            end += 1;
        }
        &rows[start..end]
    }

    /// The first header row with a `회차` cell (exactly — a correction's long text cell is not a
    /// header) whose cells' keys hold every one of `labels` (each in some cell); `series` =
    /// false for a header whose 회차 is on its second row (the claims').
    fn header(rows: &[Vec<String>], labels: &[&[&str]], series: bool) -> Option<usize> {
        rows.iter().position(|cells| {
            (!series || cells.iter().any(|cell| key(cell) == "회차"))
                && labels.iter().all(|parts| {
                    cells
                        .iter()
                        .any(|cell| parts.iter().all(|part| key(cell).contains(part)))
                })
        })
    }

    /// The bond a filing name names, when it names one only (a combined name — 전환가액ㆍ
    /// 신주인수권행사가액ㆍ교환가액의조정 — names none).
    fn titled(report_name: &str) -> Option<Bond> {
        let k = key(report_name);
        let named = ["전환", "신주인수권", "교환"]
            .iter()
            .filter(|word| k.contains(*word))
            .count();
        if named == 1 {
            Bond::named_in(report_name)
        } else {
            None
        }
    }

    /// Reads one filing named `report_name` (module doc); `Err` with why when it is not read.
    ///
    /// # Errors
    ///
    /// `DILUTION_FORM_NOT_READ` (a filing name not read), `DILUTION_BOND_UNKNOWN`,
    /// `DILUTION_TABLE_MISSING` (no adjustment or claims table).
    pub fn read(document: &str, report_name: &str) -> Result<Read, &'static str> {
        if !is_read(report_name) {
            return Err("DILUTION_FORM_NOT_READ");
        }
        let rows = table_rows(document);
        let named = rows
            .iter()
            .find(|cells| cells.first().is_some_and(|c| key(c).contains("증권의종류")))
            .and_then(|cells| cells.get(1))
            .and_then(|kind| Bond::named_in(kind));
        let bond = named.or_else(|| titled(report_name));
        if key(report_name).contains("만기전사채취득") {
            return acquisition(&rows, bond.ok_or("DILUTION_BOND_UNKNOWN")?);
        }
        if key(report_name).contains("행사") && !key(report_name).contains("가액") {
            return claims(&rows, bond);
        }
        adjustment(&rows, bond.ok_or("DILUTION_BOND_UNKNOWN")?)
    }

    /// An acquisition before maturity: the series (the form's first row, `<bond> | <회차> |
    /// 회차`), the price, the face acquired, the day, the face left after it.
    fn acquisition(rows: &[Vec<String>], bond: Bond) -> Result<Read, &'static str> {
        let series = rows
            .iter()
            .take(3)
            .find_map(|cells| {
                let at = cells.iter().position(|c| key(c) == "회차")?;
                cells[..at].iter().rev().find(|c| is_series(c)).cloned()
            })
            .ok_or("DILUTION_TABLE_MISSING")?;
        let after = labelled(rows, &["취득후", "권면"])
            .and_then(|cell| number(cell))
            .ok_or("DILUTION_TABLE_MISSING")?;
        let price = rows
            .iter()
            .find(|cells| {
                cells.first().is_some_and(|c| {
                    let k = key(c);
                    k.contains("주당") && k.contains("가액")
                })
            })
            .and_then(|cells| cells.get(1))
            .and_then(|cell| number(cell));
        Ok(Read {
            bond,
            event: Event::Acquire,
            series: vec![Stated {
                series,
                price,
                outstanding: Some(after),
                acquired_face: labelled(rows, &["취득한사채의권면"]).and_then(|cell| number(cell)),
                day: labelled(rows, &["취득일자"]).and_then(|cell| day(cell)),
                ..Stated::default()
            }],
        })
    }

    /// An adjustment: the before / after price per series, the unexercised face and the
    /// convertible shares after, the day it applies from.
    fn adjustment(rows: &[Vec<String>], bond: Bond) -> Result<Read, &'static str> {
        let prices = header(rows, &[&["조정전", "가액"], &["조정후", "가액"]], true)
            .ok_or("DILUTION_TABLE_MISSING")?;
        let applies = rows
            .iter()
            .find(|cells| {
                cells
                    .first()
                    .is_some_and(|c| key(c).contains("조정가액적용일"))
            })
            .and_then(|cells| cells.get(1))
            .and_then(|cell| day(cell));
        let mut series: Vec<Stated> = Vec::new();
        for cells in data_rows(rows, prices, 0) {
            let values = numbers(&cells[1..]);
            series.push(Stated {
                series: cells[0].clone(),
                price_before: values.first().copied(),
                price: values.get(1).copied(),
                day: applies,
                ..Stated::default()
            });
        }
        if let Some(at) = header(rows, &[&["조정후", "주식수"]], true) {
            for cells in data_rows(rows, at, 0) {
                let values = numbers(&cells[1..]);
                let Some(stated) = series.iter_mut().find(|s| s.series == cells[0]) else {
                    continue;
                };
                // [unexercised face, convertible before, convertible after]; a form without the
                // face states the two counts only.
                match values.as_slice() {
                    [face, _, after, ..] => {
                        stated.outstanding = Some(*face);
                        stated.convertible_shares = Some(*after);
                    }
                    [_, after] => stated.convertible_shares = Some(*after),
                    _ => {}
                }
            }
        }
        if series.is_empty() {
            return Err("DILUTION_TABLE_MISSING");
        }
        Ok(Read {
            bond,
            event: Event::Refix,
            series,
        })
    }

    /// Claims: the claims' shares per series and its balance row (face at issue, outstanding,
    /// price, convertible shares); the bond, when the filing name and the form do not name it,
    /// from the claims' 종류 cell.
    fn claims(rows: &[Vec<String>], bond: Option<Bond>) -> Result<Read, &'static str> {
        let balance =
            header(rows, &[&["잔액"], &["가능주식수"]], true).ok_or("DILUTION_TABLE_MISSING")?;
        let mut claimed: BTreeMap<String, (f64, Option<i32>)> = BTreeMap::new();
        let mut kind_cell: Option<String> = None;
        // The claims' header: a cell that is the day's label (its key starts with it — a
        // correction's text cell that quotes the claims is not a header) and a shares cell.
        let starts = |cells: &Vec<String>| {
            cells.iter().any(|c| {
                let k = key(c);
                k.starts_with("청구일") || k.starts_with("행사일")
            }) && cells.iter().any(|c| key(c).contains("주식수"))
        };
        if let Some(at) = rows.iter().position(starts).filter(|at| *at < balance) {
            // The header's second row (회차 · 종류) sits between it and the claims.
            let first = if rows
                .get(at + 1)
                .is_some_and(|cells| cells.first().is_some_and(|c| key(c) == "회차"))
            {
                at + 1
            } else {
                at
            };
            for cells in data_rows(rows, first, 1) {
                let Some(when) = cells.first().and_then(|c| day(c)) else {
                    continue;
                };
                let values = numbers(&cells[2..]);
                // [claimed face, price, shares issued].
                let Some(shares) = values.get(2).copied() else {
                    continue;
                };
                if kind_cell.is_none() {
                    kind_cell = cells.get(2).cloned();
                }
                let entry = claimed.entry(cells[1].clone()).or_insert((0.0, None));
                entry.0 += shares;
                entry.1 = Some(entry.1.map_or(when, |seen: i32| seen.max(when)));
            }
        }
        let mut series = Vec::new();
        for cells in data_rows(rows, balance, 0) {
            let values = numbers(&cells[1..]);
            // [face at issue, outstanding, price, convertible shares].
            let [face, outstanding, price, convertible, ..] = values.as_slice() else {
                continue;
            };
            let (shares, when) = claimed
                .get(&cells[0])
                .map_or((None, None), |(shares, when)| (Some(*shares), *when));
            series.push(Stated {
                series: cells[0].clone(),
                face: Some(*face),
                outstanding: Some(*outstanding),
                price: Some(*price),
                convertible_shares: Some(*convertible),
                shares,
                day: when,
                ..Stated::default()
            });
        }
        if series.is_empty() {
            return Err("DILUTION_TABLE_MISSING");
        }
        let bond = bond
            .or_else(|| kind_cell.as_deref().and_then(Bond::named_in))
            .ok_or("DILUTION_BOND_UNKNOWN")?;
        Ok(Read {
            bond,
            event: Event::Exercise,
            series,
        })
    }
}

/// The rows of one kept exchange filing (`record` = the cache entry's JSON: `rcept_no`,
/// `report_nm`, `document`) for `instrument`; `Err` with why when it is not read.
///
/// # Errors
///
/// A record without its parts, or a filing [`documents::read`] does not read.
pub fn document_rows(
    record: &Value,
    instrument: &str,
    revision: &str,
    computed_at_ns: i64,
) -> std::result::Result<Vec<DilutionRow>, &'static str> {
    let field = |name: &str| {
        record[name]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    let (Some(receipt), Some(title), Some(document)) =
        (field("rcept_no"), field("report_nm"), field("document"))
    else {
        return Err("DILUTION_RECORD_INCOMPLETE");
    };
    let filed_on = receipt_day(receipt).ok_or("DILUTION_RECORD_INCOMPLETE")?;
    let read = documents::read(document, title)?;
    Ok(read
        .series
        .iter()
        .enumerate()
        .map(|(index, stated)| DilutionRow {
            event_date: stated.day,
            face_amount: stated.face,
            outstanding: stated.outstanding,
            price: stated.price,
            price_before: stated.price_before,
            shares: stated.shares,
            convertible_shares: stated.convertible_shares,
            acquired_face: stated.acquired_face,
            text: Some(title.to_owned()),
            ..DilutionRow::new(
                instrument,
                read.bond,
                &stated.series,
                read.event,
                receipt,
                i32::try_from(index).unwrap_or(i32::MAX),
                filed_on,
                "dart_exchange_filing",
                revision,
                computed_at_ns,
            )
        })
        .collect())
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row with a non-finite number.
pub fn batch(rows: &[DilutionRow]) -> Result<RecordBatch> {
    let table = Table::new(dilution_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let numbers = [
            r.face_amount,
            r.outstanding,
            r.price,
            r.price_before,
            r.refix_floor,
            r.shares,
            r.convertible_shares,
            r.acquired_face,
        ];
        if numbers.iter().flatten().any(|v| !v.is_finite()) {
            return Err(invalid(format!(
                "dilution: {} {} {} states a non-finite number",
                r.instrument_id, r.series, r.receipt_no
            )));
        }
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "bond", s(r.bond.code()))?;
        table.set(&mut c, "series", s(&r.series))?;
        table.set(&mut c, "event", s(r.event.code()))?;
        table.set(&mut c, "receipt_no", s(&r.receipt_no))?;
        table.set(&mut c, "line_no", Cell::I32(r.line_no))?;
        table.set(&mut c, "event_date", Cell::opt_date(r.event_date))?;
        table.set(&mut c, "filed_on", Cell::Date(r.filed_on))?;
        table.set(&mut c, "face_amount", Cell::opt_f64(r.face_amount))?;
        table.set(&mut c, "outstanding", Cell::opt_f64(r.outstanding))?;
        table.set(&mut c, "price", Cell::opt_f64(r.price))?;
        table.set(&mut c, "price_before", Cell::opt_f64(r.price_before))?;
        table.set(&mut c, "refix_floor", Cell::opt_f64(r.refix_floor))?;
        table.set(&mut c, "shares", Cell::opt_f64(r.shares))?;
        table.set(
            &mut c,
            "convertible_shares",
            Cell::opt_f64(r.convertible_shares),
        )?;
        table.set(&mut c, "acquired_face", Cell::opt_f64(r.acquired_face))?;
        table.set(
            &mut c,
            "convertible_from",
            Cell::opt_date(r.convertible_from),
        )?;
        table.set(&mut c, "convertible_to", Cell::opt_date(r.convertible_to))?;
        table.set(&mut c, "matures_on", Cell::opt_date(r.matures_on))?;
        table.set(&mut c, "paid_on", Cell::opt_date(r.paid_on))?;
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
/// A column the contract does not have, or a code it does not know.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<DilutionRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let (instrument, market, bond, series, event, receipt, text) = (
        s("instrument_id")?,
        s("market")?,
        s("bond")?,
        s("series")?,
        s("event")?,
        s("receipt_no")?,
        s("text")?,
    );
    let (source, revision, rule) = (s("source_id")?, s("source_revision")?, s("rule_version")?);
    let line = column::<Int32Array>(batch, "line_no")?;
    let d = |name: &str| column::<Date32Array>(batch, name);
    let (event_date, filed, from, to, matures, paid) = (
        d("event_date")?,
        d("filed_on")?,
        d("convertible_from")?,
        d("convertible_to")?,
        d("matures_on")?,
        d("paid_on")?,
    );
    let f = |name: &str| column::<Float64Array>(batch, name);
    let (face, outstanding, price, before, floor, shares, convertible) = (
        f("face_amount")?,
        f("outstanding")?,
        f("price")?,
        f("price_before")?,
        f("refix_floor")?,
        f("shares")?,
        f("convertible_shares")?,
    );
    let acquired = f("acquired_face")?;
    let available = column::<Int64Array>(batch, "available_at_ns")?;
    let computed = column::<Int64Array>(batch, "computed_at_ns")?;
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push(DilutionRow {
            instrument_id: instrument.value(i).to_owned(),
            market: market.value(i).to_owned(),
            bond: Bond::from_code(bond.value(i))
                .ok_or_else(|| invalid(format!("dilution: unknown bond {:?}", bond.value(i))))?,
            series: series.value(i).to_owned(),
            event: Event::from_code(event.value(i))
                .ok_or_else(|| invalid(format!("dilution: unknown event {:?}", event.value(i))))?,
            receipt_no: receipt.value(i).to_owned(),
            line_no: line.value(i),
            event_date: opt_date(event_date, i),
            filed_on: filed.value(i),
            face_amount: opt_f64(face, i),
            outstanding: opt_f64(outstanding, i),
            price: opt_f64(price, i),
            price_before: opt_f64(before, i),
            refix_floor: opt_f64(floor, i),
            shares: opt_f64(shares, i),
            convertible_shares: opt_f64(convertible, i),
            acquired_face: opt_f64(acquired, i),
            convertible_from: opt_date(from, i),
            convertible_to: opt_date(to, i),
            matures_on: opt_date(matures, i),
            paid_on: opt_date(paid, i),
            text: opt_str(text, i).map(str::to_owned),
            available_at_ns: available.value(i),
            source_id: source.value(i).to_owned(),
            source_revision: revision.value(i).to_owned(),
            rule_version: rule.value(i).to_owned(),
            computed_at_ns: computed.value(i),
        });
    }
    Ok(out)
}

fn sort_key(row: &DilutionRow) -> (&str, Bond, &str, Event, &str, i32) {
    (
        &row.instrument_id,
        row.bond,
        &row.series,
        row.event,
        &row.receipt_no,
        row.line_no,
    )
}

/// Commits one bucket's rows (the partition replaced whole; unchanged content, clock aside,
/// writes nothing). A row stated twice (a decision in two cached windows) keeps the first.
///
/// # Errors
///
/// The lake refused the commit.
pub fn commit(lake: &Path, bucket: u32, mut rows: Vec<DilutionRow>) -> Result<CommitReport> {
    rows.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    rows.dedup_by(|next, kept| sort_key(next) == sort_key(kept));
    commit_one(
        lake,
        DILUTION_DATASET,
        DILUTION_V1,
        &partition("KR", bucket),
        batch(&rows)?,
        &KEY_COLUMNS,
        &[format!("rule:{RULE_VERSION}")],
    )
}

/// Every row of the KR `instrument`; `None` when its bucket has none.
///
/// # Errors
///
/// The bucket cannot be read.
pub fn read(lake: &Path, instrument: &str) -> Result<Option<Vec<DilutionRow>>> {
    let Some((_, batches)) = read_committed(
        lake,
        DILUTION_DATASET,
        &partition("KR", bucket_of(instrument)),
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

/// What [`produce`] did.
#[derive(Clone, Debug, Default)]
pub struct DilutionRun {
    /// Decision answers read.
    pub decisions: usize,
    /// Exchange filings read.
    pub documents: usize,
    /// Entries of a filer no instrument names.
    pub unmapped: usize,
    /// Filings not read, by why.
    pub not_read: BTreeMap<String, usize>,
    /// Instruments written.
    pub instruments: usize,
    /// Rows made.
    pub rows: usize,
    /// The bucket commits (empty on a dry run).
    pub commits: Vec<CommitReport>,
}

/// Every cache entry of `source` / `kind` of the analysis lake `lake`.
fn cached(lake: &Path, kind: &str) -> Result<Vec<crate::provider_cache::CacheRow>> {
    let mut out = Vec::new();
    for bucket in 0..crate::provider_cache::buckets_of(kind) {
        let partition = format!("source=dart/kind={kind}/bucket={bucket:04}");
        let (_, rows) = crate::docstore::read::<crate::provider_cache::CacheRow>(
            lake,
            &crate::provider_cache::CACHE_SPEC,
            &partition,
        )?;
        out.extend(rows);
    }
    Ok(out)
}

/// The KR run (module doc): the kept decisions and exchange filings of the analysis lake `lake`,
/// each at every instrument of its filer (the `opendart_corp_code` references as of `now_ns`),
/// committed one bucket at a time when `commit_rows`.
///
/// # Errors
///
/// A partition that cannot be read, or a commit the lake refused.
pub fn produce(lake: &Path, now_ns: i64, commit_rows: bool) -> Result<DilutionRun> {
    let mut run = DilutionRun::default();
    let mut of_corp: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (instrument, corp) in crate::statements::kr::corp_codes(lake, now_ns)? {
        of_corp.entry(corp).or_default().push(instrument);
    }
    let mut by_bucket: BTreeMap<u32, Vec<DilutionRow>> = BTreeMap::new();
    let mut instruments: BTreeSet<String> = BTreeSet::new();
    let mut take = |rows: Vec<DilutionRow>, by_bucket: &mut BTreeMap<u32, Vec<DilutionRow>>| {
        for row in rows {
            instruments.insert(row.instrument_id.clone());
            by_bucket
                .entry(bucket_of(&row.instrument_id))
                .or_default()
                .push(row);
        }
    };
    for entry in cached(lake, "governance")? {
        let mut parts = entry.cache_key.split('_').skip(1);
        let (Some(corp), Some(endpoint)) = (parts.next(), parts.next()) else {
            continue;
        };
        if !decisions::ENDPOINTS
            .iter()
            .any(|(name, _)| *name == endpoint)
        {
            continue;
        }
        run.decisions += 1;
        let Some(targets) = of_corp.get(corp) else {
            run.unmapped += 1;
            continue;
        };
        let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
            *run.not_read.entry("JSON".to_owned()).or_default() += 1;
            continue;
        };
        for instrument in targets {
            let rows = decisions::rows(
                endpoint,
                &record["payload"],
                instrument,
                &entry.cache_key,
                now_ns,
            );
            take(rows, &mut by_bucket);
        }
    }
    for entry in cached(lake, "dilutiondoc")? {
        run.documents += 1;
        let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
            *run.not_read.entry("JSON".to_owned()).or_default() += 1;
            continue;
        };
        let Some(targets) = record["corp_code"]
            .as_str()
            .and_then(|corp| of_corp.get(corp))
        else {
            run.unmapped += 1;
            continue;
        };
        for (i, instrument) in targets.iter().enumerate() {
            match document_rows(&record, instrument, &entry.cache_key, now_ns) {
                Ok(rows) => take(rows, &mut by_bucket),
                Err(why) => {
                    if i == 0 {
                        *run.not_read.entry(why.to_owned()).or_default() += 1;
                    }
                    break;
                }
            }
        }
    }
    run.instruments = instruments.len();
    for bucket in 0..BUCKETS {
        let Some(rows) = by_bucket.remove(&bucket) else {
            continue;
        };
        run.rows += rows.len();
        if commit_rows && !rows.is_empty() {
            run.commits.push(commit(lake, bucket, rows)?);
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests;
