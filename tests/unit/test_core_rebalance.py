"""KP-3d core 리밸런스 집행 테스트 — 파일 접촉은 전부 tmp_path(전역 data/ 무접촉·네트워크 0).

잠그는 계약:
  · **실주문 0** — 이 모듈이 order-path(``trade.execute``·KIS client)를 import 하지 않는다
  · 게이트: KR 정규장 밖 · 거래일 done 마커 존재 → 평가 자체를 안 한다
  · fail-closed: 목표 손상 · core 저널 판독 불가 · 명목자본 미확보 → 체결 0 + 사유
  · **가격 날조 금지**: 라이브 마크 부재/stale → 그 제안만 skip + 기계 사유
  · 시간축 트랜치: 당일 집행 = ``max(제안/12, 최소 문턱)`` 이지 제안 전액이 아니다
  · 노출 거버너: 배수 0 → 신규 매수 억제 · 0<m<1 → 금액 축소 · **보유 축소는 owner 기각 확정 명시**
  · 기록 순서 = core 저널 append → 스냅샷 save → REBALANCE_RECORD 저널 append
  · never raises(러너 틱 보호)
  · 통합 관통: 목표 2종목 → 드리프트 → plan → 집행 1틱 → 자본곡선에 core 반영 → 드리프트 감소
"""
from __future__ import annotations

import ast
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest

from stockbot.markets.kr.calendar.market_session import KST
from stockbot.portfolio import core_rebalance as cr
from stockbot.portfolio import equity_curve as ec
from stockbot.portfolio import portfolio_rebalance as pr
from stockbot.shared.contracts import core_book as cb
from stockbot.shared.contracts import portfolio_ledger as pl
from stockbot.shared.paths import (
    core_book_path,
    core_fills_path,
    equity_curve_path,
    index_history_cache_path,
    marks_path,
    portfolio_events_path,
    portfolio_targets_path,
    shadow_book_path,
)
from stockbot.shared.utils.atomic_json import write_json

MODE = "counterfactual"
BASE_EQUITY = 20_000_000.0
# 2026-08-04 = 월요일 · 11:00 KST(=02:00 UTC) = 정규장 안 · 월말 창(마지막 3평일 = 27·28·31) 밖.
SESSION_NOW = datetime(2026, 8, 4, 2, 0, tzinfo=UTC)
TRADE_DATE = "2026-08-04"


# ══════════════════════════════════════════════════════════════════════════════════════
# fixtures
# ══════════════════════════════════════════════════════════════════════════════════════

def _admission() -> pl.PortfolioAdmission:
    return pl.PortfolioAdmission(
        source="COMPANY_ANALYSIS", asof_utc="2026-08-03T00:00:00+00:00",
        analysis_revision="rev-1",
    )


def _write_targets(
    ledger_dir: Path, *symbols: str, weight: float = 0.04,
    thesis: pl.ExitThesis | None = None,
) -> None:
    """목표 **스냅샷만** 쓴다(사건 저널 없음). 계획 익절 경로는 저널 이력을 요구하므로, 이 fixture 로
    만든 목표는 그 경로에서 '사건 이력 없는 목표' = 복원 불가 GAP 으로 취급된다(전용 fixture =
    :func:`_commit_target`)."""
    targets = tuple(
        pl.PortfolioTarget(
            symbol=symbol, sleeve="CORE", target_weight_frac=weight,
            admission=_admission(), added_date="2026-08-03",
            reason_codes=("core_accumulation",), exit_thesis=thesis,
        )
        for symbol in symbols
    )
    write_json(
        portfolio_targets_path(ledger_dir, mode=MODE),
        pl.PortfolioTargetSet(
            revision=1, asof_utc="2026-08-03T00:00:00+00:00", mode=MODE, targets=targets
        ).to_dict(),
    )


def _write_shadow_book(ledger_dir: Path, *, realized: float = 0.0, peak: float | None = None,
                       positions: dict | None = None) -> Path:
    equity: dict = {"realized_net_total_krw": realized, "realized_net_today_krw": 0.0}
    if peak is not None:
        equity["peak_equity_krw"] = peak
    path = shadow_book_path(ledger_dir / MODE)
    write_json(path, {
        "version": 2, "positions": positions or {}, "pending_limits": {}, "plans": {},
        "equity": equity,
    })
    return path


def _write_marks(state_dir: Path, prices: dict[str, float], *, now: datetime = SESSION_NOW,
                 age_seconds: float = 5.0) -> None:
    at = (now - timedelta(seconds=age_seconds)).isoformat()
    write_json(marks_path(state_dir), {
        "version": 1,
        "marks": {symbol: {"price": price, "at": at} for symbol, price in prices.items()},
    })


def _write_month_start_curve(learning_dir: Path, *, equity: float = BASE_EQUITY) -> None:
    """회전율 분모(월초 자본)를 만드는 최소 자본곡선 원장 1행."""
    point = ec.EquityPoint(
        date="2026-08-01", mode=MODE, basis=ec.BASIS_MARK_TO_MARKET_EQUITY,
        equity_krw=equity, equity_base_krw=equity, realized_net_total_krw=0.0,
        open_positions_value_krw=0.0, unrealized_pnl_krw=0.0, cost_basis_krw=0.0,
        position_count=0, unmarked_position_count=0, mark_asof=None, intraday=False,
        recorded_at_utc="2026-08-01T06:00:00+00:00",
    )
    ec.write_equity_curve(equity_curve_path(learning_dir, mode=MODE), (point,), mode=MODE)


def _write_index_cache(
    state_dir: Path, *, closes: list[float], end_date: str = "2026-08-03"
) -> None:
    """지수 일봉 캐시(거버너 추세 축 입력) — ``krx_index_history`` 판독 형상 그대로.

    마지막 봉이 ``end_date`` 가 되도록 **뒤에서부터** 날짜를 채운다: 신선도 게이트(최신 봉 나이)와
    Faber 월말 판정(전월 말 봉)이 둘 다 실제 날짜에 의존하기 때문이다.
    """
    from stockbot.markets.kr.market_context.krx_index_history import _CACHE_VERSION

    last = datetime.strptime(end_date, "%Y-%m-%d")
    bars = {}
    for offset, close in enumerate(reversed(closes)):
        stamp = (last - timedelta(days=offset)).strftime("%Y-%m-%d")
        bars[stamp] = [close, close, close, close]
    write_json(index_history_cache_path("KOSPI", state_dir), {
        "version": _CACHE_VERSION, "bars": bars,
    })


@pytest.fixture
def env(tmp_path):
    """ledger/state/learning/marker 루트 한 벌 + 기본 소스(목표 2종목·빈 book·마크·월초 자본)."""
    ledger = tmp_path / "ledger"
    state = tmp_path / "state"
    learning = tmp_path / "learning"
    markers = state / "scan_markers"
    for path in (ledger, state, learning, markers):
        path.mkdir(parents=True, exist_ok=True)
    _write_targets(ledger, "005930", "000660")
    book_path = _write_shadow_book(ledger, peak=BASE_EQUITY)
    _write_marks(state, {"005930": 70_000.0, "000660": 200_000.0})
    _write_month_start_curve(learning)
    return {
        "ledger": ledger, "state": state, "learning": learning,
        "markers": markers, "book": book_path,
    }


def _reset_core_ledger(env) -> None:
    """마커 + core 저널 + core 스냅샷을 함께 지운다(같은 거래일 재평가용 깨끗한 출발점).

    저널만 지우면 스냅샷 ``fill_count`` 가 저널보다 커져 **저널 유실 의심** fail-closed 에 걸린다 —
    그게 계약이므로 테스트도 두 파일을 짝으로 다룬다.
    """
    for path in (
        cr.done_marker_path(env["markers"], TRADE_DATE),
        core_fills_path(env["ledger"], mode=MODE),
        core_book_path(env["ledger"], mode=MODE),
    ):
        if path.exists():
            path.unlink()


def _run(env, **overrides):
    kwargs = {
        "mode": MODE,
        "ledger_dir": env["ledger"],
        "book_path": env["book"],
        "state_dir": env["state"],
        "learning_dir": env["learning"],
        "marker_dir": env["markers"],
        "equity_base_krw": BASE_EQUITY,
        "now": SESSION_NOW,
    }
    kwargs.update(overrides)
    return cr.run_core_rebalance_once(**kwargs)


# ══════════════════════════════════════════════════════════════════════════════════════
# 안전 경계
# ══════════════════════════════════════════════════════════════════════════════════════

