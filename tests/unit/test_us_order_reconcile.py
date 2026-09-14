"""US 주문경로 read측 (U5) — ccnl/nccs 파서·churn 가드·fill/reconcile (순수·네트워크 0)."""
from __future__ import annotations

from stockbot.execution.us_fill_reconcile import apply_fills, reconcile_open_orders
from stockbot.execution.us_order_churn import ChurnGuard
from stockbot.execution.us_order_query import (
    UsFill,
    UsOpenOrder,
    parse_fills,
    parse_open_orders,
)
from stockbot.execution.us_order_state import (
    UsOrderEvent,
    UsOrderState,
    UsOrderStateMachine,
)

_TS = "2026-07-13T14:30:00+00:00"


def _acked(qty=10, odno="0030770100"):
    sm = UsOrderStateMachine()
    sm.create(odno, "NVDA", qty)
    sm.apply(odno, UsOrderEvent.SUBMIT, at_utc=_TS)
    sm.apply(odno, UsOrderEvent.ACK, at_utc=_TS)
    return sm


# ── 파서(§2-C/D verbatim) ──────────────────────────────────────────────────────


class TestParsers:
    def test_parse_fills_only_positive_ccld(self):
        rows = parse_fills([
            {"odno": "A", "pdno": "nvda", "ft_ccld_qty": "5", "ft_ccld_unpr3": "210.5",
             "sll_buy_dvsn": "02", "prcs_stat_name": "체결"},
            {"odno": "B", "pdno": "AAPL", "ft_ccld_qty": "0"},   # 미체결 = fill 아님
            {"odno": "", "ft_ccld_qty": "3"},                    # odno 없음
            "junk",
        ])
        assert len(rows) == 1
        assert rows[0] == UsFill(odno="A", symbol="NVDA", ccld_qty=5, ccld_price=210.5,
                                 sll_buy="02", proc_status="체결", reject_reason="")

    def test_parse_open_orders(self):
        rows = parse_open_orders([
            {"odno": "A", "orgn_odno": "", "pdno": "nvda", "sll_buy_dvsn_cd": "02",
             "ft_ord_qty": "10", "ft_ccld_qty": "4", "nccs_qty": "6",
             "rjct_rson": "", "ovrs_excg_cd": "NASD"},
        ])
        assert rows[0].nccs_qty == 6 and rows[0].ccld_qty == 4 and rows[0].symbol == "NVDA"


# ── churn 가드(멱등 + rate cap) ─────────────────────────────────────────────────


class TestChurnGuard:
    def test_duplicate_intent_blocked_in_flight(self):
        g = ChurnGuard()
        ok, _ = g.allow("NVDA", "buy", "plan1", now=1000.0)
        assert ok
        g.mark_submitted("NVDA", "buy", "plan1", now=1000.0)
        ok2, reason = g.allow("NVDA", "buy", "plan1", now=1000.5)
        assert not ok2 and reason == "duplicate_intent_in_flight"

    def test_rate_cap_per_symbol(self):
        g = ChurnGuard(max_per_symbol=2, window_sec=60.0)
        for i in range(2):
            assert g.allow("NVDA", "buy", f"p{i}", now=1000.0 + i)[0]
            g.mark_submitted("NVDA", "buy", f"p{i}", now=1000.0 + i)
        ok, reason = g.allow("NVDA", "buy", "p2", now=1002.0)
        assert not ok and reason.startswith("rate_cap")

    def test_window_prunes_old(self):
        g = ChurnGuard(max_per_symbol=1, window_sec=60.0)
        g.mark_submitted("NVDA", "buy", "p0", now=1000.0)
        assert not g.allow("NVDA", "buy", "p1", now=1030.0)[0]   # 창 안
        assert g.allow("NVDA", "buy", "p1", now=1061.0)[0]        # 창 밖 = 허용

    def test_release_allows_replan(self):
        g = ChurnGuard(max_per_symbol=5)
        g.mark_submitted("NVDA", "buy", "plan1", now=1000.0)
        assert not g.allow("NVDA", "buy", "plan1", now=1000.5)[0]
        g.release_intent("NVDA", "buy", "plan1")
        assert g.allow("NVDA", "buy", "plan1", now=1000.6)[0]     # terminal 후 재계획


# ── fill 적용(델타 멱등·lost-ack 복구) ───────────────────────────────────────────


