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
use crate::market::OverseasExchange;
use crate::order::{Pdno, UsSymbol};
use crate::tr;
use crate::value::{KisDecimal, parse_count};

/// Page cap of a continuation query (the examples' `max_depth=10`).
pub const MAX_PAGES: usize = 10;

/// Continuation state between pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Continuation {
    /// `ctx_area_fk100` of the last page, verbatim (`ctx_area_fk200` on an
    /// overseas query, [`Continuation::next_200`]).
    pub fk100: String,
    /// `ctx_area_nk100` of the last page, verbatim (`ctx_area_nk200` on an
    /// overseas query).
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

impl Continuation {
    /// [`Continuation::next`] for the overseas queries, whose keys are
    /// `ctx_area_fk200`/`ctx_area_nk200` (`overseas_stock/inquire_balance.py:156`,
    /// `inquire_ccnl.py:168`).
    pub fn next_200(header_tr_cont: Option<&str>, body: &Value) -> Option<Continuation> {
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
            fk100: field("ctx_area_fk200"),
            nk100: field("ctx_area_nk200"),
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
    check_dates(start, end, "INQR_STRT_DT", "INQR_END_DT")?;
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
    /// `pchs_amt` 매입금액 (US `frcr_pchs_amt1` 외화매입금액1).
    pub pchs_amt: Option<KisDecimal>,
    /// `evlu_pfls_amt` 평가손익금액 (US `frcr_evlu_pfls_amt` 외화평가손익금액).
    pub evlu_pfls_amt: Option<KisDecimal>,
    /// `evlu_pfls_rt` 평가손익율, in percent.
    pub evlu_pfls_rt: Option<KisDecimal>,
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
            pchs_amt: decimal(row, "pchs_amt"),
            evlu_pfls_amt: decimal(row, "evlu_pfls_amt"),
            evlu_pfls_rt: decimal(row, "evlu_pfls_rt"),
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
/// The last four state a stop-limit (2026-10-27): `ord_dvsn_cd` 주문구분코드
/// (`chk_inquire_daily_ccld.py:40`), `stpm_cndt_pric` 스톱지정가조건가격 (`:56`),
/// `stpm_efct_occr_dtmd` 스톱지정가효력발생상세시각 (`:57`) and `stpm_efct_occr_yn`
/// 스톱지정가효력발생여부 (the portal's `data.csv`; not in the check script) —
/// each optional: a row without one simply does not carry it.
pub const DAILY_CCLD_ROW_FIELDS: [&str; 19] = [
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
    "ord_dvsn_cd",
    "stpm_cndt_pric",
    "stpm_efct_occr_yn",
    "stpm_efct_occr_dtmd",
];

/// One daily-order row (`output1`), as text: paper has never returned one
/// (module doc), so no typed reading is claimed for it yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DailyCcldRow {
    /// The kept fields present on the row.
    pub fields: BTreeMap<&'static str, String>,
}

impl DailyCcldRow {
    fn kept(&self, key: &str) -> Option<&str> {
        self.fields
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    }

    /// `ord_dvsn_cd` (`22` on a stop-limit), when the row states it.
    pub fn order_division(&self) -> Option<&str> {
        self.kept("ord_dvsn_cd")
    }

    /// `stpm_cndt_pric`: a stop-limit's trigger as KIS holds it; `None` when
    /// absent, blank or not a number (never zero for "none").
    pub fn stop_condition_price(&self) -> Option<KisDecimal> {
        self.kept("stpm_cndt_pric").and_then(KisDecimal::parse)
    }

    /// `stpm_efct_occr_yn`: whether the stop has triggered (`Y`/`N`); `None`
    /// when absent or any other text.
    pub fn stop_triggered(&self) -> Option<bool> {
        match self.kept("stpm_efct_occr_yn")? {
            "Y" => Some(true),
            "N" => Some(false),
            _ => None,
        }
    }

    /// `stpm_efct_occr_dtmd`: when the stop triggered, as KIS wrote it.
    pub fn stop_triggered_at(&self) -> Option<&str> {
        self.kept("stpm_efct_occr_dtmd")
    }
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

// ───────────────────────────────────────────── the US (overseas) paper account
//
// Requests: the official examples' parameter sets (`examples_llm/overseas_stock/`
// at `2077773a`, `tr` module doc). Responses: the examples read none of their
// fields, so every response field name below is the KIS portal's and `[U]`
// until the paper probe (`kis-paper-probe --market US`) prints a real answer:
// a name that is not there reads as `None`, never as zero.

/// The overseas `output` rows of a response: an array, one object (the
/// examples wrap a lone object, `inquire_balance.py` "output1은 단일 객체"), or
/// nothing. An empty object is no row.
fn rows_of<'a>(
    tr_id: &'static str,
    body: &'a Value,
    key: &str,
) -> Result<Vec<&'a Value>, KisError> {
    match body.get(key) {
        Some(Value::Array(rows)) => Ok(rows.iter().collect()),
        Some(Value::Object(row)) if row.is_empty() => Ok(Vec::new()),
        Some(row @ Value::Object(_)) => Ok(vec![row]),
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(_) => Err(KisError::Shape {
            tr_id,
            reason: format!("{key} is neither an array nor an object"),
        }),
    }
}

