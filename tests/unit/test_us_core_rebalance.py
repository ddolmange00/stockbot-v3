"""W7 — 미장 CORE 슬리브 리밸런스 레인(``us_trade/manage/us_core_rebalance.py``) 단위 테스트.

잠그는 계약:
  ① 선별 — 스크린 상위 N 등가중 · 유동성 하한(결측 포함) · 섹터 캡 · 제외 사유 보존
  ② 집행 — 편입/청산/비용/수량 · 월 1회 · 하루 1회 · 결손 재시도 backoff
  ③ 정직 — 마크 없음·스크린 결손·look-ahead·원장 손상은 **행동하지 않고 사유를 남긴다**
  ④ 경계 — 주문 경로 import 0 · 단타/스윙 원장 무접촉 · never raises
"""
from __future__ import annotations

import ast
import json
from pathlib import Path

import pytest

from stockbot.portfolio import us_core_rebalance as lane
from stockbot.portfolio.us_core_rebalance import (
    EXCLUDE_LIQUIDITY_UNKNOWN,
    EXCLUDE_NON_COMMON_EQUITY,
    EXCLUDE_SCREEN_CLOSE_UNKNOWN,
    EXCLUDE_SECTOR_CAP,
    EXCLUDE_THIN_LIQUIDITY,
    SKIP_ALREADY_RAN_TODAY,
    SKIP_ENTRY_HOLD,
    SKIP_LEDGER_UNTRUSTWORTHY,
    SKIP_NO_LIVE_MARK,
    SKIP_OFF_SESSION,
    SKIP_RETRY_BACKOFF,
    SKIP_SCREEN_MISSING,
    SKIP_SCREEN_NOT_BEFORE_FILL,
    STATUS_EXECUTED,
    STATUS_NO_ACTION,
    STATUS_SKIPPED,
    UsCoreParams,
    run_us_core_lane,
    select_us_core_targets,
)
from stockbot.shared.contracts.core_screen import save_core_screen_snapshot
from stockbot.shared.contracts.us_core_book import (
    SIDE_BUY,
    SIDE_SELL,
    load_us_core_book,
    load_us_core_fills,
    load_us_core_status,
)
from stockbot.strategies.us_core_screen import UsScreenInput, build_us_core_screen

_MODE = "counterfactual"
_SCREEN_DATE = "2026-08-31"
_TRADE_DATE = "2026-09-01"
_NOW = "2026-09-01T14:31:00+00:00"


def _screen_input(i: int, *, sector="Technology", mdv=25e6, name=None, close=100.0):
    """복합점수가 i 에 **단조 증가**하도록 전 축을 같은 방향으로 흔든다(랭킹 결정론)."""
    return UsScreenInput(
        symbol=f"S{i:03d}", name=name or f"S{i} Inc Common Stock", exchange="NASDAQ",
        sector=sector,
        market_cap_usd=1e10, earnings_yield=0.02 + i * 0.001,
        book_to_price=0.3 + i * 0.001, gross_profit_to_assets=0.2 + i * 0.001,
        operating_cash_flow_to_assets=0.1 + i * 0.001, momentum_12_1=0.2 + i * 0.001,
        median_dollar_volume_usd=mdv,
        close=close, close_date=_SCREEN_DATE.replace("-", ""),
        fiscal_period_end="20260630", ttm_available=True,
        total_equity_asof="20260630", shares_asof="20260630",
    )


def _snapshot(rows, *, trading_date=_SCREEN_DATE):
    return build_us_core_screen(
        rows, trading_date=trading_date, generated_at_utc=f"{trading_date}T23:00:00+00:00",
        price_asof=trading_date.replace("-", ""), momentum_window=("20250829", "20260803"),
        value_asof="20260831", sector_asof="20260831",
    )


def _write_screen(observe_dir, rows, *, trading_date=_SCREEN_DATE):
    save_core_screen_snapshot(_snapshot(rows, trading_date=trading_date),
                              observe_dir=observe_dir)


def _quotes(prices: dict[str, float]):
    return lambda symbol: prices.get(symbol)


def _run(tmp_path, *, prices, params=None, trading_date=_TRADE_DATE, now=_NOW,
         session_open=True, entry_holds=(), force=False):
    return run_us_core_lane(
        ledger_dir=tmp_path / "ledger", observe_dir=tmp_path / "observe", mode=_MODE,
        trading_date=trading_date, now_iso=now, quote_fn=_quotes(prices),
        # 픽스처 행이 전부 같은 섹터라 캡을 끈다 — 캡 자체는 전용 테스트가 켠 채로 잠근다.
        params=params or UsCoreParams(top_n=3, equity_usd=30_000.0, max_per_sector=0),
        session_open=session_open, entry_holds=entry_holds, force=force,
    )


