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

// ───────────────────────────────────────────── the US (overseas) paper account
//
// Repository `koreainvestment/open-trading-api`, commit `2077773a` (read
// 2026-10-21), paths relative to `examples_llm/overseas_stock/`. Same rule as
// above: only TRs found there have a constant. 미체결내역 (`inquire-nccs`,
// `TTTS3018R`) has **no** paper TR and is absent; the US equivalent of KR's
// daily-order rows is 주문체결내역 (`inquire-ccnl`).

/// 해외주식 주문 [v1_해외주식-001] — `order/order.py:25`.
pub const US_ORDER_PATH: &str = "/uapi/overseas-stock/v1/trading/order";
/// Paper US **buy** (NASD/NYSE/AMEX) — `order/order.py:113` (`TTTT1002U`,
/// "[모의투자] VTTT1002U"; the code turns `T` into `V` for `demo`, `:151`).
pub const TR_US_ORDER_BUY: &str = "VTTT1002U";
/// Paper US **sell** — the id the example's comment and `ord_dvsn` docstring
/// name (`order/order.py:130`, `:58`), not the `V`-for-`T` swap its code
/// makes of `TTTT1006U` (`:151`, [`TR_US_ORDER_SELL_SAMPLE_CODE`]). Settled
/// by the first paper sells (2026-10-22 04:46–04:58 KST, `US-PAPER-1`): the
/// paper server answered all seven `VTTT1006U` sells `90000000`
/// "모의투자에서는 해당업무가 제공되지 않습니다" while every `VTTT1002U` buy of
/// the same body shape was accepted.
pub const TR_US_ORDER_SELL: &str = "VTTT1001U";
/// The id the example's code builds for a paper US sell (`order/order.py:130`
/// `TTTT1006U` with `V` for `T`, `:151`) — refused by the paper server
/// (`90000000`, [`TR_US_ORDER_SELL`]); never sent, kept so the refusal stays
/// checkable.
pub const TR_US_ORDER_SELL_SAMPLE_CODE: &str = "VTTT1006U";

/// 해외주식 정정취소주문 [v1_해외주식-003] — `order_rvsecncl/order_rvsecncl.py:23`.
pub const US_ORDER_RVSECNCL_PATH: &str = "/uapi/overseas-stock/v1/trading/order-rvsecncl";
/// Paper US revise/cancel — `order_rvsecncl/order_rvsecncl.py:106`.
pub const TR_US_ORDER_RVSECNCL: &str = "VTTT1004U";

/// 해외주식 잔고 [v1_해외주식-006] — `inquire_balance/inquire_balance.py:25`.
/// On paper `OVRS_EXCG_CD` `NASD` is 나스닥 only (`:49`, "[모의] NASD : 나스닥
/// NYSE : 뉴욕 AMEX : 아멕스"), so a whole US picture is three calls.
pub const US_INQUIRE_BALANCE_PATH: &str = "/uapi/overseas-stock/v1/trading/inquire-balance";
/// Paper US balance — `inquire_balance/inquire_balance.py:98`; paging by
/// `ctx_area_fk200`/`ctx_area_nk200` (`:156-158`).
pub const TR_US_INQUIRE_BALANCE: &str = "VTTS3012R";

/// 해외주식 매수가능금액조회 [v1_해외주식-014] — `inquire_psamount/inquire_psamount.py:26`.
pub const US_INQUIRE_PSAMOUNT_PATH: &str = "/uapi/overseas-stock/v1/trading/inquire-psamount";
/// Paper US buying power — `inquire_psamount/inquire_psamount.py:96`.
pub const TR_US_INQUIRE_PSAMOUNT: &str = "VTTS3007R";

/// 해외주식 체결기준현재잔고 [v1_해외주식-008] —
/// `inquire_present_balance/inquire_present_balance.py:26`.
pub const US_INQUIRE_PRESENT_BALANCE_PATH: &str =
    "/uapi/overseas-stock/v1/trading/inquire-present-balance";
/// Paper US present balance — `inquire_present_balance.py:108`.
pub const TR_US_INQUIRE_PRESENT_BALANCE: &str = "VTRP6504R";

/// 해외주식 주문체결내역 [v1_해외주식-007] — `inquire_ccnl/inquire_ccnl.py:25`.
/// Dates are the market's local dates (`:58-59`, "현지시각 기준").
pub const US_INQUIRE_CCNL_PATH: &str = "/uapi/overseas-stock/v1/trading/inquire-ccnl";
/// Paper US order/fill rows — `inquire_ccnl/inquire_ccnl.py:131`.
pub const TR_US_INQUIRE_CCNL: &str = "VTTS3035R";

/// 해외주식 실시간체결통보 [실시간-009], paper — `ccnl_notice/ccnl_notice.py:51-54`
/// (`H0GSCNI0` real, `H0GSCNI9` demo).
pub const TR_NOTICE_US_PAPER: &str = "H0GSCNI9";

/// Every TR id this crate may put in a `tr_id` header. A paper TR id starts
/// with `V` (orders and account queries) or `H0` (the realtime notice); the
/// two quotations, [`TR_INQUIRE_ASKING_PRICE`] and [`TR_INQUIRE_PRICE`], are
/// account-less and the same on both hosts. The tests pin that no real-environment account or order id
/// (`T…`, `C…`) is in the set.
pub const ALL_TR_IDS: [&str; 18] = [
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
    TR_US_ORDER_BUY,
    TR_US_ORDER_SELL,
    TR_US_ORDER_RVSECNCL,
    TR_US_INQUIRE_BALANCE,
    TR_US_INQUIRE_PSAMOUNT,
    TR_US_INQUIRE_PRESENT_BALANCE,
    TR_US_INQUIRE_CCNL,
    TR_NOTICE_US_PAPER,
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
                    || tr == TR_NOTICE_US_PAPER
                    || tr == TR_INQUIRE_ASKING_PRICE
                    || tr == TR_INQUIRE_PRICE,
                "{tr} is not a paper TR id"
            );
        }
        for real in [
            "TTTC0012U",
            "H0STCNI0",
            "TTTT1002U",
            "TTTT1006U",
            "TTTT1004U",
            "TTTS3012R",
            "TTTS3007R",
            "CTRP6504R",
            "TTTS3035R",
            "H0GSCNI0",
            TR_US_ORDER_SELL_SAMPLE_CODE,
        ] {
            assert!(!ALL_TR_IDS.contains(&real), "{real}");
        }
    }
}
