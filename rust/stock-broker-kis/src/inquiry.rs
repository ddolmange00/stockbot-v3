//! Paper account queries: request parameters, response parsers, paging.
//!
//! Pure. The GETs are `net`'s. Parameter sets are the official examples'
//! (`tr` module doc names the repository and commit):
//!
//! * balance — `inquire_balance/inquire_balance.py:122-134`, with the values of
//!   its own example call (`:73`: `AFHR_FLPR_YN=N`, `INQR_DVSN=01`,
//!   `UNPR_DVSN=01`, `FUND_STTL_ICLD_YN=N`, `FNCG_AMT_AUTO_RDPT_YN=N`,
//!   `PRCS_DVSN=00`) and `OFL_YN` always blank (`:126`);
//! * buying power — `inquire_psbl_order/inquire_psbl_order.py:102-110`;
//!   `ORD_DVSN=01` 시장가 is the documented way to get a quantity with the
//!   margin rate applied (`:43-49`), `CMA_EVLU_AMT_ICLD_YN=N`,
//!   `OVRS_ICLD_YN=N` (example `:65`);
//! * daily orders — `inquire_daily_ccld/inquire_daily_ccld.py:156-174`, values
//!   of its example (`:89-94`: `SLL_BUY_DVSN_CD=00`, `CCLD_DVSN=00`,
//!   `INQR_DVSN=00`, `INQR_DVSN_3=00`), `EXCG_ID_DVSN_CD=KRX` (default `:44`;
//!   paper is KRX-only per lead's portal relay — `[U]` until the probe runs).
//!
//! Paging: a response **header** `tr_cont` of `M` or `F` means another page;
//! the next request sends header `tr_cont: N` and the body's
//! `ctx_area_fk100`/`ctx_area_nk100` back verbatim
//! (`inquire_balance.py:153-164`, `inquire_daily_ccld.py:193-205`). The
//! examples cap the recursion at ten (`max_depth=10`, `:42`/`:48`);
//! [`MAX_PAGES`] does the same and a longer run is an error, not a truncation.
//!
//! The fixtures under `tests/fixtures/` are the legacy controlled paper probe's
//! captured replies (2026-05-29, `stockbot/shared/kis/order_records.py:1-20`):
//! paper `inquire-daily-ccld` returned `output1` **empty** even after a fill,
//! with only the `output2` aggregate moving. The parsers keep that visible
//! ([`DailyCcldPage::rows`] empty) rather than inferring rows.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::config::PaperAccount;
use crate::error::KisError;
use crate::order::Pdno;
use crate::tr;
use crate::value::{KisDecimal, parse_count};

/// Page cap of a continuation query (the examples' `max_depth=10`).
pub const MAX_PAGES: usize = 10;

/// Continuation state between pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Continuation {
    /// `ctx_area_fk100` of the last page, verbatim.
    pub fk100: String,
    /// `ctx_area_nk100` of the last page, verbatim.
    pub nk100: String,
}

impl Continuation {
    /// The next page's continuation when the response header says there is
    /// one (`M`/`F`); `None` on the last page.
    pub fn next(header_tr_cont: Option<&str>, body: &Value) -> Option<Continuation> {
        let more = matches!(header_tr_cont.map(str::trim), Some("M" | "F"));
        if !more {
            return None;
        }
        let field = |key: &str| {
            body.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        Some(Continuation {
            fk100: field("ctx_area_fk100"),
            nk100: field("ctx_area_nk100"),
        })
    }
}

/// The request-header `tr_cont` of a page: blank on the first, `N` after
/// (`inquire_balance.py:163`).
pub fn request_tr_cont(continuation: Option<&Continuation>) -> &'static str {
    if continuation.is_some() { "N" } else { "" }
}

/// One GET's TR, path and query (`(key, value)` in the official order).
///
/// The query holds `CANO`: `Debug` shows only the TR and the keys.
#[derive(Clone)]
pub struct QueryRequest {
    /// Path on the paper host.
    pub path: &'static str,
    /// `tr_id` header.
    pub tr_id: &'static str,
    /// Query parameters.
    pub params: Vec<(&'static str, String)>,
}

impl std::fmt::Debug for QueryRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueryRequest")
            .field("path", &self.path)
            .field("tr_id", &self.tr_id)
            .field(
                "keys",
                &self.params.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            )
            .finish()
    }
}