def test_module_never_imports_the_order_path():
    """실주문 0 — 정적 AST 로 확인(test_process_boundary 의 계열 가드를 이 모듈에 좁혀 적용)."""
    source = Path(cr.__file__).read_text(encoding="utf-8")
    modules: list[str] = []
    for node in ast.walk(ast.parse(source)):
        if isinstance(node, ast.Import):
            modules.extend(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            modules.append(node.module)
    forbidden = [
        module for module in modules
        if module.startswith(("stockbot.execution", "stockbot.shared.kis", "surface."))
    ]
    assert not forbidden, f"core 집행기가 주문 능력을 import 했다: {forbidden}"


def test_run_never_raises_even_with_broken_roots(tmp_path):
    result = cr.run_core_rebalance_once(
        mode=MODE, ledger_dir=tmp_path / "nope", book_path=tmp_path / "nope" / "b.json",
        state_dir=tmp_path / "nope", learning_dir=tmp_path / "nope",
        marker_dir=tmp_path / "nope", equity_base_krw=BASE_EQUITY, now=SESSION_NOW,
    )
    assert result.status in (cr.STATUS_SKIPPED, cr.STATUS_FAILED)
    assert result.reason


# ══════════════════════════════════════════════════════════════════════════════════════
# 게이트
# ══════════════════════════════════════════════════════════════════════════════════════

@pytest.mark.parametrize("when,label", [
    (datetime(2026, 8, 3, 23, 30, tzinfo=UTC), "08:30 KST — 개장 전"),
    (datetime(2026, 8, 4, 7, 0, tzinfo=UTC), "16:00 KST — 접속매매 종료 후"),
    (datetime(2026, 8, 8, 2, 0, tzinfo=UTC), "토요일"),
])
def test_outside_the_session_nothing_is_evaluated(env, when, label):
    result = _run(env, now=when)
    assert result.status == cr.STATUS_SKIPPED, label
    assert "정규장" in (result.reason or "")
    assert not core_fills_path(env["ledger"], mode=MODE).exists()


def test_done_marker_makes_it_once_per_trading_day(env):
    first = _run(env)
    assert first.marker_written
    second = _run(env)
    assert second.status == cr.STATUS_SKIPPED and "이미 실행" in (second.reason or "")
    # 두 번째 호출은 체결을 만들지 않는다.
    assert len(cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills) == len(first.fills)


def test_marker_name_is_trading_date_scoped(tmp_path):
    assert cr.done_marker_path(tmp_path, "2026-08-04").name == "core_rebalance.20260804.done"


# ══════════════════════════════════════════════════════════════════════════════════════
# fail-closed
# ══════════════════════════════════════════════════════════════════════════════════════

def test_missing_targets_skips_without_fills(env):
    portfolio_targets_path(env["ledger"], mode=MODE).unlink()
    result = _run(env)
    assert result.status == cr.STATUS_SKIPPED and "목표" in (result.reason or "")
    assert result.fills == ()


def test_corrupt_target_ledger_is_fail_closed(env):
    portfolio_targets_path(env["ledger"], mode=MODE).write_text("{broken", encoding="utf-8")
    result = _run(env)
    assert result.status == cr.STATUS_SKIPPED and result.fills == ()


def test_untrustworthy_core_journal_blocks_execution(env):
    path = core_fills_path(env["ledger"], mode=MODE)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text('{"schema": "core_fill.v1", "sym', encoding="utf-8")   # crash-tail
    result = _run(env)
    assert result.status == cr.STATUS_SKIPPED
    assert "저널" in (result.reason or "")
    assert result.fills == ()


def test_missing_nominal_equity_is_fail_closed(env):
    result = _run(env, equity_base_krw=None)
    assert result.status == cr.STATUS_SKIPPED and "명목자본" in (result.reason or "")


# ══════════════════════════════════════════════════════════════════════════════════════
# 가격 정직성
# ══════════════════════════════════════════════════════════════════════════════════════

def test_missing_mark_skips_that_proposal_with_a_reason(env):
    _write_marks(env["state"], {"005930": 70_000.0})     # 000660 마크 없음
    result = _run(env)
    skipped = {s.symbol: s.reason for s in result.skipped}
    assert skipped.get("000660") == cr.SKIP_NO_MARK
    assert [f.symbol for f in result.fills] == ["005930"]


def test_stale_mark_is_not_used_as_a_fill_price(env):
    _write_marks(env["state"], {"005930": 70_000.0, "000660": 200_000.0}, age_seconds=99_999)
    result = _run(env)
    assert result.fills == ()
    assert {s.reason for s in result.skipped} == {cr.SKIP_STALE_MARK}


def test_fill_price_carries_adverse_slippage(env):
    result = _run(env)
    fill = next(f for f in result.fills if f.symbol == "005930")
    assert fill.price_krw > 70_000.0
    assert fill.price_krw == pytest.approx(cb.apply_slippage(70_000.0, cb.SIDE_BUY), abs=1e-4)
    # 비용은 원장 저장 시 4자리 반올림되므로 그 폭 안에서 일치한다(값 자체는 rate 모델 산출).
    assert fill.cost_krw == pytest.approx(
        cb.leg_cost_krw(cb.SIDE_BUY, fill.qty * fill.price_krw), abs=1e-3
    )


def test_expensive_share_is_bought_one_share_at_a_time_not_blocked_forever(env):
    """1주 값 > 당일 트랜치 금액인 고가주도 **영원히 못 사는 상태가 되지 않는다**(1주 바닥)."""
    _write_marks(env["state"], {"005930": 70_000.0, "000660": 200_000.0})
    tranche = max(0.04 * BASE_EQUITY / cr.TRANCHE_DAYS, cr.MIN_TRANCHE_NOTIONAL_KRW)
    assert tranche < 200_000.0, "픽스처 전제: 1주 값이 당일 트랜치 금액보다 비싸야 한다"
    result = _run(env)
    expensive = next(f for f in result.fills if f.symbol == "000660")
    assert expensive.qty == 1
    assert "1주 바닥" in (expensive.note or "")


# ══════════════════════════════════════════════════════════════════════════════════════
# 트랜치 · 거버너
# ══════════════════════════════════════════════════════════════════════════════════════

def test_daily_tranche_is_a_fraction_of_the_proposal_not_the_whole(env):
    """목표 4% × 2천만 = 80만원 제안 → 당일 집행은 max(80만/12, 10만) = 10만원 언저리."""
    result = _run(env)
    fill = next(f for f in result.fills if f.symbol == "005930")
    executed = fill.qty * fill.price_krw
    full_proposal = 0.04 * BASE_EQUITY
    assert executed < full_proposal / 2
    assert executed <= max(full_proposal / cr.TRANCHE_DAYS, cr.MIN_TRANCHE_NOTIONAL_KRW) + 1.0


def test_governor_zero_suppresses_new_buys(env):
    """자본이 고점의 80% 아래 = 배수 0 → 신규 매수 억제(사유 동반 · 체결 0)."""
    _write_shadow_book(env["ledger"], realized=-8_000_000.0, peak=BASE_EQUITY)
    result = _run(env)
    assert result.governor is not None and result.governor.multiplier == 0.0
    assert result.governor.status == pr.GOVERNOR_SUPPRESSED
    assert result.fills == ()
    assert {s.reason for s in result.skipped} == {cr.SKIP_GOVERNOR}


def test_governor_below_trend_halves_the_daily_buy(env):
    """지수가 200거래일 평균 아래 → 배수 0.5. 같은 입력에서 당일 체결 수량이 절반이 된다.

    저가주 마크를 쓰는 이유: 당일 트랜치가 1~2주 규모면 **1주 바닥**이 축소를 반올림으로 삼킨다
    (집행기 주석의 정직 한계). 축소가 실효를 갖는 구간(수십 주)에서 검증한다.
    """
    _write_marks(env["state"], {"005930": 1_000.0, "000660": 1_000.0})
    _write_index_cache(env["state"], closes=[100.0] * 260)
    full = _run(env)
    full_qty = sum(f.qty for f in full.fills)
    assert full_qty > 10, "픽스처 전제: 축소가 반올림에 삼켜지지 않을 만큼 수량이 커야 한다"

    # 추세만 꺾어 같은 거래일을 다시 평가한다(마커·core 원장 **양쪽** 초기화 = 같은 출발점).
    # ⚠️ 저널만 지우고 스냅샷을 남기면 이제 "저널 유실 의심"으로 fail-closed 된다(그게 계약이다).
    # 마지막 40봉(= 7월 말 포함)을 낮춰 **전월 말 종가**가 SMA 아래가 되게 한다(Faber = 월말 판정).
    _write_index_cache(env["state"], closes=[*([100.0] * 220), *([50.0] * 40)])
    _reset_core_ledger(env)
    result = _run(env)
    assert result.governor is not None
    assert result.governor.trend_multiplier == pytest.approx(pr.GOVERNOR_BELOW_TREND_MULTIPLIER)
    assert sum(f.qty for f in result.fills) == pytest.approx(full_qty // 2, abs=2)


def test_faber_judges_on_the_previous_month_end_close_not_today(env):
    """§KP ⑦ Faber = **월말 판정**. 이번 달 안에서 지수가 급락해도 배수는 전월 말 기준으로 유지된다.

    오늘 종가로 판정하면 이동평균 근처에서 매일 배수가 뒤집혀 적립이 들쭉날쭉해진다(그건 Faber 가
    아니라 다른 규칙이다).
    """
    # 8월 봉만 폭락(전월 말 = 7/31 은 여전히 평균 위) → 추세 축은 정상(1.0)이어야 한다.
    _write_index_cache(env["state"], closes=[*([100.0] * 257), *([10.0] * 3)])
    result = _run(env)
    assert result.governor is not None
    assert result.governor.trend_multiplier == pytest.approx(1.0)
    assert result.governor.index_close == pytest.approx(100.0)   # 7/31 종가


def test_stale_index_cache_makes_the_trend_axis_unknown(env):
    """낡은 지수로 '추세 정상' 판정을 내지 않는다 — 그건 판정이 아니라 추측이다."""
    _write_index_cache(env["state"], closes=[100.0] * 260, end_date="2026-06-01")
    result = _run(env)
    assert result.governor is not None
    assert pr.GOVERNOR_AXIS_TREND in result.governor.unknown_axes
    assert any("임계를 넘었다" in note for note in result.notes)


def test_governor_reports_unknown_axes_without_faking_a_verdict(env):
    """지수 캐시가 없으면 추세 축은 UNKNOWN — 배수를 0 으로도 1 로도 위장하지 않고 이름을 남긴다."""
    result = _run(env)
    assert result.governor is not None
    assert pr.GOVERNOR_AXIS_TREND in result.governor.unknown_axes
    assert result.governor.partial is True
    assert result.governor.multiplier == 1.0        # 낙폭 축은 정상이라 배수 1


def test_result_states_that_governor_sell_down_was_rejected(env):
    """거버너 = 매수 스로틀 전용(owner 확정 2026-08-04). 결과 notes 의 서술도 기각 확정형이어야 한다."""
    result = _run(env)
    assert any("보유 축소" in note for note in result.notes)
    assert "기각" in pr.GOVERNOR_SELL_DOWN_PENDING
    assert "미구현" not in pr.GOVERNOR_SELL_DOWN_PENDING


# ══════════════════════════════════════════════════════════════════════════════════════
# 기록 (원장 3종)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_fill_snapshot_and_journal_are_all_written(env):
    result = _run(env)
    assert result.status == cr.STATUS_EXECUTED and result.fills

    journal = cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"])
    assert len(journal.fills) == len(result.fills)

    book = cb.load_core_book(mode=MODE, ledger_dir=env["ledger"])
    assert book.status == cb.CORE_BOOK_PRESENT
    assert book.book is not None and book.book.fill_count == len(result.fills)
    assert {h.symbol for h in book.book.holdings} == {f.symbol for f in result.fills}

    events = pl.load_ledger_events(mode=MODE, ledger_dir=env["ledger"])
    records = [e for e in events.events if e.kind == pl.EVENT_REBALANCE_RECORD]
    assert len(records) == len(result.fills)
    for event in records:
        assert event.weight_after_frac > (event.weight_before_frac or 0.0)
        assert event.sleeve == "CORE"
    assert result.journal_errors == ()


def test_rebalance_record_axis_survives_a_mixed_sleeve_symbol(env):
    """같은 종목을 satellite 도 들고 있을 때 before/after 가 **같은 축**이어야 한다(§3-J).

    before = 드리프트가 쓴 합산 비중(satellite+core)인데 after 를 core 몫만으로 다시 계산하면
    매수 기록이 비중 **감소**로 남는다 — 원장이 정반대 사실을 말하게 된다.
    """
    _write_shadow_book(env["ledger"], peak=BASE_EQUITY, positions={
        "005930|day": {
            "position": {"symbol": "005930", "entry_price": 70_000.0, "qty_open": 5},
            "trade_id": "t-1", "last_seen_price": 70_000.0,
        }
    })
    result = _run(env)
    assert any(f.symbol == "005930" for f in result.fills)

    events = pl.load_ledger_events(mode=MODE, ledger_dir=env["ledger"])
    record = next(
        e for e in events.events
        if e.kind == pl.EVENT_REBALANCE_RECORD and e.symbol == "005930"
    )
    assert record.weight_before_frac > 0.0        # satellite 보유가 이미 비중을 만든다
    assert record.weight_after_frac > record.weight_before_frac
    assert result.journal_errors == ()


def test_status_receipt_is_written_for_the_desk(env):
    from stockbot.shared.paths import core_rebalance_status_path

    _run(env)
    receipt = core_rebalance_status_path(env["ledger"], mode=MODE)
    assert receipt.exists()
    import json

    payload = json.loads(receipt.read_text(encoding="utf-8"))
    assert payload["schema"] == cr.CORE_REBALANCE_STATUS_SCHEMA
    assert payload["governor"]["multiplier"] is not None
    assert payload["governor_sell_down_pending"]


def test_partial_commit_self_heals_on_the_next_run(env):
    """저널만 있고 스냅샷이 없는 상태(= append 직후 크래시)에서 다음 실행이 스냅샷을 복원한다."""
    fill = cb.CoreFill(
        symbol="005930", side=cb.SIDE_BUY, qty=1, price_krw=70_000.0,
        cost_krw=cb.leg_cost_krw(cb.SIDE_BUY, 70_000.0),
        asof_utc="2026-08-03T05:00:00+00:00", trade_date="2026-08-03",
        reason="underweight_accumulate_to_target", mode=MODE,
    )
    cb.append_core_fill(fill, ledger_dir=env["ledger"])
    assert cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).status == cb.CORE_BOOK_MISSING

    _run(env)
    healed = cb.load_core_book(mode=MODE, ledger_dir=env["ledger"])
    assert healed.book is not None
    assert healed.book.by_symbol()["005930"].qty >= 1


def test_existing_core_holding_reduces_the_next_days_drift(env):
    """이미 산 만큼은 다음 평가에서 언더웨이트가 줄어든다(core 보유가 드리프트 분자에 합류)."""
    first = _run(env)
    first_qty = {f.symbol: f.qty for f in first.fills}

    # 다음 거래일: 마커·마크를 다음 날로 옮긴다(원장은 그대로 = 보유 유지).
    next_day = SESSION_NOW + timedelta(days=1)
    _write_marks(env["state"], {"005930": 70_000.0, "000660": 200_000.0}, now=next_day)
    second = _run(env, now=next_day)
    assert second.plan is not None
    row = next(r for r in second.plan.proposals if r.symbol == "005930")
    assert row.current_frac > 0.0        # 보유가 비중으로 잡힌다
    assert row.notional_krw < 0.04 * BASE_EQUITY
    assert first_qty["005930"] > 0


# ══════════════════════════════════════════════════════════════════════════════════════
# 통합 관통 — 목표 → 드리프트 → plan → 집행 → 자본곡선
# ══════════════════════════════════════════════════════════════════════════════════════

def test_end_to_end_core_accumulation_reaches_the_equity_curve(env):
    """목표 2종목 → 집행 1틱 → core 체결·저널·자본곡선 core 축 → 다음 틱 드리프트 감소."""
    result = _run(env)
    assert result.status == cr.STATUS_EXECUTED
    assert {f.symbol for f in result.fills} == {"005930", "000660"}

    # 회계: 러너와 같은 경로(core 원장 + 신선 마크 주입)로 자본곡선 1행을 기록한다.
    accounting = cr.load_core_book_for_accounting(mode=MODE, ledger_dir=env["ledger"])
    assert accounting.reason is None and not accounting.blocked
    core_book = accounting.book
    assert core_book is not None
    marks = cb.read_live_marks(env["state"], now=SESSION_NOW)
    record = ec.record_equity_point(
        book_path=env["book"],
        curve_path=equity_curve_path(env["learning"], mode=MODE),
        mode=MODE,
        equity_base_krw=BASE_EQUITY,
        now=SESSION_NOW,
        core_book=core_book,
        core_marks={s: m.price_krw for s, m in marks.items() if not m.stale},
        min_interval_sec=0.0,
    )
    assert record.status == ec.STATUS_WRITTEN
    point = record.point
    assert point is not None
    assert point.core_position_count == 2
    assert point.core_positions_value_krw > 0.0
    assert point.position_count == 2                      # satellite 0 + core 2
    assert {symbol for symbol, _v, _f in point.position_weights} == {"005930", "000660"}

    # 회계 항등식: 기초 + 실현(sat) + 실현(core) + 미실현 = 자본.
    assert point.equity_krw == pytest.approx(
        point.equity_base_krw + point.realized_net_total_krw
        + point.core_realized_net_krw + point.unrealized_pnl_krw,
        abs=0.05,
    )
    # core 매수는 현금을 자산으로 옮길 뿐 — 자본이 주는 폭은 정확히 **비용 + 슬리피지**다
    # (체결가는 관측가보다 위이고, 평가는 관측가로 한다).
    prices = {"005930": 70_000.0, "000660": 200_000.0}
    friction = sum(
        f.qty * f.price_krw + f.cost_krw - prices[f.symbol] * f.qty for f in result.fills
    )
    assert friction > 0.0
    assert point.equity_krw == pytest.approx(BASE_EQUITY - friction, abs=0.05)

    # 저널 관통: REBALANCE_RECORD 가 종목마다 남았다.
    events = pl.load_ledger_events(mode=MODE, ledger_dir=env["ledger"])
    assert {e.symbol for e in events.events if e.kind == pl.EVENT_REBALANCE_RECORD} == {
        "005930", "000660"
    }
    assert portfolio_events_path(env["ledger"], mode=MODE).exists()

    # 다음 거래일: 같은 목표에 대해 남은 언더웨이트가 줄었다.
    next_day = SESSION_NOW + timedelta(days=1)
    _write_marks(env["state"], {"005930": 70_000.0, "000660": 200_000.0}, now=next_day)
    second = _run(env, now=next_day)
    assert second.plan is not None
    before = 0.04 * BASE_EQUITY
    after = next(p for p in second.plan.proposals if p.symbol == "005930").notional_krw
    assert after < before


# ══════════════════════════════════════════════════════════════════════════════════════
# 보유·목표 심볼(§KP ④ 데이터 전제)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_held_and_target_symbols_puts_holdings_and_targets_first(env):
    _write_shadow_book(env["ledger"], peak=BASE_EQUITY, positions={
        "035420|swing": {
            "position": {"symbol": "035420", "entry_price": 150_000.0, "qty_open": 3},
            "trade_id": "t-1", "last_seen_price": 151_000.0,
        }
    })
    _run(env)      # core 보유 생성
    symbols = cr.held_and_target_symbols(mode=MODE, ledger_dir=env["ledger"])
    assert "035420" in symbols                      # satellite 보유
    assert {"005930", "000660"} <= set(symbols)     # core 보유 + 목표
    assert len(symbols) == len(set(symbols))        # 중복 없음


def test_held_and_target_symbols_never_raises_on_missing_ledger(tmp_path):
    assert cr.held_and_target_symbols(mode=MODE, ledger_dir=tmp_path / "nope") == ()


def test_accounting_reader_does_not_write_files(env):
    """회계 판독은 스냅샷을 저장하지 않는다(단일 writer = 집행기)."""
    fill = cb.CoreFill(
        symbol="005930", side=cb.SIDE_BUY, qty=1, price_krw=70_000.0,
        cost_krw=cb.leg_cost_krw(cb.SIDE_BUY, 70_000.0),
        asof_utc="2026-08-03T05:00:00+00:00", trade_date="2026-08-03",
        reason="underweight_accumulate_to_target", mode=MODE,
    )
    cb.append_core_fill(fill, ledger_dir=env["ledger"])
    read = cr.load_core_book_for_accounting(mode=MODE, ledger_dir=env["ledger"])
    assert read.book is not None and read.book.by_symbol()["005930"].qty == 1
    assert read.reason is not None and "뒤처져" in read.reason and not read.blocked
    assert cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).status == cb.CORE_BOOK_MISSING


