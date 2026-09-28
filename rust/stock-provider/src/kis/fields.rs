//! Official KIS realtime column **names**, in wire order.
//!
//! Verified 1:1 against `GPT-PROPOSAL-0002` §1·§2·§3·§4, which transcribes the
//! Korea Investment official repository. Sources:
//!
//! * current column lists (H0STCNT0 / H0STASP0 / H0NXCNT0):
//!   <https://github.com/koreainvestment/open-trading-api/blob/main/examples_user/domestic_stock/domestic_stock_functions_ws.py>
//! * H0STCNT0 Korean mapping + wire envelope:
//!   <https://github.com/koreainvestment/open-trading-api/blob/main/examples_llm/domestic_stock/ccnl_krx/chk_ccnl_krx.py>
//! * H0STASP0 Korean mapping + wire envelope:
//!   <https://github.com/koreainvestment/open-trading-api/blob/main/examples_llm/domestic_stock/asking_price_krx/chk_asking_price_krx.py>
//! * H0NXCNT0 (NXT):
//!   <https://github.com/koreainvestment/open-trading-api/blob/main/examples_llm/domestic_stock/ccnl_nxt/ccnl_nxt.py>
//! * HDFSCNT0 (overseas), current 25-field list:
//!   <https://github.com/koreainvestment/open-trading-api/blob/main/examples_user/overseas_stock/overseas_stock_functions_ws.py>
//! * legacy dispatcher (envelope flag behaviour, legacy overseas 26-field list):
//!   <https://github.com/koreainvestment/open-trading-api/blob/main/legacy/websocket/python/ws_domestic%2Boverseas_stock.py>
//!
//! Only **names and their order** are checked in here — no values, no fixture
//! data. Every typed column index in [`crate::kis::frame`] is derived from
//! these arrays with [`index_of`], which is a `const fn`: a mistyped or
//! renamed column stops the build instead of silently reading the neighbouring
//! field. `golden_frame.rs` then proves the arrays themselves match the wire
//! with fixture evidence (ratio columns, `TRHT_YN`, `BSOP_DATE`, and a
//! synthetic line whose price and best bid differ).
//!
//! # Four schemas, never one parser
//!
//! | TR | columns | note |
//! |---|---|---|
//! | `H0STCNT0` (KRX trade) | 46 | idx 21 = `CCLD_DVSN` |
//! | `H0NXCNT0` (NXT trade) | 46 | same layout, idx 21 = **`CNTG_CLS_CODE`** — a different id with no published value table, so it is never aliased to the KRX enum |
//! | `H0STASP0` (KRX book) | 59 | |
//! | `HDFSCNT0` (overseas trade) | 25 | the live wire and the legacy official sample carry **26**: a leading 실시간종목코드 (the subscription key), then the 25; decoded by that named column when it is the record's own key, refused by schema otherwise |

/// The 46 columns of `H0STCNT0` (KRX 체결), in wire order.
pub const TRADE_FIELDS: [&str; 46] = [
    "MKSC_SHRN_ISCD",
    "STCK_CNTG_HOUR",
    "STCK_PRPR",
    "PRDY_VRSS_SIGN",
    "PRDY_VRSS",
    "PRDY_CTRT",
    "WGHN_AVRG_STCK_PRC",
    "STCK_OPRC",
    "STCK_HGPR",
    "STCK_LWPR",
    "ASKP1",
    "BIDP1",
    "CNTG_VOL",
    "ACML_VOL",
    "ACML_TR_PBMN",
    "SELN_CNTG_CSNU",
    "SHNU_CNTG_CSNU",
    "NTBY_CNTG_CSNU",
    "CTTR",
    "SELN_CNTG_SMTN",
    "SHNU_CNTG_SMTN",
    "CCLD_DVSN",
    "SHNU_RATE",
    "PRDY_VOL_VRSS_ACML_VOL_RATE",
    "OPRC_HOUR",
    "OPRC_VRSS_PRPR_SIGN",
    "OPRC_VRSS_PRPR",
    "HGPR_HOUR",
    "HGPR_VRSS_PRPR_SIGN",
    "HGPR_VRSS_PRPR",
    "LWPR_HOUR",
    "LWPR_VRSS_PRPR_SIGN",
    "LWPR_VRSS_PRPR",
    "BSOP_DATE",
    "NEW_MKOP_CLS_CODE",
    "TRHT_YN",
    "ASKP_RSQN1",
    "BIDP_RSQN1",
    "TOTAL_ASKP_RSQN",
    "TOTAL_BIDP_RSQN",
    "VOL_TNRT",
    "PRDY_SMNS_HOUR_ACML_VOL",
    "PRDY_SMNS_HOUR_ACML_VOL_RATE",
    "HOUR_CLS_CODE",
    "MRKT_TRTM_CLS_CODE",
    "VI_STND_PRC",
];