fn account_params(account: &PaperAccount) -> Vec<(&'static str, String)> {
    vec![
        ("CANO", account.cano().expose().to_string()),
        ("ACNT_PRDT_CD", account.product_code().to_string()),
    ]
}

/// 주식잔고조회 (`VTTC8434R`), one page.
pub fn balance_request(account: &PaperAccount, page: Option<&Continuation>) -> QueryRequest {
    let mut params = account_params(account);
    let page = page.cloned().unwrap_or_default();
    params.extend([
        ("AFHR_FLPR_YN", "N".to_string()),
        ("OFL_YN", String::new()),
        ("INQR_DVSN", "01".to_string()),
        ("UNPR_DVSN", "01".to_string()),
        ("FUND_STTL_ICLD_YN", "N".to_string()),
        ("FNCG_AMT_AUTO_RDPT_YN", "N".to_string()),
        ("PRCS_DVSN", "00".to_string()),
        ("CTX_AREA_FK100", page.fk100),
        ("CTX_AREA_NK100", page.nk100),
    ]);
    QueryRequest {
        path: tr::INQUIRE_BALANCE_PATH,
        tr_id: tr::TR_INQUIRE_BALANCE,
        params,
    }
}

/// 매수가능조회 (`VTTC8908R`) for `pdno` at `ord_unpr` 원, market division.
/// `ord_unpr` is what the example sends (`:65`, a price); what paper does with
/// a market division and a price is `[U]` until the probe runs.
pub fn psbl_order_request(account: &PaperAccount, pdno: &Pdno, ord_unpr: u64) -> QueryRequest {
    let mut params = account_params(account);
    params.extend([
        ("PDNO", pdno.as_str().to_string()),
        ("ORD_UNPR", ord_unpr.to_string()),
        ("ORD_DVSN", "01".to_string()),
        ("CMA_EVLU_AMT_ICLD_YN", "N".to_string()),
        ("OVRS_ICLD_YN", "N".to_string()),
    ]);
    QueryRequest {
        path: tr::INQUIRE_PSBL_ORDER_PATH,
        tr_id: tr::TR_INQUIRE_PSBL_ORDER,
        params,
    }
}

/// 주식현재가 호가/예상체결 (`FHKST01010200`) for `pdno`, KRX division `J` —
/// the request `stock-stream`'s REST tape sends (`tape::KR_BOOK_TR`). It holds
/// no account field. The answer is read by `stock_stream::tape::parse_kr_book`,
/// not here.
pub fn asking_price_request(pdno: &Pdno) -> QueryRequest {
    QueryRequest {
        path: tr::INQUIRE_ASKING_PRICE_PATH,
        tr_id: tr::TR_INQUIRE_ASKING_PRICE,
        params: vec![
            ("FID_COND_MRKT_DIV_CODE", "J".to_string()),
            ("FID_INPUT_ISCD", pdno.as_str().to_string()),
        ],
    }
}

/// 주식현재가 시세 (`FHKST01010100`) for `pdno`, KRX division `J` — the
/// request `stock-stream`'s VI poll sends. No account field; the answer is read
/// by `stock_stream::vi::parse_kr_vi`, not here.
pub fn price_request(pdno: &Pdno) -> QueryRequest {
    QueryRequest {
        path: tr::INQUIRE_PRICE_PATH,
        tr_id: tr::TR_INQUIRE_PRICE,
        params: vec![
            ("FID_COND_MRKT_DIV_CODE", "J".to_string()),
            ("FID_INPUT_ISCD", pdno.as_str().to_string()),
        ],
    }
}

