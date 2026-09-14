"""단일 장부(KR+US) NAV 조립 — KR 장부 판독기 · 합산기 · 키 계약(원칙 H · 네트워크 0).

``compute_gross_exposure``(live 노출 계산기)는 이 파일의 대상이 아니다 — 그것은 order_loop 경로의
기존 테스트가 잠근다. 여기서 잠그는 것은 S2-B ② 로 추가된 세 가지다:

1. ``read_kr_shadow_side`` 가 KR ``shadow_lifecycle._persist`` 산출물을 **그 키로** 읽는가
2. 파일 부재/손상을 0 으로 강등하지 않고 ``None``(미확인)으로 돌려주는가
3. ``compose_shadow_nav_krw`` 의 환산·합산식과 daily/DD 판정 불가 규약
"""
from __future__ import annotations

import inspect
import math

import pytest

from stockbot.portfolio.capital_accounting import (
    NAV_BASIS_KR_PLUS_US,
    NAV_BASIS_US_ONLY,
    ShadowSideTotals,
    compose_shadow_nav_krw,
    read_kr_shadow_side,
)
from stockbot.shared.utils.atomic_json import write_json

_NOMINAL = 10_000_000.0


def _position(*, entry, qty_open, per_share_risk, last_seen):
    """KR ``_serialize_position`` + ShadowPosition 래퍼의 **키 계약 사본**(판독에 쓰는 키만)."""
    return {
        "position": {
            "entry_price": entry,
            "qty_open": qty_open,
            "per_share_risk": per_share_risk,
            "current_stop": entry - per_share_risk,
        },
        "last_seen_price": last_seen,
    }


def _book_doc(**over):
    doc = {
        "version": 2,
        "positions": {},
        "pending_limits": {},
        "plans": {},
        "equity": {"realized_net_total_krw": 0.0, "realized_net_today_krw": 0.0},
    }
    doc.update(over)
    return doc