# ══════════════════════════════════════════════════════════════════════════════════════
# 트림 축 분리 (설계 판정 — 매수 억제는 합산 · 감축은 core-only)
# ══════════════════════════════════════════════════════════════════════════════════════

def _seed_core(env, *, symbol="005930", qty: int, price: float, date="2026-08-01") -> None:
    """core 원장에 보유를 심는다(저널 append → 스냅샷 재생·저장 = 집행기와 같은 순서)."""
    fill = cb.CoreFill(
        symbol=symbol, side=cb.SIDE_BUY, qty=qty, price_krw=price,
        cost_krw=cb.leg_cost_krw(cb.SIDE_BUY, qty * price),
        asof_utc=f"{date}T05:00:00+00:00", trade_date=date,
        reason="underweight_accumulate_to_target", mode=MODE,
    )
    cb.append_core_fill(fill, ledger_dir=env["ledger"])
    cb.save_core_book(
        cb.rebuild_core_book_from_fills(
            cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills, mode=MODE
        ),
        ledger_dir=env["ledger"],
    )


def test_trim_is_not_proposed_when_the_overweight_is_the_day_trading_sleeve(env):
    """SA-F4 회귀: 단타가 크게 든 종목의 core 를 팔지 않는다(§KP ③ 승자 보호 = core 소유권).

    합산 비중 16%(단타 46주 + core 4주)로 §③ 트리거를 넘겼지만 core 몫은 1.6% 뿐이다 —
    그 초과는 단타 관리 루프가 처분할 몫이고 core 를 팔 이유가 아니다.
    """
    _write_targets(env["ledger"], "005930", weight=0.04)
    _seed_core(env, qty=4, price=70_000.0)
    _write_shadow_book(env["ledger"], peak=BASE_EQUITY, positions={
        "005930|day": {
            "position": {"symbol": "005930", "entry_price": 70_000.0, "qty_open": 46},
            "trade_id": "t-1", "last_seen_price": 70_000.0,
        }
    })
    _write_marks(env["state"], {"005930": 70_000.0})

    result = _run(env)

    sells = [f for f in result.fills if f.side == cb.SIDE_SELL]
    assert sells == [], "단타 몫 때문에 core 를 팔면 안 된다"
    assert cr.SKIP_NOT_CORE_OVERWEIGHT in {s.reason for s in result.skipped}