/// 주식일별주문체결조회 within three months (`VTTC0081R`), one page, all
/// sides and states, newest first. Dates are `YYYYMMDD` (KST trading dates).
///
/// # Errors
///
/// [`KisError::InvalidRequest`] for a date that is not eight digits or a range
/// that runs backwards.
pub fn daily_ccld_request(
    account: &PaperAccount,
    start: &str,
    end: &str,
    page: Option<&Continuation>,
) -> Result<QueryRequest, KisError> {
    for (field, date) in [("INQR_STRT_DT", start), ("INQR_END_DT", end)] {
        if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
            return Err(KisError::InvalidRequest {
                field,
                reason: "must be YYYYMMDD".to_string(),
            });
        }
    }
    if start > end {
        return Err(KisError::InvalidRequest {
            field: "INQR_STRT_DT",
            reason: "starts after INQR_END_DT".to_string(),
        });
    }
    let page = page.cloned().unwrap_or_default();
    let mut params = account_params(account);
    params.extend([
        ("INQR_STRT_DT", start.to_string()),
        ("INQR_END_DT", end.to_string()),
        ("SLL_BUY_DVSN_CD", "00".to_string()),
        ("PDNO", String::new()),
        ("CCLD_DVSN", "00".to_string()),
        ("INQR_DVSN", "00".to_string()),
        ("INQR_DVSN_3", "00".to_string()),
        ("ORD_GNO_BRNO", String::new()),
        ("ODNO", String::new()),
        ("INQR_DVSN_1", String::new()),
        ("CTX_AREA_FK100", page.fk100),
        ("CTX_AREA_NK100", page.nk100),
        ("EXCG_ID_DVSN_CD", crate::order::EXCG_KRX.to_string()),
    ]);
    Ok(QueryRequest {
        path: tr::INQUIRE_DAILY_CCLD_PATH,
        tr_id: tr::TR_INQUIRE_DAILY_CCLD_INNER,
        params,
    })
}

fn str_field(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn decimal(row: &Value, key: &str) -> Option<KisDecimal> {
    row.get(key)
        .and_then(Value::as_str)
        .and_then(KisDecimal::parse)
}

fn count(row: &Value, key: &str) -> Option<u64> {
    row.get(key).and_then(Value::as_str).and_then(parse_count)
}

fn require_ok(tr_id: &'static str, body: &Value) -> Result<(), KisError> {
    match body.get("rt_cd").and_then(Value::as_str) {
        Some("0") => Ok(()),
        _ => Err(KisError::Shape {
            tr_id,
            reason: "rt_cd is not \"0\"".to_string(),
        }),
    }
}

fn array<'a>(tr_id: &'static str, body: &'a Value, key: &str) -> Result<&'a [Value], KisError> {
    match body.get(key) {
        Some(Value::Array(rows)) => Ok(rows),
        None | Some(Value::Null) => Ok(&[]),
        Some(_) => Err(KisError::Shape {
            tr_id,
            reason: format!("{key} is not an array"),
        }),
    }
}

/// One holding row of the balance (`output1`; names `chk_inquire_balance.py:22-47`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Holding {
    /// `pdno`.
    pub pdno: String,
    /// `prdt_name`.
    pub name: String,
    /// `hldg_qty` 보유수량.
    pub hldg_qty: Option<u64>,
    /// `ord_psbl_qty` 주문가능수량.
    pub ord_psbl_qty: Option<u64>,
    /// `thdt_buyqty` 금일매수수량.
    pub thdt_buy_qty: Option<u64>,
    /// `thdt_sll_qty` 금일매도수량.
    pub thdt_sll_qty: Option<u64>,
    /// `pchs_avg_pric` 매입평균가격.
    pub pchs_avg_pric: Option<KisDecimal>,
    /// `prpr` 현재가.
    pub prpr: Option<KisDecimal>,
    /// `evlu_amt` 평가금액.
    pub evlu_amt: Option<KisDecimal>,
}