/// Whether a balance row's own `ovrs_excg_cd` names `exchange`: `Some(true)`
/// or `Some(false)` for a code read (the order codes `NASD`/`NYSE`/`AMEX` or
/// the quotation codes `NAS`/`NYS`/`AMS`), `None` for a blank or unknown one —
/// such a row is kept, and a symbol listed under two exchanges is then caught
/// when the three answers are merged (`net::KisPaperClient::inquire_balance`).
pub fn row_exchange_matches(row_code: &str, exchange: OverseasExchange) -> Option<bool> {
    let read = match row_code.trim() {
        "NASD" | "NAS" => OverseasExchange::Nasd,
        "NYSE" | "NYS" => OverseasExchange::Nyse,
        "AMEX" | "AMS" => OverseasExchange::Amex,
        _ => return None,
    };
    Some(read == exchange)
}

/// 해외주식 잔고 (`VTTS3012R`) for one exchange, one page, in USD
/// (`overseas_stock/inquire_balance/inquire_balance.py:102-109`).
pub fn us_balance_request(
    account: &PaperAccount,
    exchange: OverseasExchange,
    page: Option<&Continuation>,
) -> QueryRequest {
    let page = page.cloned().unwrap_or_default();
    let mut params = account_params(account);
    params.extend([
        ("OVRS_EXCG_CD", exchange.code().to_string()),
        ("TR_CRCY_CD", "USD".to_string()),
        ("CTX_AREA_FK200", page.fk100),
        ("CTX_AREA_NK200", page.nk100),
    ]);
    QueryRequest {
        path: tr::US_INQUIRE_BALANCE_PATH,
        tr_id: tr::TR_US_INQUIRE_BALANCE,
        params,
    }
}

/// Parses one `VTTS3012R` page of `exchange`'s answer into the shared
/// [`BalancePage`] shape: `output1` rows as [`Holding`] (`ovrs_pdno`,
/// `ovrs_item_name`, `ovrs_cblc_qty` 해외잔고수량, `ord_psbl_qty`,
/// `pchs_avg_pric`, `now_pric2`, `ovrs_stck_evlu_amt`, `frcr_pchs_amt1`,
/// `frcr_evlu_pfls_amt`, `evlu_pfls_rt` (KIS `chk_inquire_balance.py`); the 금일
/// counts have no US column and stay `None`). A row whose own `ovrs_excg_cd`
/// names another exchange is dropped ([`row_exchange_matches`]). `summary` is
/// `None`: the US cash is not in this answer (present balance, buying power).
///
/// # Errors
///
/// [`KisError::Shape`] for `rt_cd != "0"` or a malformed `output1`.
pub fn parse_us_balance(body: &Value, exchange: OverseasExchange) -> Result<BalancePage, KisError> {
    let tr_id = tr::TR_US_INQUIRE_BALANCE;
    require_ok(tr_id, body)?;
    let holdings = rows_of(tr_id, body, "output1")?
        .into_iter()
        .filter(|row| {
            row_exchange_matches(&str_field(row, "ovrs_excg_cd"), exchange) != Some(false)
        })
        .map(|row| Holding {
            pdno: str_field(row, "ovrs_pdno"),
            name: str_field(row, "ovrs_item_name"),
            hldg_qty: count(row, "ovrs_cblc_qty"),
            ord_psbl_qty: count(row, "ord_psbl_qty"),
            thdt_buy_qty: None,
            thdt_sll_qty: None,
            pchs_avg_pric: decimal(row, "pchs_avg_pric"),
            prpr: decimal(row, "now_pric2"),
            evlu_amt: decimal(row, "ovrs_stck_evlu_amt"),
            pchs_amt: decimal(row, "frcr_pchs_amt1"),
            evlu_pfls_amt: decimal(row, "frcr_evlu_pfls_amt"),
            evlu_pfls_rt: decimal(row, "evlu_pfls_rt"),
        })
        .collect();
    Ok(BalancePage {
        holdings,
        summary: None,
        msg_cd: str_field(body, "msg_cd"),
    })
}

/// 해외주식 매수가능금액조회 (`VTTS3007R`) for `symbol` on `exchange` at
/// `price` dollars (`overseas_stock/inquire_psamount/inquire_psamount.py:100-106`).
pub fn us_psamount_request(
    account: &PaperAccount,
    exchange: OverseasExchange,
    symbol: &UsSymbol,
    price: KisDecimal,
) -> QueryRequest {
    let mut params = account_params(account);
    params.extend([
        ("OVRS_EXCG_CD", exchange.code().to_string()),
        ("OVRS_ORD_UNPR", price.to_string()),
        ("ITEM_CD", symbol.as_str().to_string()),
    ]);
    QueryRequest {
        path: tr::US_INQUIRE_PSAMOUNT_PATH,
        tr_id: tr::TR_US_INQUIRE_PSAMOUNT,
        params,
    }
}