/// The 59 columns of `H0STASP0` (KRX 호가), in wire order.
pub const QUOTE_FIELDS: [&str; 59] = [
    "MKSC_SHRN_ISCD",
    "BSOP_HOUR",
    "HOUR_CLS_CODE",
    "ASKP1",
    "ASKP2",
    "ASKP3",
    "ASKP4",
    "ASKP5",
    "ASKP6",
    "ASKP7",
    "ASKP8",
    "ASKP9",
    "ASKP10",
    "BIDP1",
    "BIDP2",
    "BIDP3",
    "BIDP4",
    "BIDP5",
    "BIDP6",
    "BIDP7",
    "BIDP8",
    "BIDP9",
    "BIDP10",
    "ASKP_RSQN1",
    "ASKP_RSQN2",
    "ASKP_RSQN3",
    "ASKP_RSQN4",
    "ASKP_RSQN5",
    "ASKP_RSQN6",
    "ASKP_RSQN7",
    "ASKP_RSQN8",
    "ASKP_RSQN9",
    "ASKP_RSQN10",
    "BIDP_RSQN1",
    "BIDP_RSQN2",
    "BIDP_RSQN3",
    "BIDP_RSQN4",
    "BIDP_RSQN5",
    "BIDP_RSQN6",
    "BIDP_RSQN7",
    "BIDP_RSQN8",
    "BIDP_RSQN9",
    "BIDP_RSQN10",
    "TOTAL_ASKP_RSQN",
    "TOTAL_BIDP_RSQN",
    "OVTM_TOTAL_ASKP_RSQN",
    "OVTM_TOTAL_BIDP_RSQN",
    "ANTC_CNPR",
    "ANTC_CNQN",
    "ANTC_VOL",
    "ANTC_CNTG_VRSS",
    "ANTC_CNTG_VRSS_SIGN",
    "ANTC_CNTG_PRDY_CTRT",
    "ACML_VOL",
    "TOTAL_ASKP_RSQN_ICDC",
    "TOTAL_BIDP_RSQN_ICDC",
    "OVTM_TOTAL_ASKP_ICDC",
    "OVTM_TOTAL_BIDP_ICDC",
    "STCK_DEAL_CLS_CODE",
];

/// The 46 columns of `H0NXCNT0` (NXT 체결), in wire order.
///
/// Positionally identical to [`TRADE_FIELDS`] except index 21, which KIS names
/// `CNTG_CLS_CODE` rather than `CCLD_DVSN`. No exhaustive value table for it
/// exists in the official repository, so [`crate::kis::frame::NxtTradeFrame`]
/// keeps that column as a raw string and interprets nothing
/// (GPT-PROPOSAL-0002 §3).
pub const NXT_TRADE_FIELDS: [&str; 46] = {
    let mut fields = TRADE_FIELDS;
    fields[21] = "CNTG_CLS_CODE";
    fields
};

/// The 25 columns of the current `HDFSCNT0` (해외주식 체결), in wire order.
///
/// `ZDIV` is the decimal-place count every price column on this feed is quoted
/// with — the overseas feed does **not** share the KRX whole-won scale.
pub const OVERSEAS_TRADE_FIELDS: [&str; 25] = [
    "SYMB", "ZDIV", "TYMD", "XYMD", "XHMS", "KYMD", "KHMS", "OPEN", "HIGH", "LOW", "LAST", "SIGN",
    "DIFF", "RATE", "PBID", "PASK", "VBID", "VASK", "EVOL", "TVOL", "TAMT", "BIVL", "ASVL", "STRN",
    "MTYP",
];

/// Column count of the **legacy** official `HDFSCNT0` sample.
///
/// It carries an extra leading 실시간종목코드 (the subscription key,
/// `DNASAAPL`) before the 25 current columns. This is also the form the live
/// wire carries (the Python client's capture of 2026-08-06, from which it
/// served US bars through 2026-09-22). `crate::kis::frame` decodes it by that
/// one named leading column — only when the key names the record's own
/// symbol — and refuses any other 26-column record by this schema id.
pub const OVERSEAS_TRADE_LEGACY_FIELD_COUNT: usize = 26;