/// The balance summary (`output2[0]`; names `chk_inquire_balance.py:48-71`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BalanceSummary {
    /// `dnca_tot_amt` 예수금총금액.
    pub dnca_tot_amt: Option<KisDecimal>,
    /// `nxdy_excc_amt` 익일정산금액.
    pub nxdy_excc_amt: Option<KisDecimal>,
    /// `prvs_rcdl_excc_amt` 가수도정산금액 (D+2).
    pub prvs_rcdl_excc_amt: Option<KisDecimal>,
    /// `thdt_buy_amt` 금일매수금액.
    pub thdt_buy_amt: Option<KisDecimal>,
    /// `thdt_sll_amt` 금일매도금액.
    pub thdt_sll_amt: Option<KisDecimal>,
    /// `thdt_tlex_amt` 금일제비용금액.
    pub thdt_tlex_amt: Option<KisDecimal>,
    /// `scts_evlu_amt` 유가평가금액.
    pub scts_evlu_amt: Option<KisDecimal>,
    /// `tot_evlu_amt` 총평가금액.
    pub tot_evlu_amt: Option<KisDecimal>,
    /// `nass_amt` 순자산금액.
    pub nass_amt: Option<KisDecimal>,
}

/// One balance page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BalancePage {
    /// `output1`.
    pub holdings: Vec<Holding>,
    /// `output2[0]`, when present.
    pub summary: Option<BalanceSummary>,
    /// `msg_cd`.
    pub msg_cd: String,
}

/// Parses one `VTTC8434R` page (`output2` is an array, `inquire_balance.py:147`).
///
/// # Errors
///
/// [`KisError::Shape`] for `rt_cd != "0"` or a non-array output.
pub fn parse_balance(body: &Value) -> Result<BalancePage, KisError> {
    let tr_id = tr::TR_INQUIRE_BALANCE;
    require_ok(tr_id, body)?;
    let holdings = array(tr_id, body, "output1")?
        .iter()
        .map(|row| Holding {
            pdno: str_field(row, "pdno"),
            name: str_field(row, "prdt_name"),
            hldg_qty: count(row, "hldg_qty"),
            ord_psbl_qty: count(row, "ord_psbl_qty"),
            thdt_buy_qty: count(row, "thdt_buyqty"),
            thdt_sll_qty: count(row, "thdt_sll_qty"),
            pchs_avg_pric: decimal(row, "pchs_avg_pric"),
            prpr: decimal(row, "prpr"),
            evlu_amt: decimal(row, "evlu_amt"),
        })
        .collect();
    let summary = array(tr_id, body, "output2")?
        .first()
        .map(|row| BalanceSummary {
            dnca_tot_amt: decimal(row, "dnca_tot_amt"),
            nxdy_excc_amt: decimal(row, "nxdy_excc_amt"),
            prvs_rcdl_excc_amt: decimal(row, "prvs_rcdl_excc_amt"),
            thdt_buy_amt: decimal(row, "thdt_buy_amt"),
            thdt_sll_amt: decimal(row, "thdt_sll_amt"),
            thdt_tlex_amt: decimal(row, "thdt_tlex_amt"),
            scts_evlu_amt: decimal(row, "scts_evlu_amt"),
            tot_evlu_amt: decimal(row, "tot_evlu_amt"),
            nass_amt: decimal(row, "nass_amt"),
        });
    Ok(BalancePage {
        holdings,
        summary,
        msg_cd: str_field(body, "msg_cd"),
    })
}

/// Buying power (`output`; names `chk_inquire_psbl_order.py:22-35`, the two
/// figures to read `inquire_psbl_order.py:38-49`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BuyingPower {
    /// `ord_psbl_cash` 주문가능현금.
    pub ord_psbl_cash: Option<KisDecimal>,
    /// `nrcvb_buy_amt` 미수없는매수금액.
    pub nrcvb_buy_amt: Option<KisDecimal>,
    /// `nrcvb_buy_qty` 미수없는매수수량.
    pub nrcvb_buy_qty: Option<u64>,
    /// `max_buy_amt` 최대매수금액.
    pub max_buy_amt: Option<KisDecimal>,
    /// `max_buy_qty` 최대매수수량.
    pub max_buy_qty: Option<u64>,
    /// `psbl_qty_calc_unpr` 가능수량계산단가.
    pub psbl_qty_calc_unpr: Option<KisDecimal>,
    /// `msg_cd`.
    pub msg_cd: String,
}