/// US buying power (`VTTS3007R` `output`; portal names, `[U]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsBuyingPower {
    /// `tr_crcy_cd` 거래통화코드 (`USD`).
    pub tr_crcy_cd: String,
    /// `ord_psbl_frcr_amt` 주문가능외화금액 — what a buy may spend, in USD: the
    /// figure the venue reads as orderable cash.
    pub ord_psbl_frcr_amt: Option<KisDecimal>,
    /// `ovrs_ord_psbl_amt` 해외주문가능금액.
    pub ovrs_ord_psbl_amt: Option<KisDecimal>,
    /// `frcr_ord_psbl_amt1` 외화주문가능금액1.
    pub frcr_ord_psbl_amt1: Option<KisDecimal>,
    /// `max_ord_psbl_qty` 최대주문가능수량.
    pub max_ord_psbl_qty: Option<u64>,
    /// `ovrs_max_ord_psbl_qty` 해외최대주문가능수량.
    pub ovrs_max_ord_psbl_qty: Option<u64>,
    /// `ord_psbl_qty` 주문가능수량.
    pub ord_psbl_qty: Option<u64>,
    /// `exrt` 환율.
    pub exrt: Option<KisDecimal>,
    /// `msg_cd`.
    pub msg_cd: String,
}

/// Parses a `VTTS3007R` reply.
///
/// # Errors
///
/// [`KisError::Shape`] for `rt_cd != "0"` or no `output` row.
pub fn parse_us_buying_power(body: &Value) -> Result<UsBuyingPower, KisError> {
    let tr_id = tr::TR_US_INQUIRE_PSAMOUNT;
    require_ok(tr_id, body)?;
    let rows = rows_of(tr_id, body, "output")?;
    let output = rows.first().ok_or(KisError::Shape {
        tr_id,
        reason: "output holds no row".to_string(),
    })?;
    Ok(UsBuyingPower {
        tr_crcy_cd: str_field(output, "tr_crcy_cd"),
        ord_psbl_frcr_amt: decimal(output, "ord_psbl_frcr_amt"),
        ovrs_ord_psbl_amt: decimal(output, "ovrs_ord_psbl_amt"),
        frcr_ord_psbl_amt1: decimal(output, "frcr_ord_psbl_amt1"),
        max_ord_psbl_qty: count(output, "max_ord_psbl_qty"),
        ovrs_max_ord_psbl_qty: count(output, "ovrs_max_ord_psbl_qty"),
        ord_psbl_qty: count(output, "ord_psbl_qty"),
        exrt: decimal(output, "exrt"),
        msg_cd: str_field(body, "msg_cd"),
    })
}

/// 해외주식 체결기준현재잔고 (`VTRP6504R`): 외화 (`WCRC_FRCR_DVSN_CD` `02`), the
/// US (`NATN_CD` `840`), every US market (`TR_MKET_CD` `00`), every product
/// (`INQR_DVSN_CD` `00`) — `overseas_stock/inquire_present_balance/
/// inquire_present_balance.py:112-119`. Paging repeats it with header
/// `tr_cont: N` (`:186-200`), no continuation keys.
pub fn us_present_balance_request(account: &PaperAccount) -> QueryRequest {
    let mut params = account_params(account);
    params.extend([
        ("WCRC_FRCR_DVSN_CD", "02".to_string()),
        ("NATN_CD", "840".to_string()),
        ("TR_MKET_CD", "00".to_string()),
        ("INQR_DVSN_CD", "00".to_string()),
    ]);
    QueryRequest {
        path: tr::US_INQUIRE_PRESENT_BALANCE_PATH,
        tr_id: tr::TR_US_INQUIRE_PRESENT_BALANCE,
        params,
    }
}

/// One holding of the present balance (`output1`; portal names, `[U]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsPresentHolding {
    /// `pdno`.
    pub pdno: String,
    /// `prdt_name`.
    pub name: String,
    /// `ovrs_excg_cd`.
    pub exchange: String,
    /// `cblc_qty13` 잔고수량13.
    pub cblc_qty: Option<u64>,
    /// `ord_psbl_qty1` 주문가능수량1.
    pub ord_psbl_qty: Option<u64>,
    /// `avg_unpr3` 평균단가3.
    pub avg_unpr: Option<KisDecimal>,
    /// `ovrs_now_pric1` 해외현재가격1.
    pub now_price: Option<KisDecimal>,
}

