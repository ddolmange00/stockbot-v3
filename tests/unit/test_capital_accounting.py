"""단일 장부(KR+US) NAV 조립 — KR 장부 판독기 · 합산기 · 키 계약(원칙 H · 네트워크 0).

``compute_gross_exposure``(live 노출 계산기)는 이 파일의 대상이 아니다 — 그것은 order_loop 경로의
기존 테스트가 잠근다. 여기서 잠그는 것은 S2-B ② 로 추가된 세 가지다:

1. ``read_kr_shadow_side`` 가 KR ``shadow_lifecycle._persist`` 산출물을 **그 키로** 읽는가
2. 파일 부재/손상을 0 으로 강등하지 않고 ``None``(미확인)으로 돌려주는가 · 장부가 **신뢰 불가**
   라고 스스로 기록한 상태는 ``KrSideUntrusted`` 로 fail-loud 하는가
3. ``compose_shadow_nav_krw`` 의 환산·합산식과 daily/DD 판정 불가 규약
"""
from __future__ import annotations

import inspect
import math

import pytest

from stockbot.portfolio.capital_accounting import (
    NAV_BASIS_KR_ONLY,
    NAV_BASIS_KR_PLUS_US,
    NAV_BASIS_NOMINAL_ONLY,
    NAV_BASIS_US_ONLY,
    US_SIDE_ABSENT,
    KrSideUntrusted,
    ShadowSideTotals,
    UsSideUntrusted,
    compose_shadow_nav_krw,
    read_kr_shadow_side,
    read_us_shadow_side,
    us_side_overlay_krw,
    us_side_untrusted_overlay,
)
from stockbot.shared.utils.atomic_json import write_json

_NOMINAL = 10_000_000.0
# 판독 시점의 KR 거래일 — 장부의 ``realized_today_date`` 와 같아야 당일 실현이 오늘 분자가 된다.
_TODAY = "2026-07-13"


def _read(path, *, today=_TODAY):
    return read_kr_shadow_side(path, today_kr=today)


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
        "equity": {
            "realized_net_total_krw": 0.0,
            "realized_net_today_krw": 0.0,
            "realized_today_date": _TODAY,
        },
    }
    doc.update(over)
    return doc


