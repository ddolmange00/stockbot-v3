//! Paper (모의) TR ids and paths, each with the line of KIS's official
//! repository it was read off.
//!
//! Repository `koreainvestment/open-trading-api`, commit
//! `277ec0eb7a9b7f63b6807829286c80f36649dad2` (2026-09-28, `main` when read);
//! paths below are relative to `examples_llm/domestic_stock/` unless they name
//! another root. Raw files:
//! `https://raw.githubusercontent.com/koreainvestment/open-trading-api/277ec0eb7a9b7f63b6807829286c80f36649dad2/<path>`.
//!
//! Only TRs found there have a constant. Not provided in paper and therefore
//! absent here (lead's relay of the portal, not re-read by this crate):
//! 매도가능수량조회 `TTTC8408R`, 정정취소가능주문조회 `TTTC0084R` (the legacy
//! paper probe of 2026-05-29 saw "모의투자에서는 해당업무가 제공되지 않습니다",
//! `tests/fixtures/kis/inquire_psbl_rvsecncl_unavailable_paper.json`), 예약주문.
//!
//! The legacy Python table (`stockbot/shared/kis/config.py:78-80`) carries the
//! superseded order ids `VTTC0802U`/`VTTC0801U`; the current example's own
//! docstring still mentions `TTC0802U` (`order_cash/order_cash.py:40`) but its
//! code sends `VTTC0012U`/`VTTC0011U` (`:110-116`), and those are what this
//! crate sends.

/// 주식주문(현금) [v1_국내주식-001] — `order_cash/order_cash.py:22`.
pub const ORDER_CASH_PATH: &str = "/uapi/domestic-stock/v1/trading/order-cash";
/// Paper cash **buy** — `order_cash/order_cash.py:113-114`
/// (`elif ord_dv == "buy": tr_id = "VTTC0012U"` under `env_dv == "demo"`).
pub const TR_ORDER_CASH_BUY: &str = "VTTC0012U";
/// Paper cash **sell** — `order_cash/order_cash.py:111-112`.
pub const TR_ORDER_CASH_SELL: &str = "VTTC0011U";

/// 주식주문(정정취소) [v1_국내주식-003] — `order_rvsecncl/order_rvsecncl.py:23`.
pub const ORDER_RVSECNCL_PATH: &str = "/uapi/domestic-stock/v1/trading/order-rvsecncl";
/// Paper revise/cancel — `order_rvsecncl/order_rvsecncl.py:108-109`.
pub const TR_ORDER_RVSECNCL: &str = "VTTC0013U";

/// 주식잔고조회 [v1_국내주식-006] — `inquire_balance/inquire_balance.py:24`.
pub const INQUIRE_BALANCE_PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-balance";
/// Paper balance — `inquire_balance/inquire_balance.py:117-118`. Paper pages
/// hold at most 20 rows (`:47`); continuation `:153-164`.
pub const TR_INQUIRE_BALANCE: &str = "VTTC8434R";

/// 매수가능조회 [v1_국내주식-007] — `inquire_psbl_order/inquire_psbl_order.py:22`.
pub const INQUIRE_PSBL_ORDER_PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-psbl-order";
/// Paper buying power — `inquire_psbl_order/inquire_psbl_order.py:97-98`.
pub const TR_INQUIRE_PSBL_ORDER: &str = "VTTC8908R";

/// 주식일별주문체결조회 [v1_국내주식-005] — `inquire_daily_ccld/inquire_daily_ccld.py:24`.
pub const INQUIRE_DAILY_CCLD_PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-daily-ccld";
/// Paper daily orders, within three months — `inquire_daily_ccld.py:149-150`
/// (`pd_dv == "inner"`). Paper pages hold at most 15 rows (`:53`).
pub const TR_INQUIRE_DAILY_CCLD_INNER: &str = "VTTC0081R";
/// Paper daily orders, older than three months — `inquire_daily_ccld.py:147-148`
/// (`pd_dv == "before"`).
pub const TR_INQUIRE_DAILY_CCLD_BEFORE: &str = "VTSC9215R";

/// 국내주식 실시간체결통보 [실시간-005], paper — `ccnl_notice/ccnl_notice.py:57-58`
/// (the docstring `:29`: "모의투자는 H0STCNI9 로 변경하여 사용합니다").
pub const TR_NOTICE_PAPER: &str = "H0STCNI9";

/// 주식현재가 호가/예상체결 [v1_국내주식-011] —
/// `inquire_asking_price_exp_ccn/inquire_asking_price_exp_ccn.py`. A quotation:
/// it names no account, and its TR id is the same on the paper and the real
/// host (the paper host answering it with ten levels a side was seen by the
/// legacy probe, `scripts/probe_kis_orderbook.py`). Read only by the one-name
/// paper test (`stock-host` `execution::paper_one_name`).
pub const INQUIRE_ASKING_PRICE_PATH: &str =
    "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn";
/// The book TR — the one `stock-stream`'s REST tape asks (`tape::KR_BOOK_TR`).
pub const TR_INQUIRE_ASKING_PRICE: &str = "FHKST01010200";

/// 주식현재가 시세 [v1_국내주식-008] — `inquire_price/inquire_price.py`. A
/// quotation like [`TR_INQUIRE_ASKING_PRICE`]; its `vi_cls_code` is what
/// `stock-stream`'s VI poll reads (`vi::parse_kr_vi`; the paper probe of
/// 2026-06-01 read it on 005930). Read only by the one-name paper test.
pub const INQUIRE_PRICE_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-price";
/// The price TR — the one `stock-stream`'s VI poll asks.
pub const TR_INQUIRE_PRICE: &str = "FHKST01010100";

/// Access-token issuance — `examples_llm/kis_auth.py:215`.
pub const TOKEN_PATH: &str = "/oauth2/tokenP";
/// Websocket approval key — `examples_llm/kis_auth.py:487`.
pub const APPROVAL_PATH: &str = "/oauth2/Approval";

/// Every TR id this crate may put in a `tr_id` header. A paper TR id starts
/// with `V` (orders and account queries) or `H0` (the realtime notice); the
/// two quotations, [`TR_INQUIRE_ASKING_PRICE`] and [`TR_INQUIRE_PRICE`], are
/// account-less and the same on both hosts. The tests pin that no real-environment account or order id
/// (`T…`, `C…`) is in the set.
pub const ALL_TR_IDS: [&str; 10] = [
    TR_ORDER_CASH_BUY,
    TR_ORDER_CASH_SELL,
    TR_ORDER_RVSECNCL,
    TR_INQUIRE_BALANCE,
    TR_INQUIRE_PSBL_ORDER,
    TR_INQUIRE_DAILY_CCLD_INNER,
    TR_INQUIRE_DAILY_CCLD_BEFORE,
    TR_NOTICE_PAPER,
    TR_INQUIRE_ASKING_PRICE,
    TR_INQUIRE_PRICE,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tr_id_is_a_paper_id() {
        for tr in ALL_TR_IDS {
            assert!(
                tr.starts_with('V')
                    || tr == TR_NOTICE_PAPER
                    || tr == TR_INQUIRE_ASKING_PRICE
                    || tr == TR_INQUIRE_PRICE,
                "{tr} is not a paper TR id"
            );
        }
        assert!(!ALL_TR_IDS.contains(&"TTTC0012U"));
        assert!(!ALL_TR_IDS.contains(&"H0STCNI0"));
    }
}
