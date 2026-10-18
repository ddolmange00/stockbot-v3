//! `credit_balance` — the daily margin balances `stock-stream`'s collector keeps (SB-64,
//! `credit_balance.v1` in the canonical lake: KIS `FHPST04760000` for every KR universe name once a
//! day after the close, a restated row appended as the next revision) instead of the call of every
//! analysis (`credit_balance_loader`, KRP:1657-1696; `parse_credit_balances`).
//!
//! * Rows of the ticker whose trade day is on or before the settlement reference (the document's
//!   last completed session — the Python's `last_trading_date`) and received by the cutoff; of a
//!   trade day the highest revision so received; the newest [`ROWS`] days, ascending.
//! * Field for field the Python parser's mapping (`whol_loan_rmnd_rate` = 잔고율, `whol_loan_gvrt`
//!   = 공여율 — never swapped); the rates are the verbatim strings parsed; amounts in KIS's raw
//!   unit (`amount_unit = KIS_RAW`).
//! * STALE when the newest trade day is more than [`FRESH_DAYS`] calendar days before the
//!   settlement reference (two sessions' lag is the source's normal basis).

use std::collections::BTreeMap;

use arrow::array::{Array, Date32Array, Int64Array, StringArray, UInt32Array};
use stock_domain::lake::canonical_partition_segment;
use stock_lake::layout;
use stock_lake::reader::{StringEq, Verify, read_partition_where};
use stock_lake::schema::CREDIT_BALANCE_DATASET;

use crate::error::invalid;
use crate::py_compat::{PyDict, PyValue};
use crate::table::column;
use crate::time::{date_label, month_label};

use super::{Evidence, Fail, Loaded, Outcome, Request, revision};

/// The TR.
pub const TR: &str = "FHPST04760000";
/// The evidence source (`kis_<TR>`).
pub const SOURCE: &str = "kis_FHPST04760000";
/// Rows in the series (one KIS call's thirty).
pub const ROWS: usize = 30;
/// The staleness bound, calendar days.
pub const FRESH_DAYS: i32 = 7;
/// Calendar days read back from the settlement reference.
const READ_DAYS: i32 = 75;

/// One stored row (the columns the series reads).
#[derive(Clone, Debug, PartialEq)]
pub struct Stored {
    /// Trade day (`Date32`).
    pub deal_date: i32,
    /// The row's revision.
    pub revision: u32,
    /// When it was received.
    pub available_ns: i64,
    /// The row as `CreditBalanceRow.to_dict()`.
    pub row: PyValue,
    /// `loan_balance_qty` and `loan_balance_ratio_pct` (the revision's last members).
    pub balance: (Option<f64>, Option<f64>),
}

fn rate(text: Option<&str>) -> Option<f64> {
    text.and_then(|t| t.replace(',', "").trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn int(a: &Int64Array, i: usize) -> Option<f64> {
    (!a.is_null(i)).then(|| a.value(i) as f64)
}

fn text<'a>(a: &'a StringArray, i: usize) -> Option<&'a str> {
    (!a.is_null(i)).then(|| a.value(i))
}