/// One currency of the present balance (`output2`; portal names, `[U]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsCashRow {
    /// `crcy_cd` 통화코드.
    pub crcy_cd: String,
    /// `frcr_dncl_amt_2` 외화예수금액2 — the deposit.
    pub frcr_dncl_amt_2: Option<KisDecimal>,
    /// `frcr_drwg_psbl_amt_1` 외화출금가능금액1.
    pub frcr_drwg_psbl_amt_1: Option<KisDecimal>,
    /// `frcr_buy_amt_smtl` 외화매수금액합계.
    pub frcr_buy_amt_smtl: Option<KisDecimal>,
    /// `frcr_sll_amt_smtl` 외화매도금액합계.
    pub frcr_sll_amt_smtl: Option<KisDecimal>,
}

/// The account totals of the present balance (`output3`). Names and labels
/// from KIS's official `overseas_stock/inquire_present_balance/
/// chk_inquire_present_balance.py:64-85` (`main`, 2026-10-25). The currency of
/// these figures under `WCRC_FRCR_DVSN_CD` `02` is not stated there (`[U]`:
/// the block also carries 예수금액 and CMA figures, which read as the won
/// side), so nothing here is taken for a dollar total: the figures travel as
/// the broker wrote them (`BrokerBalanceFacts::account_totals`) until a paper
/// answer shows which currency they are in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct UsAccountTotals {
    /// `pchs_amt_smtl_amt` 매입금액합계금액.
    pub pchs_amt_smtl_amt: Option<KisDecimal>,
    /// `evlu_amt_smtl_amt` 평가금액합계금액.
    pub evlu_amt_smtl_amt: Option<KisDecimal>,
    /// `tot_evlu_pfls_amt` 총평가손익금액.
    pub tot_evlu_pfls_amt: Option<KisDecimal>,
    /// `tot_asst_amt` 총자산금액.
    pub tot_asst_amt: Option<KisDecimal>,
    /// `frcr_evlu_tota` 외화평가총액.
    pub frcr_evlu_tota: Option<KisDecimal>,
    /// `tot_dncl_amt` 총예수금액.
    pub tot_dncl_amt: Option<KisDecimal>,
    /// `wdrw_psbl_tot_amt` 인출가능총금액.
    pub wdrw_psbl_tot_amt: Option<KisDecimal>,
    /// `frcr_use_psbl_amt` 외화사용가능금액.
    pub frcr_use_psbl_amt: Option<KisDecimal>,
    /// `ustl_buy_amt_smtl` 미결제매수금액합계.
    pub ustl_buy_amt_smtl: Option<KisDecimal>,
    /// `ustl_sll_amt_smtl` 미결제매도금액합계.
    pub ustl_sll_amt_smtl: Option<KisDecimal>,
}

impl UsAccountTotals {
    /// Every figure stated, by its KIS name, as the broker wrote it.
    pub fn stated(&self) -> Vec<(&'static str, String)> {
        [
            ("pchs_amt_smtl_amt", self.pchs_amt_smtl_amt),
            ("evlu_amt_smtl_amt", self.evlu_amt_smtl_amt),
            ("tot_evlu_pfls_amt", self.tot_evlu_pfls_amt),
            ("tot_asst_amt", self.tot_asst_amt),
            ("frcr_evlu_tota", self.frcr_evlu_tota),
            ("tot_dncl_amt", self.tot_dncl_amt),
            ("wdrw_psbl_tot_amt", self.wdrw_psbl_tot_amt),
            ("frcr_use_psbl_amt", self.frcr_use_psbl_amt),
            ("ustl_buy_amt_smtl", self.ustl_buy_amt_smtl),
            ("ustl_sll_amt_smtl", self.ustl_sll_amt_smtl),
        ]
        .into_iter()
        .filter_map(|(name, value)| value.map(|value| (name, value.to_string())))
        .collect()
    }
}

/// The present balance, every page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct UsPresentBalance {
    /// Pages read.
    pub pages: usize,
    /// `output1` of every page.
    pub holdings: Vec<UsPresentHolding>,
    /// `output2` of every page.
    pub cash: Vec<UsCashRow>,
    /// `output3` of the last page that stated one ([`UsAccountTotals`]).
    pub totals: Option<UsAccountTotals>,
    /// `msg_cd` of the last page.
    pub msg_cd: String,
}

impl UsPresentBalance {
    /// The USD deposit (`frcr_dncl_amt_2` of the `USD` row): `None` when no
    /// USD row or no readable figure — never zero.
    pub fn usd_deposit(&self) -> Option<KisDecimal> {
        self.cash
            .iter()
            .find(|row| row.crcy_cd.trim() == "USD")
            .and_then(|row| row.frcr_dncl_amt_2)
    }
}