/// Parses a `VTTC8908R` reply.
///
/// # Errors
///
/// [`KisError::Shape`] for `rt_cd != "0"` or a missing `output` object.
pub fn parse_buying_power(body: &Value) -> Result<BuyingPower, KisError> {
    let tr_id = tr::TR_INQUIRE_PSBL_ORDER;
    require_ok(tr_id, body)?;
    let output = body
        .get("output")
        .filter(|o| o.is_object())
        .ok_or(KisError::Shape {
            tr_id,
            reason: "output is not an object".to_string(),
        })?;
    Ok(BuyingPower {
        ord_psbl_cash: decimal(output, "ord_psbl_cash"),
        nrcvb_buy_amt: decimal(output, "nrcvb_buy_amt"),
        nrcvb_buy_qty: count(output, "nrcvb_buy_qty"),
        max_buy_amt: decimal(output, "max_buy_amt"),
        max_buy_qty: count(output, "max_buy_qty"),
        psbl_qty_calc_unpr: decimal(output, "psbl_qty_calc_unpr"),
        msg_cd: str_field(body, "msg_cd"),
    })
}

/// Fields of a daily-order row kept by [`DailyCcldRow`] — names
/// `chk_inquire_daily_ccld.py:22-57`. Contact and network fields
/// (`ctac_tlno`, `inqr_ip_addr`, `ordr_empno`) are deliberately not kept.
pub const DAILY_CCLD_ROW_FIELDS: [&str; 15] = [
    "ord_dt",
    "ord_gno_brno",
    "odno",
    "orgn_odno",
    "sll_buy_dvsn_cd",
    "pdno",
    "ord_qty",
    "ord_unpr",
    "ord_tmd",
    "tot_ccld_qty",
    "avg_prvs",
    "cncl_yn",
    "tot_ccld_amt",
    "rmn_qty",
    "rjct_qty",
];

/// One daily-order row (`output1`), as text: paper has never returned one
/// (module doc), so no typed reading is claimed for it yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DailyCcldRow {
    /// The kept fields present on the row.
    pub fields: BTreeMap<&'static str, String>,
}

/// The daily-order aggregate (`output2`, an object; fixture-confirmed names).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DailyCcldSummary {
    /// `tot_ord_qty`.
    pub tot_ord_qty: Option<u64>,
    /// `tot_ccld_qty`.
    pub tot_ccld_qty: Option<u64>,
    /// `tot_ccld_amt`.
    pub tot_ccld_amt: Option<KisDecimal>,
    /// `prsm_tlex_smtl` 추정제비용합계.
    pub prsm_tlex_smtl: Option<KisDecimal>,
    /// `pchs_avg_pric` — `-nan` before any fill is `None`.
    pub pchs_avg_pric: Option<KisDecimal>,
}

/// One daily-order page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DailyCcldPage {
    /// `output1`.
    pub rows: Vec<DailyCcldRow>,
    /// `output2`.
    pub summary: Option<DailyCcldSummary>,
    /// `msg_cd` (`70070000` "모의투자 조회할 내역(자료)이 없습니다." on the
    /// legacy fixtures, even beside a non-zero aggregate).
    pub msg_cd: String,
}