def test_trim_fires_when_core_alone_exceeds_the_trigger(env):
    """core 몫만으로 15% 를 넘기면 §③ 상한이 실제로 집행된다(10% 까지·core 축 금액)."""
    _write_targets(env["ledger"], "005930", weight=0.04)
    _seed_core(env, qty=50, price=70_000.0)      # 350만 / 2천만 = 17.5%
    _write_marks(env["state"], {"005930": 70_000.0})

    result = _run(env)

    sells = [f for f in result.fills if f.side == cb.SIDE_SELL]
    assert sells and sells[0].symbol == "005930"
    # 감축 금액은 core 축(17.5% → 10% = 7.5%p)과 트랜치 상한 중 작은 쪽을 넘지 않는다.
    assert sells[0].qty * sells[0].price_krw <= 0.075 * BASE_EQUITY + 1.0


def test_expensive_core_holding_can_always_be_trimmed_by_one_share(env):
    """SELL 1주 바닥 — 트림 금액이 1주 값에 못 미쳐도 고가주가 영구히 못 팔리지 않는다."""
    _write_targets(env["ledger"], "000660", weight=0.04)
    _seed_core(env, symbol="000660", qty=20, price=200_000.0)   # 400만 / 2천만 = 20%
    _write_marks(env["state"], {"000660": 200_000.0})

    result = _run(env, tranche_days=100, min_tranche_notional_krw=1_000.0)

    sells = [f for f in result.fills if f.side == cb.SIDE_SELL]
    assert sells and sells[0].qty >= 1
    assert "1주 바닥" in (sells[0].note or "")


# ══════════════════════════════════════════════════════════════════════════════════════
# 마커 계약 = "판정 완료"
# ══════════════════════════════════════════════════════════════════════════════════════

def test_data_only_skips_do_not_burn_the_trading_day(env):
    """마크가 전무한 날은 마커를 쓰지 않는다 — 마크가 도착하면 같은 거래일에 다시 시도한다."""
    write_json(marks_path(env["state"]), {"version": 1, "marks": {}})

    blocked = _run(env)
    assert blocked.status == cr.STATUS_NO_ACTION
    assert blocked.fills == () and blocked.marker_written is False
    assert {s.reason for s in blocked.skipped} == {cr.SKIP_NO_MARK}
    assert not cr.done_marker_path(env["markers"], TRADE_DATE).exists()

    # 마크가 도착하면 같은 거래일에 집행된다.
    _write_marks(env["state"], {"005930": 70_000.0, "000660": 200_000.0})
    later = _run(env)
    assert later.status == cr.STATUS_EXECUTED and later.marker_written is True


def test_decision_class_no_action_still_writes_the_marker(env):
    """거버너 억제처럼 **판정이 끝난** 무동작은 마커를 쓴다(그날 다시 볼 이유가 없다)."""
    _write_shadow_book(env["ledger"], realized=-8_000_000.0, peak=BASE_EQUITY)
    _write_month_start_curve(env["learning"], equity=BASE_EQUITY)

    result = _run(env)
    assert result.fills == ()
    assert {s.reason for s in result.skipped} == {cr.SKIP_GOVERNOR}
    assert result.marker_written is True


def test_journal_guard_blocks_re_execution_when_the_marker_cannot_be_written(env, monkeypatch):
    """마커 write 가 계속 실패해도 하루 상한이 붕괴하지 않는다(저널 2차 가드).

    실사고 재현: 마커가 없으면 데몬이 10초마다 다시 집행해 그날 목표 전액을 사버린다.
    """
    def _no_marker(self):     # Path.touch 를 막아 마커 write 실패를 재현
        raise OSError("read-only marker dir")

    monkeypatch.setattr(Path, "touch", _no_marker, raising=True)

    first = _run(env)
    assert first.status == cr.STATUS_EXECUTED and first.marker_written is False
    first_count = len(cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills)
    assert first_count > 0
    filled = {f.symbol for f in first.fills}

    for _ in range(120):      # 120틱 = 20분치 데몬 폴
        again = _run(env)
        assert again.fills == ()
        # 심볼 단위 가드: 오늘 이미 체결한 종목만 막는다(전체 차단이 아니다).
        assert {s.symbol for s in again.skipped if s.reason == cr.SKIP_ALREADY_FILLED_TODAY} == filled
    assert len(cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills) == first_count


def test_the_journal_guard_is_per_symbol_not_a_whole_day_block(env):
    """grok 재현 A/B: A 를 체결한 뒤 마크가 늦게 도착한 B 는 **같은 거래일에** 집행돼야 한다.

    전체 차단이면 B 가 당일 영구 보류되고, 그날 적립이 통째로 사라진다.
    """
    _write_marks(env["state"], {"005930": 70_000.0})        # B(000660) 마크 결손
    first = _run(env)
    assert [f.symbol for f in first.fills] == ["005930"]
    assert first.marker_written is False, "미처리 데이터-skip 심볼이 남으면 마커를 쓰지 않는다"

    _write_marks(env["state"], {"005930": 70_000.0, "000660": 200_000.0})
    second = _run(env)
    assert [f.symbol for f in second.fills] == ["000660"], "늦게 도착한 B 가 집행돼야 한다"
    assert cr.SKIP_ALREADY_FILLED_TODAY in {s.reason for s in second.skipped}
    assert second.marker_written is True                     # 이제 미처리 심볼이 없다

    ledger_fills = cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills
    assert sorted(f.symbol for f in ledger_fills) == ["000660", "005930"]
    assert len({f.fill_id for f in ledger_fills}) == 2       # 결정적 id 가 서로 다르다