# ── ① 선별 ──────────────────────────────────────────────────────────────────────────
def test_selection_takes_top_n_equal_weight_in_screen_order():
    snapshot = _snapshot([_screen_input(i) for i in range(20)])
    selection = select_us_core_targets(snapshot, UsCoreParams(top_n=3, max_per_sector=0))
    assert selection.symbols() == tuple(row.symbol for row in snapshot.rows[:3])
    assert [t.rank for t in selection.targets] == [1, 2, 3]
    assert [t.target_frac for t in selection.targets] == [pytest.approx(1 / 3)] * 3
    assert selection.screen_trading_date == _SCREEN_DATE


def test_selection_excludes_thin_and_unknown_liquidity_with_reasons():
    rows = [_screen_input(i) for i in range(10)]
    rows[9] = _screen_input(9, mdv=1e6)          # 하한 미달(최상위 점수)
    rows[8] = _screen_input(8, mdv=None)         # 미상 — 통과로 강등하지 않는다
    snapshot = _snapshot(rows)
    selection = select_us_core_targets(
        snapshot, UsCoreParams(top_n=2, max_per_sector=0, min_dollar_volume_usd=10e6),
    )
    assert dict(selection.excluded) == {
        "S009": EXCLUDE_THIN_LIQUIDITY, "S008": EXCLUDE_LIQUIDITY_UNKNOWN,
    }
    assert selection.symbols() == ("S007", "S006")


def test_selection_applies_the_sector_cap_and_keeps_the_reason():
    # 섹터 percentile 최소 표본(UsCoreScreenParams.min_sector_group=10) 때문에 섹터당 10행이 필요하다
    # — 그보다 작은 단면은 스크린 자체가 전 행을 랭킹에서 뺀다(테스트가 캡이 아닌 결측을 볼 위험).
    rows = [
        _screen_input(i, sector="Technology" if i >= 10 else "Health Care") for i in range(20)
    ]
    snapshot = _snapshot(rows)
    # 슬롯(5) > 캡 총량(2 섹터 × 2) 이라 캡이 반드시 문다. 개별 심볼 순서는 고정하지 않는다 —
    # 스크린 percentile 이 **섹터 내** 기준이라 각 섹터 1위가 동점(100)이고, 그 tie 순서는 이
    # 레인의 계약이 아니다(잠글 것은 "한 섹터가 캡을 넘지 못한다"는 사실이다).
    selection = select_us_core_targets(snapshot, UsCoreParams(top_n=5, max_per_sector=2))
    counts: dict[str, int] = {}
    for target in selection.targets:
        counts[target.sector] = counts.get(target.sector, 0) + 1
    assert counts == {"Technology": 2, "Health Care": 2}
    assert len(selection.targets) == 4 < 5          # 캡 때문에 슬롯을 다 못 채운다
    capped = [sym for sym, reason in selection.excluded if reason == EXCLUDE_SECTOR_CAP]
    assert capped and set(capped) <= {row.symbol for row in snapshot.rows}
    assert set(capped).isdisjoint(selection.symbols())   # 제외분이 목표에 다시 들어오지 않는다

    # 캡 0 = 해제 — 같은 단면에서 슬롯이 전부 찬다(캡이 원인이었음을 증명).
    uncapped = select_us_core_targets(snapshot, UsCoreParams(top_n=5, max_per_sector=0))
    assert len(uncapped.targets) == 5 and not uncapped.excluded


def test_selection_refuses_non_common_equity_listings():
    """실측 결함(2026-09-04 스냅샷): 상위 10 중 2 슬롯이 Alphabet **의무전환 우선주 예탁증서**였다.

    보통주 지분 팩터(E/P·B/P·GP/A)로 매긴 순위를 그 청구권 구조가 다른 증권에 그대로 적용해 담으면,
    같은 발행사의 펀더멘털을 엉뚱한 증권에 붙여 사는 것이다. 스크린 순위는 forward 계약 동결이라
    건드리지 않고(관측 계층) **편입 자격은 레인에서** 판정한다.
    """
    rows = [_screen_input(i) for i in range(12)]
    rows[11] = _screen_input(
        11,
        name="Alphabet Inc. - Depositary Shares representing a 1/20th Interest in a Share of "
             "Series B Mandatory Convertible Preferred Stock",
    )
    rows[10] = _screen_input(10, close=None)     # 실측: PBI·UAN·CQP 가 close=None 로 상위 등재
    snapshot = _snapshot(rows)
    selection = select_us_core_targets(snapshot, UsCoreParams(top_n=2, max_per_sector=0))

    excluded = dict(selection.excluded)
    assert excluded["S011"] == EXCLUDE_NON_COMMON_EQUITY
    assert excluded["S010"] == EXCLUDE_SCREEN_CLOSE_UNKNOWN
    assert selection.symbols() == ("S009", "S008")
    # 보통주 ADR 은 죽이지 않는다(오탐 비용이 큰 토큰은 쓰지 않았다는 증명).
    adr = [_screen_input(i) for i in range(12)]
    adr[11] = _screen_input(
        11, name="VALE S.A.  American Depositary Shares Each Representing one common share",
    )
    keep = select_us_core_targets(_snapshot(adr), UsCoreParams(top_n=1, max_per_sector=0))
    assert keep.symbols() == ("S011",) and not keep.excluded