/// Parses one `VTRP6504R` page into `out`.
///
/// # Errors
///
/// [`KisError::Shape`] for `rt_cd != "0"` or a malformed output.
pub fn parse_us_present_balance(body: &Value, out: &mut UsPresentBalance) -> Result<(), KisError> {
    let tr_id = tr::TR_US_INQUIRE_PRESENT_BALANCE;
    require_ok(tr_id, body)?;
    let holdings = rows_of(tr_id, body, "output1")?;
    let cash = rows_of(tr_id, body, "output2")?;
    let totals = rows_of(tr_id, body, "output3")?;
    out.pages += 1;
    if let Some(row) = totals.first() {
        out.totals = Some(UsAccountTotals {
            pchs_amt_smtl_amt: decimal(row, "pchs_amt_smtl_amt"),
            evlu_amt_smtl_amt: decimal(row, "evlu_amt_smtl_amt"),
            tot_evlu_pfls_amt: decimal(row, "tot_evlu_pfls_amt"),
            tot_asst_amt: decimal(row, "tot_asst_amt"),
            frcr_evlu_tota: decimal(row, "frcr_evlu_tota"),
            tot_dncl_amt: decimal(row, "tot_dncl_amt"),
            wdrw_psbl_tot_amt: decimal(row, "wdrw_psbl_tot_amt"),
            frcr_use_psbl_amt: decimal(row, "frcr_use_psbl_amt"),
            ustl_buy_amt_smtl: decimal(row, "ustl_buy_amt_smtl"),
            ustl_sll_amt_smtl: decimal(row, "ustl_sll_amt_smtl"),
        });
    }
    out.holdings
        .extend(holdings.into_iter().map(|row| UsPresentHolding {
            pdno: str_field(row, "pdno"),
            name: str_field(row, "prdt_name"),
            exchange: str_field(row, "ovrs_excg_cd"),
            cblc_qty: count(row, "cblc_qty13"),
            ord_psbl_qty: count(row, "ord_psbl_qty1"),
            avg_unpr: decimal(row, "avg_unpr3"),
            now_price: decimal(row, "ovrs_now_pric1"),
        }));
    out.cash.extend(cash.into_iter().map(|row| UsCashRow {
        crcy_cd: str_field(row, "crcy_cd"),
        frcr_dncl_amt_2: decimal(row, "frcr_dncl_amt_2"),
        frcr_drwg_psbl_amt_1: decimal(row, "frcr_drwg_psbl_amt_1"),
        frcr_buy_amt_smtl: decimal(row, "frcr_buy_amt_smtl"),
        frcr_sll_amt_smtl: decimal(row, "frcr_sll_amt_smtl"),
    }));
    out.msg_cd = str_field(body, "msg_cd");
    Ok(())
}

/// Fields of a US order row kept by [`DailyCcldRow`] (`VTTS3035R` `output`;
/// portal names, `[U]`). `ft_ccld_qty` is the order's cumulative fill,
/// `nccs_qty` what still works, `rjct_rson` a refusal's reason;
/// `ord_dt`/`ord_tmd` are read as the market's local date and time (`[U]`:
/// `dmst_ord_dt`/`thco_ord_tmd` are the Korean ones).
pub const US_CCNL_ROW_FIELDS: [&str; 19] = [
    "ord_dt",
    "ord_gno_brno",
    "odno",
    "orgn_odno",
    "sll_buy_dvsn_cd",
    "rvse_cncl_dvsn",
    "pdno",
    "ft_ord_qty",
    "ft_ord_unpr3",
    "ft_ccld_qty",
    "ft_ccld_unpr3",
    "ft_ccld_amt3",
    "nccs_qty",
    "prcs_stat_name",
    "rjct_rson",
    "ord_tmd",
    "ovrs_excg_cd",
    "dmst_ord_dt",
    "thco_ord_tmd",
];

/// 해외주식 주문체결내역 (`VTTS3035R`) of the local dates `start..=end`, one
/// page — paper takes only the "all" values (`overseas_stock/inquire_ccnl/
/// inquire_ccnl.py:57-67`: `PDNO` "", `SLL_BUY_DVSN` `00`, `CCLD_NCCS_DVSN`
/// `00`, `OVRS_EXCG_CD` "", `SORT_SQN` "" — no sort order on paper; `ODNO`
/// "" — no search by order number), in the example's key order (`:135-150`).
///
/// # Errors
///
/// [`KisError::InvalidRequest`] for a date that is not eight digits or a range
/// that runs backwards.
pub fn us_ccnl_request(
    account: &PaperAccount,
    start: &str,
    end: &str,
    page: Option<&Continuation>,
) -> Result<QueryRequest, KisError> {
    check_dates(start, end, "ORD_STRT_DT", "ORD_END_DT")?;
    let page = page.cloned().unwrap_or_default();
    let mut params = account_params(account);
    params.extend([
        ("PDNO", String::new()),
        ("ORD_STRT_DT", start.to_string()),
        ("ORD_END_DT", end.to_string()),
        ("SLL_BUY_DVSN", "00".to_string()),
        ("CCLD_NCCS_DVSN", "00".to_string()),
        ("OVRS_EXCG_CD", String::new()),
        ("SORT_SQN", String::new()),
        ("ORD_DT", String::new()),
        ("ORD_GNO_BRNO", String::new()),
        ("ODNO", String::new()),
        ("CTX_AREA_NK200", page.nk100),
        ("CTX_AREA_FK200", page.fk100),
    ]);
    Ok(QueryRequest {
        path: tr::US_INQUIRE_CCNL_PATH,
        tr_id: tr::TR_US_INQUIRE_CCNL,
        params,
    })
}