/// Schema id reported when a legacy 26-column overseas frame arrives.
pub const OVERSEAS_TRADE_LEGACY_SCHEMA: &str = "HDFSCNT0-legacy-26";

/// The 16 columns of the current `HDFSASP0` (해외주식 실시간호가 [실시간-021]),
/// in wire order and in the official spelling.
///
/// Source: `koreainvestment/open-trading-api`
/// `examples_user/overseas_stock/overseas_stock_functions_ws.py::asking_price`
/// and `examples_llm/overseas_stock/asking_price/asking_price.py` (identical
/// lists); Korean names from `chk_asking_price.py`'s `COLUMN_MAPPING`: 종목코드,
/// 소숫점자리수, 현지일자, 현지시간, 한국일자, 한국시간, 매수총잔량, 매도총잔량,
/// 매수총잔량대비, 매도총잔량대비, 매수호가1, 매도호가1, 매수잔량1, 매도잔량1,
/// 매수잔량대비1, 매도잔량대비1. The same file states the entitlement: "미국시세
/// 실시간 1호가(매수/매도) 시세가 무료로 제공됩니다" — one level each side, free,
/// for US listings; Asian venues need a paid subscription and are not served
/// here. The key is the `D<venue><symbol>` of the trade feed (`DNASAAPL`).
///
/// Like `HDFSCNT0`, the legacy dispatcher
/// (`legacy/websocket/python/ws_domestic+overseas_stock.py::stockhoka_overseas`)
/// reads a **17**-column record with an extra leading 실시간종목코드; that form
/// is decoded by its named leading `D` key, as for `HDFSCNT0`, and refused by
/// schema id when the key is not the record's own.
pub const OVERSEAS_QUOTE_FIELDS: [&str; 16] = [
    "symb", "zdiv", "xymd", "xhms", "kymd", "khms", "bvol", "avol", "bdvl", "advl", "pbid1",
    "pask1", "vbid1", "vask1", "dbid1", "dask1",
];

/// Column count of the legacy official `HDFSASP0` sample.
pub const OVERSEAS_QUOTE_LEGACY_FIELD_COUNT: usize = 17;

/// Schema id reported when a legacy 17-column overseas book arrives.
pub const OVERSEAS_QUOTE_LEGACY_SCHEMA: &str = "HDFSASP0-legacy-17";

/// Column count of the `HDFSASP0` record the live wire carries (2026-09-28
/// US session, every frame: "expected 16 fields (1 x 16), found 71").
///
/// Every official source states the same leading columns and none states 71
/// (checked 2026-09-29 against `koreainvestment/open-trading-api` main):
/// `examples_llm/overseas_stock/asking_price/asking_price.py` and
/// `examples_user/overseas_stock/overseas_stock_functions_ws.py::asking_price`
/// list the 16 [`OVERSEAS_QUOTE_FIELDS`]; `legacy/Sample01/kis_ovrseastk_ws.py`
/// (`bid_usa_cols`) lists the same 16 behind a leading `RSYM` 실시간종목코드 —
/// the 17 [`OVERSEAS_QUOTE_LEGACY_FIELD_COUNT`]. The live record is that
/// keyed 17 followed by 54 columns no official source names. The same shape
/// as the KRX records of that day (`H0STCNT0` 47, `H0STASP0` 63 against 46
/// and 59): documented leading columns, undocumented columns appended. So the
/// record is decoded by its documented leading 17 only, under anchors that
/// prove they did not move (`crate::kis::frame::parse_frame`), and the
/// appended 54 are neither read nor named.
pub const OVERSEAS_QUOTE_DEPTH_FIELD_COUNT: usize = 71;

/// Schema id reported when a 71-column overseas book is refused.
pub const OVERSEAS_QUOTE_DEPTH_SCHEMA: &str = "HDFSASP0-keyed-appended-71";

/// Byte-wise `&str` equality usable in a `const fn`.
const fn str_eq(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Position of `name` in `names`.
///
/// Evaluated at compile time by every caller in [`crate::kis::frame`], so a
/// column that is not in the official list is a build failure, not a runtime
/// read of the wrong field. This is the only `panic!` in the crate and it can
/// never execute: reaching it in a `const` context is a compile error.
pub const fn index_of(names: &[&str], name: &str) -> usize {
    let mut index = 0;
    while index < names.len() {
        if str_eq(names[index], name) {
            return index;
        }
        index += 1;
    }
    panic!("column name is not in the TR field list")
}