/// Parses one `VTTC0081R` page (`output2` is an object, `inquire_daily_ccld.py:187`).
///
/// # Errors
///
/// [`KisError::Shape`] for `rt_cd != "0"` or a non-array `output1`.
pub fn parse_daily_ccld(body: &Value) -> Result<DailyCcldPage, KisError> {
    let tr_id = tr::TR_INQUIRE_DAILY_CCLD_INNER;
    require_ok(tr_id, body)?;
    let rows = array(tr_id, body, "output1")?
        .iter()
        .map(|row| DailyCcldRow {
            fields: DAILY_CCLD_ROW_FIELDS
                .iter()
                .filter_map(|key| {
                    row.get(*key)
                        .and_then(Value::as_str)
                        .map(|v| (*key, v.trim().to_string()))
                })
                .collect(),
        })
        .collect();
    let summary = body
        .get("output2")
        .filter(|o| o.is_object())
        .map(|o| DailyCcldSummary {
            tot_ord_qty: count(o, "tot_ord_qty"),
            tot_ccld_qty: count(o, "tot_ccld_qty"),
            tot_ccld_amt: decimal(o, "tot_ccld_amt"),
            prsm_tlex_smtl: decimal(o, "prsm_tlex_smtl"),
            pchs_avg_pric: decimal(o, "pchs_avg_pric"),
        });
    Ok(DailyCcldPage {
        rows,
        summary,
        msg_cd: str_field(body, "msg_cd"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let text = match name {
            "balance" => include_str!("../tests/fixtures/inquire_balance_with_holding.json"),
            "ccld_open" => include_str!("../tests/fixtures/inquire_daily_ccld_open.json"),
            "ccld_filled" => include_str!("../tests/fixtures/inquire_daily_ccld_filled.json"),
            "ccld_cancel" => include_str!("../tests/fixtures/inquire_daily_ccld_after_cancel.json"),
            "rvsecncl_paper" => {
                include_str!("../tests/fixtures/inquire_psbl_rvsecncl_unavailable_paper.json")
            }
            other => panic!("{other}"),
        };
        serde_json::from_str(text).expect("fixture json")
    }

    fn account() -> PaperAccount {
        PaperAccount::new("50123456", "01").expect("account")
    }

    #[test]
    fn asking_price_request_names_the_book_tr_and_no_account() {
        let request = asking_price_request(&Pdno::new("005930").expect("pdno"));
        assert_eq!(request.tr_id, "FHKST01010200");
        assert_eq!(
            request.path,
            "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn"
        );
        assert_eq!(
            request.params,
            vec![
                ("FID_COND_MRKT_DIV_CODE", "J".to_string()),
                ("FID_INPUT_ISCD", "005930".to_string()),
            ]
        );
        assert!(request.params.iter().all(|(key, _)| !key.contains("CANO")));
        let price = price_request(&Pdno::new("005930").expect("pdno"));
        assert_eq!(price.tr_id, "FHKST01010100");
        assert_eq!(
            price.path,
            "/uapi/domestic-stock/v1/quotations/inquire-price"
        );
        assert_eq!(price.params, request.params);
    }

    #[test]
    fn balance_fixture_parses_exactly() {
        let page = parse_balance(&fixture("balance")).expect("parses");
        assert_eq!(page.holdings.len(), 1);
        let held = &page.holdings[0];
        assert_eq!(held.pdno, "005180");
        assert_eq!(held.name, "빙그레");
        assert_eq!(held.hldg_qty, Some(1));
        assert_eq!(held.ord_psbl_qty, Some(1));
        assert_eq!(held.pchs_avg_pric.and_then(KisDecimal::whole), Some(72600));
        let summary = page.summary.expect("summary");
        assert_eq!(
            summary.dnca_tot_amt.and_then(KisDecimal::whole),
            Some(100_403_738)
        );
        assert_eq!(summary.thdt_tlex_amt.and_then(KisDecimal::whole), Some(10));
        assert_eq!(page.msg_cd, "20310000");
    }

    #[test]
    fn daily_ccld_fixtures_keep_the_empty_rows_and_the_nan_average_honest() {
        let open = parse_daily_ccld(&fixture("ccld_open")).expect("open");
        assert!(open.rows.is_empty());
        let summary = open.summary.expect("summary");
        assert_eq!(summary.tot_ord_qty, Some(1));
        assert_eq!(summary.tot_ccld_qty, Some(0));
        assert_eq!(summary.pchs_avg_pric, None, "-nan is unknown, not 0");
        assert_eq!(open.msg_cd, "70070000");

        let filled = parse_daily_ccld(&fixture("ccld_filled")).expect("filled");
        assert!(filled.rows.is_empty());
        let summary = filled.summary.expect("summary");
        assert_eq!(summary.tot_ccld_qty, Some(1));
        assert_eq!(
            summary.tot_ccld_amt.and_then(KisDecimal::whole),
            Some(72600)
        );

        let cancelled = parse_daily_ccld(&fixture("ccld_cancel")).expect("cancel");
        assert_eq!(cancelled.summary.expect("summary").tot_ord_qty, Some(0));
    }

    #[test]
    fn a_refusal_is_not_parsed_as_an_empty_page() {
        assert!(matches!(
            parse_daily_ccld(&fixture("rvsecncl_paper")),
            Err(KisError::Shape { .. })
        ));
        assert!(parse_balance(&serde_json::json!({"rt_cd": "0", "output1": {}})).is_err());
    }

    #[test]
    fn daily_ccld_rows_keep_only_the_named_fields() {
        let body = serde_json::json!({
            "rt_cd": "0", "msg_cd": "x",
            "output1": [{"odno": " 0000032811 ", "ord_qty": "1", "ctac_tlno": "010-0000-0000",
                         "inqr_ip_addr": "10.0.0.1"}],
            "output2": {"tot_ord_qty": "1"}
        });
        let page = parse_daily_ccld(&body).expect("parses");
        let row = &page.rows[0].fields;
        assert_eq!(row.get("odno").map(String::as_str), Some("0000032811"));
        assert!(!row.contains_key("ctac_tlno"));
        assert!(!row.contains_key("inqr_ip_addr"));
    }

    #[test]
    fn paging_follows_the_response_header() {
        let body = fixture("balance");
        assert_eq!(Continuation::next(None, &body), None);
        assert_eq!(Continuation::next(Some("D"), &body), None);
        assert_eq!(Continuation::next(Some("E"), &body), None);
        let next = Continuation::next(Some("M"), &body).expect("more");
        assert_eq!(next.fk100.len(), 100, "sent back verbatim, not trimmed");
        assert!(Continuation::next(Some("F"), &body).is_some());
        assert_eq!(request_tr_cont(None), "");
        assert_eq!(request_tr_cont(Some(&next)), "N");
        let request = balance_request(&account(), Some(&next));
        let fk = request
            .params
            .iter()
            .find(|(k, _)| *k == "CTX_AREA_FK100")
            .expect("fk");
        assert_eq!(fk.1.len(), 100);
    }

    #[test]
    fn requests_carry_the_official_parameter_sets() {
        let keys = |r: &QueryRequest| r.params.iter().map(|(k, _)| *k).collect::<Vec<_>>();
        let balance = balance_request(&account(), None);
        assert_eq!(balance.tr_id, "VTTC8434R");
        assert_eq!(
            keys(&balance),
            [
                "CANO",
                "ACNT_PRDT_CD",
                "AFHR_FLPR_YN",
                "OFL_YN",
                "INQR_DVSN",
                "UNPR_DVSN",
                "FUND_STTL_ICLD_YN",
                "FNCG_AMT_AUTO_RDPT_YN",
                "PRCS_DVSN",
                "CTX_AREA_FK100",
                "CTX_AREA_NK100"
            ]
        );
        assert!(!format!("{balance:?}").contains("50123456"));
        let psbl = psbl_order_request(&account(), &Pdno::new("005930").expect("pdno"), 70_000);
        assert_eq!(psbl.tr_id, "VTTC8908R");
        assert_eq!(
            keys(&psbl),
            [
                "CANO",
                "ACNT_PRDT_CD",
                "PDNO",
                "ORD_UNPR",
                "ORD_DVSN",
                "CMA_EVLU_AMT_ICLD_YN",
                "OVRS_ICLD_YN"
            ]
        );
        let ccld = daily_ccld_request(&account(), "20261005", "20261005", None).expect("ccld");
        assert_eq!(ccld.tr_id, "VTTC0081R");
        assert_eq!(ccld.params.len(), 15);
        assert!(daily_ccld_request(&account(), "2026105", "20261005", None).is_err());
        assert!(daily_ccld_request(&account(), "20261006", "20261005", None).is_err());
    }
}