def test_selection_refuses_a_kr_snapshot():
    from stockbot.shared.contracts import core_screen as cs

    kr = cs.CoreScreenSnapshot(
        market=cs.MARKET_KR, trading_date=_SCREEN_DATE, generated_at_utc=_NOW,
        price_asof="20260831", value_asof="20260831", sector_asof="20260831",
        momentum_window=("20250829", "20260803"),
        weights=dict.fromkeys(cs.families_for_market(cs.MARKET_KR), 0.25),
        missing_design_axes=(), universe_count=0, top_n=0,
    )
    with pytest.raises(ValueError, match="US snapshot"):
        select_us_core_targets(kr, UsCoreParams())


# ── ② 집행 ──────────────────────────────────────────────────────────────────────────
def test_first_rebalance_buys_equal_weight_and_writes_the_ledger(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    prices = {"S009": 100.0, "S008": 200.0, "S007": 50.0}

    result = _run(tmp_path, prices=prices)

    assert result.status == STATUS_EXECUTED
    assert result.rebalance_due and result.rebalance_completed
    assert result.targets == ("S009", "S008", "S007")
    log = load_us_core_fills(mode=_MODE, ledger_dir=tmp_path / "ledger")
    assert log.trustworthy and len(log.fills) == 3
    fill = next(f for f in log.fills if f.symbol == "S009")
    # 목표 명목 10,000 ÷ (100 × 슬리피지) → 99 주 · 체결가는 관측가보다 **불리**
    assert fill.side == SIDE_BUY and fill.qty == 99
    assert fill.price_usd > 100.0
    assert fill.cost_usd > 0.0
    assert fill.screen_asof == _SCREEN_DATE and fill.trade_date == _TRADE_DATE
    assert fill.screen_rank == 1 and fill.target_frac == pytest.approx(1 / 3)
    assert fill.fill_id == f"{_TRADE_DATE}-S009-0"
    book = load_us_core_book(mode=_MODE, ledger_dir=tmp_path / "ledger")
    assert book.book is not None and len(book.book.holdings) == 3
    status = load_us_core_status(mode=_MODE, ledger_dir=tmp_path / "ledger")
    assert status.last_rebalance_month == "2026-09" and status.last_status == STATUS_EXECUTED
    assert status.payload["authority"] == "SHADOW_COUNTERFACTUAL"


def test_second_run_same_day_is_skipped_and_same_month_does_not_rebalance(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    prices = {"S009": 100.0, "S008": 200.0, "S007": 50.0}
    _run(tmp_path, prices=prices)

    same_day = _run(tmp_path, prices=prices)
    assert same_day.status == STATUS_SKIPPED and same_day.reason == SKIP_ALREADY_RAN_TODAY

    later = _run(tmp_path, prices=prices, trading_date="2026-09-15",
                 now="2026-09-15T14:31:00+00:00")
    assert later.status == STATUS_NO_ACTION and later.rebalance_due is False
    assert len(load_us_core_fills(mode=_MODE, ledger_dir=tmp_path / "ledger").fills) == 3


def test_next_month_liquidates_screen_dropouts_and_buys_the_new_entrants(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0})

    # 다음 달 스크린에서 S009 가 사라지고 S006 이 들어온다.
    rows = [_screen_input(i) for i in range(10)]
    rows[9] = _screen_input(9, mdv=1e6)          # 유동성 하한 미달 → 탈락
    _write_screen(tmp_path / "observe", rows, trading_date="2026-09-30")

    result = _run(tmp_path, prices={"S009": 130.0, "S008": 200.0, "S007": 50.0, "S006": 40.0},
                  trading_date="2026-10-01", now="2026-10-01T14:31:00+00:00")

    assert result.status == STATUS_EXECUTED and result.rebalance_completed
    fills = load_us_core_fills(mode=_MODE, ledger_dir=tmp_path / "ledger").fills
    sells = [f for f in fills if f.side == SIDE_SELL]
    assert [f.symbol for f in sells] == ["S009"]
    assert sells[0].reason == lane.REASON_SCREEN_DROPOUT
    assert sells[0].qty == 99 and sells[0].price_usd < 130.0     # 전량 · 매도 슬리피지
    assert {f.symbol for f in fills if f.side == SIDE_BUY} == {"S009", "S008", "S007", "S006"}
    book = load_us_core_book(mode=_MODE, ledger_dir=tmp_path / "ledger").book
    assert {h.symbol for h in book.holdings} == {"S008", "S007", "S006"}
    assert book.realized_net_usd > 0.0                            # 130 매도 > 100 매수


def test_holding_a_target_again_does_not_re_buy(tmp_path):
    """v1 규약: 목표에 있고 이미 보유면 아무것도 하지 않는다(드리프트 리밸런싱 없음)."""
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0})
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)],
                  trading_date="2026-09-30")

    result = _run(tmp_path, prices={"S009": 300.0, "S008": 200.0, "S007": 50.0},
                  trading_date="2026-10-01", now="2026-10-01T14:31:00+00:00")

    assert result.status == STATUS_NO_ACTION and result.rebalance_completed
    assert len(load_us_core_fills(mode=_MODE, ledger_dir=tmp_path / "ledger").fills) == 3