/// The ticker's stored rows of the months `months` (module doc).
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn read(
    canonical: &std::path::Path,
    symbol: &str,
    months: &[String],
) -> crate::error::Result<Vec<Stored>> {
    let mut out = Vec::new();
    for month in months {
        let partition = canonical_partition_segment("KR", month);
        let dir = layout::partition_dir(canonical, CREDIT_BALANCE_DATASET, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            continue;
        }
        let read = read_partition_where(
            canonical,
            CREDIT_BALANCE_DATASET,
            &partition,
            Verify::Sha256,
            StringEq {
                column: "instrument_id",
                value: symbol,
            },
        )?;
        if let Some(q) = read.quarantined.first() {
            return Err(invalid(format!(
                "{CREDIT_BALANCE_DATASET}/{partition}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        for batch in &read.batches {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            let deal = column::<Date32Array>(batch, "deal_date")?;
            let settle = column::<Date32Array>(batch, "settlement_date")?;
            let i64s = |name: &str| column::<Int64Array>(batch, name);
            let strs = |name: &str| column::<StringArray>(batch, name);
            let close = i64s("close")?;
            let (lnq, lrq, lbq) = (
                i64s("loan_new_qty")?,
                i64s("loan_redeem_qty")?,
                i64s("loan_balance_qty")?,
            );
            let (lna, lra, lba) = (
                i64s("loan_new_amount")?,
                i64s("loan_redeem_amount")?,
                i64s("loan_balance_amount")?,
            );
            let (lbr, lor) = (strs("loan_balance_rate")?, strs("loan_offer_rate")?);
            let (snq, srq, sbq) = (
                i64s("short_loan_new_qty")?,
                i64s("short_loan_redeem_qty")?,
                i64s("short_loan_balance_qty")?,
            );
            let (sbr, sor) = (
                strs("short_loan_balance_rate")?,
                strs("short_loan_offer_rate")?,
            );
            let available = i64s("pit_available_at_ns")?;
            let revisions = column::<UInt32Array>(batch, "revision")?;
            for i in 0..batch.num_rows() {
                if ids.value(i) != symbol {
                    continue;
                }
                let nn = |v: Option<f64>| v.filter(|v| *v >= 0.0);
                let f = |v: Option<f64>| v.map_or(PyValue::Null, PyValue::Float);
                let balance_qty = nn(int(lbq, i));
                let balance_rate = rate(text(lbr, i));
                let mut d = PyDict::new();
                d.set("date", date_label(deal.value(i)));
                d.set(
                    "settlement_date",
                    if settle.is_null(i) {
                        PyValue::Null
                    } else {
                        PyValue::from(date_label(settle.value(i)))
                    },
                );
                d.set("close", f(int(close, i).filter(|v| *v > 0.0)));
                d.set("loan_new_qty", f(nn(int(lnq, i))));
                d.set("loan_redeem_qty", f(nn(int(lrq, i))));
                d.set("loan_balance_qty", f(balance_qty));
                d.set("loan_new_amount", f(nn(int(lna, i))));
                d.set("loan_redeem_amount", f(nn(int(lra, i))));
                d.set("loan_balance_amount", f(nn(int(lba, i))));
                d.set("loan_balance_ratio_pct", f(balance_rate));
                d.set("loan_offer_ratio_pct", f(rate(text(lor, i))));
                d.set("short_loan_new_qty", f(nn(int(snq, i))));
                d.set("short_loan_redeem_qty", f(nn(int(srq, i))));
                d.set("short_loan_balance_qty", f(nn(int(sbq, i))));
                d.set("short_loan_balance_ratio_pct", f(rate(text(sbr, i))));
                d.set("short_loan_offer_ratio_pct", f(rate(text(sor, i))));
                out.push(Stored {
                    deal_date: deal.value(i),
                    revision: revisions.value(i),
                    available_ns: available.value(i),
                    row: PyValue::Dict(d),
                    balance: (balance_qty, balance_rate),
                });
            }
        }
    }
    Ok(out)
}

/// The section from `rows` at the settlement reference `settlement` (`Date32`; module doc).
pub fn from_rows(request: &Request, settlement: i32, rows: Vec<Stored>) -> Outcome {
    let mut by_day: BTreeMap<i32, Stored> = BTreeMap::new();
    for row in rows {
        if row.deal_date > settlement || row.available_ns > request.cutoff_ns {
            continue;
        }
        let keep = by_day
            .get(&row.deal_date)
            .is_none_or(|held| row.revision > held.revision);
        if keep {
            by_day.insert(row.deal_date, row);
        }
    }
    let skip = by_day.len().saturating_sub(ROWS);
    let series: Vec<Stored> = by_day.into_values().skip(skip).collect();
    let Some(last) = series.last() else {
        return Err(Fail::Empty(format!(
            "credit_balance.v1 에 {} 의 결제일 기준일({}) 이전 신용잔고 행 없음",
            request.symbol,
            date_label(settlement)
        )));
    };
    let repr =
        |v: Option<f64>| v.map_or_else(|| "None".to_string(), |v| PyValue::Float(v).py_str());
    let settlement_text = date_label(settlement).replace('-', "");
    let rev = revision(
        "kis_credit_",
        &format!(
            "{}|{settlement_text}|{}|{}|{}|{}",
            request.symbol,
            series.len(),
            date_label(last.deal_date),
            repr(last.balance.0),
            repr(last.balance.1)
        ),
    );
    let gap = settlement - last.deal_date;
    let evidence = Evidence::usable(
        "credit_balance",
        SOURCE,
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        gap > FRESH_DAYS,
        Some(1.0),
        (gap > FRESH_DAYS).then(|| {
            format!(
                "신용잔고 최신 거래일 {} (결제일 기준일 대비 {gap}일 경과)",
                date_label(last.deal_date)
            )
        }),
    );
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("source", TR);
    d.set("amount_unit", "KIS_RAW");
    d.set(
        "rows",
        PyValue::List(series.into_iter().map(|s| s.row).collect()),
    );
    Ok(Loaded {
        evidence,
        payload: PyValue::Dict(d),
    })
}

/// `credit_balance` of `request` at the settlement reference `settlement` (the last completed
/// session; `None` = no completed bars).
pub fn load(lakes: super::Lakes<'_>, request: &Request, settlement: Option<i32>) -> Outcome {
    let Some(settlement) = settlement else {
        return Err(Fail::Unavailable(
            "완료 거래일 확인 불가 — 완료 일봉 없음(가격 구획)".to_string(),
        ));
    };
    let mut months: Vec<String> = Vec::new();
    for day in (settlement - READ_DAYS)..=settlement {
        let month = month_label(day);
        if !months.contains(&month) {
            months.push(month);
        }
    }
    from_rows(
        request,
        settlement,
        read(lakes.canonical, &request.symbol, &months)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(day: i32, revision: u32, available_ns: i64, qty: f64) -> Stored {
        let mut d = PyDict::new();
        d.set("date", date_label(day));
        d.set("loan_balance_qty", qty);
        Stored {
            deal_date: day,
            revision,
            available_ns,
            row: PyValue::Dict(d),
            balance: (Some(qty), Some(0.36)),
        }
    }

    #[test]
    fn a_trade_day_takes_its_newest_revision_received_by_the_cutoff() {
        let request = Request::new("005930", 1_792_105_200_000_000_000);
        let settlement = crate::time::parse_date("2026-10-15").expect("day");
        let rows = vec![
            stored(settlement - 2, 0, 0, 10.0),
            stored(settlement - 2, 1, 0, 11.0),
            stored(settlement - 2, 2, i64::MAX, 12.0),
            stored(settlement - 20, 0, 0, 9.0),
        ];
        let done = from_rows(&request, settlement, rows).expect("credit");
        let rows = done
            .payload
            .as_dict()
            .and_then(|d| d.get("rows"))
            .and_then(PyValue::as_list)
            .expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[1].as_dict().and_then(|r| r.get("loan_balance_qty")),
            Some(&PyValue::Float(11.0))
        );
        assert_eq!(done.evidence.health, super::super::Health::Live);
        let old = vec![stored(settlement - 9, 0, 0, 1.0)];
        assert_eq!(
            from_rows(&request, settlement, old)
                .expect("old")
                .evidence
                .health,
            super::super::Health::Stale
        );
    }

    #[test]
    fn rates_parse_as_the_python_number_rule() {
        assert_eq!(rate(Some("0.36")), Some(0.36));
        assert_eq!(rate(Some("1,234.5")), Some(1234.5));
        assert_eq!(rate(Some("-")), None);
        assert_eq!(rate(Some("-1")), None);
    }
}