def test_journal_append_failure_keeps_the_day_retryable(env, monkeypatch):
    """원장 기록 실패가 있으면 마커를 쓰지 않는다 — 집행하려던 것이 남지 않았기 때문이다."""
    def _boom(*_args, **_kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(cr, "append_core_fill", _boom, raising=True)
    result = _run(env)
    assert result.fills == () and result.journal_errors
    assert result.marker_written is False
    assert any("재시도" in note for note in result.notes)


# ══════════════════════════════════════════════════════════════════════════════════════
# 거버너 peak = 합산 자본곡선 HWM
# ══════════════════════════════════════════════════════════════════════════════════════

def test_governor_peak_comes_from_the_equity_curve_not_the_satellite_book(env):
    """분자(합산 자본)와 분모(고점)가 같은 자여야 한다 — shadow_book peak 은 satellite 전용."""
    # 곡선 고점 2,500만(> 현재 2,000만) · shadow_book peak 은 일부러 다른 값(1,000만).
    high = ec.EquityPoint(
        date="2026-08-01", mode=MODE, basis=ec.BASIS_MARK_TO_MARKET_EQUITY,
        equity_krw=25_000_000.0, equity_base_krw=BASE_EQUITY, realized_net_total_krw=0.0,
        open_positions_value_krw=0.0, unrealized_pnl_krw=5_000_000.0, cost_basis_krw=0.0,
        position_count=0, unmarked_position_count=0, mark_asof=None, intraday=False,
        recorded_at_utc="2026-08-01T06:00:00+00:00",
    )
    ec.write_equity_curve(equity_curve_path(env["learning"], mode=MODE), (high,), mode=MODE)
    _write_shadow_book(env["ledger"], peak=10_000_000.0)

    result = _run(env)

    assert result.governor is not None
    assert result.governor.peak_equity_krw == pytest.approx(25_000_000.0)
    # 2,000만 / 2,500만 = 고점의 80% = 플로어 → 배수 0.
    assert result.governor.multiplier == 0.0


def test_governor_drawdown_axis_is_unknown_without_a_curve(env):
    """원장이 없으면 그 축은 UNKNOWN — 1.0 조용한 폴백 금지."""
    equity_curve_path(env["learning"], mode=MODE).unlink()
    result = _run(env)
    assert result.governor is not None
    assert pr.GOVERNOR_AXIS_DRAWDOWN in result.governor.unknown_axes


# ══════════════════════════════════════════════════════════════════════════════════════
# 마크 타당성·세션 검증·집행 창
# ══════════════════════════════════════════════════════════════════════════════════════

def test_implausible_mark_is_refused_against_the_satellite_reference(env):
    """대조축 대비 밴드를 벗어난 관측가로 체결하지 않는다(KIS 응답 진위 실사고 계보).

    대조축 = 같은 종목의 satellite ``last_seen``(독립 관측). 마크가 그 10배면 응답 자체가 의심스럽고,
    그 가격으로 수량을 내면 1/10 만 사거나(매수) 10배를 판다(매도).
    """
    _write_targets(env["ledger"], "005930", weight=0.04)
    _write_shadow_book(env["ledger"], peak=BASE_EQUITY, positions={
        "005930|day": {
            "position": {"symbol": "005930", "entry_price": 70_000.0, "qty_open": 1},
            "trade_id": "t-1", "last_seen_price": 70_000.0,
        }
    })
    _write_marks(env["state"], {"005930": 700_000.0})     # 10배 = 밴드 밖

    result = _run(env)

    assert result.fills == ()
    assert {s.reason for s in result.skipped} == {cr.SKIP_IMPLAUSIBLE_MARK}
    assert result.marker_written is False                 # 데이터 계열 → 마커 유지 안 함


def test_mark_inside_the_band_is_accepted(env):
    """밴드 안이면 통과 — 상·하한가(±30%) 종목의 정당한 체결을 막지 않는다."""
    _write_targets(env["ledger"], "005930", weight=0.04)
    _write_shadow_book(env["ledger"], peak=BASE_EQUITY, positions={
        "005930|day": {
            "position": {"symbol": "005930", "entry_price": 70_000.0, "qty_open": 1},
            "trade_id": "t-1", "last_seen_price": 70_000.0,
        }
    })
    _write_marks(env["state"], {"005930": 70_000.0 * 1.29})

    result = _run(env)
    assert [f.symbol for f in result.fills] == ["005930"]


def test_first_fill_is_allowed_when_no_reference_axis_exists(env):
    """대조축이 하나도 없으면(첫 체결) 밴드 검증을 생략한다 — 없는 기준으로 막으면 영원히 못 산다."""
    result = _run(env)
    assert result.status == cr.STATUS_EXECUTED and result.fills


def test_pre_session_marks_never_produce_a_fill(env):
    """개장(09:00 KST) 이전 관측가로 오늘 체결을 만들지 않는다 — 갭을 통째로 무시하게 된다.

    현재 기본값에서는 **신선도 임계(300초)가 먼저** 걸러낸다(집행 창이 09:30 부터라 개장 전 마크는
    항상 30분 이상 늙어 있다). 두 관문이 겹치는 것은 의도된 이중 방어이고, 세션 관문 단독 거동은
    아래 :func:`test_usable_marks_rejects_pre_session_observations` 가 단위로 잠근다.
    """
    pre_open = SESSION_NOW.astimezone(KST).replace(hour=8, minute=30).astimezone(UTC)
    write_json(marks_path(env["state"]), {
        "version": 1,
        "marks": {"005930": {"price": 70_000.0, "at": pre_open.isoformat()}},
    })
    result = _run(env)
    assert result.fills == ()
    assert {s.reason for s in result.skipped} <= {cr.SKIP_STALE_MARK, cr.SKIP_NO_MARK}
    assert result.marker_written is False


def test_usable_marks_rejects_pre_session_observations():
    """세션 관문 단독 거동: 나이가 신선해도 **개장 전** 관측이면 못 쓴다(신선도와 다른 축)."""
    from stockbot.shared.contracts.core_book import LiveMark

    now = SESSION_NOW                                  # 11:00 KST
    pre_open = now.astimezone(KST).replace(hour=8, minute=40).astimezone(UTC)
    in_session = now.astimezone(KST).replace(hour=10, minute=59).astimezone(UTC)
    live = {
        "PRE": LiveMark("PRE", 100.0, pre_open.isoformat(), 60.0, False),
        "OK": LiveMark("OK", 200.0, in_session.isoformat(), 60.0, False),
        "OLD": LiveMark("OLD", 300.0, in_session.isoformat(), 9_999.0, True),
    }
    usable, rejected = cr._usable_marks(live, now)
    assert usable == {"OK": 200.0}
    assert rejected == {"PRE": cr.SKIP_PREOPEN_MARK, "OLD": cr.SKIP_STALE_MARK}


@pytest.mark.parametrize("when,label", [
    (datetime(2026, 8, 4, 0, 15, tzinfo=UTC), "09:15 KST — 개장 직후 갭 구간"),
    (datetime(2026, 8, 4, 6, 0, tzinfo=UTC), "15:00 KST — 마감 직전"),
])
def test_execution_window_defers_outside_09_30_to_14_30(env, when, label):
    result = _run(env, now=when)
    assert result.status == cr.STATUS_SKIPPED, label
    assert "집행 창" in (result.reason or "")


# ══════════════════════════════════════════════════════════════════════════════════════
# 저널 역방향 불일치 fail-closed
# ══════════════════════════════════════════════════════════════════════════════════════

def _make_reverse_mismatch(env) -> None:
    """스냅샷 fill_count > 저널 줄 수(= 저널 유실) 상태를 만든다."""
    _seed_core(env, qty=1, price=70_000.0)
    core_fills_path(env["ledger"], mode=MODE).write_text("", encoding="utf-8")


def test_journal_loss_blocks_execution(env):
    _make_reverse_mismatch(env)
    result = _run(env)
    assert result.status == cr.STATUS_SKIPPED
    assert "저널 유실 의심" in (result.reason or "")
    assert result.fills == ()


def test_journal_loss_blocks_accounting_too(env):
    """회계도 같이 멈춘다 — core 를 모르는 채 0 으로 적으면 자본이 조용히 과소계상된다."""
    _make_reverse_mismatch(env)
    read = cr.load_core_book_for_accounting(mode=MODE, ledger_dir=env["ledger"])
    assert read.blocked is True and "저널 유실 의심" in (read.reason or "")

    record = ec.record_equity_point(
        book_path=env["book"],
        curve_path=equity_curve_path(env["learning"], mode=MODE),
        mode=MODE, equity_base_krw=BASE_EQUITY, now=SESSION_NOW,
        core_blocked_reason=read.reason, min_interval_sec=0.0,
    )
    assert record.status == ec.STATUS_SKIPPED and "과소계상" in (record.reason or "")


# ══════════════════════════════════════════════════════════════════════════════════════
# 영수증 (입력 fail-closed · FAILED)
# ══════════════════════════════════════════════════════════════════════════════════════

def _receipt(env) -> dict:
    import json

    from stockbot.shared.paths import core_rebalance_status_path

    path = core_rebalance_status_path(env["ledger"], mode=MODE)
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def test_input_fail_closed_leaves_a_receipt_for_the_desk(env):
    """왜 안 샀는지가 화면에 보여야 한다 — 로그 뒤짐으로만 알 수 있으면 숨긴 것이다."""
    portfolio_targets_path(env["ledger"], mode=MODE).write_text("{broken", encoding="utf-8")
    result = _run(env)
    assert result.status == cr.STATUS_SKIPPED
    payload = _receipt(env)
    assert payload.get("status") == cr.STATUS_SKIPPED and payload.get("reason")


@pytest.mark.parametrize("setup,label", [
    ("session", "세션 밖(16:00 KST)"),
    ("no_targets", "목표 미설정(편입 전 정상 초기 상태)"),
    ("empty_targets", "목표 집합에 종목 0"),
])
def test_normal_states_never_touch_the_receipt(env, setup, label):
    """정상 상태는 영수증을 **쓰지 않는다** — 데몬 주기(10초)마다 파일이 다시 쓰이면 원장 디렉토리가
    아무 일도 없는 날에 매 틱 변하고, ``recorded_at_utc`` 가 "방금 판정했다"처럼 읽힌다.

    실데이터 스모크에서 실측된 결함이다: 편입 전(목표 0) 상태가 fail-closed 로 분류돼 있었다.
    """
    if setup == "session":
        _run(env, now=datetime(2026, 8, 4, 7, 0, tzinfo=UTC))     # 16:00 KST
    elif setup == "no_targets":
        portfolio_targets_path(env["ledger"], mode=MODE).unlink()
        result = _run(env)
        assert result.status == cr.STATUS_SKIPPED and "목표가 아직 없다" in (result.reason or "")
    else:
        write_json(
            portfolio_targets_path(env["ledger"], mode=MODE),
            pl.PortfolioTargetSet(
                revision=1, asof_utc="2026-08-03T00:00:00+00:00", mode=MODE, targets=()
            ).to_dict(),
        )
        result = _run(env)
        assert result.status == cr.STATUS_SKIPPED and "종목이 없다" in (result.reason or "")
    assert _receipt(env) == {}, label


# ══════════════════════════════════════════════════════════════════════════════════════
# 다틱 수렴·무동작 하루 (테스트 실효 보강)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_repeated_days_converge_to_the_target_without_oscillating(env):
    """여러 거래일에 걸쳐 현재 비중이 목표로 **단조 수렴**하고 왕복 진동하지 않는다."""
    _write_targets(env["ledger"], "005930", weight=0.04)
    _write_marks(env["state"], {"005930": 1_000.0})

    fracs: list[float] = []
    sides: set[str] = set()
    day = SESSION_NOW
    for _ in range(20):
        result = _run(env, now=day)
        if result.plan is not None and result.plan.proposals:
            fracs.append(result.plan.proposals[0].current_frac)
        sides.update(f.side for f in result.fills)
        day += timedelta(days=1)
        if day.astimezone(KST).weekday() >= 5:
            day += timedelta(days=2)
        _write_marks(env["state"], {"005930": 1_000.0}, now=day)

    assert sides == {cb.SIDE_BUY}, "적립 도중 매도가 섞이면 왕복 진동이다"
    assert fracs == sorted(fracs), "현재 비중이 단조 증가해야 한다"
    assert fracs[-1] > fracs[0]
    assert fracs[-1] <= 0.04 + 1e-6, "목표를 넘겨 사지 않는다"


def test_a_day_with_no_marks_records_nothing_and_stays_retryable(env):
    """마크가 하루 종일 없으면 체결 0·마커 0·원장 무변경(무동작 하루)."""
    write_json(marks_path(env["state"]), {"version": 1, "marks": {}})
    for _ in range(10):
        result = _run(env)
        assert result.fills == () and result.marker_written is False
    assert cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills == ()
    assert cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).status == cb.CORE_BOOK_MISSING