def test_budget_guard_blocks_buying_with_money_the_bucket_does_not_have(tmp_path):
    """청산이 보류된 채 신규가 들어오면 취득원가 합이 자본을 넘는다 — 없는 돈으로 담지 않는다.

    신규 편입만으로는 발화하지 않는다(정수 내림이라 Σ 목표명목 ≤ 자본). 실제 발화 조건은 이
    시나리오다: 탈락 종목의 마크가 없어 매도가 보류됐는데 같은 달에 신규 편입이 들어오는 달.
    """
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0})   # 자본 30k 소진

    rows = [_screen_input(i) for i in range(10)]
    rows[9] = _screen_input(9, mdv=1e6)              # S009 탈락 → 청산 대상
    _write_screen(tmp_path / "observe", rows, trading_date="2026-09-30")

    # S009 마크 없음 → 매도 보류 · S006 은 신규 편입 시도
    result = _run(tmp_path, prices={"S008": 200.0, "S007": 50.0, "S006": 40.0},
                  trading_date="2026-10-01", now="2026-10-01T14:31:00+00:00")

    reasons = dict(result.skipped)
    assert reasons["S009"] == SKIP_NO_LIVE_MARK
    assert reasons["S006"] == lane.SKIP_BUDGET_EXHAUSTED
    assert result.rebalance_completed is False       # 예산 결손은 재시도 대상(달을 넘기지 않는다)
    assert {f.symbol for f in load_us_core_fills(
        mode=_MODE, ledger_dir=tmp_path / "ledger").fills} == {"S009", "S008", "S007"}


def test_a_target_priced_above_the_slot_is_skipped_not_rounded_up(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    result = _run(tmp_path, prices={"S009": 20_000.0, "S008": 200.0, "S007": 50.0})
    assert dict(result.skipped)["S009"] == lane.SKIP_BELOW_ONE_SHARE
    assert {f.symbol for f in load_us_core_fills(
        mode=_MODE, ledger_dir=tmp_path / "ledger").fills} == {"S008", "S007"}


# ── ③ 정직(행동하지 않고 사유를 남긴다) ────────────────────────────────────────────────
def test_off_session_writes_nothing_at_all(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    result = _run(tmp_path, prices={"S009": 100.0}, session_open=False)
    assert result.status == STATUS_SKIPPED and result.reason == SKIP_OFF_SESSION
    assert not (tmp_path / "ledger").exists()        # 관측 없는 실행은 영수증도 남기지 않는다


def test_missing_screen_holds_the_whole_rebalance(tmp_path):
    """스크린이 없으면 아무것도 담지 않는다 — 그리고 **가동한 적 없는 레인은 원장을 만들지 않는다**.

    상태 없음을 관측 파일로 바꾸면 "레인 미가동"과 "돌았는데 소스가 없다"가 파일 존재로 구분되지
    않고, 스크린 생산자가 켜지기 전 세션마다 빈 영수증이 쌓인다. 사실은 결과·로그에 남는다.
    """
    result = _run(tmp_path, prices={"S009": 100.0})
    assert result.status == STATUS_SKIPPED and result.reason == SKIP_SCREEN_MISSING
    assert result.rebalance_due is True and result.rebalance_completed is False
    assert not (tmp_path / "ledger").exists()

    # 이미 가동한 레인(보유가 있다)에서 스크린이 사라지면 그것은 **관측할 사건**이라 영수증에 남는다.
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0})
    for snapshot in (tmp_path / "observe" / "core_screen").glob("US_*.json"):
        snapshot.unlink()

    later = _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0},
                 trading_date="2026-10-01", now="2026-10-01T14:31:00+00:00")
    assert later.status == STATUS_NO_ACTION
    assert dict(later.skipped) == {"*": SKIP_SCREEN_MISSING}
    assert later.rebalance_completed is False
    assert load_us_core_status(
        mode=_MODE, ledger_dir=tmp_path / "ledger").last_status == STATUS_NO_ACTION


