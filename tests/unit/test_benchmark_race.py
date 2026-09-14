"""벤치마크 레이스 축(trade/observe/providers/benchmark_race.py) 계약 테스트 — 네트워크 0.

Yahoo 일봉 파싱은 **실조회 fixture**(``tests/fixtures/yahoo_chart_1d_brk_b.json`` — 2026-08-02
``GET query1.finance.yahoo.com/v8/finance/chart/BRK-B?interval=1d&range=1y`` 원문 그대로)로 잠근다.
합성 payload 만 쓰면 파서가 "우리가 상상한 응답"만 통과하고 실제 응답에서 깨진다.

잠그는 계약:
  · 실응답 파싱(수정종가 우선·거래소 로컬 거래일 환산·마지막 값 = meta 현재가)
  · 신원 guard(심볼/granularity 불일치 응답 폐기 — HTTP 200 은 진위 증거가 아니다)
  · **원화 환산**(KP-4.1): 미장 축 = 종가 × 당일 USD/KRW · 결손은 직전 환율(forward-fill, 미래값
    금지) · 환율 미확보면 basis 를 ``US_CLOSE_USD_UNCONVERTED`` 로 강등하고 사유를 싣는다 ·
    KR 지수 축은 환산 대상이 아니다(이미 원화)
  · 정규화(공통 앵커 100 · 앵커일 휴장 시 직전 거래일 · 앵커 밖 시리즈는 anchored=False)
  · 앵커 선정(짧은 표본이 공통 창을 끌어내리지 않는다)
  · 다운샘플(주 1포인트 · 첫·끝 보존 · 짧은 시리즈 원본 유지)
  · 봇 실현 자본곡선(net 완전성 게이트·청산일 결손 제외·표본 사유)
  · 축별 실패 격리(Yahoo 전축 실패에도 KR 지수·봇 축이 산다 · 마지막 포착값 유지)
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.analysis import benchmark_race as br
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeSide,
)
from stockbot.shared.quant.trade_attribution import PnlAttribution

_FIXTURE = Path(__file__).resolve().parents[1] / "fixtures" / "yahoo_chart_1d_brk_b.json"


def _real_payload() -> dict:
    return json.loads(_FIXTURE.read_text(encoding="utf-8"))


def _levels(pairs) -> tuple[br.LevelPoint, ...]:
    return tuple(br.LevelPoint(date=d, level=v) for d, v in pairs)


def _series(key, pairs, **kw) -> br.RaceSeries:
    return br.RaceSeries(
        key=key, name=kw.pop("name", key), kind=kw.pop("kind", br.KIND_US_INDEX),
        basis=kw.pop("basis", br.BASIS_CLOSE), source=kw.pop("source", "test"),
        levels=_levels(pairs), **kw,
    )


def _fx_payload(rates) -> dict:
    """``KRW=X`` 일봉 payload — **실측 형상 그대로**(2026-08-03 probe).

    ``meta.symbol="KRW=X"`` · ``dataGranularity="1d"`` · ``gmtoffset=3600``(Europe/London — 봉이
    현지 00:00 에 열려 거래일 라벨이 그날 그대로다) · ``indicators.quote[0].close``. 그래서 UTC 자정
    타임스탬프를 쓰면 파서가 같은 날짜로 되돌린다(01:00 로컬).
    """
    stamps, closes = [], []
    for day, rate in rates:
        stamps.append(int(datetime.fromisoformat(day).replace(tzinfo=UTC).timestamp()))
        closes.append(rate)
    return {"chart": {"result": [{
        "meta": {"symbol": br.USDKRW_YAHOO_SYMBOL, "dataGranularity": "1d", "gmtoffset": 3600},
        "timestamp": stamps,
        "indicators": {"quote": [{"close": closes}]},
    }]}}


def _usd_levels() -> tuple[br.LevelPoint, ...]:
    """실조회 BRK-B 일봉(USD) — 환산 전 원값."""
    levels, _basis = br.parse_yahoo_daily_levels(_real_payload(), expect_symbol="BRK-B")
    return levels


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 실응답 파싱
# ══════════════════════════════════════════════════════════════════════════════════════

def test_real_yahoo_daily_response_parses_to_adjusted_closes():
    """실조회 원문 → 251 거래일·수정종가 basis·마지막 값이 meta 현재가와 일치."""
    payload = _real_payload()
    levels, basis = br.parse_yahoo_daily_levels(payload, expect_symbol="BRK-B")

    assert basis == br.BASIS_ADJUSTED_CLOSE
    assert len(levels) == 251
    # 거래소 로컬 거래일 환산: 1754055000(=13:30Z) + gmtoffset(-14400) → 2025-08-01(NYSE 09:30 EDT)
    assert levels[0].date == "2025-08-01"
    assert levels[-1].date == "2026-07-31"
    meta = payload["chart"]["result"][0]["meta"]
    assert levels[-1].level == pytest.approx(meta["regularMarketPrice"], abs=0.01)
    assert [p.date for p in levels] == sorted(p.date for p in levels)  # 시간 오름차순


def test_real_response_period_returns_and_annualization():
    """실응답에서 1M/3M/1Y·연환산이 산출된다(range=1y = 364일 구간이라 허용오차 안에서 1Y 성립)."""
    levels, _ = br.parse_yahoo_daily_levels(_real_payload(), expect_symbol="BRK-B")

    assert br.series_span_days(levels) == 364
    assert br.period_return_pct(levels, 30) == pytest.approx(2.36, abs=0.01)
    assert br.period_return_pct(levels, 365) == pytest.approx(8.18, abs=0.01)
    assert br.annualized_pct(levels) == pytest.approx(8.21, abs=0.05)
    # 표본이 짧으면 긴 구간 수익률은 여전히 None — 짧은 구간을 1년인 척하지 않는다.
    assert br.period_return_pct(levels[-40:], 365) is None
    assert br.annualized_pct(levels[-5:]) is None


def test_identity_mismatch_discards_the_whole_response():
    """다른 심볼이 200 으로 와도 채택하지 않는다(HTTP 200 은 진위 증거가 아니다)."""
    payload = _real_payload()
    assert br.parse_yahoo_daily_levels(payload, expect_symbol="ARKK") == ((), None)

    payload["chart"]["result"][0]["meta"]["dataGranularity"] = "1wk"
    assert br.parse_yahoo_daily_levels(payload, expect_symbol="BRK-B") == ((), None)


def test_null_closes_are_skipped_not_filled():
    """휴장/결손 봉(null)은 행째 건너뛴다 — 0 이나 직전값으로 메우지 않는다."""
    payload = {"chart": {"result": [{
        "meta": {"symbol": "ARKK", "dataGranularity": "1d", "gmtoffset": -14400},
        "timestamp": [1754055000, 1754314200, 1754400600],
        "indicators": {"quote": [{"close": [10.0, None, 12.0]}]},
    }]}}
    levels, basis = br.parse_yahoo_daily_levels(payload, expect_symbol="ARKK")
    assert basis == br.BASIS_CLOSE          # adjclose 부재 → 원 종가 라벨
    assert [(p.date, p.level) for p in levels] == [("2025-08-01", 10.0), ("2025-08-05", 12.0)]


def test_broken_payloads_never_raise():
    for payload in (None, {}, {"chart": {}}, {"chart": {"result": []}},
                    {"chart": {"result": [{"meta": {"symbol": "X"}}]}}):
        assert br.parse_yahoo_daily_levels(payload, expect_symbol="X") == ((), None)


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 앵커·정규화·다운샘플
# ══════════════════════════════════════════════════════════════════════════════════════

def test_anchor_is_the_latest_start_among_qualifying_series():
    early = _series("sp500", [("2026-01-05", 100.0), ("2026-06-01", 110.0)])
    late = _series("bot", [("2026-03-02", 50.0), ("2026-06-01", 55.0)], kind=br.KIND_BOT)
    assert br.resolve_anchor_date([early, late]) == "2026-03-02"


def test_a_too_short_series_does_not_drag_the_common_start_line():
    """봇 표본이 3일이면 1년 보드를 3일 레이스로 만들지 않는다(앵커 자격 = 2점 ∧ 14일)."""
    long_series = _series("sp500", [("2026-01-05", 100.0), ("2026-06-01", 110.0)])
    stub = _series("bot", [("2026-05-30", 1.0), ("2026-06-01", 1.1)], kind=br.KIND_BOT)
    single = _series("cathie", [("2026-05-31", 9.0)])

    assert br.resolve_anchor_date([long_series, stub, single]) == "2026-01-05"
    assert br.resolve_anchor_date([stub, single]) is None      # 자격자 0 → 공통 창 없음


def test_normalization_uses_the_last_point_on_or_before_the_anchor():
    """앵커일에 그 시장이 휴장이면 직전 거래일 값을 기준으로 잡는다(달력 불일치 흡수)."""
    levels = _levels([("2026-06-29", 200.0), ("2026-07-01", 210.0), ("2026-07-02", 220.0)])
    points, anchored = br.normalize_to_anchor(levels, "2026-06-30")

    assert anchored is True
    assert [(p.date, p.value) for p in points] == [
        ("2026-06-29", 100.0), ("2026-07-01", 105.0), ("2026-07-02", 110.0),
    ]


def test_series_that_starts_after_the_anchor_is_flagged_not_faked():
    """앵커 밖에서 시작한 시리즈는 자기 첫 값 100 + ``anchored=False`` — 같은 출발선인 척하지 않는다."""
    levels = _levels([("2026-07-10", 50.0), ("2026-07-11", 55.0)])
    points, anchored = br.normalize_to_anchor(levels, "2026-06-30")

    assert anchored is False
    assert [(p.date, p.value) for p in points] == [("2026-07-10", 100.0), ("2026-07-11", 110.0)]


def test_downsample_keeps_one_point_per_week_and_both_ends():
    from datetime import date, timedelta

    start = date(2026, 1, 1)
    dense = [
        br.CurvePoint(date=(start + timedelta(days=i)).isoformat(), value=100.0 + i)
        for i in range(120)
    ]
    kept = br.downsample_weekly(dense)

    assert len(kept) < len(dense)
    assert kept[0] == dense[0] and kept[-1] == dense[-1]
    assert [p.date for p in kept] == sorted(p.date for p in kept)
    assert len({p.date for p in kept}) == len(kept)             # 날짜 중복 없음
    # 짧은 시리즈는 손대지 않는다(몇 개 없는 관측을 다운샘플하면 곡선이 사라진다).
    assert br.downsample_weekly(dense[:20]) == tuple(dense[:20])


def test_curve_row_survives_an_empty_series_with_a_reason():
    curve = br.build_curve(_series("cathie", [], blank_reason="ARKK 무응답"), anchor_date="2026-01-05")
    assert curve.points == () and curve.n_points == 0
    assert curve.blank_reason == "ARKK 무응답"
    assert curve.ret_1m is None and curve.ann_pct is None       # 0 으로 강등하지 않는다


# ══════════════════════════════════════════════════════════════════════════════════════
# 2-b. 통화 환산 — 미장 축은 원화로 놓아야 봇(원화)과 같은 레이스다 (KP-4.1)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_us_levels_are_multiplied_by_the_same_day_exchange_rate():
    """환산 = 종가 × **그날** 환율. 그리고 그 결과는 USD 정규화 곡선과 **다르다**(그게 고친 편향이다)."""
    usd = _levels([("2026-07-01", 100.0), ("2026-07-02", 110.0)])
    fx = _levels([("2026-07-01", 1300.0), ("2026-07-02", 1400.0)])
    krw, diag = br.convert_levels_to_krw(usd, fx)

    assert [(p.date, p.level) for p in krw] == [
        ("2026-07-01", 130_000.0),      # 100 × 1300
        ("2026-07-02", 154_000.0),      # 110 × 1400
    ]
    assert diag["converted"] is True and diag["n_converted"] == 2
    assert diag["note"] is None                                 # 결손 0 = 사유 없음(잡음 금지)

    usd_points, _ = br.normalize_to_anchor(usd, "2026-07-01")
    krw_points, _ = br.normalize_to_anchor(krw, "2026-07-01")
    assert usd_points[-1].value == pytest.approx(110.0)          # USD 수익률 +10.00%
    assert krw_points[-1].value == pytest.approx(118.4615, abs=0.001)   # 원화 수익률 +18.46%
    assert krw_points[-1].value != usd_points[-1].value


def test_a_missing_fx_day_uses_the_previous_rate_never_a_future_one():
    """환율 결손일(실측: ``KRW=X`` 에 null 종가 봉이 있다)은 **직전** 환율로 메운다 — 뒤의 값 금지."""
    usd = _levels([("2026-07-01", 100.0), ("2026-07-02", 100.0), ("2026-07-03", 100.0)])
    fx = _levels([("2026-07-01", 1300.0), ("2026-07-03", 1500.0)])   # 07-02 결손
    krw, diag = br.convert_levels_to_krw(usd, fx)

    assert [p.level for p in krw] == [130_000.0, 130_000.0, 150_000.0]
    assert diag["n_gap_filled"] == 1 and diag["n_dropped"] == 0
    assert "forward-fill" in diag["note"]


def test_points_before_the_fx_series_are_dropped_and_a_stale_fx_tail_is_named():
    """앞머리는 **버리고**(과거 환율을 지어내지 않는다) 꼬리는 마지막 환율로 환산하되 그 일수를 밝힌다."""
    usd = _levels([("2026-06-30", 100.0), ("2026-07-01", 100.0), ("2026-07-02", 100.0)])
    fx = _levels([("2026-07-01", 1300.0)])
    krw, diag = br.convert_levels_to_krw(usd, fx)

    assert [(p.date, p.level) for p in krw] == [
        ("2026-07-01", 130_000.0), ("2026-07-02", 130_000.0),
    ]
    assert diag["n_dropped"] == 1 and diag["n_stale_tail"] == 1
    assert "이전 1일은 환산 불가로 제외" in diag["note"]
    assert "미래 환율 사용 금지" in diag["note"]


def test_without_any_fx_series_nothing_is_converted_and_the_reason_says_usd():
    krw, diag = br.convert_levels_to_krw(_levels([("2026-07-01", 100.0)]), ())

    assert krw == () and diag["converted"] is False
    assert "미확보" in diag["note"] and "미환산 USD" in diag["note"]


def test_an_fx_series_that_starts_after_the_whole_window_converts_nothing():
    usd = _levels([("2026-06-01", 100.0), ("2026-06-02", 101.0)])
    krw, diag = br.convert_levels_to_krw(usd, _levels([("2026-07-01", 1300.0)]))

    assert krw == () and diag["converted"] is False and diag["n_dropped"] == 2
    assert "덮지 않아" in diag["note"] and "미환산 USD" in diag["note"]


def test_empty_levels_convert_to_nothing_without_inventing_a_reason():
    """값이 애초에 없으면 환산 사유를 붙이지 않는다 — 사유는 호출자(무응답·창 밖)가 이미 안다."""
    krw, diag = br.convert_levels_to_krw((), _levels([("2026-07-01", 1300.0)]))
    assert krw == () and diag["converted"] is False and diag["note"] is None


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 봇 실현 자본곡선
# ══════════════════════════════════════════════════════════════════════════════════════

def _trade_events(
    trade_id: str, *, entry_ts: str, exit_ts: str | None, gross: float, net: float | None,
    close_event_ts: str | None = None,
) -> list[TradeEvent]:
    """ENTRY_SNAPSHOT + TRADE_CLOSED 쌍(실제 원장 계약 그대로).

    ⚠️ ``build_closed_trades`` 는 payload 의 ``exit_decision_ts`` 가 없으면 **TRADE_CLOSED 이벤트의
    외부 ts** 로 복원한다(closed_trade_builder.py:235) — 그래서 청산일이 진짜로 없으려면 그 외부
    ts 도 날짜로 못 읽히는 값이어야 한다(``close_event_ts`` 로 그 경로를 재현).
    """
    entry = EntrySnapshot(
        trade_id=trade_id, symbol="005930", market=Market.KOSPI, side=TradeSide.LONG,
        entry_decision_ts=entry_ts, target_qty=10, entry_avg_fill_price_krw=1000.0,
        initial_stop_price_krw=900.0, initial_risk_per_share_krw=100.0,
    )
    outcome = ClosedOutcome(
        exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.FINAL, closed_qty=10,
        exit_decision_ts=exit_ts,
        pnl=PnlAttribution(
            realized_gross_pnl_krw=gross, realized_net_pnl_krw=net,
            realized_r_multiple=(net / 1000.0) if net is not None else None,
        ),
    )
    return [
        TradeEvent(
            event_id=f"{trade_id}-entry", event_type=TradeEventType.ENTRY_SNAPSHOT,
            trade_id=trade_id, ts=entry_ts, payload=entry.to_dict(),
        ),
        TradeEvent(
            event_id=f"{trade_id}-close", event_type=TradeEventType.TRADE_CLOSED,
            trade_id=trade_id, ts=close_event_ts or exit_ts or entry_ts,
            payload=outcome.to_dict(),
        ),
    ]


def _write_ledger(tmp_path: Path, events: list[TradeEvent]) -> Path:
    partition = tmp_path / "counterfactual"
    partition.mkdir(exist_ok=True)
    (partition / "trade_events.jsonl").write_text(
        "".join(json.dumps(e.to_dict()) + "\n" for e in events), encoding="utf-8"
    )
    return partition


def test_bot_curve_is_realized_net_equity_on_the_nominal_base(tmp_path):
    """봇 곡선 = 명목자본 + 청산일별 실현 net 누적. 시작점 = 첫 진입일(합성 날짜 금지)."""
    partition = _write_ledger(tmp_path, [
        *_trade_events("t1", entry_ts="2026-07-01T00:30:00+00:00",
                       exit_ts="2026-07-02T05:00:00+00:00", gross=120.0, net=100.0),
        *_trade_events("t2", entry_ts="2026-07-02T00:30:00+00:00",
                       exit_ts="2026-07-02T06:00:00+00:00", gross=60.0, net=50.0),
        *_trade_events("t3", entry_ts="2026-07-03T00:30:00+00:00",
                       exit_ts="2026-07-03T06:00:00+00:00", gross=-40.0, net=-50.0),
    ])
    levels, diag = br.bot_realized_levels(partition, equity_base_krw=1000.0)

    assert diag["basis"] == br.BASIS_BOT_REALIZED_NET
    assert diag["net_available"] is True and diag["n_closed_trades"] == 3
    assert [(p.date, p.level) for p in levels] == [
        ("2026-07-01", 1000.0),     # 첫 진입일 = 자본 기준선
        ("2026-07-02", 1150.0),     # +100 +50
        ("2026-07-03", 1100.0),     # -50
    ]
    assert "얇다" in (diag["blank_reason"] or "")   # 표본 3건 = 통계적으로 얇다는 사실을 남긴다


def test_bot_curve_falls_back_to_gross_and_says_so_when_net_is_incomplete(tmp_path):
    """청산 하나라도 net 결손 → 전체를 gross 로 내리고 라벨·사유로 밝힌다(부분 net 오표시 금지)."""
    partition = _write_ledger(tmp_path, [
        *_trade_events("t1", entry_ts="2026-07-01T00:30:00+00:00",
                       exit_ts="2026-07-02T05:00:00+00:00", gross=120.0, net=100.0),
        *_trade_events("t2", entry_ts="2026-07-02T00:30:00+00:00",
                       exit_ts="2026-07-03T05:00:00+00:00", gross=60.0, net=None),
    ])
    levels, diag = br.bot_realized_levels(partition, equity_base_krw=1000.0)

    assert diag["basis"] == br.BASIS_BOT_REALIZED_GROSS
    assert diag["net_available"] is False
    assert [p.level for p in levels] == [1000.0, 1120.0, 1180.0]
    assert "gross" in (diag["blank_reason"] or "")


def test_bot_curve_excludes_undated_exits_instead_of_guessing_the_entry_day(tmp_path):
    """청산일을 못 읽는 레코드는 **제외**하고 사유를 남긴다 — 진입일로 귀속시키지 않는다."""
    partition = _write_ledger(tmp_path, [
        *_trade_events("t1", entry_ts="2026-07-01T00:30:00+00:00",
                       exit_ts="2026-07-02T05:00:00+00:00", gross=120.0, net=100.0),
        *_trade_events("t2", entry_ts="2026-07-02T00:30:00+00:00",
                       exit_ts=None, close_event_ts="n/a", gross=60.0, net=50.0),
    ])
    levels, diag = br.bot_realized_levels(partition, equity_base_krw=1000.0)

    assert [(p.date, p.level) for p in levels] == [("2026-07-01", 1000.0), ("2026-07-02", 1100.0)]
    assert "청산일 결손 1건" in (diag["blank_reason"] or "")


def test_bot_curve_is_honestly_blank_without_closed_trades(tmp_path):
    partition = tmp_path / "counterfactual"
    partition.mkdir()
    levels, diag = br.bot_realized_levels(partition, equity_base_krw=1000.0)

    assert levels == ()
    assert diag["n_closed_trades"] == 0
    assert "표본이 아직 없다" in diag["blank_reason"]


def test_bot_axis_is_blank_without_a_nominal_equity_base(tmp_path):
    """분모(명목자본)를 모르면 곡선을 만들지 않는다 — 기본값을 지어내지 않는다."""
    provider = br.BenchmarkRaceProvider(
        yahoo_daily_fetch=lambda _s: {}, ledger_dir=tmp_path, equity_base_krw=None,
    )
    bot = next(c for c in provider.snapshot().curves if c.key == br.BOT_SERIES_KEY)

    assert bot.points == () and bot.basis is None
    assert "명목자본" in bot.blank_reason
    assert bot.name == br.BOT_DISPLAY_NAME == "KAIVROS"   # 표시명 SSOT 1곳(카이브로스 — 대표님 확정 2026-08-02)


def test_realized_curve_and_dashboard_pnl_series_read_the_same_daily_aggregate(tmp_path):
    """이원화 lock(KP-2): 레이스 보드의 봇 실현 곡선과 대시보드 P&L 그래프는 **같은 일별 집계**다.

    두 소비자가 각자 by-day 합을 굴리던 구조를 ``shadow_trade_summary.daily_realized_series`` 로
    단일화했다 — 같은 원장에서 나온 두 화면의 숫자가 갈리면 여기서 red.
    """
    from stockbot.surface.dashboard.shadow_perf_reader import ShadowPerfReader

    partition = _write_ledger(tmp_path, [
        *_trade_events("t1", entry_ts="2026-07-01T00:30:00+00:00",
                       exit_ts="2026-07-02T05:00:00+00:00", gross=120.0, net=100.0),
        *_trade_events("t2", entry_ts="2026-07-02T00:30:00+00:00",
                       exit_ts="2026-07-02T06:00:00+00:00", gross=60.0, net=50.0),
        *_trade_events("t3", entry_ts="2026-07-03T00:30:00+00:00",
                       exit_ts="2026-07-03T06:00:00+00:00", gross=-40.0, net=-50.0),
    ])
    levels, _diag = br.bot_realized_levels(partition, equity_base_krw=1000.0)
    series = ShadowPerfReader(tmp_path, mode="counterfactual").state()["pnl_series"]

    by_date = {row["date"]: row["cumulative_net_krw"] for row in series}
    curve_after_base = {p.date: p.level for p in levels if p.date in by_date}
    assert by_date == {"2026-07-02": 150.0, "2026-07-03": 100.0}
    assert curve_after_base == {d: 1000.0 + v for d, v in by_date.items()}


# ══════════════════════════════════════════════════════════════════════════════════════
# 3-b. 봇 곡선 승격 — 일별 시가평가 원장(KP-2)
# ══════════════════════════════════════════════════════════════════════════════════════

def _write_equity_curve(tmp_path: Path, days: list[tuple[str, float]], *, unmarked: int = 0) -> Path:
    """일별 시가평가 원장 fixture(producer 계약 그대로 — write_equity_curve 로 기록)."""
    from stockbot.portfolio.equity_curve import (
        BASIS_MARK_TO_MARKET_EQUITY,
        EquityPoint,
        write_equity_curve,
    )
    from stockbot.shared.paths import equity_curve_path

    rows = tuple(
        EquityPoint(
            date=day, mode="counterfactual", basis=BASIS_MARK_TO_MARKET_EQUITY,
            equity_krw=equity, equity_base_krw=1000.0, realized_net_total_krw=0.0,
            open_positions_value_krw=0.0, unrealized_pnl_krw=equity - 1000.0,
            cost_basis_krw=1000.0, position_count=1, unmarked_position_count=unmarked,
            mark_asof=f"{day}T06:30:00+00:00", intraday=False,
            recorded_at_utc=f"{day}T06:30:00+00:00",
        )
        for day, equity in days
    )
    path = equity_curve_path(tmp_path, mode="counterfactual")
    write_equity_curve(path, rows, mode="counterfactual")
    return path


def _closed_ledger(tmp_path: Path) -> Path:
    return _write_ledger(tmp_path, _trade_events(
        "t1", entry_ts="2026-07-01T00:30:00+00:00",
        exit_ts="2026-07-02T05:00:00+00:00", gross=120.0, net=100.0,
    ))


def _bot_curve(tmp_path: Path, **kw):
    provider = br.BenchmarkRaceProvider(
        yahoo_daily_fetch=lambda _s: {}, ledger_dir=_closed_ledger(tmp_path),
        learning_dir=tmp_path, equity_base_krw=1000.0, window_days=100_000, **kw,
    )
    return next(c for c in provider.snapshot().curves if c.key == br.BOT_SERIES_KEY)


def test_bot_axis_stays_on_realized_until_the_ledger_reaches_the_gate(tmp_path):
    """원장이 얇으면 승격하지 않는다 — 그리고 몇 일 남았는지 화면에 그대로 말한다."""
    _write_equity_curve(tmp_path, [
        (f"2026-07-{day:02d}", 1000.0 + day) for day in range(1, br.MIN_MARK_TO_MARKET_DAYS)
    ])
    bot = _bot_curve(tmp_path)

    assert bot.basis == br.BASIS_BOT_REALIZED_NET
    assert bot.source == "trade_events:counterfactual"
    assert "1일 더 쌓이면" in bot.blank_reason
    assert "미실현 미반영" in bot.blank_reason


def test_bot_axis_promotes_to_mark_to_market_once_the_ledger_is_deep_enough(tmp_path):
    """원장이 게이트를 넘으면 곡선을 **대체**한다(두 basis 를 이어붙이지 않는다)."""
    days = [(f"2026-07-{day:02d}", 1000.0 + day * 10) for day in range(1, 6)]
    _write_equity_curve(tmp_path, days)
    bot = _bot_curve(tmp_path)

    assert bot.basis == br.BASIS_BOT_MARK_TO_MARKET == "MARK_TO_MARKET_EQUITY"
    assert bot.source == "equity_curve:counterfactual"
    assert [p.date for p in bot.points] == [d for d, _v in days]      # 청산일(07-01/07-02)이 섞이지 않는다
    assert bot.n_observations == len(days)
    # 정규화는 앵커(=첫 관측 1010)를 100 으로: 1050/1010 = +3.96%
    assert bot.points[0].value == 100.0 and bot.points[-1].value == pytest.approx(103.96, abs=0.01)
    assert "일별 시가평가 5일" in bot.blank_reason


def test_promoted_curve_says_which_days_were_valued_at_cost(tmp_path):
    """마크 결손일이 있으면 승격 후에도 그 사실을 숨기지 않는다."""
    _write_equity_curve(
        tmp_path, [(f"2026-07-{day:02d}", 1000.0 + day) for day in range(1, 6)], unmarked=1,
    )
    bot = _bot_curve(tmp_path)

    assert bot.basis == br.BASIS_BOT_MARK_TO_MARKET
    assert "마크 결손일 5일" in bot.blank_reason


def test_zero_or_negative_equity_days_are_excluded_but_announced(tmp_path):
    """지수화(값/기준값×100)가 표현 못 하는 파산일은 곡선에서 빠지되 **말한다**(조용한 제외 금지)."""
    days = [(f"2026-07-{day:02d}", 1000.0 + day) for day in range(1, 6)]
    _write_equity_curve(tmp_path, [*days, ("2026-07-06", 0.0)])
    bot = _bot_curve(tmp_path)

    assert [p.date for p in bot.points] == [d for d, _v in days]
    assert "자본 0 이하 1일" in bot.blank_reason


def test_equity_curve_outside_the_board_window_does_not_promote(tmp_path):
    """창 밖(오래된) 원장으로는 승격하지 않는다 — 보드가 재는 구간의 데이터여야 한다."""
    _write_equity_curve(tmp_path, [(f"2020-01-{day:02d}", 1000.0 + day) for day in range(1, 6)])
    provider = br.BenchmarkRaceProvider(
        yahoo_daily_fetch=lambda _s: {}, ledger_dir=_closed_ledger(tmp_path),
        learning_dir=tmp_path, equity_base_krw=1000.0, window_days=365,
    )
    bot = next(c for c in provider.snapshot().curves if c.key == br.BOT_SERIES_KEY)

    assert bot.basis == br.BASIS_BOT_REALIZED_NET


def test_missing_equity_curve_ledger_names_the_path_it_looked_at(tmp_path):
    """writer(러너 훅)와 reader 의 경로가 어긋나면 조용히 실현 곡선에 머무는 대신 경로를 노출한다."""
    bot = _bot_curve(tmp_path)

    assert bot.basis == br.BASIS_BOT_REALIZED_NET
    assert "equity_curve" in bot.blank_reason and "counterfactual.json" in bot.blank_reason


def test_corrupt_equity_curve_ledger_never_kills_the_bot_axis(tmp_path):
    from stockbot.shared.paths import equity_curve_path

    path = equity_curve_path(tmp_path, mode="counterfactual")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{ broken", encoding="utf-8")
    bot = _bot_curve(tmp_path)

    assert bot.basis == br.BASIS_BOT_REALIZED_NET and bot.points       # 실현 곡선으로 계속 산다
    assert "손상" in bot.blank_reason


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. KR 지수 축(로컬 캐시 · 네트워크 0)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_kr_index_axis_reads_the_local_cache_without_network(tmp_path):
    from stockbot.shared.paths import index_history_cache_path
    from stockbot.shared.utils.atomic_json import write_json

    write_json(index_history_cache_path("KOSPI", tmp_path), {
        "version": 1, "idx_name": "코스피",
        "bars": {"20260701": [10.0, 11.0, 9.0, 10.5], "20260702": [10.5, 12.0, 10.0, 11.0],
                 "20260703": None},
    })
    levels = br.kr_index_levels(tmp_path, "KOSPI")

    assert [(p.date, p.level) for p in levels] == [("2026-07-01", 10.5), ("2026-07-02", 11.0)]
    assert br.kr_index_levels(tmp_path, "KOSDAQ") == ()      # 캐시 부재 = 빈 튜플(무raise)


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 축별 실패 격리 · 마지막 포착값
# ══════════════════════════════════════════════════════════════════════════════════════

def _kospi_cache(tmp_path) -> None:
    from stockbot.shared.paths import index_history_cache_path
    from stockbot.shared.utils.atomic_json import write_json

    bars = {f"202607{day:02d}": [100.0, 101.0, 99.0, 100.0 + day] for day in range(1, 29)}
    write_json(index_history_cache_path("KOSPI", tmp_path), {
        "version": 1, "idx_name": "코스피", "bars": bars,
    })


def test_one_failed_yahoo_symbol_does_not_kill_the_board(tmp_path):
    """Yahoo 한 심볼 누락 = 그 축만 blank. 나머지 벤치마크·KR 지수 축은 그대로 산다."""
    _kospi_cache(tmp_path)
    payload = _real_payload()

    provider = br.BenchmarkRaceProvider(
        yahoo_daily_fetch=lambda _syms: {"BRK-B": payload},   # ARKK/^GSPC/^IXIC/KRW=X 누락
        state_dir=tmp_path, equity_base_krw=None,
        window_days=100_000,      # 창 밖 절단이 이 테스트를 오염시키지 않게
    )
    curves = {c.key: c for c in provider.snapshot().curves}

    # 환율까지 누락된 fetch 라 buffett 축은 살아있되 **미환산 USD** 로 라벨된다(아래 전용 테스트).
    assert curves["buffett"].points and curves["buffett"].basis == br.BASIS_US_USD_UNCONVERTED
    assert curves["cathie"].points == () and "미확보" in curves["cathie"].blank_reason
    assert curves["kospi"].points                                # 로컬 축 생존
    assert curves["kosdaq"].points == () and curves["kosdaq"].blank_reason


def test_whole_yahoo_axis_failure_keeps_local_axes_alive(tmp_path):
    _kospi_cache(tmp_path)

    def _boom(_symbols):
        raise RuntimeError("yahoo down")

    provider = br.BenchmarkRaceProvider(
        yahoo_daily_fetch=_boom, state_dir=tmp_path, equity_base_krw=None, window_days=100_000,
    )
    snapshot = provider.snapshot()
    curves = {c.key: c for c in snapshot.curves}

    assert all(curves[k].points == () for k in ("buffett", "cathie", "sp500", "nasdaq"))
    assert all(curves[k].blank_reason for k in ("buffett", "cathie", "sp500", "nasdaq"))
    assert curves["kospi"].points                                # 보드가 통째로 죽지 않는다
    assert snapshot.blank_reason is None                         # 값이 하나라도 있으면 전체 blank 아님


def test_last_good_daily_series_survives_a_later_fetch_failure(tmp_path):
    """일봉을 한 번 받아둔 뒤 조회가 실패해도 마지막 포착값을 유지한다(나이는 fetched_at 이 말한다)."""
    payload = _real_payload()
    calls = {"n": 0}

    def _flaky(_symbols):
        calls["n"] += 1
        return {"BRK-B": payload} if calls["n"] == 1 else {}

    provider = br.BenchmarkRaceProvider(
        yahoo_daily_fetch=_flaky, equity_base_krw=None, window_days=100_000,
    )
    first = {c.key: c for c in provider.snapshot().curves}["buffett"]
    second = {c.key: c for c in provider.snapshot().curves}["buffett"]

    assert calls["n"] == 2
    assert second.n_points == first.n_points
    assert second.fetched_at_utc == first.fetched_at_utc      # 조회 시각을 현재로 덮지 않는다


def test_window_trims_history_older_than_the_board_window(tmp_path):
    """보드 창(기본 1년) 밖의 캐시는 곡선에 흘러들지 않는다."""
    payload = _real_payload()
    provider = br.BenchmarkRaceProvider(
        yahoo_daily_fetch=lambda _s: {"BRK-B": payload}, equity_base_krw=None, window_days=30,
    )
    curve = {c.key: c for c in provider.snapshot(now=datetime(2026, 7, 31, tzinfo=UTC)).curves}
    buffett = curve["buffett"]

    assert buffett.first_date >= "2026-07-01"
    assert buffett.last_date == "2026-07-31"


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 원화 정합 — provider 관통(주입 fetch 로 환율까지 · 실패 시 라벨 강등)
# ══════════════════════════════════════════════════════════════════════════════════════

def _race_provider(fetch, **kw):
    return br.BenchmarkRaceProvider(
        yahoo_daily_fetch=fetch, equity_base_krw=None, window_days=100_000, **kw,
    )


def test_us_axis_is_priced_in_krw_and_the_number_moves_with_the_exchange_rate():
    """실응답 BRK-B × 환율 시계열 → 원화 수익률. USD-only 값(8.18%)과 **다른 숫자**가 나온다."""
    usd = _usd_levels()
    # 2026-02-01 을 경계로 원화가 10% 약세(1300 → 1430)인 시나리오.
    rates = [(p.date, 1300.0 if p.date < "2026-02-01" else 1430.0) for p in usd]
    asked: dict = {}

    def _fetch(symbols):
        asked["symbols"] = symbols
        return {"BRK-B": _real_payload(), br.USDKRW_YAHOO_SYMBOL: _fx_payload(rates)}

    buffett = {c.key: c for c in _race_provider(_fetch).snapshot().curves}["buffett"]

    assert br.USDKRW_YAHOO_SYMBOL in asked["symbols"]        # 환율도 **같은 주입 fetch** 로 받는다
    assert buffett.basis == br.BASIS_US_KRW_CONVERTED == "US_CLOSE_KRW_CONVERTED"
    assert buffett.source == "yahoo:BRK-B×yahoo:KRW=X"       # 환산 출처를 숨기지 않는다
    assert buffett.blank_reason is None                      # 환율 결손 0 → 사유 없음
    assert buffett.n_observations == len(usd)                # 환산으로 관측이 사라지지 않는다

    usd_1y = br.period_return_pct(usd, 365)                  # 8.18% (USD 관점)
    expected = ((1.0 + usd_1y / 100.0) * (1430.0 / 1300.0) - 1.0) * 100.0
    assert buffett.ret_1y == pytest.approx(round(expected, 2), abs=0.02)
    assert buffett.ret_1y - usd_1y > 5.0                     # 환율 축이 실제로 숫자를 바꾼다


def test_missing_fx_downgrades_the_basis_instead_of_drawing_usd_as_if_it_were_krw():
    """환율을 못 받으면 USD 곡선을 **조용히** 그리지 않는다 — 라벨을 내리고 사유를 싣는다(숨김도 아님)."""
    buffett = {
        c.key: c
        for c in _race_provider(lambda _s: {"BRK-B": _real_payload()}).snapshot().curves
    }["buffett"]

    assert buffett.basis == br.BASIS_US_USD_UNCONVERTED == "US_CLOSE_USD_UNCONVERTED"
    assert buffett.source == "yahoo:BRK-B"
    assert "미확보" in buffett.blank_reason and "미환산 USD" in buffett.blank_reason
    assert buffett.points                                    # 축을 지우지 않는다(빈 화면 ≠ 해결)
    assert buffett.ret_1y == pytest.approx(8.18, abs=0.01)   # USD 원값 그대로 — 라벨이 그 사실을 말한다


def test_a_wrong_symbol_in_the_fx_slot_is_discarded_like_any_other_identity_mismatch():
    """환율 응답도 신원 guard 를 통과해야 한다(HTTP 200 은 진위 증거가 아니다)."""
    fake = _fx_payload([("2026-07-30", 1300.0), ("2026-07-31", 1300.0)])
    fake["chart"]["result"][0]["meta"]["symbol"] = "JPY=X"    # 다른 통화가 200 으로 돌아온 경우

    buffett = {
        c.key: c
        for c in _race_provider(
            lambda _s: {"BRK-B": _real_payload(), br.USDKRW_YAHOO_SYMBOL: fake}
        ).snapshot().curves
    }["buffett"]

    assert buffett.basis == br.BASIS_US_USD_UNCONVERTED
    assert "미확보" in buffett.blank_reason


def test_last_good_fx_keeps_the_krw_basis_when_a_later_fx_fetch_fails():
    """환율 조회가 한 번 실패했다고 원화 축이 USD 로 되돌아가지 않는다(마지막 포착값 유지)."""
    usd = _usd_levels()
    fx = _fx_payload([(p.date, 1300.0) for p in usd])
    calls = {"n": 0}

    def _flaky(_symbols):
        calls["n"] += 1
        payloads = {"BRK-B": _real_payload()}
        if calls["n"] == 1:
            payloads[br.USDKRW_YAHOO_SYMBOL] = fx
        return payloads

    provider = _race_provider(_flaky)
    first = {c.key: c for c in provider.snapshot().curves}["buffett"]
    second = {c.key: c for c in provider.snapshot().curves}["buffett"]

    assert calls["n"] == 2
    assert first.basis == second.basis == br.BASIS_US_KRW_CONVERTED
    assert [p.value for p in second.points] == [p.value for p in first.points]


def test_kr_index_axis_is_never_currency_converted(tmp_path):
    """코스피/코스닥은 이미 원화다 — 환율이 있어도 곱하지 않는다(basis 도 그대로)."""
    _kospi_cache(tmp_path)
    fx = _fx_payload([(f"2026-07-{day:02d}", 1300.0) for day in range(1, 29)])

    curves = {
        c.key: c
        for c in _race_provider(
            lambda _s: {br.USDKRW_YAHOO_SYMBOL: fx}, state_dir=tmp_path
        ).snapshot().curves
    }
    raw = br.kr_index_levels(tmp_path, "KOSPI")

    assert curves["kospi"].basis == br.BASIS_INDEX_CLOSE
    assert curves["kospi"].source == "local_index_cache:KOSPI"
    assert curves["kospi"].blank_reason is None
    # 앵커 정규화 전 원값이 그대로 = 환산이 끼어들지 않았다.
    normalized, _anchored = br.normalize_to_anchor(raw, raw[0].date)
    assert [p.value for p in curves["kospi"].points] == [p.value for p in normalized]