# ══════════════════════════════════════════════════════════════════════════════════════
# KP-3d 검수 수리 — 파티션 강제 · 불가분 트림 · 거버너 fail-closed
# ══════════════════════════════════════════════════════════════════════════════════════

def test_the_executor_is_counterfactual_partition_only(env):
    """live 파티션으로 부르면 거부한다 — 이 원장에 남는 것은 반사실 체결이다."""
    result = _run(env, mode="live")
    assert result.status == cr.STATUS_FAILED
    assert "counterfactual" in (result.reason or "")


def test_indivisible_trim_that_would_gut_the_winner_is_held(env):
    """1주 매도가 목적지(10%)를 과도 하회하면 보류한다 — 못 파는 것보다 승자 절단이 큰 위반이다."""
    _write_targets(env["ledger"], "005930", weight=0.04)
    # 1주 = 자본의 20% → 팔면 core 비중이 20% → 0% (목적지 10% 를 완전히 하회).
    _seed_core(env, qty=1, price=4_000_000.0)
    _write_marks(env["state"], {"005930": 4_000_000.0})

    result = _run(env)

    assert [f for f in result.fills if f.side == cb.SIDE_SELL] == []
    assert cr.SKIP_INDIVISIBLE_TRIM in {s.reason for s in result.skipped}
    # 결정 계열이므로 마커는 쓴다(그날 다시 볼 이유가 없다).
    assert result.marker_written is True


def test_governor_all_axes_unknown_suppresses_buys(env):
    """전 축 UNKNOWN = fail-closed — 자본곡선·지수가 둘 다 없으면 사지 않는다."""
    equity_curve_path(env["learning"], mode=MODE).unlink()   # 낙폭 축 UNKNOWN
    # 지수 캐시도 없다 → 추세 축 UNKNOWN.
    result = _run(env)

    assert result.governor is not None
    assert result.governor.multiplier == 0.0
    assert result.governor.status == pr.GOVERNOR_SUPPRESSED
    assert result.fills == ()
    assert {s.reason for s in result.skipped} == {cr.SKIP_GOVERNOR}


def test_fills_carry_a_deterministic_id(env):
    result = _run(env)
    assert result.fills
    for fill in result.fills:
        assert fill.fill_id == f"{TRADE_DATE}-{fill.symbol}-0"


def test_holiday_calendar_is_injected_all_the_way_into_the_month_end_window(env):
    """KR 휴장 캘린더가 **순수 함수까지** 흘러간다(러너 공급 → 집행기 → plan builder).

    캘린더가 없으면 월말 회피 창이 "마지막 N 평일"이라 공휴일이 말일에 걸릴 때 실제 마지막 거래일과
    하루 이틀 어긋난다. 주입되면 그 근사가 사라지고, plan 의 근사 note 도 붙지 않는다.
    """
    class _AllHoliday:
        def is_open_day(self, yyyymmdd: str) -> bool:
            return False

    # 캘린더가 "오늘도 휴장"이라 하면 세션 게이트가 먼저 막는다(주입이 실제로 소비된다는 증거).
    blocked = _run(env, calendar=_AllHoliday())
    assert blocked.status == cr.STATUS_SKIPPED and "정규장" in (blocked.reason or "")

    class _OpenExceptMonthEnd:
        """8월 마지막 3영업일만 휴장 — 월말 창이 그만큼 앞으로 당겨져야 한다."""

        def is_open_day(self, yyyymmdd: str) -> bool:
            return yyyymmdd not in {"20260827", "20260828", "20260831"}

    plan_with = _run(env, calendar=_OpenExceptMonthEnd()).plan
    assert plan_with is not None
    # 캘린더가 주입되면 "휴장일 미반영" 근사 note 를 달지 않는다(근사가 사라졌으므로).
    assert not any("휴장일" in note and "미반영" in note for note in plan_with.notes)

    _reset_core_ledger(env)
    plan_without = _run(env).plan
    assert plan_without is not None
    assert any(note == pr.MONTH_END_CALENDAR_NOTE for note in plan_without.notes)


def test_month_end_window_shifts_when_holidays_are_known():
    """순수 함수 단위: 말일이 휴장이면 창이 앞선 거래일로 당겨진다(근사 제거의 실효)."""
    from datetime import date as _date

    class _Closed:
        def __init__(self, closed: set[str]) -> None:
            self.closed = closed

        def is_open_day(self, yyyymmdd: str) -> bool:
            return yyyymmdd not in self.closed

    # 2026-08 마지막 3평일 = 27(목)·28(금)·31(월).
    assert pr.last_weekdays_of_month(_date(2026, 8, 4), 3) == (
        _date(2026, 8, 27), _date(2026, 8, 28), _date(2026, 8, 31)
    )
    shifted = pr.last_weekdays_of_month(
        _date(2026, 8, 4), 3, calendar=_Closed({"20260831"})
    )
    assert shifted == (_date(2026, 8, 26), _date(2026, 8, 27), _date(2026, 8, 28))
    assert pr.in_month_end_window(
        _date(2026, 8, 26), trading_days=3, calendar=_Closed({"20260831"})
    ) is True


# ══════════════════════════════════════════════════════════════════════════════════════
# KP-5b 계획 익절 (편입 때 서명한 ExitThesis 의 기계 실행)
# ══════════════════════════════════════════════════════════════════════════════════════

def _thesis(price: float, action: str = pl.EXIT_ACTION_TRIM_TO_HALF) -> pl.ExitThesis:
    return pl.ExitThesis(
        target_price_krw=price,
        target_action=action,
        thesis_note="업황 회복 · 밸류 하단에서 편입",
        invalidation_note="분기 영업이익 적자 전환",
        review_horizon_days=90,
    )


def _reset_target_ledger(env) -> None:
    """목표 스냅샷 + 사건 저널을 함께 지운다(env fixture 가 스냅샷만 써둔 상태에서 출발점 정리).

    둘을 짝으로 다뤄야 하는 이유 = 계획 익절은 **저널↔스냅샷 정합**을 선행 게이트로 보기 때문이다
    (스냅샷만 있는 목표는 '사건 이력 없는 목표' = 복원 불가 GAP 이라 fail-closed).
    """
    for path in (
        portfolio_targets_path(env["ledger"], mode=MODE),
        portfolio_events_path(env["ledger"], mode=MODE),
    ):
        if path.exists():
            path.unlink()


def _commit_target(
    env, symbol: str, *, weight: float = 0.04, thesis: pl.ExitThesis | None = None
) -> pl.PortfolioTargetSet:
    """데스크 워커(``portfolio_admission_jobs._commit``)와 **같은 순서**로 목표 1건을 편입한다.

    TARGET_ADD 저널 append → 목표 스냅샷 save. 실제 편입 경로가 남기는 것과 같은 원장 상태를 만들어야
    계획 익절의 정합 게이트를 그대로 통과한다(스냅샷만 쓰는 fixture 로는 재현되지 않는다).
    """
    current = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    revision = (current.revision if current is not None else 0) + 1
    target = pl.PortfolioTarget(
        symbol=symbol, sleeve="CORE", target_weight_frac=weight,
        admission=_admission(), added_date="2026-08-03",
        reason_codes=("core_accumulation",), exit_thesis=thesis,
    )
    updated = pl.PortfolioTargetSet(
        revision=revision, asof_utc="2026-08-03T00:00:00+00:00", mode=MODE,
        targets=((*current.targets, target) if current is not None else (target,)),
    )
    pl.append_ledger_event(
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_ADD, symbol=symbol, mode=MODE, revision=revision,
            asof_utc="2026-08-03T00:00:00+00:00", reason_codes=("core_accumulation",),
            weight_after_frac=weight, admission=_admission(), sleeve="CORE",
            exit_thesis=thesis,
        ),
        ledger_dir=env["ledger"],
    )
    pl.save_target_set(updated, ledger_dir=env["ledger"])
    return updated