def test_screen_dated_on_the_trade_date_is_look_ahead_and_holds(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)],
                  trading_date=_TRADE_DATE)
    result = _run(tmp_path, prices={"S009": 100.0})
    assert dict(result.skipped) == {"*": SKIP_SCREEN_NOT_BEFORE_FILL}
    assert load_us_core_fills(mode=_MODE, ledger_dir=tmp_path / "ledger").fills == ()


def test_a_symbol_without_a_live_mark_is_skipped_and_the_month_retries(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    result = _run(tmp_path, prices={"S009": 100.0, "S008": 200.0})    # S007 마크 없음

    assert dict(result.skipped)["S007"] == SKIP_NO_LIVE_MARK
    assert result.rebalance_completed is False       # 결손이 있는 달은 완료로 각인하지 않는다
    status = load_us_core_status(mode=_MODE, ledger_dir=tmp_path / "ledger")
    assert status.last_rebalance_month is None

    # 다음 날 마크가 살아나면 같은 달 안에서 나머지를 담는다.
    done = _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0},
                trading_date="2026-09-02", now="2026-09-02T14:31:00+00:00")
    assert done.status == STATUS_EXECUTED and done.rebalance_completed
    assert {f.symbol for f in load_us_core_fills(
        mode=_MODE, ledger_dir=tmp_path / "ledger").fills} == {"S009", "S008", "S007"}


def test_entry_holds_block_buys_but_never_block_liquidations(tmp_path):
    """EXIT-always 방향: 진입 게이트(kill 등)가 보유 정리를 막지 않는다."""
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0})
    rows = [_screen_input(i) for i in range(10)]
    rows[9] = _screen_input(9, mdv=1e6)              # S009 탈락 → 청산 대상
    _write_screen(tmp_path / "observe", rows, trading_date="2026-09-30")

    result = _run(tmp_path, prices={"S009": 130.0, "S008": 200.0, "S007": 50.0, "S006": 40.0},
                  trading_date="2026-10-01", now="2026-10-01T14:31:00+00:00",
                  entry_holds=("kill_switch_active",))

    sells = [f for f in load_us_core_fills(mode=_MODE, ledger_dir=tmp_path / "ledger").fills
             if f.side == SIDE_SELL]
    assert [f.symbol for f in sells] == ["S009"]     # 청산은 집행됐다
    assert dict(result.skipped)["S006"].startswith(SKIP_ENTRY_HOLD)
    assert "kill_switch_active" in dict(result.skipped)["S006"]
    assert result.rebalance_completed is False       # 보류된 매수는 다음 시도에서 재평가


def test_a_broken_journal_stops_execution_instead_of_partial_replay(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    path = tmp_path / "ledger" / _MODE / "us_core_fills.jsonl"
    path.parent.mkdir(parents=True)
    path.write_text('{"broken"\n{"also": "broken"}\n', encoding="utf-8")

    result = _run(tmp_path, prices={"S009": 100.0})
    assert result.status == STATUS_SKIPPED and result.reason == SKIP_LEDGER_UNTRUSTWORTHY
    assert result.error and "손상" in result.error


def test_a_snapshot_ahead_of_the_journal_is_not_auto_replayed(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    book_path = tmp_path / "ledger" / _MODE / "us_core_book.json"
    book_path.parent.mkdir(parents=True)
    book_path.write_text(json.dumps({
        "schema": "us_core_book.v1", "mode": _MODE, "asof_utc": _NOW, "fill_count": 5,
        "holdings": [], "realized_net_usd": 0.0,
    }), encoding="utf-8")

    result = _run(tmp_path, prices={"S009": 100.0})
    assert result.reason == lane.SKIP_BOOK_UNREADABLE
    assert "저널" in result.error


def test_retry_backoff_bounds_the_quote_budget_on_a_deficient_day(tmp_path):
    """결손 재시도는 정당하지만 10초 틱마다 폴하면 레인 1회 예산이 세션 전체로 번진다."""
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    first = _run(tmp_path, prices={"S009": 100.0})       # 마크 결손 → 미완의 리밸런스
    assert first.rebalance_completed is False

    soon = _run(tmp_path, prices={"S009": 100.0}, now="2026-09-01T14:36:00+00:00")
    assert soon.status == STATUS_SKIPPED and soon.reason == SKIP_RETRY_BACKOFF

    later = _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0},
                 now="2026-09-01T15:31:00+00:00")
    assert later.status == STATUS_EXECUTED and later.rebalance_completed