class TestReadKrShadowSide:
    def test_missing_file_is_unknown_not_empty(self, tmp_path):
        """부재 = ``None``. 0 으로 강등하면 없는 여유 자본이 생겨 US 게이트가 느슨해진다."""
        assert _read(tmp_path / "nope.json") is None

    def test_corrupt_file_is_unknown(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        path.write_text("{not json", encoding="utf-8")
        assert _read(path) is None

    def test_non_object_document_is_unknown(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, [1, 2, 3])
        assert _read(path) is None

    def test_empty_book_contributes_nothing(self, tmp_path):
        """빈 장부의 기여는 0 이다 — 명목자본은 여기 없다(장부의 속성이라 합산기가 든다)."""
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc())
        side = _read(path)
        assert side is not None
        assert (side.gross, side.open_risk, side.unrealized) == (0.0, 0.0, 0.0)
        assert side.pnl_total() == 0.0 and side.today_pnl() == 0.0

    def test_positions_mark_to_market_with_entry_fallback(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc(
            equity={"realized_net_total_krw": 50_000.0, "realized_net_today_krw": -20_000.0,
                    "realized_today_date": _TODAY},
            positions={
                # mark 있는 포지션 = last_seen 시가평가
                "005930|S1": _position(entry=1_000.0, qty_open=10, per_share_risk=100.0,
                                       last_seen=1_100.0),
                # mark 없는 포지션 = entry 폴백(gross), 미실현은 **제외**(날조 금지)
                "000660|S1": _position(entry=2_000.0, qty_open=5, per_share_risk=200.0,
                                       last_seen=None),
            },
        ))
        side = _read(path)
        assert side is not None
        assert side.unrealized == pytest.approx(1_000.0)                 # (1100-1000)*10
        assert side.gross == pytest.approx(1_100.0 * 10 + 2_000.0 * 5)
        assert side.open_risk == pytest.approx(100.0 * 10 + 200.0 * 5)
        assert side.pnl_total() == pytest.approx(50_000.0 + 1_000.0)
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
        side = _read(path)
        assert side is not None
        assert side.gross == pytest.approx(900.0 * 4 + 750.0 * 7)
        assert side.open_risk == pytest.approx(90.0 * 4 + (750.0 - 700.0) * 7)

    def test_yesterdays_realized_pnl_is_not_todays_numerator(self, tmp_path):
        """``realized_today_date`` != 오늘 = 그 값은 **다른 날**의 실현손익이다.

        구 코드는 날짜를 보지 않고 값을 그대로 썼다 — KR 러너가 밤에 멈춰 있으면(당일 롤은
        KR 프로세스가 한다) 어제의 -3% 가 오늘 US 일손실 게이트의 분자로 들어가 신규 진입이
        하루 종일 막히거나(손실일) 여유가 있는 것처럼 보였다(이익일).
        """
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc(
            equity={"realized_net_total_krw": 50_000.0, "realized_net_today_krw": -300_000.0,
                    "realized_today_date": "2026-07-10"},
            positions={"005930|S1": _position(entry=1_000.0, qty_open=10, per_share_risk=100.0,
                                              last_seen=1_100.0)},
        ))
        side = _read(path)
        assert side is not None
        assert side.realized_net_today == 0.0                      # 오늘 KR 실현 0(사실)
        assert side.today_pnl() == pytest.approx(1_000.0)          # 미실현만 남는다
        assert side.realized_net_total == pytest.approx(50_000.0)  # 누적 총계는 날짜와 무관
        # 같은 파일을 그 날짜로 읽으면 당일 실현이 살아난다.
        same_day = _read(path, today="2026-07-10")
        assert same_day is not None and same_day.realized_net_today == pytest.approx(-300_000.0)

    def test_missing_today_date_is_not_treated_as_today(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc(
            equity={"realized_net_total_krw": 0.0, "realized_net_today_krw": -1_000.0},
        ))
        side = _read(path)
        assert side is not None and side.realized_net_today == 0.0

    @pytest.mark.parametrize("equity_over", [
        {"measurement_tracking_status": "BROKEN"},
        {"book_persist_consecutive_failures": 3},
    ])
    def test_a_book_that_distrusts_itself_is_not_us_only(self, tmp_path, equity_over):
        """KR 장부의 자기 불신 신호 = ``None``(미확인)이 아니라 fail-loud.

        미확인은 US_ONLY 로 분모를 줄여도 보수 방향이지만, 이쪽은 **KR 노출이 실재하는데** 그
        크기를 못 믿는 상태다. US_ONLY 로 접으면 모르는 KR 노출 위에 US 신규 등록이 얹힌다.
        """
        path = tmp_path / "shadow_book.json"
        equity = {"realized_net_total_krw": 0.0, "realized_net_today_krw": 0.0,
                  "realized_today_date": _TODAY, **equity_over}
        write_json(path, _book_doc(equity=equity, positions={
            "005930|S1": _position(entry=1_000.0, qty_open=10, per_share_risk=100.0,
                                   last_seen=1_100.0),
        }))
        with pytest.raises(KrSideUntrusted):
            _read(path)

    def test_a_healthy_book_is_not_flagged_untrusted(self, tmp_path):
        """정상 writer 산출(TRACKED · streak 0)은 그대로 읽힌다 — 게이트가 상시 잠기지 않게."""
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc(equity={
            "realized_net_total_krw": 0.0, "realized_net_today_krw": 0.0,
            "realized_today_date": _TODAY,
            "measurement_tracking_status": "TRACKED",
            "book_persist_consecutive_failures": 0,
        }))
        assert _read(path) is not None

    def test_broken_rows_are_skipped_not_fabricated(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        write_json(path, _book_doc(
            positions={"bad": {"position": "not-a-dict"}, "zero": _position(
                entry=100.0, qty_open=0, per_share_risk=10.0, last_seen=110.0)},
            pending_limits={"bad": [1, 2]},
            plans={"bad": {"plan": None}},
        ))
        side = _read(path)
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
        '"realized_net_total_krw"', '"realized_net_today_krw"', '"realized_today_date"',
        '"measurement_tracking_status"', '"book_persist_consecutive_failures"',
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


_TODAY_US = "2026-07-10"


def _us_position(*, avg, qty, initial_stop, last_price=0.0, phase=None):
    """``UsShadowPosition.to_dict`` 의 **키 계약 사본**(판독에 쓰는 키만)."""
    return {
        "avg_price": avg, "qty": qty, "initial_stop": initial_stop,
        "last_price": last_price, "last_price_phase": phase,
    }


def _us_book_doc(**over):
    doc = {
        "schema_version": "us_shadow_book.v2",
        "pending": [],
        "positions": {},
        "realized_net_usd_total": 0.0,
        "equity": {
            "realized_net_usd_total": 0.0,
            "realized_net_usd_today": 0.0,
            "today_trading_date": _TODAY_US,
        },
    }
    doc.update(over)
    return doc


class TestReadUsShadowSide:
    """STR-2 역방향: KR 게이트가 US 장부를 읽는 판독기(``read_kr_shadow_side`` 의 대칭)."""

    def _read(self, path, *, today=_TODAY_US):
        return read_us_shadow_side(path, today_us=today)

    def test_missing_file_is_unknown_not_zero(self, tmp_path):
        assert self._read(tmp_path / "nope.json") is None

    def test_unreadable_file_is_untrusted_not_unknown(self, tmp_path):
        """US 러너 자신이 같은 조건에서 사람 개입을 요구한다 — 모르는 노출 위에 KR 진입 금지."""
        path = tmp_path / "us_shadow_book.json"
        path.write_text("{ not json", encoding="utf-8")
        with pytest.raises(UsSideUntrusted):
            self._read(path)

    def test_non_dict_top_level_is_untrusted(self, tmp_path):
        path = tmp_path / "us_shadow_book.json"
        write_json(path, [1, 2, 3])
        with pytest.raises(UsSideUntrusted):
            self._read(path)

    def test_empty_book_contributes_nothing(self, tmp_path):
        path = tmp_path / "us_shadow_book.json"
        write_json(path, _us_book_doc())
        side = self._read(path)
        assert side is not None
        assert (side.gross, side.open_risk, side.unrealized) == (0.0, 0.0, 0.0)
        assert side.pnl_total() == 0.0 and side.today_pnl() == 0.0

    def test_positions_and_pending_legs_are_committed(self, tmp_path):
        path = tmp_path / "us_shadow_book.json"
        write_json(path, _us_book_doc(
            realized_net_usd_total=1_000.0,
            equity={"realized_net_usd_total": 1_000.0, "realized_net_usd_today": -500.0,
                    "today_trading_date": _TODAY_US},
            positions={
                # 정규장 mark = 시가평가
                "NVDA": _us_position(avg=100.0, qty=10, initial_stop=95.0,
                                     last_price=110.0, phase="regular"),
                # 시간외 mark = mark 없음(얇은 프린트로 분모를 흔들지 않는다)
                "AAPL": _us_position(avg=200.0, qty=5, initial_stop=190.0,
                                     last_price=250.0, phase="after"),
            },
            pending=[{"qty": 4, "price": 50.0, "plan_stop": 45.0}],
        ))
        side = self._read(path)
        assert side is not None
        assert side.unrealized == pytest.approx(100.0)            # (110-100)*10 · AAPL 제외
        assert side.gross == pytest.approx(100.0 * 10 + 200.0 * 5 + 50.0 * 4)
        assert side.open_risk == pytest.approx(5.0 * 10 + 10.0 * 5 + 5.0 * 4)
        assert side.pnl_total() == pytest.approx(1_000.0 + 100.0)
        assert side.today_pnl() == pytest.approx(-500.0 + 100.0)

    def test_other_trading_date_is_not_todays_numerator(self, tmp_path):
        path = tmp_path / "us_shadow_book.json"
        write_json(path, _us_book_doc(equity={
            "realized_net_usd_total": 0.0, "realized_net_usd_today": -900.0,
            "today_trading_date": "2026-07-09",
        }))
        side = self._read(path)
        assert side is not None and side.realized_net_today == 0.0

    def test_dateless_legacy_book_keeps_today_unknown(self, tmp_path):
        """날짜 없는 구 장부의 당일 실현은 **미확인** — 0 이면 "오늘 US 손실 없음"을 날조한다."""
        path = tmp_path / "us_shadow_book.json"
        write_json(path, _us_book_doc(equity={"realized_net_usd_total": 5.0}))
        side = self._read(path)
        assert side is not None
        assert side.realized_net_today is None and side.today_pnl() is None

    def test_broken_rows_are_skipped_not_fabricated(self, tmp_path):
        path = tmp_path / "us_shadow_book.json"
        write_json(path, _us_book_doc(
            positions={"bad": "not-a-dict",
                       "zero": _us_position(avg=10.0, qty=0, initial_stop=9.0)},
            pending=["nope", {"qty": 0, "price": 5.0, "plan_stop": 4.0}],
        ))
        side = self._read(path)
        assert side is not None
        assert (side.gross, side.open_risk, side.unrealized) == (0.0, 0.0, 0.0)


class TestUsBookKeyContract:
    """US writer 가 판독기의 키를 계속 쓰는지 잠근다(KR 계약 테스트의 대칭)."""

    _WRITER_KEYS = (
        '"pending"', '"positions"', '"realized_net_usd_total"', '"equity"',
        '"realized_net_usd_today"', '"today_trading_date"',
    )
    _POSITION_FIELDS = ("avg_price", "qty", "initial_stop", "last_price", "last_price_phase")
    _LEG_FIELDS = ("qty", "price", "plan_stop")

    def test_writer_still_emits_every_key_the_reader_consumes(self):
        from stockbot.execution import us_shadow_book

        source = inspect.getsource(us_shadow_book)
        missing = [key for key in self._WRITER_KEYS if key not in source]
        assert not missing, (
            f"US shadow_book writer 가 더 이상 쓰지 않는 키: {missing} — "
            "capital_accounting.read_us_shadow_side 를 같이 고쳐라"
        )

    def test_dataclass_fields_match_the_reader(self):
        from stockbot.execution.us_shadow_book import UsPendingLeg, UsShadowPosition

        assert set(self._POSITION_FIELDS) <= set(UsShadowPosition.__dataclass_fields__)
        assert set(self._LEG_FIELDS) <= set(UsPendingLeg.__dataclass_fields__)

    def test_regular_phase_literal_matches_the_session_enum(self):
        """판독기는 markets 층을 import 하지 않으므로 리터럴을 쓴다 — 두 값을 여기서 대조한다."""
        from stockbot.markets.us.calendar.us_session import UsSessionPhase
        from stockbot.portfolio.capital_accounting import _US_REGULAR_PHASE

        assert UsSessionPhase.REGULAR.value == _US_REGULAR_PHASE


class TestComposeShadowNav:
    #: US 항은 **손익만** 든다(명목자본은 장부에 하나 — 합산기의 ``nominal_krw``).
    _US = ShadowSideTotals(
        realized_net_total=1_000.0, realized_net_today=-500.0,
        unrealized=200.0, gross=30_000.0, open_risk=500.0,
    )

    def test_us_only_basis_when_kr_is_unknown(self):
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=None, us=self._US, fx_rate=1_300.0, fx_as_of="t",
        )
        assert view.nav_basis == NAV_BASIS_US_ONLY
        # KR 장부를 못 읽어도 **명목자본은 남는다** — 시장 판독과 독립인 장부의 속성이다.
        assert view.nav_krw == pytest.approx(_NOMINAL + 1_200.0 * 1_300.0)
        assert view.gross_krw == pytest.approx(30_000.0 * 1_300.0)
        assert view.open_risk_krw == pytest.approx(500.0 * 1_300.0)
        assert view.today_pnl_krw == pytest.approx(-300.0 * 1_300.0)
        assert (view.fx_rate, view.fx_as_of) == (1_300.0, "t")

    def test_kr_only_basis_when_us_is_unknown(self):
        """대칭: US 장부 미확인 = ``KR_ONLY`` 로 US 항 제외(0 가산이 아니라 미확인 표기)."""
        kr = ShadowSideTotals(
            realized_net_total=100_000.0, realized_net_today=-50_000.0, unrealized=20_000.0,
            gross=3_000_000.0, open_risk=200_000.0,
        )
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=kr, us=None, fx_rate=1_300.0, fx_as_of=None,
        )
        assert view.nav_basis == NAV_BASIS_KR_ONLY
        assert view.nav_krw == pytest.approx(_NOMINAL + 120_000.0)
        assert view.gross_krw == pytest.approx(3_000_000.0)
        assert view.open_risk_krw == pytest.approx(200_000.0)
        assert view.today_pnl_krw == pytest.approx(-30_000.0)
        assert view.us_equity_usd == 0.0

    def test_combined_basis_sums_both_ledgers(self):
        kr = ShadowSideTotals(
            realized_net_total=100_000.0,
            realized_net_today=-50_000.0, unrealized=20_000.0,
            gross=3_000_000.0, open_risk=200_000.0,
        )
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=kr, us=self._US, fx_rate=1_300.0, fx_as_of=None,
        )
        assert view.nav_basis == NAV_BASIS_KR_PLUS_US
        assert view.nav_krw == pytest.approx(_NOMINAL + 120_000.0 + 1_200.0 * 1_300.0)
        assert view.gross_krw == pytest.approx(3_000_000.0 + 30_000.0 * 1_300.0)
        assert view.open_risk_krw == pytest.approx(200_000.0 + 500.0 * 1_300.0)
        assert view.today_pnl_krw == pytest.approx(-30_000.0 + (-300.0) * 1_300.0)

    def test_view_carries_the_components_for_fx_restatement(self):
        """HWM 재평가용 구성분(환산 전)을 함께 싣는다 — KRW 합계만 남기면 peak 에 환율이 굳는다."""
        kr = ShadowSideTotals(
            realized_net_total=0.0, realized_net_today=0.0,
            unrealized=0.0, gross=0.0, open_risk=0.0,
        )
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=kr, us=self._US, fx_rate=1_300.0, fx_as_of=None,
        )
        assert view.kr_equity_krw == pytest.approx(_NOMINAL)
        assert view.us_equity_usd == pytest.approx(1_200.0)
        # 합계는 구성분의 환산 합과 정확히 일치한다(재평가가 같은 수를 재현한다).
        assert view.nav_krw == pytest.approx(
            view.kr_equity_krw + view.us_equity_usd * view.fx_rate
        )

    def test_kr_realized_today_override_freezes_only_the_realized_leg(self):
        """동결 주입은 KR **실현**만 대체하고 미실현은 라이브로 남긴다(US 항 무관)."""
        kr = ShadowSideTotals(
            realized_net_total=0.0,
            realized_net_today=0.0,          # KST 자정 롤 이후의 라이브 판독값
            unrealized=20_000.0, gross=0.0, open_risk=0.0,
        )
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=kr, us=self._US, fx_rate=1_300.0, fx_as_of=None,
            kr_realized_today_override=-50_000.0,   # 그 US 거래일 첫 판독에서 동결한 값
        )
        assert view.today_pnl_krw == pytest.approx(
            -50_000.0 + 20_000.0 + (-300.0) * 1_300.0
        )
        # 미주입이면 라이브 판독(0) 을 그대로 쓴다 = 동결이 실제로 값을 바꾼다(공허 방지).
        live = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=kr, us=self._US, fx_rate=1_300.0, fx_as_of=None,
        )
        assert live.today_pnl_krw == pytest.approx(20_000.0 + (-300.0) * 1_300.0)

    def test_us_realized_today_override_freezes_only_the_realized_leg(self):
        """대칭 동결(STR-2): US 당일 실현만 대체하고 US 미실현은 라이브로 남긴다.

        US 당일항은 ET 자정(= 13~14시 KST · KR 정규장 한가운데)에 롤하므로, KR 게이트가 라이브
        판독을 쓰면 포지션·손익 변화 없이 같은 KR 세션 안에서 일손실 정지가 스스로 풀린다.
        """
        us = ShadowSideTotals(
            realized_net_total=0.0, realized_net_today=0.0,   # ET 자정 롤 이후 라이브 판독값
            unrealized=200.0, gross=0.0, open_risk=0.0,
        )
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=None, us=us, fx_rate=1_300.0, fx_as_of=None,
            us_realized_today_override=-5_000.0,
        )
        assert view.today_pnl_krw == pytest.approx((-5_000.0 + 200.0) * 1_300.0)
        live = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=None, us=us, fx_rate=1_300.0, fx_as_of=None,
        )
        assert live.today_pnl_krw == pytest.approx(200.0 * 1_300.0)

    def test_override_is_ignored_when_the_kr_side_is_unknown(self):
        """KR 항 자체가 제외(US_ONLY)면 동결값도 쓰지 않는다 — 없는 장부의 손익을 만들지 않는다."""
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=None, us=self._US, fx_rate=1_300.0, fx_as_of=None,
            kr_realized_today_override=-50_000.0,
        )
        assert view.nav_basis == NAV_BASIS_US_ONLY
        assert view.today_pnl_krw == pytest.approx(-300.0 * 1_300.0)
        assert (view.kr_equity_krw, view.us_equity_usd) == (
            pytest.approx(_NOMINAL), pytest.approx(1_200.0),
        )

    def test_both_sides_unknown_is_nominal_only_not_a_false_provenance(self):
        """safety-audit F8: 두 장부 다 미확인이면 분모는 **명목자본만**이다.

        이것을 ``US_ONLY``/``KR_ONLY`` 로 적으면 "그쪽은 읽었다"는 거짓 provenance 가 되고
        사후에 어느 항을 본 분모였는지 재현할 수 없다.
        """
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=None, us=None, fx_rate=1_300.0, fx_as_of=None,
        )
        assert view.nav_basis == NAV_BASIS_NOMINAL_ONLY
        assert view.nav_krw == pytest.approx(_NOMINAL)
        assert (view.gross_krw, view.open_risk_krw, view.us_equity_usd) == (0.0, 0.0, 0.0)

    @pytest.mark.parametrize("fx", [0.0, -1.0, math.nan, math.inf])
    def test_broken_fx_is_rejected_not_defaulted(self, fx):
        with pytest.raises(ValueError):
            compose_shadow_nav_krw(
                nominal_krw=_NOMINAL, kr=None, us=self._US, fx_rate=fx, fx_as_of=None,
            )

    @pytest.mark.parametrize("nominal", [0.0, -1.0, math.nan, math.inf])
    def test_broken_nominal_is_rejected_not_defaulted(self, nominal):
        """명목자본이 없으면 분모가 없다 — 0 으로 조립해 캡을 침묵 무력화하지 않는다."""
        with pytest.raises(ValueError):
            compose_shadow_nav_krw(
                nominal_krw=nominal, kr=None, us=self._US, fx_rate=1_300.0, fx_as_of=None,
            )

    def test_daily_and_drawdown_are_none_when_the_basis_is_undetermined(self):
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=None, us=self._US, fx_rate=1_300.0, fx_as_of=None,
        )
        assert view.daily_pnl_pct(None) is None
        assert view.daily_pnl_pct(0.0) is None
        assert view.daily_pnl_pct(math.nan) is None
        assert view.drawdown_pct(None) is None
        assert view.drawdown_pct(0.0) is None

    def test_daily_and_drawdown_percentages(self):
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL, kr=None, us=self._US, fx_rate=1_000.0, fx_as_of=None,
        )
        # nav = 10,000,000(명목) + 1,200 x 1,000 = 11,200,000 · today = -300,000
        assert view.nav_krw == pytest.approx(11_200_000.0)
        assert view.daily_pnl_pct(10_000_000.0) == pytest.approx(-3.0)
        assert view.drawdown_pct(20_000_000.0) == pytest.approx(44.0)
        assert view.drawdown_pct(5_000_000.0) == 0.0      # NAV >= peak = 드로다운 없음