/// Parses one `VTTS3035R` page into the shared [`DailyCcldPage`] shape: the
/// rows of `output` keeping [`US_CCNL_ROW_FIELDS`], no aggregate.
///
/// # Errors
///
/// [`KisError::Shape`] for `rt_cd != "0"` or a malformed `output`.
pub fn parse_us_ccnl(body: &Value) -> Result<DailyCcldPage, KisError> {
    let tr_id = tr::TR_US_INQUIRE_CCNL;
    require_ok(tr_id, body)?;
    let rows = rows_of(tr_id, body, "output")?
        .into_iter()
        .map(|row| DailyCcldRow {
            fields: US_CCNL_ROW_FIELDS
                .iter()
                .filter_map(|key| {
                    row.get(*key)
                        .and_then(Value::as_str)
                        .map(|v| (*key, v.trim().to_string()))
                })
                .collect(),
        })
        .collect();
    Ok(DailyCcldPage {
        rows,
        summary: None,
        msg_cd: str_field(body, "msg_cd"),
    })
}

fn check_dates(
    start: &str,
    end: &str,
    start_field: &'static str,
    end_field: &'static str,
) -> Result<(), KisError> {
    for (field, date) in [(start_field, start), (end_field, end)] {
        if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
            return Err(KisError::InvalidRequest {
                field,
                reason: "must be YYYYMMDD".to_string(),
            });
        }
    }
    if start > end {
        return Err(KisError::InvalidRequest {
            field: start_field,
            reason: format!("starts after {end_field}"),
        });
    }
    Ok(())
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
        assert_eq!(held.pchs_amt.and_then(KisDecimal::whole), Some(72600));
        assert_eq!(held.evlu_pfls_amt.and_then(KisDecimal::whole), Some(0));
        assert_eq!(
            held.evlu_pfls_rt.map(|v| v.to_string()).as_deref(),
            Some("0.00")
        );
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
        // A row without the stop-limit fields states none of them.
        let plain = &page.rows[0];
        assert_eq!(plain.order_division(), None);
        assert_eq!(plain.stop_condition_price(), None);
        assert_eq!(plain.stop_triggered(), None);
        assert_eq!(plain.stop_triggered_at(), None);
    }

    /// 2026-10-27: a stop-limit's row states its code, trigger and whether it
    /// triggered; a blank or unknown value is no reading.
    #[test]
    fn daily_ccld_rows_read_the_stop_limit_fields_when_present() {
        let body = serde_json::json!({
            "rt_cd": "0", "msg_cd": "x",
            "output1": [
                {"odno": "0000032900", "ord_dvsn_cd": "22", "stpm_cndt_pric": "68000",
                 "stpm_efct_occr_yn": "N", "stpm_efct_occr_dtmd": ""},
                {"odno": "0000032901", "ord_dvsn_cd": "22", "stpm_cndt_pric": " ",
                 "stpm_efct_occr_yn": "Y", "stpm_efct_occr_dtmd": "20261027101503123"},
                {"odno": "0000032902", "stpm_efct_occr_yn": "?"}
            ]
        });
        let page = parse_daily_ccld(&body).expect("parses");
        let [first, second, third] = &page.rows[..] else {
            panic!("three rows: {page:?}");
        };
        assert_eq!(first.order_division(), Some("22"));
        assert_eq!(
            first.stop_condition_price().and_then(KisDecimal::whole),
            Some(68_000)
        );
        assert_eq!(first.stop_triggered(), Some(false));
        assert_eq!(first.stop_triggered_at(), None);
        assert_eq!(second.stop_condition_price(), None);
        assert_eq!(second.stop_triggered(), Some(true));
        assert_eq!(second.stop_triggered_at(), Some("20261027101503123"));
        assert_eq!(third.stop_triggered(), None);
        assert_eq!(third.order_division(), None);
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
    fn us_requests_carry_the_official_parameter_sets() {
        let keys = |r: &QueryRequest| r.params.iter().map(|(k, _)| *k).collect::<Vec<_>>();
        let balance = us_balance_request(&account(), OverseasExchange::Nyse, None);
        assert_eq!(balance.tr_id, "VTTS3012R");
        assert_eq!(
            balance.path,
            "/uapi/overseas-stock/v1/trading/inquire-balance"
        );
        assert_eq!(
            keys(&balance),
            [
                "CANO",
                "ACNT_PRDT_CD",
                "OVRS_EXCG_CD",
                "TR_CRCY_CD",
                "CTX_AREA_FK200",
                "CTX_AREA_NK200"
            ]
        );
        assert!(
            balance
                .params
                .contains(&("OVRS_EXCG_CD", "NYSE".to_string()))
        );
        assert!(balance.params.contains(&("TR_CRCY_CD", "USD".to_string())));
        let power = us_psamount_request(
            &account(),
            OverseasExchange::Nasd,
            &UsSymbol::new("AAPL").expect("symbol"),
            KisDecimal::from_units(1_452_500, 4).expect("price"),
        );
        assert_eq!(power.tr_id, "VTTS3007R");
        assert_eq!(
            power.params[2..],
            [
                ("OVRS_EXCG_CD", "NASD".to_string()),
                ("OVRS_ORD_UNPR", "145.2500".to_string()),
                ("ITEM_CD", "AAPL".to_string()),
            ]
        );
        let present = us_present_balance_request(&account());
        assert_eq!(present.tr_id, "VTRP6504R");
        assert_eq!(
            present.params[2..],
            [
                ("WCRC_FRCR_DVSN_CD", "02".to_string()),
                ("NATN_CD", "840".to_string()),
                ("TR_MKET_CD", "00".to_string()),
                ("INQR_DVSN_CD", "00".to_string()),
            ]
        );
        let ccnl = us_ccnl_request(&account(), "20261021", "20261021", None).expect("ccnl");
        assert_eq!(ccnl.tr_id, "VTTS3035R");
        assert_eq!(
            keys(&ccnl),
            [
                "CANO",
                "ACNT_PRDT_CD",
                "PDNO",
                "ORD_STRT_DT",
                "ORD_END_DT",
                "SLL_BUY_DVSN",
                "CCLD_NCCS_DVSN",
                "OVRS_EXCG_CD",
                "SORT_SQN",
                "ORD_DT",
                "ORD_GNO_BRNO",
                "ODNO",
                "CTX_AREA_NK200",
                "CTX_AREA_FK200"
            ]
        );
        for (key, value) in &ccnl.params[2..] {
            match *key {
                "ORD_STRT_DT" | "ORD_END_DT" => assert_eq!(value, "20261021"),
                "SLL_BUY_DVSN" | "CCLD_NCCS_DVSN" => assert_eq!(value, "00"),
                other => assert_eq!(value, "", "{other} is blank on paper"),
            }
        }
        assert!(us_ccnl_request(&account(), "20261022", "20261021", None).is_err());
        assert!(!format!("{ccnl:?}").contains("50123456"));
    }

    #[test]
    fn a_us_balance_page_reads_its_exchange_rows() {
        let body = serde_json::json!({
            "rt_cd": "0", "msg_cd": "70070000",
            "ctx_area_fk200": "F".repeat(200), "ctx_area_nk200": "",
            "output1": [
                {"ovrs_pdno": "AAPL", "ovrs_item_name": "애플", "ovrs_cblc_qty": "3",
                 "ord_psbl_qty": "3", "pchs_avg_pric": "145.2500", "now_pric2": "150.10000",
                 "ovrs_stck_evlu_amt": "450.30", "ovrs_excg_cd": "NASD",
                 "frcr_pchs_amt1": "435.75", "frcr_evlu_pfls_amt": "14.55",
                 "evlu_pfls_rt": "3.34"},
                {"ovrs_pdno": "IBM", "ovrs_cblc_qty": "1", "ovrs_excg_cd": "NYSE"},
                {"ovrs_pdno": "TSLA", "ovrs_cblc_qty": "2", "ovrs_excg_cd": "NAS"},
                {"ovrs_pdno": "XYZ", "ovrs_cblc_qty": "", "ovrs_excg_cd": ""}
            ],
            "output2": {"tot_evlu_pfls_amt": "1.00"}
        });
        let page = parse_us_balance(&body, OverseasExchange::Nasd).expect("parses");
        let symbols: Vec<&str> = page.holdings.iter().map(|h| h.pdno.as_str()).collect();
        assert_eq!(symbols, ["AAPL", "TSLA", "XYZ"], "IBM is NYSE's row");
        assert_eq!(page.holdings[0].hldg_qty, Some(3));
        assert_eq!(
            page.holdings[0].pchs_avg_pric.and_then(|p| p.units_at(4)),
            Some(1_452_500)
        );
        assert_eq!(page.holdings[2].hldg_qty, None, "blank is unknown, not 0");
        // The account's own purchase amount, P&L and return, verbatim.
        let aapl = &page.holdings[0];
        assert_eq!(
            aapl.pchs_amt.map(|v| v.to_string()).as_deref(),
            Some("435.75")
        );
        assert_eq!(
            aapl.evlu_pfls_amt.map(|v| v.to_string()).as_deref(),
            Some("14.55")
        );
        assert_eq!(
            aapl.evlu_pfls_rt.map(|v| v.to_string()).as_deref(),
            Some("3.34")
        );
        assert_eq!(page.holdings[1].evlu_pfls_amt, None, "not stated is None");
        assert!(page.summary.is_none());
        let next = Continuation::next_200(Some("M"), &body).expect("more");
        assert_eq!(next.fk100.len(), 200);
        assert_eq!(Continuation::next_200(Some("D"), &body), None);
        // A lone object is one row.
        let one = serde_json::json!({"rt_cd": "0", "output1": {"ovrs_pdno": "SPY",
            "ovrs_cblc_qty": "1"}});
        assert_eq!(
            parse_us_balance(&one, OverseasExchange::Amex)
                .expect("one")
                .holdings
                .len(),
            1
        );
        assert!(
            parse_us_balance(&serde_json::json!({"rt_cd": "1"}), OverseasExchange::Amex).is_err()
        );
        assert_eq!(
            row_exchange_matches("AMS", OverseasExchange::Amex),
            Some(true)
        );
        assert_eq!(
            row_exchange_matches("NYS", OverseasExchange::Amex),
            Some(false)
        );
        assert_eq!(row_exchange_matches("BATS", OverseasExchange::Amex), None);
    }

    #[test]
    fn us_buying_power_present_balance_and_order_rows_decode() {
        let power = parse_us_buying_power(&serde_json::json!({
            "rt_cd": "0", "msg_cd": "70070000",
            "output": {"tr_crcy_cd": "USD", "ord_psbl_frcr_amt": "100000.00",
                       "ovrs_ord_psbl_amt": "99000.00", "max_ord_psbl_qty": "688",
                       "ord_psbl_qty": "688", "exrt": "1380.5000"}
        }))
        .expect("power");
        assert_eq!(
            power.ord_psbl_frcr_amt.and_then(|a| a.units_at(4)),
            Some(1_000_000_000)
        );
        assert_eq!(power.max_ord_psbl_qty, Some(688));
        assert_eq!(power.frcr_ord_psbl_amt1, None);
        assert!(parse_us_buying_power(&serde_json::json!({"rt_cd": "0"})).is_err());

        let mut present = UsPresentBalance::default();
        parse_us_present_balance(
            &serde_json::json!({
                "rt_cd": "0", "msg_cd": "x",
                "output1": [{"pdno": "AAPL", "prdt_name": "애플", "cblc_qty13": "3.000000",
                             "ord_psbl_qty1": "3", "avg_unpr3": "145.250000",
                             "ovrs_now_pric1": "150.10", "ovrs_excg_cd": "NASD"}],
                "output2": [{"crcy_cd": "KRW", "frcr_dncl_amt_2": "0"},
                            {"crcy_cd": "USD", "frcr_dncl_amt_2": "98765.43",
                             "frcr_drwg_psbl_amt_1": "98000.00"}],
                "output3": {"tot_asst_amt": "1", "evlu_amt_smtl_amt": "2500.10",
                            "frcr_evlu_tota": ""}
            }),
            &mut present,
        )
        .expect("present");
        assert_eq!(present.pages, 1);
        let totals = present.totals.as_ref().expect("output3");
        assert_eq!(totals.tot_asst_amt.and_then(|v| v.units_at(0)), Some(1));
        assert_eq!(totals.frcr_evlu_tota, None, "a blank figure is not stated");
        assert_eq!(
            totals.stated(),
            vec![
                ("evlu_amt_smtl_amt", "2500.10".to_string()),
                ("tot_asst_amt", "1".to_string())
            ]
        );
        assert_eq!(present.holdings[0].cblc_qty, Some(3));
        assert_eq!(
            present.usd_deposit().and_then(|d| d.units_at(2)),
            Some(9_876_543)
        );
        assert_eq!(UsPresentBalance::default().usd_deposit(), None);

        let rows = parse_us_ccnl(&serde_json::json!({
            "rt_cd": "0", "msg_cd": "x",
            "output": [{"odno": "0030135009", "orgn_odno": "", "pdno": "AAPL",
                        "sll_buy_dvsn_cd": "02", "ft_ord_qty": "2", "ft_ccld_qty": "1",
                        "nccs_qty": "1", "ft_ccld_unpr3": "145.25000000", "ord_tmd": "093105",
                        "ord_dt": "20261021", "rjct_rson": "", "ctac_tlno": "010"}]
        }))
        .expect("rows");
        assert!(rows.summary.is_none());
        let row = &rows.rows[0].fields;
        assert_eq!(row.get("ft_ccld_qty").map(String::as_str), Some("1"));
        assert!(!row.contains_key("ctac_tlno"));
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