def test_the_lane_never_raises_into_the_runner_thread(tmp_path):
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])

    def _boom(_symbol):
        raise RuntimeError("quote provider exploded")

    result = run_us_core_lane(
        ledger_dir=tmp_path / "ledger", observe_dir=tmp_path / "observe", mode=_MODE,
        trading_date=_TRADE_DATE, now_iso=_NOW, quote_fn=_boom,
        params=UsCoreParams(top_n=3), session_open=True,
    )
    assert result.status == lane.STATUS_FAILED
    assert "RuntimeError" in result.error


# ── ④ 경계 ──────────────────────────────────────────────────────────────────────────
def test_params_read_env_and_fail_loud_on_a_typo():
    params = UsCoreParams.from_settings({
        "US_CORE_TOP_N": "5", "US_CORE_EQUITY_USD": "50000",
        "US_CORE_MAX_PER_SECTOR": "", "US_CORE_MIN_DOLLAR_VOLUME_USD": None,
    })
    assert params.top_n == 5 and params.equity_usd == 50_000.0
    assert params.max_per_sector == lane.DEFAULT_US_CORE_MAX_PER_SECTOR
    assert params.min_dollar_volume_usd == lane.DEFAULT_US_CORE_MIN_DOLLAR_VOLUME_USD
    assert params.target_frac == pytest.approx(0.2)
    assert params.target_notional_usd == pytest.approx(10_000.0)
    with pytest.raises(ValueError, match="US_CORE_TOP_N"):
        UsCoreParams.from_settings({"US_CORE_TOP_N": "ten"})


def test_lane_imports_no_order_path():
    """실주문 0 의 기계 증명: 레인은 집행(execute)·주문 클라이언트를 import 하지 않는다."""
    src = Path(lane.__file__)
    tree = ast.parse(src.read_text(encoding="utf-8"), filename=str(src))
    mods: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            mods += [a.name for a in node.names]
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            mods.append(node.module)
            mods += [f"{node.module}.{a.name}" for a in node.names]
    forbidden = [
        m for m in mods
        if m.startswith(("stockbot.execution", "stockbot.risk"))
        or "order" in m.lower() or "kis" in m.lower()
    ]
    assert not forbidden, forbidden
    # 단타/스윙 장부와도 무접촉이어야 두 버킷의 자본·회계가 분리된 채로 남는다.
    assert not [m for m in mods if "us_shadow_book" in m]


def test_the_lane_never_touches_the_shadow_ledger(tmp_path):
    """CORE 집행이 단타/스윙 원장 바이트를 건드리지 않는다(같은 파티션·다른 장부)."""
    shadow = tmp_path / "ledger" / _MODE / "trade_events-2026-09-01.jsonl"
    shadow.parent.mkdir(parents=True)
    shadow.write_text('{"event_type": "ENTRY_SNAPSHOT"}\n', encoding="utf-8")
    shadow_book = tmp_path / "state" / "us_shadow_book.json"
    shadow_book.parent.mkdir(parents=True)
    shadow_book.write_text('{"schema_version": "us_shadow_book.v1"}', encoding="utf-8")
    before = (shadow.read_bytes(), shadow_book.read_bytes())

    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    result = _run(tmp_path, prices={"S009": 100.0, "S008": 200.0, "S007": 50.0})

    assert result.status == STATUS_EXECUTED
    assert (shadow.read_bytes(), shadow_book.read_bytes()) == before