class TestUsSideOverlay:
    """KR 게이트가 소비하는 US 오버레이의 계약(safety-audit F1·F6)."""

    def test_untrusted_overlay_reports_today_pnl_as_unknown(self):
        """F1: 신뢰 불가 상태의 당일 손익은 **미확인**이다 — 0.0 이면 소비자가 그것을 유효값으로
        읽어 합산 daily 를 "한도 미달"로 판정하고 열려 있던 일손실 정지를 해소해 버린다."""
        overlay = us_side_untrusted_overlay("corrupt")
        assert overlay.today_pnl_krw is None
        assert overlay.untrusted_reason == "corrupt"
        assert (overlay.equity_krw, overlay.gross_krw, overlay.open_risk_krw) == (0.0, 0.0, 0.0)
        # 부재(US_SIDE_ABSENT)와는 다르다: 장부가 없으면 US 당일 손익은 **없는 것**이다.
        assert US_SIDE_ABSENT.today_pnl_krw == 0.0
        assert US_SIDE_ABSENT.untrusted_reason is None

    def test_an_inert_side_needs_no_fx(self):
        """F6: 기여가 전 축 0 이면 어떤 환율을 곱해도 같다 — 환율 없이도 오버레이가 선다."""
        inert = ShadowSideTotals(
            realized_net_total=0.0, realized_net_today=0.0, unrealized=0.0,
            gross=0.0, open_risk=0.0,
        )
        assert inert.is_inert()
        overlay = us_side_overlay_krw(inert, fx_rate=None)
        assert overlay.nav_basis == NAV_BASIS_KR_PLUS_US      # 장부를 읽었다는 사실은 남는다
        assert (overlay.equity_krw, overlay.gross_krw, overlay.today_pnl_krw) == (0.0, 0.0, 0.0)
        # 환율 없이 만든 오버레이는 그 사실을 실어 소비자가 HWM 재평가를 보류하게 한다.
        assert overlay.fx_rate is None

    def test_a_contributing_side_without_fx_is_rejected(self):
        """환산할 것이 있는데 환율이 없으면 분모를 만들 수 없다 — 1.0 대체 금지(fail-loud)."""
        live = ShadowSideTotals(
            realized_net_total=0.0, realized_net_today=0.0, unrealized=0.0,
            gross=30_000.0, open_risk=0.0,
        )
        assert not live.is_inert()
        for fx in (None, 0.0, -1.0, math.nan):
            with pytest.raises(ValueError):
                us_side_overlay_krw(live, fx_rate=fx)

    @pytest.mark.parametrize("field", ["gross", "open_risk", "unrealized", "realized_net_total"])
    def test_any_nonzero_axis_breaks_inertness(self, field):
        kwargs = {
            "realized_net_total": 0.0, "realized_net_today": 0.0, "unrealized": 0.0,
            "gross": 0.0, "open_risk": 0.0,
        }
        kwargs[field] = 1.0
        assert not ShadowSideTotals(**kwargs).is_inert()

    def test_an_unknown_today_still_counts_as_inert(self):
        """당일 실현 미확인(None)도 곱셈 항등이라 환율은 불요다 — 미확인 표기는 그대로 간다."""
        side = ShadowSideTotals(
            realized_net_total=0.0, realized_net_today=None, unrealized=0.0,
            gross=0.0, open_risk=0.0,
        )
        assert side.is_inert()
        assert us_side_overlay_krw(side, fx_rate=None).today_pnl_krw is None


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