def _seed_core_sell(env, *, symbol: str, qty: int, price: float, date: str) -> None:
    """core 원장에 **매도** 체결을 심는다(회전율 분자 사전 소진용). 보유 재생까지 갱신한다."""
    fill = cb.CoreFill(
        symbol=symbol, side=cb.SIDE_SELL, qty=qty, price_krw=price,
        cost_krw=cb.leg_cost_krw(cb.SIDE_SELL, qty * price),
        asof_utc=f"{date}T05:00:00+00:00", trade_date=date,
        reason="winner_weight_above_trim_trigger", mode=MODE,
    )
    cb.append_core_fill(fill, ledger_dir=env["ledger"])
    cb.save_core_book(
        cb.rebuild_core_book_from_fills(
            cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills, mode=MODE
        ),
        ledger_dir=env["ledger"],
    )


def _plan_env(
    env,
    *,
    symbol: str = "005930",
    qty: int,
    cost: float,
    thesis: pl.ExitThesis,
    mark: float | None,
    weight: float = 0.04,
) -> None:
    """계획 익절 시나리오 한 벌: 목표 원장 리셋 → 계획 있는 편입 → core 보유 → 마크."""
    _reset_target_ledger(env)
    _commit_target(env, symbol, weight=weight, thesis=thesis)
    _seed_core(env, symbol=symbol, qty=qty, price=cost)
    _write_marks(env["state"], {} if mark is None else {symbol: mark})


def test_thesis_trim_sells_half_and_halves_the_target(env):
    """도달 → 보유 절반(홀수 절사) 매도 + 목표비중 절반 + **계획 보존**."""
    _plan_env(env, qty=5, cost=70_000.0, thesis=_thesis(100_000.0), mark=120_000.0)

    result = _run(env)

    assert len(result.thesis_fills) == 1
    fill = result.thesis_fills[0]
    assert fill.side == cb.SIDE_SELL and fill.qty == 2          # 5 // 2 = 2(절사·남는 쪽이 많다)
    assert fill.reason == pl.REASON_THESIS_TARGET_REACHED
    assert fill.price_krw == pytest.approx(cb.apply_slippage(120_000.0, cb.SIDE_SELL), abs=1e-4)
    assert "thesis 도달 익절" in (fill.note or "")
    assert "목표가" in (fill.note or "") and "마크" in (fill.note or "")
    assert fill in result.fills, "체결 전량 축(fills)에도 실린다 — 소비자가 한 축으로 센다"
    assert result.status == cr.STATUS_EXECUTED
    assert result.journal_errors == ()

    book = cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).book
    assert book is not None and book.by_symbol()["005930"].qty == 3

    targets = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    assert targets is not None
    row = targets.by_symbol()["005930"]
    assert row.target_weight_frac == pytest.approx(0.02)
    assert row.exit_thesis is not None and row.exit_thesis.target_price_krw == 100_000.0

    events = pl.load_ledger_events(mode=MODE, ledger_dir=env["ledger"]).events
    retarget = [e for e in events if e.kind == pl.EVENT_TARGET_RETARGET]
    assert len(retarget) == 1
    assert retarget[0].reason_codes == (pl.REASON_THESIS_TARGET_REACHED,)
    assert retarget[0].weight_before_frac == pytest.approx(0.04)
    assert retarget[0].weight_after_frac == pytest.approx(0.02)
    assert retarget[0].exit_thesis is None, "사건에 계획을 싣지 않는 것이 replay 보존 규칙이다"


def test_the_trimmed_symbol_is_not_bought_back_in_the_same_tick(env):
    """익절로 목표를 절반으로 줄인 뒤 남은 언더웨이트를 같은 틱에 되사지 않는다(거래일 심볼 가드).

    좌표: 보유 5주 · 마크 90,000(평단 대비 +28.6% = 타당성 밴드 안이라 매수를 막는 다른 사유가 없다).
    익절 뒤 보유 3주(27만) vs 절반 목표 2%(≈40만) → 밴드(0.5%p) 밖 언더웨이트라 **제안은 생긴다** —
    그것을 막는 것이 심볼 가드다.
    """
    _plan_env(env, qty=5, cost=70_000.0, thesis=_thesis(85_000.0), mark=90_000.0)

    result = _run(env)

    assert {f.side for f in result.fills} == {cb.SIDE_SELL}
    assert result.plan is not None
    assert any(
        p.symbol == "005930" and p.action == pr.ACTION_BUY for p in result.plan.actionable
    ), "되사기 제안 자체는 생겨야 이 가드가 실효를 갖는다"
    assert cr.SKIP_ALREADY_FILLED_TODAY in {s.reason for s in result.skipped}


def test_thesis_full_exit_sells_everything_and_removes_the_target(env):
    _plan_env(
        env, qty=4, cost=70_000.0,
        thesis=_thesis(100_000.0, pl.EXIT_ACTION_FULL_EXIT), mark=120_000.0,
    )

    result = _run(env)

    assert len(result.thesis_fills) == 1 and result.thesis_fills[0].qty == 4
    book = cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).book
    assert book is not None and book.holdings == ()

    targets = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    assert targets is not None and targets.targets == ()

    events = pl.load_ledger_events(mode=MODE, ledger_dir=env["ledger"]).events
    removes = [e for e in events if e.kind == pl.EVENT_TARGET_REMOVE]
    assert len(removes) == 1
    assert removes[0].reason_codes == (pl.REASON_THESIS_TARGET_REACHED,)
    assert removes[0].weight_after_frac == 0.0
    # 목표가 0종목이 되면 그 뒤 리밸런스는 평가 대상이 없다(정상 종료 — 마커는 쓴다).
    assert result.marker_written is True
    assert any("리밸런스 제안은 평가하지 않았다" in note for note in result.notes)


def test_thesis_below_the_target_price_changes_nothing(env):
    _plan_env(env, qty=5, cost=70_000.0, thesis=_thesis(200_000.0), mark=76_000.0)

    result = _run(env)

    assert result.thesis_fills == ()
    assert [f for f in result.fills if f.side == cb.SIDE_SELL] == []
    targets = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    assert targets is not None
    assert targets.by_symbol()["005930"].target_weight_frac == pytest.approx(0.04)
    # 미도달은 skip 레코드를 남기지 않는다(계획을 가진 보유가 매일 지나는 정상 상태).
    assert not {s.reason for s in result.skipped} & {
        cr.SKIP_THESIS_SINGLE_SHARE, cr.SKIP_THESIS_ALREADY_EXECUTED,
        cr.SKIP_THESIS_LEDGER_BLOCKED, cr.SKIP_THESIS_LEDGER_REJECTED,
    }


def test_thesis_without_a_mark_is_deferred_not_guessed(env):
    """마크가 없으면 도달을 판정하지 않는다 — 가격 날조 금지 · 같은 거래일 재시도."""
    _plan_env(env, qty=5, cost=70_000.0, thesis=_thesis(76_000.0), mark=None)

    blocked = _run(env)
    assert blocked.thesis_fills == ()
    assert cr.SKIP_NO_MARK in {s.reason for s in blocked.skipped}
    assert blocked.marker_written is False

    _write_marks(env["state"], {"005930": 77_000.0})
    later = _run(env)
    assert len(later.thesis_fills) == 1


def test_a_single_share_holding_is_not_sold_by_a_half_trim(env):
    """1주 보유의 '절반'은 0주다 — 남은 1주를 파는 것은 계획에 없는 전량 청산이라 보류한다."""
    _plan_env(env, qty=1, cost=70_000.0, thesis=_thesis(75_000.0), mark=76_000.0)

    result = _run(env)

    assert result.thesis_fills == ()
    assert cr.SKIP_THESIS_SINGLE_SHARE in {s.reason for s in result.skipped}
    # 매도가 0 인 것이 요지다(적립 매수는 계획과 무관하게 계속 돌 수 있다).
    assert [f for f in result.fills if f.side == cb.SIDE_SELL] == []
    book = cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).book
    assert book is not None and book.by_symbol()["005930"].qty >= 1
    targets = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    assert targets is not None
    assert targets.by_symbol()["005930"].target_weight_frac == pytest.approx(0.04)
    assert result.marker_written is True, "결정 계열 — 그날 다시 볼 이유가 없다"


def test_a_limit_up_mark_does_not_block_the_planned_exit(env):
    """상한가급 급등(대조축 대비 ±30% 밴드 밖)이어도 계획 도달은 집행된다(설계 판정).

    밴드는 매수·밴드트림의 **수량 산출**을 지키는 장치이고, 계획 익절은 절대 목표가와의 대조라
    같은 밴드를 걸면 정확히 계획대로 도달한 순간에 집행이 막힌다.
    """
    _plan_env(env, qty=4, cost=70_000.0, thesis=_thesis(150_000.0), mark=175_000.0)

    # 같은 마크를 리밸런스 축(대조축 = 평단 70,000)으로 재면 타당성 밴드에 걸린다 — 그 축을
    # 익절 판정에 쓰지 않는다는 것이 이 테스트의 요지다.
    assert cr._implausible(175_000.0, [70_000.0], band=cr.MARK_PLAUSIBILITY_BAND_FRAC)[0] is True

    result = _run(env)

    assert len(result.thesis_fills) == 1 and result.thesis_fills[0].qty == 2
    assert cr.SKIP_IMPLAUSIBLE_MARK not in {s.reason for s in result.skipped}


def test_the_planned_exit_fires_once_per_trading_day(env):
    """마커가 유실돼 같은 거래일에 다시 돌아도 두 번 팔지 않는다(심볼 단위 저널 가드)."""
    _plan_env(env, qty=6, cost=70_000.0, thesis=_thesis(75_000.0), mark=76_000.0)

    first = _run(env)
    assert len(first.thesis_fills) == 1 and first.thesis_fills[0].qty == 3

    cr.done_marker_path(env["markers"], TRADE_DATE).unlink()
    second = _run(env)
    assert second.thesis_fills == ()
    assert cr.SKIP_ALREADY_FILLED_TODAY in {s.reason for s in second.skipped}
    sells = [
        f for f in cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills
        if f.side == cb.SIDE_SELL
    ]
    assert len(sells) == 1