# ── ⑤ 러너 배선(us_shadow_runner) ────────────────────────────────────────────────────
def test_runner_tick_runs_the_core_lane_without_touching_the_order_path(tmp_path):
    """러너 틱이 CORE 레인을 실제로 돌리고, 그 실행이 주문 경로를 한 번도 부르지 않는다.

    스텁 클라이언트는 시세 ``query`` 만 응답한다 — 주문 메서드 호출이 있으면 AttributeError 로
    즉시 터진다(실주문 0 의 런타임 증명). 단타/스윙 book 은 후보 파일이 없어 계획 0 인 상태라
    CORE 레인만 사건을 만든다.
    """
    from datetime import UTC, datetime

    from stockbot.app.us_shadow_runner import run_tick
    from stockbot.execution.us_shadow_book import UsShadowBook, us_manage_params
    from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
    from stockbot.position.models import ManageParams
    from stockbot.shared.utils.env_loader import Settings

    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])

    class _QuoteStub:
        """시세만 답한다. 주문 관련 속성은 **존재하지 않는다**(호출 시 AttributeError)."""

        def __init__(self) -> None:
            self.symbols: list[str] = []

        def query(self, *, tr_id, path, params):
            self.symbols.append(params.get("SYMB"))
            return {"rt_cd": "0", "output": {
                "rsym": "DNASX", "zdiv": "4", "base": "100", "pvol": "1",
                "last": "100.00", "sign": "2", "diff": "0", "rate": "0",
                "tvol": "1", "tamt": "1", "ordy": "",
            }}

    settings = Settings({
        "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "US_DATA_LEDGER_DIR": str(tmp_path / "ledger"),
        "US_CORE_TOP_N": "3",
        "US_CORE_EQUITY_USD": "30000",
        "US_CORE_MAX_PER_SECTOR": "0",
        # 실 저장소 유출 차단(진입 게이트가 읽는 KR state 캐시).
        "DATA_STATE_DIR": str(tmp_path / "kr-state"),
    }, source="<test>")
    book = UsShadowBook(
        tmp_path / "state" / "us_shadow_book.json",
        manage_params=us_manage_params(ManageParams()),
    )
    client = _QuoteStub()

    # 2026-09-01(화) 15:00 ET = 19:00 UTC → REGULAR
    summary = run_tick(
        client, UsTradingCalendar(), book, settings,
        now=datetime(2026, 9, 1, 19, 0, tzinfo=UTC),
        # 단일 장부 NAV 의 USD/KRW seam — 미주입이면 실 판독기가 Yahoo 를 때린다(네트워크 0 규율).
        fx_quote=lambda _now: (1350.0, "2026-09-01T18:00:00+00:00"),
    )

    core = summary["core"]
    assert core["status"] == STATUS_EXECUTED
    assert len(core["fills"]) == 3 and core["targets"] == ["S009", "S008", "S007"]
    assert core["error"] is None
    fills = load_us_core_fills(mode=_MODE, ledger_dir=tmp_path / "ledger").fills
    assert {f.symbol for f in fills} == {"S009", "S008", "S007"}
    assert all(f.side == SIDE_BUY and f.mode == _MODE for f in fills)
    # CORE 레인의 폴은 목표 심볼에만 쓰인다(단타 레인은 계획 0 이라 폴 대상이 없다).
    assert set(client.symbols) == {"S009", "S008", "S007"}
    # 단타/스윙 book 은 사건 0 — 두 레인이 서로의 원장을 건드리지 않는다.
    assert summary["registered"] == 0 and summary["fills"] == [] and not book.positions


def test_runner_tick_holds_the_core_lane_on_an_env_typo(tmp_path):
    """env 오설정은 틱을 죽이지 않고 **CORE 레인만** 보류한다(계획 게이트와 같은 fail-safe 방향)."""
    from datetime import UTC, datetime

    from stockbot.app.us_shadow_runner import run_tick
    from stockbot.execution.us_shadow_book import UsShadowBook, us_manage_params
    from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
    from stockbot.position.models import ManageParams
    from stockbot.shared.utils.env_loader import Settings

    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])

    class _NeverCalled:
        def query(self, **_kwargs):
            raise AssertionError("보류된 레인은 시세를 폴링하지 않는다")

    settings = Settings({
        "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "US_DATA_LEDGER_DIR": str(tmp_path / "ledger"),
        "US_CORE_TOP_N": "세 개",
        "DATA_STATE_DIR": str(tmp_path / "kr-state"),
    }, source="<test>")
    book = UsShadowBook(
        tmp_path / "state" / "us_shadow_book.json",
        manage_params=us_manage_params(ManageParams()),
    )

    summary = run_tick(
        _NeverCalled(), UsTradingCalendar(), book, settings,
        now=datetime(2026, 9, 1, 19, 0, tzinfo=UTC),
        fx_quote=lambda _now: (1350.0, "2026-09-01T18:00:00+00:00"),
    )

    assert summary["core"]["status"] == STATUS_SKIPPED
    assert summary["core"]["reason"] == lane.SKIP_PARAMS_ENV_INVALID
    assert "US_CORE_TOP_N" in summary["core"]["error"]
    assert not (tmp_path / "ledger").exists()          # 보류는 원장을 만들지 않는다
    assert summary["entry_gate"]["new_entries_allowed"] is True   # 틱의 나머지는 정상


# ══════════ U4: 저널 손상 영구 정지가 어떤 표면에도 안 뜨던 결함 (safety-auditor) ══════════
# ``trustworthy=False`` → SKIP_LEDGER_UNTRUSTWORTHY 는 fail-closed 로 옳지만, 그 정지는 **사람이
# 저널을 고치기 전까지 영구**다. 그런데 status=SKIPPED·skipped=[] 라 러너 stdout 조각의 어느
# 갈래에도 안 걸려 요약 줄에 흔적이 0 이었다 — CORE 레인이 조용히 죽은 채로 남는다.
# 계약: 영수증에 alert 블록(사유·마지막 신뢰 fill_id·복구 절차) + CRITICAL 로그 + 러너 조각 승격.
# 자가 복구는 하지 않는다(잘린 저널을 봇이 고치면 그게 원장 날조다).