class TestReadKrShadowSide:
    def test_missing_file_is_unknown_not_empty(self, tmp_path):
        """부재 = ``None``. 0 으로 강등하면 없는 여유 자본이 생겨 US 게이트가 느슨해진다."""
        assert read_kr_shadow_side(tmp_path / "nope.json", nominal_equity_krw=_NOMINAL) is None

    def test_corrupt_file_is_unknown(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        path.write_text("{not json", encoding="utf-8")
        assert read_kr_shadow_side(path, nominal_equity_krw=_NOMINAL) is None

    def test_non_object_document_is_unknown(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, [1, 2, 3])
        assert read_kr_shadow_side(path, nominal_equity_krw=_NOMINAL) is None

    def test_empty_book_is_nominal_only(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc())
        side = read_kr_shadow_side(path, nominal_equity_krw=_NOMINAL)
        assert side is not None
        assert (side.gross, side.open_risk, side.unrealized) == (0.0, 0.0, 0.0)
        assert side.equity() == _NOMINAL and side.today_pnl() == 0.0

    def test_positions_mark_to_market_with_entry_fallback(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc(
            equity={"realized_net_total_krw": 50_000.0, "realized_net_today_krw": -20_000.0},
            positions={
                # mark 있는 포지션 = last_seen 시가평가
                "005930|S1": _position(entry=1_000.0, qty_open=10, per_share_risk=100.0,
                                       last_seen=1_100.0),
                # mark 없는 포지션 = entry 폴백(gross), 미실현은 **제외**(날조 금지)
                "000660|S1": _position(entry=2_000.0, qty_open=5, per_share_risk=200.0,
                                       last_seen=None),
            },
        ))
        side = read_kr_shadow_side(path, nominal_equity_krw=_NOMINAL)
        assert side is not None
        assert side.unrealized == pytest.approx(1_000.0)                 # (1100-1000)*10
        assert side.gross == pytest.approx(1_100.0 * 10 + 2_000.0 * 5)
        assert side.open_risk == pytest.approx(100.0 * 10 + 200.0 * 5)
        assert side.equity() == pytest.approx(_NOMINAL + 50_000.0 + 1_000.0)
        assert side.today_pnl() == pytest.approx(-20_000.0 + 1_000.0)

    def test_resting_limits_and_pending_ladder_legs_are_committed(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc(
            pending_limits={
                "005930|S1": {"limit_price": 900.0, "qty": 4, "per_share_risk": 90.0},
            },
            plans={
                "000660|S1": {
                    "plan": {
                        "plan_stop": 700.0,
                        "legs": [
                            {"tranche_id": 1, "trigger_price": 800.0, "qty": 10,
                             "status": "filled"},
                            {"tranche_id": 2, "trigger_price": 750.0, "qty": 10,
                             "status": "pending"},
                        ],
                    },
                    # 2번 leg 의 3주는 이미 체결 → position 이 담는다(잔량 7주만 약정)
                    "partial_filled_qty": {"2": 3},
                },
            },
        ))
        side = read_kr_shadow_side(path, nominal_equity_krw=_NOMINAL)
        assert side is not None
        assert side.gross == pytest.approx(900.0 * 4 + 750.0 * 7)
        assert side.open_risk == pytest.approx(90.0 * 4 + (750.0 - 700.0) * 7)

    def test_broken_rows_are_skipped_not_fabricated(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc(
            positions={"bad": {"position": "not-a-dict"}, "zero": _position(
                entry=100.0, qty_open=0, per_share_risk=10.0, last_seen=110.0)},
            pending_limits={"bad": [1, 2]},
            plans={"bad": {"plan": None}},
        ))
        side = read_kr_shadow_side(path, nominal_equity_krw=_NOMINAL)
        assert side is not None
        assert (side.gross, side.open_risk, side.unrealized) == (0.0, 0.0, 0.0)


class TestKrBookKeyContract:
    """판독기가 의존하는 키가 **KR writer 소스에 실제로 존재**하는지 잠근다(이름 드리프트 래칫).

    정적 대조다 — 값이 맞는지가 아니라 "writer 가 그 이름으로 쓴다"만 증명한다. KR writer 가
    키를 바꾸면 US 게이트의 분모가 조용히 0 이 되는데(판독기가 기본값으로 떨어진다), 그 무음
    회귀를 여기서 red 로 만든다. 실제 값 대조는 위 TestReadKrShadowSide 가 스키마 사본으로 한다.
    """

    _WRITER_KEYS = (
        # ShadowBook._persist 페이로드
        '"positions"', '"pending_limits"', '"plans"', '"equity"',
        '"realized_net_total_krw"', '"realized_net_today_krw"',
        '"last_seen_price"', '"limit_price"', '"per_share_risk"', '"qty"',
        '"partial_filled_qty"', '"plan"',
        # _serialize_position
        '"entry_price"', '"qty_open"', '"current_stop"',
    )

    def test_writer_still_emits_every_key_the_reader_consumes(self):
        from stockbot.app.runtime import shadow_lifecycle

        source = inspect.getsource(shadow_lifecycle)
        missing = [key for key in self._WRITER_KEYS if key not in source]
        assert not missing, (
            f"KR shadow_book writer 가 더 이상 쓰지 않는 키: {missing} — "
            "capital_accounting.read_kr_shadow_side 를 같이 고쳐라"
        )

    def test_tranche_leg_keys_match_the_plan_serializer(self):
        from stockbot.entry.tranche_plan import TrancheLeg, TrancheStatus, TrancheTrigger

        leg = TrancheLeg(
            tranche_id=1, trigger_price=100.0, qty=3,
            trigger=TrancheTrigger.PULLBACK_LIMIT, status=TrancheStatus.PENDING,
        ).to_dict()
        assert {"tranche_id", "trigger_price", "qty", "status"} <= set(leg)
        assert leg["status"] == "pending"   # 판독기의 pending 필터 문자열


class TestComposeShadowNav:
    _US = ShadowSideTotals(
        nominal_equity=100_000.0, realized_net_total=1_000.0, realized_net_today=-500.0,
        unrealized=200.0, gross=30_000.0, open_risk=500.0,
    )

    def test_us_only_basis_when_kr_is_unknown(self):
        view = compose_shadow_nav_krw(kr=None, us=self._US, fx_rate=1_300.0, fx_as_of="t")
        assert view.nav_basis == NAV_BASIS_US_ONLY
        assert view.nav_krw == pytest.approx(101_200.0 * 1_300.0)
        assert view.gross_krw == pytest.approx(30_000.0 * 1_300.0)
        assert view.open_risk_krw == pytest.approx(500.0 * 1_300.0)
        assert view.today_pnl_krw == pytest.approx(-300.0 * 1_300.0)
        assert (view.fx_rate, view.fx_as_of) == (1_300.0, "t")

    def test_combined_basis_sums_both_ledgers(self):
        kr = ShadowSideTotals(
            nominal_equity=10_000_000.0, realized_net_total=100_000.0,
            realized_net_today=-50_000.0, unrealized=20_000.0,
            gross=3_000_000.0, open_risk=200_000.0,
        )
        view = compose_shadow_nav_krw(kr=kr, us=self._US, fx_rate=1_300.0, fx_as_of=None)
        assert view.nav_basis == NAV_BASIS_KR_PLUS_US
        assert view.nav_krw == pytest.approx(10_120_000.0 + 101_200.0 * 1_300.0)
        assert view.gross_krw == pytest.approx(3_000_000.0 + 30_000.0 * 1_300.0)
        assert view.open_risk_krw == pytest.approx(200_000.0 + 500.0 * 1_300.0)
        assert view.today_pnl_krw == pytest.approx(-30_000.0 + (-300.0) * 1_300.0)

    @pytest.mark.parametrize("fx", [0.0, -1.0, math.nan, math.inf])
    def test_broken_fx_is_rejected_not_defaulted(self, fx):
        with pytest.raises(ValueError):
            compose_shadow_nav_krw(kr=None, us=self._US, fx_rate=fx, fx_as_of=None)

    def test_daily_and_drawdown_are_none_when_the_basis_is_undetermined(self):
        view = compose_shadow_nav_krw(kr=None, us=self._US, fx_rate=1_300.0, fx_as_of=None)
        assert view.daily_pnl_pct(None) is None
        assert view.daily_pnl_pct(0.0) is None
        assert view.daily_pnl_pct(math.nan) is None
        assert view.drawdown_pct(None) is None
        assert view.drawdown_pct(0.0) is None

    def test_daily_and_drawdown_percentages(self):
        view = compose_shadow_nav_krw(kr=None, us=self._US, fx_rate=1_000.0, fx_as_of=None)
        # nav = 101,200,000 · today = -300,000
        assert view.daily_pnl_pct(100_000_000.0) == pytest.approx(-0.3)
        assert view.drawdown_pct(200_000_000.0) == pytest.approx(49.4)
        assert view.drawdown_pct(50_000_000.0) == 0.0      # NAV >= peak = 드로다운 없음


class TestReadKrCoreCommitted:
    """core(장기 적립) 보유는 shadow book 밖 원장이지만 같은 자본을 점유한다 — 단일 장부 gross 가산."""

    def test_book_outside_a_mode_partition_has_no_core_ledger(self, tmp_path):
        from stockbot.portfolio.capital_accounting import read_kr_core_committed_krw

        assert read_kr_core_committed_krw(tmp_path / "shadow_book.json") == (0.0, None)

    def test_partition_without_core_fills_is_zero_not_blocked(self, tmp_path):
        from stockbot.portfolio.capital_accounting import read_kr_core_committed_krw

        book = tmp_path / "ledger" / "counterfactual" / "shadow_book.json"
        book.parent.mkdir(parents=True)
        value, reason = read_kr_core_committed_krw(book)
        assert (value, reason) == (0.0, None)

    def test_blocked_read_returns_a_reason_not_a_silent_zero(self, tmp_path, monkeypatch):
        from stockbot.portfolio import capital_accounting, core_rebalance

        book = tmp_path / "ledger" / "counterfactual" / "shadow_book.json"
        book.parent.mkdir(parents=True)

        def _blocked(*, mode, ledger_dir):
            assert (mode, ledger_dir) == ("counterfactual", tmp_path / "ledger")
            return core_rebalance.CoreAccountingRead(reason="crash-tail", blocked=True)

        monkeypatch.setattr(core_rebalance, "load_core_book_for_accounting", _blocked)
        value, reason = capital_accounting.read_kr_core_committed_krw(book)
        assert value == 0.0
        assert reason == "crash-tail"