def test_the_same_plan_does_not_fire_again_on_the_next_trading_day(env):
    """계획은 **1회 실행**이다 — 도달 상태가 이어져도 다음 거래일에 또 반토막 내지 않는다."""
    _plan_env(env, qty=6, cost=70_000.0, thesis=_thesis(75_000.0), mark=76_000.0)
    first = _run(env)
    assert len(first.thesis_fills) == 1

    next_day = SESSION_NOW + timedelta(days=1)
    _write_marks(env["state"], {"005930": 76_000.0}, now=next_day)
    second = _run(env, now=next_day)

    assert second.thesis_fills == ()
    assert cr.SKIP_THESIS_ALREADY_EXECUTED in {s.reason for s in second.skipped}
    sells = [
        f for f in cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills
        if f.side == cb.SIDE_SELL
    ]
    assert len(sells) == 1, "같은 계획이 다음 날 또 반토막 내면 승자가 며칠 만에 사라진다"
    targets = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    assert targets is not None
    assert targets.by_symbol()["005930"].target_weight_frac == pytest.approx(0.02)


def test_a_renewed_plan_re_arms_the_exit(env):
    """계획을 갱신하면(새 ExitThesis 를 실은 RETARGET) 다시 무장된다 — 영구 잠금이 아니다."""
    _plan_env(env, qty=8, cost=70_000.0, thesis=_thesis(75_000.0), mark=76_000.0)
    first = _run(env)
    assert len(first.thesis_fills) == 1 and first.thesis_fills[0].qty == 4

    # owner 가 목표를 올리며 새 계획을 서명한다(증액이라 리서치 근거 동봉 = 계약 그대로).
    current = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    assert current is not None
    renewed = _thesis(90_000.0)
    revision = current.revision + 1
    held = current.by_symbol()["005930"]
    pl.append_ledger_event(
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=MODE, revision=revision,
            asof_utc="2026-08-04T00:30:00+00:00", reason_codes=("core_accumulation",),
            weight_before_frac=held.target_weight_frac, weight_after_frac=0.03,
            admission=_admission(), sleeve="CORE", exit_thesis=renewed,
        ),
        ledger_dir=env["ledger"],
    )
    pl.save_target_set(
        pl.PortfolioTargetSet(
            revision=revision, asof_utc="2026-08-04T00:30:00+00:00", mode=MODE,
            targets=(
                pl.PortfolioTarget(
                    symbol="005930", sleeve="CORE", target_weight_frac=0.03,
                    admission=_admission(), added_date=held.added_date,
                    reason_codes=held.reason_codes, exit_thesis=renewed,
                ),
            ),
        ),
        ledger_dir=env["ledger"],
    )

    next_day = SESSION_NOW + timedelta(days=1)
    _write_marks(env["state"], {"005930": 95_000.0}, now=next_day)
    second = _run(env, now=next_day)

    assert len(second.thesis_fills) == 1 and second.thesis_fills[0].qty == 2   # 4 // 2
    targets = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    assert targets is not None
    assert targets.by_symbol()["005930"].target_weight_frac == pytest.approx(0.015)


def test_a_diverged_target_ledger_blocks_the_exit_before_selling(env):
    """목표 원장을 못 믿으면 **팔지도 않는다** — 매도만 하고 목표를 못 고치면 다음 날 되산다."""
    _reset_target_ledger(env)
    _write_targets(env["ledger"], "005930", weight=0.04, thesis=_thesis(75_000.0))  # 저널 이력 없음
    _seed_core(env, qty=5, price=70_000.0)
    _write_marks(env["state"], {"005930": 76_000.0})

    result = _run(env)

    assert result.thesis_fills == ()
    assert cr.SKIP_THESIS_LEDGER_BLOCKED in {s.reason for s in result.skipped}
    assert result.marker_written is False, "원장을 고치면 같은 거래일에 재시도한다"
    assert any("계획 익절 보류" in note for note in result.notes)
    assert [f for f in result.fills if f.side == cb.SIDE_SELL] == [], "팔지 않았다"
    book = cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).book
    assert book is not None and book.by_symbol()["005930"].qty >= 5


def test_a_failed_target_snapshot_save_leaves_a_recoverable_gap(env, monkeypatch):
    """체결 뒤 스냅샷 저장이 실패해도 사건은 저널에 남는다 — 센서가 GAP 으로 띄우고 자가 치유된다."""
    _plan_env(env, qty=6, cost=70_000.0, thesis=_thesis(75_000.0), mark=76_000.0)

    def _boom(*_args, **_kwargs):
        raise pl.PortfolioLedgerError("disk full")

    monkeypatch.setattr(cr, "save_target_set", _boom, raising=True)
    result = _run(env)

    assert len(result.thesis_fills) == 1, "매도는 이미 사실이다(되돌리지 않는다)"
    assert any("목표 스냅샷 저장 실패" in err for err in result.journal_errors)
    assert result.marker_written is False

    verdict = pl.reconcile_targets_with_journal(
        pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]),
        pl.load_ledger_events(mode=MODE, ledger_dir=env["ledger"]),
    )
    assert verdict.status == pl.TARGETS_RECONCILE_GAP

    monkeypatch.undo()
    again = _run(env)
    assert again.thesis_fills == (), "저널 재생 위에서도 같은 날 두 번 팔지 않는다"


def test_a_failed_target_event_append_is_reported_loudly(env, monkeypatch):
    """매도는 났는데 목표 변경을 못 남긴 구간은 기계가 닫지 못한다 — 사유를 크게 남긴다."""
    _plan_env(env, qty=6, cost=70_000.0, thesis=_thesis(75_000.0), mark=76_000.0)

    def _boom(*_args, **_kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(cr, "append_ledger_event", _boom, raising=True)
    result = _run(env)

    assert len(result.thesis_fills) == 1
    assert any(
        "목표 변경" in err and "기록 실패" in err for err in result.journal_errors
    )
    assert result.marker_written is False
    targets = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"]).target_set
    assert targets is not None
    assert targets.by_symbol()["005930"].target_weight_frac == pytest.approx(0.04)


def test_the_planned_exit_is_not_capped_by_the_monthly_turnover_budget(env):
    """회전율 캡(월 3%)은 밴드 리밸런스의 예산이라 계획 익절을 막지 않는다 — **분자에는 계상**된다."""
    _plan_env(env, qty=6, cost=70_000.0, thesis=_thesis(75_000.0), mark=76_000.0)
    # 이번 달에 이미 100만원(자본의 5% > 캡 3%)을 팔았다.
    _seed_core(env, symbol="000660", qty=20, price=200_000.0, date="2026-08-01")
    _seed_core_sell(env, symbol="000660", qty=5, price=200_000.0, date="2026-08-03")

    result = _run(env)

    assert len(result.thesis_fills) == 1, "캡이 계획 실행을 막으면 서명한 계약이 깨진다"
    fills = cb.load_core_fills(mode=MODE, ledger_dir=env["ledger"]).fills
    _bought, sold = cb.monthly_traded_notional_krw(fills, year_month="2026-08")
    thesis_fill = result.thesis_fills[0]
    assert sold == pytest.approx(
        1_000_000.0 + thesis_fill.qty * thesis_fill.price_krw, abs=1.0
    ), "익절 매도가 회전율 분자에 들어간다(이중 기준 금지)"
    assert result.plan is not None
    assert result.plan.month_sold_frac == pytest.approx(sold / BASE_EQUITY, rel=1e-6)
    assert result.plan.month_sold_frac > pr.CORE_MONTHLY_TURNOVER_CAP_FRAC


def test_planned_exit_end_to_end(env):
    """편입(계획) → 도달 1틱 → core book 절반 · 목표 절반 · 저널 사건 → 다음 거래일 재매도 없음."""
    _plan_env(env, qty=10, cost=70_000.0, thesis=_thesis(75_000.0), mark=80_000.0)

    result = _run(env)

    # ① 체결
    assert result.status == cr.STATUS_EXECUTED and len(result.thesis_fills) == 1
    fill = result.thesis_fills[0]
    assert (fill.symbol, fill.side, fill.qty) == ("005930", cb.SIDE_SELL, 5)
    # ② 보유
    book = cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).book
    assert book is not None and book.by_symbol()["005930"].qty == 5
    assert book.realized_net_krw > 0.0, "익절이므로 실현손익이 원장에 남는다"
    # ③ 목표 + 계획 보존(스냅샷·저널 replay 양쪽)
    read = pl.load_target_set(mode=MODE, ledger_dir=env["ledger"])
    assert read.target_set is not None
    assert read.target_set.by_symbol()["005930"].target_weight_frac == pytest.approx(0.02)
    log = pl.load_ledger_events(mode=MODE, ledger_dir=env["ledger"])
    replayed = pl.rebuild_target_set_from_journal(log.events, mode=MODE)
    row = replayed.by_symbol()["005930"]
    assert row.target_weight_frac == pytest.approx(0.02)
    assert row.exit_thesis is not None and row.exit_thesis.target_price_krw == 75_000.0
    assert pl.reconcile_targets_with_journal(read, log).status == pl.TARGETS_RECONCILE_MATCH
    # ④ 익절 대금이 현금으로 돌아와 다음 매수 예산이 된다(별도 배선 0 — 현금 산식이 반영).
    assert any("현금 산식" in note for note in result.notes)
    # ⑤ 다음 거래일: 도달이 이어져도 같은 계획으로 다시 팔지 않는다.
    next_day = SESSION_NOW + timedelta(days=1)
    _write_marks(env["state"], {"005930": 82_000.0}, now=next_day)
    second = _run(env, now=next_day)
    assert second.thesis_fills == ()
    assert cb.load_core_book(mode=MODE, ledger_dir=env["ledger"]).book.by_symbol()[
        "005930"
    ].qty == 5