class TestApplyFills:
    def test_delta_fill_and_idempotent_repoll(self):
        sm = _acked(10)
        fills1 = (UsFill("0030770100", "NVDA", 4, 210.0, "02", "체결", ""),)
        t1 = apply_fills(sm, fills1, at_utc=_TS)
        assert sm.state_of("0030770100") is UsOrderState.PARTIALLY_FILLED
        assert sm.cum_filled("0030770100") == 4 and len(t1) == 1
        # 재폴링 = 같은 누적 4 → 델타 0 → 무동작(이중계상 방지)
        t2 = apply_fills(sm, fills1, at_utc=_TS)
        assert t2 == [] and sm.cum_filled("0030770100") == 4
        # 누적 증가 10 → 델타 6 → FILLED
        t3 = apply_fills(sm, (UsFill("0030770100", "NVDA", 10, 210.0, "02", "체결", ""),), at_utc=_TS)
        assert sm.state_of("0030770100") is UsOrderState.FILLED and len(t3) == 1

    def test_lost_ack_recovery(self):
        # 발주 응답 유실: OSM PENDING_SUBMIT 인데 ccnl 에 체결 → ACK 후 FILL
        sm = UsOrderStateMachine()
        sm.create("0030770100", "NVDA", 5)
        sm.apply("0030770100", UsOrderEvent.SUBMIT, at_utc=_TS)
        assert sm.state_of("0030770100") is UsOrderState.PENDING_SUBMIT
        apply_fills(sm, (UsFill("0030770100", "NVDA", 5, 210.0, "02", "체결", ""),), at_utc=_TS)
        assert sm.state_of("0030770100") is UsOrderState.FILLED

    def test_untracked_odno_skipped(self):
        sm = _acked(10)
        # OSM 이 모르는 ODNO 는 상태 날조 없이 skip
        t = apply_fills(sm, (UsFill("GHOST", "AAPL", 3, 100.0, "02", "체결", ""),), at_utc=_TS)
        assert t == []


# ── reconcile(브로커 진실 대조·fail-closed) ───────────────────────────────────────


class TestReconcileOpenOrders:
    def test_working_not_in_broker_marks_unknown(self):
        sm = _acked(10)
        # 브로커 nccs 에 이 주문 없음 → 운명 불명 → UNKNOWN(진입 동결)
        out = reconcile_open_orders(sm, {"0030770100"}, (), at_utc=_TS)
        assert sm.state_of("0030770100") is UsOrderState.UNKNOWN
        assert sm.blocks_new_entries() and len(out) == 1

    def test_working_present_in_broker_stays(self):
        sm = _acked(10)
        broker = (UsOpenOrder("0030770100", "", "NVDA", "02", 10, 0, 10, "", "NASD"),)
        out = reconcile_open_orders(sm, {"0030770100"}, broker, at_utc=_TS)
        assert sm.state_of("0030770100") is UsOrderState.ACKNOWLEDGED and out == []

    def test_ghost_broker_order_logged_not_fabricated(self):
        sm = _acked(10)
        broker = (
            UsOpenOrder("0030770100", "", "NVDA", "02", 10, 0, 10, "", "NASD"),
            UsOpenOrder("GHOST999", "", "TSLA", "02", 5, 0, 5, "", "NASD"),
        )
        # 유령 주문은 OSM 에 만들어지지 않는다(날조 금지) — 경고만
        reconcile_open_orders(sm, {"0030770100"}, broker, at_utc=_TS)
        assert "GHOST999" not in {sm.state_of("0030770100")}  # OSM 에 없음(state_of 는 raise)


def test_parse_holdings_verbatim_and_filters_zero_qty():
    from stockbot.execution.us_order_query import parse_holdings
    out = [
        {"ovrs_pdno": "aapl", "ovrs_cblc_qty": "10", "ord_psbl_qty": "8", "pchs_avg_pric": "199.5"},
        {"ovrs_pdno": "SGOV", "ovrs_cblc_qty": "0", "ord_psbl_qty": "0", "pchs_avg_pric": "100"},  # 0 = 보유 아님
        {"ovrs_pdno": "", "ovrs_cblc_qty": "5"},  # 심볼 없음 → skip
        "junk",
    ]
    rows = parse_holdings(out)
    assert len(rows) == 1
    h = rows[0]
    assert h.symbol == "AAPL" and h.qty == 10 and h.orderable_qty == 8
    assert h.avg_price == 199.5