def _crash_tail_journal(tmp_path) -> Path:
    """append 중 프로세스 사망 재현: 온전한 체결 1건 뒤 개행 없이 잘린 마지막 줄."""
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    path = tmp_path / "ledger" / _MODE / "us_core_fills.jsonl"
    path.parent.mkdir(parents=True)
    good = {
        "schema": "us_core_fill.v1",
        "symbol": "S000", "side": "BUY", "qty": 10, "price_usd": 100.0,
        "cost_usd": 0.0, "asof_utc": "2026-08-03T13:31:00+00:00",
        "trade_date": "2026-08-03", "reason": "rebalance_buy", "mode": _MODE,
        "screen_asof": "2026-07-31", "screen_rank": 1, "fill_id": "2026-08-03-S000-0",
    }
    path.write_text(json.dumps(good) + "\n" + '{"symbol": "S001", "side": "B',
                    encoding="utf-8")
    return path


def test_untrustworthy_journal_raises_an_operator_alert_in_the_receipt(tmp_path):
    """정지가 영수증의 alert 블록으로 뜬다 — 사유·마지막 신뢰 체결·복구 절차가 한 자리에."""
    journal = _crash_tail_journal(tmp_path)
    result = _run(tmp_path, prices={"S000": 100.0})

    assert result.status == STATUS_SKIPPED and result.reason == SKIP_LEDGER_UNTRUSTWORTHY
    alert = result.alert
    assert alert is not None, "영구 정지인데 어떤 알림 축도 없다(조용한 죽음)"
    assert alert["kind"] == lane.CORE_ALERT_LEDGER_UNTRUSTWORTHY
    assert alert["reason"] == SKIP_LEDGER_UNTRUSTWORTHY
    assert alert["last_trusted_fill_id"] == "2026-08-03-S000-0"
    assert alert["trusted_fill_count"] == 1
    assert alert["malformed"] == 1
    assert alert["self_healing"] is False
    assert alert["recovery"] == lane.CORE_ALERT_RECOVERY
    assert alert["journal_path"] == str(journal)

    receipt = json.loads(
        (tmp_path / "ledger" / _MODE / "us_core_status.json").read_text(encoding="utf-8")
    )
    assert receipt["alert"] == alert, "영수증과 레인 결과의 사실이 갈라졌다"


def test_untrustworthy_journal_alert_reaches_the_runner_summary(tmp_path):
    """러너 tick 요약(=stdout 조각의 소스)에도 같은 alert 가 실린다."""
    _crash_tail_journal(tmp_path)
    summary = _run(tmp_path, prices={"S000": 100.0}).to_summary()
    assert summary["alert"]["kind"] == lane.CORE_ALERT_LEDGER_UNTRUSTWORTHY
    # 구판이 이 정지를 놓친 이유를 그대로 못박는다: 아래 두 갈래로는 절대 안 걸린다.
    assert summary["skipped"] == [] and summary["status"] != "FAILED"


def test_untrustworthy_journal_logs_critical(tmp_path, caplog):
    """로그 축에도 CRITICAL 로 뜬다(표면이 하나 죽어도 다른 하나가 남는다)."""
    import logging

    _crash_tail_journal(tmp_path)
    with caplog.at_level(logging.CRITICAL, logger="stockbot.portfolio.us_core_rebalance"):
        _run(tmp_path, prices={"S000": 100.0})
    assert any(
        "us_core_lane_halted_ledger_untrustworthy" in r.getMessage()
        for r in caplog.records
    )


def test_a_healthy_lane_carries_no_alert(tmp_path):
    """대조군: 정상 실행은 alert=None(빈 알림을 만들지 않는다 — 경보 피로 금지)."""
    _write_screen(tmp_path / "observe", [_screen_input(i) for i in range(10)])
    result = _run(tmp_path, prices={f"S00{i}": 100.0 for i in range(3)})
    assert result.alert is None
    assert result.to_summary()["alert"] is None
    receipt = json.loads(
        (tmp_path / "ledger" / _MODE / "us_core_status.json").read_text(encoding="utf-8")
    )
    assert receipt["alert"] is None


def test_the_lane_does_not_self_heal_the_broken_journal(tmp_path):
    """잘린 저널을 봇이 고치지 않는다(원장 날조 금지) — 파일 바이트 불변 + 정지 유지."""
    journal = _crash_tail_journal(tmp_path)
    before = journal.read_bytes()
    _run(tmp_path, prices={"S000": 100.0})
    assert journal.read_bytes() == before
    again = _run(tmp_path, prices={"S000": 100.0}, now="2026-09-01T15:31:00+00:00")
    assert again.reason == SKIP_LEDGER_UNTRUSTWORTHY
