"""US 잔차 모멘텀 + 하락일 파티션(역행 강도) 어댑터 — 계약·정렬·정직성·가중 0 락.

S11-f 이후 이 어댑터는 계산·정렬·태그·대조군을 **커널**(``trade.shared.quant.factor_momentum`` ·
``trade.shared.contracts.candidate_schema``)에서 직접 import 한다. 그래서 예전의 "리터럴 사본이
드리프트하지 않는가" 가드는 **객체 동일성**(``is``) 단언으로 단순해졌다 — 사본이 존재하지 않으므로
드리프트가 구조적으로 불가능하다. 나머지 테스트는 어댑터 고유 책임(데이터 소싱·정직성·가중 0)이다.
"""
from __future__ import annotations

import pytest

from stockbot.market_data.factor_momentum import ResidualMomentumParams
from stockbot.markets.us.sources import us_factor_provider as ufp
from stockbot.shared.contracts.candidate_schema import (
    CONTROL_SAME_SCAN_PEERS,
    GradeMeasurementContract,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth

# 잔차 창 최소 요구 = lookback(252) + skip(21) + beta_window(126) + 2 = 401 세션.
_PARAMS = ResidualMomentumParams()
_NEED = _PARAMS.lookback_days + _PARAMS.skip_days + _PARAMS.beta_window + 2


def _dates(n: int, start: str = "20240102") -> list[str]:
    """연속 YYYYMMDD 날짜 n개(달력 규칙 무관 — spine 은 문자열 정렬만 쓴다)."""
    from datetime import datetime, timedelta

    base = datetime.strptime(start, "%Y%m%d")
    return [(base + timedelta(days=i)).strftime("%Y%m%d") for i in range(n)]


def _bars(dates: list[str], closes: list[float]) -> tuple[DailyBar, ...]:
    return tuple(
        DailyBar(date=d, open=c, high=c * 1.01, low=c * 0.99, close=c, volume=1_000.0)
        for d, c in zip(dates, closes, strict=True)
    )


def _fake_market(dates: list[str]) -> dict[str, float]:
    """지수: 3세션마다 -1%, 나머지 +0.4% (하락일이 창의 1/3 = 파티션 표본 확보)."""
    closes: dict[str, float] = {}
    level = 100.0
    for i, d in enumerate(dates):
        level *= 0.99 if i % 3 == 0 else 1.004
        closes[d] = level
    return closes


def _panel_for(dates: list[str], *, n_symbols: int, seed: float) -> dict[str, tuple[DailyBar, ...]]:
    """β≈1 종목 n개. 심볼마다 다른 상수 잔차 drift 를 넣어 횡단면 분산을 만든다."""
    market = _fake_market(dates)
    ordered = sorted(market)
    panel: dict[str, tuple[DailyBar, ...]] = {}
    for k in range(n_symbols):
        drift = (k - n_symbols / 2) * seed
        level = 50.0
        closes: list[float] = []
        prev_m: float | None = None
        for d in ordered:
            m = market[d]
            r_m = 0.0 if prev_m is None else (m / prev_m - 1.0)
            prev_m = m
            level *= 1.0 + r_m + drift
            closes.append(level)
        panel[f"SYM{k:03d}"] = _bars(ordered, closes)
    return panel


def _provider(panel, dates, **kwargs):
    return ufp.UsFactorMomentumProvider(
        max(dates),
        residual_params=_PARAMS,
        bars_by_symbol=panel,
        history_calendar_days=len(dates) + 10,
        benchmark_fetch=lambda: ("S&P500(SPY)", _fake_market(dates)),
        apply_env_overrides=False,
        **kwargs,
    )


# ── 1. 태그·계약 어휘 = 커널 객체 그 자체 (사본 0 락) ────────────────────────────────────────


def test_tags_are_the_kernel_objects_not_copies():
    """어댑터의 태그 == 커널 상수 **같은 객체**. 사본이 없으니 드리프트가 구조적으로 불가능하다.

    구 KR SSOT 경로(``enrich.momentum``)도 같은 객체를 re-export 하므로 국장/미장 어휘 이원화 0 이
    한 단언으로 증명된다.
    """
    from stockbot.market_data.factor_momentum import (
        TAG_COUNTER_TREND_LAGGARD,
        TAG_COUNTER_TREND_LEADER,
        TAG_RESIDUAL_MOMENTUM_LAGGARD,
        TAG_RESIDUAL_MOMENTUM_LEADER,
    )
    from stockbot.strategies.signals.enrich import momentum as kr_enrich

    assert ufp.TAG_RESIDUAL_MOMENTUM_LEADER is TAG_RESIDUAL_MOMENTUM_LEADER
    assert ufp.TAG_RESIDUAL_MOMENTUM_LAGGARD is TAG_RESIDUAL_MOMENTUM_LAGGARD
    assert ufp.TAG_COUNTER_TREND_LEADER is TAG_COUNTER_TREND_LEADER
    assert ufp.TAG_COUNTER_TREND_LAGGARD is TAG_COUNTER_TREND_LAGGARD
    # KR 소비 경로(구 SSOT)도 같은 객체를 본다.
    assert kr_enrich.TAG_COUNTER_TREND_LEADER is ufp.TAG_COUNTER_TREND_LEADER
    assert kr_enrich.TAG_RESIDUAL_MOMENTUM_LAGGARD is ufp.TAG_RESIDUAL_MOMENTUM_LAGGARD
    assert set(ufp.US_FACTOR_TAGS) == {
        TAG_RESIDUAL_MOMENTUM_LEADER, TAG_RESIDUAL_MOMENTUM_LAGGARD,
        TAG_COUNTER_TREND_LEADER, TAG_COUNTER_TREND_LAGGARD,
    }


def test_measurement_contract_is_the_frozen_kr_contract():
    """측정 계약 = KR 이 후보 파일에 동결한 것 그대로(+21d NEXT_OPEN_TO_CLOSE rank-IC·월 12관측·|t|>=2)."""
    contract = ufp.US_COUNTER_TREND_MEASUREMENT_CONTRACT
    assert contract == GradeMeasurementContract()
    assert contract.metric == "rank_ic_spearman"
    assert contract.horizon_days == 21
    assert contract.basis == "NEXT_OPEN_TO_CLOSE"
    assert contract.observation_unit == "MONTH"
    assert contract.min_observations == 12
    assert contract.min_abs_t == 2.0
    # 대조군 = 같은 스캔의 태그 없는 또래(시장 지수 대비가 아니다). 커널 상수 **같은 객체**이고,
    # KR 정산기(``candidate_grade_forward``)도 그것을 re-export 한다 = 라벨 이원화 0.
    from stockbot.learning.measurement.candidate_grade_forward import (
        CONTROL_SAME_SCAN_PEERS as kr_control,
    )

    assert ufp.US_COUNTER_TREND_CONTROL is CONTROL_SAME_SCAN_PEERS
    assert kr_control is CONTROL_SAME_SCAN_PEERS
    assert ufp.US_FACTOR_PRIOR_BASIS == "UNMEASURED_PRIOR"


# ── 2. 정렬 규약: 위치가 아니라 날짜 (KR 구현과 동치) ─────────────────────────────────────────


def test_date_align_is_the_single_kernel_function():
    """US 경로의 ``date_align`` == 커널 함수 **같은 객체**(KR 어댑터가 부르는 그것) + 규약 확인.

    S11-f 이전에는 KR ``KrxFactorMomentumProvider._date_align`` 과 US 사본 두 벌이 있어 같은
    입력·같은 출력을 대조해야 했다. 이제 사본이 없다 — 정렬 규약은 커널 함수 하나다.
    """
    from stockbot.market_data.factor_momentum import date_align as kernel_date_align
    from stockbot.markets.kr.sources import krx_factor_provider as krx

    assert ufp.date_align is kernel_date_align
    assert krx.date_align is kernel_date_align
    assert not hasattr(krx.KrxFactorMomentumProvider, "_date_align")  # 사본 삭제 락

    index = {"20240102": 10.0, "20240103": 11.0, "20240104": 12.0, "20240105": 13.0}
    symbols = {
        "FULL": {"20240102": 1.0, "20240103": 2.0, "20240104": 3.0, "20240105": 4.0},
        "HALTED": {"20240102": 1.0, "20240104": 3.0, "20240105": 4.0},   # 20240103 결번
        "LATE": {"20240104": 3.0, "20240105": 4.0},                       # 앞부분 없음
    }
    aligned, market = ufp.date_align(symbols, index)
    assert market == [10.0, 11.0, 12.0, 13.0]
    assert aligned["HALTED"] == [1.0, 1.0, 3.0, 4.0]   # 거래정지일 = 직전 종가 이월(수익률 0)
    assert "LATE" not in aligned                        # 앞선 가격 날조 금지 → 드롭


def test_symbol_extra_session_outside_the_spine_is_ignored_not_shifted():
    """spine 에 없는 종목 세션은 **버려진다**(뒤 값들을 한 칸 밀어 β 를 오염시키지 않는다)."""
    index = {"20240102": 10.0, "20240103": 11.0}
    symbols = {"S": {"20240102": 1.0, "20240102X": 9.9, "20240103": 2.0}}
    aligned, _ = ufp.date_align(symbols, index)
    assert aligned["S"] == [1.0, 2.0]


# ── 3. 태그 산출 (KR 순수 함수 실물 호출) ────────────────────────────────────────────────────


def test_counter_trend_and_residual_tags_are_produced_from_the_kr_math():
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    provider = _provider(panel, dates)
    counts = provider.counts()
    assert counts["rated"] == 40
    assert counts["down_rated"] == 40            # 하락일 표본 충족 → 파티션 랭크 산출
    assert counts[ufp.TAG_COUNTER_TREND_LEADER] > 0
    assert counts[ufp.TAG_COUNTER_TREND_LAGGARD] > 0
    # 전체 창 축과 하락일 축은 **별 축**이라 한 후보에 동시 부착될 수 있다.
    top = max(panel, key=lambda s: provider.get_residual_momentum(s).down_rating)
    assert ufp.TAG_COUNTER_TREND_LEADER in provider.tags(top)
    # 등급 라벨은 분포상 위치일 뿐 — 모든 종목이 리더가 되지는 않는다.
    tagged = [s for s in panel if ufp.TAG_COUNTER_TREND_LEADER in provider.tags(s)]
    assert 0 < len(tagged) < len(panel)


def test_down_day_sample_shortfall_omits_counter_trend_but_keeps_full_window_axis():
    """하락일 표본 미달 = "못 쟀다"(원칙 D) — COUNTER_TREND 미부착, 전체 창 축은 그대로."""
    import dataclasses

    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    strict = dataclasses.replace(_PARAMS, min_down_days=10_000)
    provider = ufp.UsFactorMomentumProvider(
        max(dates),
        residual_params=strict,
        bars_by_symbol=panel,
        history_calendar_days=len(dates) + 10,
        benchmark_fetch=lambda: ("S&P500(SPY)", _fake_market(dates)),
        apply_env_overrides=False,
    )
    counts = provider.counts()
    assert counts["rated"] == 40 and counts["down_rated"] == 0
    assert counts[ufp.TAG_COUNTER_TREND_LEADER] == 0
    assert counts[ufp.TAG_COUNTER_TREND_LAGGARD] == 0
    any_symbol = next(iter(panel))
    signal = provider.get_residual_momentum(any_symbol)
    assert signal.down_rating is None and signal.down_residual_mom is None
    assert signal.down_days_n > 0                       # 사유가 표본임이 읽힌다(0 강등 아님)
    assert signal.rating >= 1                           # 전체 창 축은 살아 있다
    evidence = provider.source_evidence()
    assert evidence.health is EvidenceHealth.LIVE
    assert "down-day partition unranked" in (evidence.blank_reason or "")


def test_unknown_symbol_and_short_history_are_none_not_fabricated():
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    panel["SHORT"] = _bars(dates[-30:], [10.0 + i for i in range(30)])
    provider = _provider(panel, dates)
    assert provider.get_residual_momentum("NOT_IN_PANEL") is None
    assert provider.tags("NOT_IN_PANEL") == ()
    assert provider.provenance_vote("NOT_IN_PANEL") is None
    assert provider.get_residual_momentum("SHORT") is None   # 이력 부족 → 무랭크(omit)


# ── 4. 가중 0 락 ─────────────────────────────────────────────────────────────────────────────


def test_vote_family_carries_zero_weight_in_the_us_scout_mix():
    """provenance vote 의 family 는 ``FAMILY_WEIGHTS`` 에 없어 점수 혼합에 0 을 더한다."""
    from stockbot.strategies.us_scout import FAMILY_WEIGHTS

    assert ufp.US_FACTOR_VOTE_FAMILY not in FAMILY_WEIGHTS
    assert FAMILY_WEIGHTS.get(ufp.US_FACTOR_VOTE_FAMILY, 0.0) == 0.0


def test_provider_emits_no_family_scores_channel():
    """어댑터 산출물에 랭킹 채널(family score/weight)이 **존재하지 않는 것**이 불변식."""
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    provider = _provider(panel, dates)
    vote = provider.provenance_vote(next(iter(panel)))
    assert set(vote) == {
        "engine", "family", "pctile", "raw", "down_pctile", "down_raw", "down_days_n", "tags",
    }
    for banned in ("family_scores", "score", "weight", "swing_score", "context_score"):
        assert banned not in vote
    assert not hasattr(provider, "family_scores")


def test_scout_scores_are_byte_identical_when_the_votes_are_appended():
    """태그 주입은 후보 점수를 바꾸지 않는다(랭킹 무영향 뮤테이션 락)."""
    import dataclasses

    from stockbot.strategies.us_scout import UsScoutThresholds, compute_signals, score_cross_section

    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    provider = _provider(panel, dates)
    signal_sets = [
        compute_signals(sym, bars, completed_return_pct=0.5) for sym, bars in panel.items()
    ]
    adv = dict.fromkeys(panel, 10000000.0)
    before = score_cross_section(signal_sets, adv, thresholds=UsScoutThresholds())
    after = [
        dataclasses.replace(
            r,
            votes=(*r.votes, *provider.tags(r.symbol), provider.provenance_vote(r.symbol)),
        )
        for r in before
    ]
    for b, a in zip(before, after, strict=True):
        assert (b.context_score, b.swing_score, b.event_score, b.intraday_score) == (
            a.context_score, a.swing_score, a.event_score, a.intraday_score
        )
        assert b.family_pctiles == a.family_pctiles
        assert b.candidate_types == a.candidate_types


# ── 5. 정직성 (결손을 0·정상으로 강등하지 않는다) ────────────────────────────────────────────


def test_missing_benchmark_is_broken_with_a_reason():
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    provider = ufp.UsFactorMomentumProvider(
        max(dates),
        residual_params=_PARAMS,
        bars_by_symbol=panel,
        benchmark_fetch=lambda: (None, None),
        apply_env_overrides=False,
    )
    assert provider.get_residual_momentum("SYM000") is None
    evidence = provider.source_evidence()
    assert evidence.health is EvidenceHealth.BROKEN
    assert evidence.error_code == "US_FACTOR_BENCHMARK_UNAVAILABLE"
    assert evidence.coverage == 0.0


def test_benchmark_fetch_raising_does_not_escape_the_build():
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)

    def _boom():
        raise OSError("disk gone")

    provider = ufp.UsFactorMomentumProvider(
        max(dates),
        residual_params=_PARAMS,
        bars_by_symbol=panel,
        benchmark_fetch=_boom,
        apply_env_overrides=False,
    )
    assert provider.tags("SYM000") == ()
    assert provider.source_evidence().error_code == "US_FACTOR_BENCHMARK_UNAVAILABLE"


def test_panel_not_injected_is_broken_not_empty():
    provider = ufp.UsFactorMomentumProvider(
        "20260904",
        residual_params=_PARAMS,
        benchmark_fetch=lambda: ("S&P500(SPY)", {"20260903": 1.0}),
        apply_env_overrides=False,
    )
    evidence = provider.source_evidence()
    assert evidence.health is EvidenceHealth.BROKEN
    assert evidence.error_code == "US_FACTOR_PANEL_NOT_INJECTED"


def test_stale_benchmark_spine_degrades_evidence():
    """패널이 spine 끝보다 2세션 앞서면 잔차는 그 구간을 못 본 값 → STALE 강등."""
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    market = _fake_market(dates)
    for day in sorted(market)[-2:]:                      # 지수만 2세션 뒤처지게 만든다
        market.pop(day)
    provider = ufp.UsFactorMomentumProvider(
        max(dates),
        residual_params=_PARAMS,
        bars_by_symbol=panel,
        history_calendar_days=len(dates) + 10,
        benchmark_fetch=lambda: ("S&P500(SPY)", market),
        apply_env_overrides=False,
    )
    evidence = provider.source_evidence()
    assert evidence.health is EvidenceHealth.STALE
    assert evidence.error_code == "US_FACTOR_BENCHMARK_SPINE_STALE"
    assert "2 session(s) behind anchor" in (evidence.blank_reason or "")


def test_look_ahead_cut_drops_bars_after_the_anchor():
    """anchor 이후 봉은 창에 들어가지 못한다(미완료 봉 오염 차단)."""
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    anchor = dates[-3]
    provider = ufp.UsFactorMomentumProvider(
        anchor,
        residual_params=_PARAMS,
        bars_by_symbol=panel,
        history_calendar_days=len(dates) + 10,
        benchmark_fetch=lambda: ("S&P500(SPY)", _fake_market(dates)),
        apply_env_overrides=False,
    )
    windowed = provider._completed_closes_by_date("SYM000")
    assert max(windowed) == anchor
    assert all(day <= anchor for day in windowed)


# ── 6. 모집단 선별·evidence 각인·env prior ───────────────────────────────────────────────────


def test_top_n_selection_uses_the_liquidity_rank_deterministically():
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    ordered = sorted(panel)
    adv = {sym: float(idx) for idx, sym in enumerate(ordered)}   # 심볼 오름차순 = ADV 오름차순
    provider = _provider(panel, dates, rank_by=adv, top_n=25)
    counts = provider.counts()
    assert counts["universe"] == 25 and counts["rated"] == 25
    # 모집단 = ADV 내림차순 상위 25 = 심볼 역순 상위 25 (하위 15 는 횡단면에 없다).
    assert all(provider.get_residual_momentum(s) is not None for s in ordered[-25:])
    assert all(provider.get_residual_momentum(s) is None for s in ordered[:15])


def test_source_evidence_stamps_contract_control_and_priors():
    dates = _dates(_NEED + 5)
    panel = _panel_for(dates, n_symbols=40, seed=0.00015)
    provider = _provider(panel, dates)
    evidence = provider.source_evidence()
    assert evidence.source == "us_factor_momentum"
    assert evidence.health is EvidenceHealth.LIVE
    revision = evidence.revision or ""
    for token in (
        "rank_ic_spearman", "NEXT_OPEN_TO_CLOSE", "MONTH12", "t2.0",
        ufp.US_COUNTER_TREND_CONTROL, "UNMEASURED_PRIOR",
        f"mindown{_PARAMS.min_down_days}", f"minsym{_PARAMS.min_symbols}",
        "S&P500(SPY)",
    ):
        assert token in revision, token
    assert evidence.as_of == f"{max(dates)[:4]}-{max(dates)[4:6]}-{max(dates)[6:]}T00:00:00+00:00"
    assert 0.0 < (evidence.coverage or 0.0) <= 1.0


@pytest.mark.parametrize(
    ("env_value", "expected_uses_prior"), [("", True), ("abc", True), ("0", True), ("7", False)]
)
def test_env_overrides_fall_back_to_the_kr_prior(monkeypatch, env_value, expected_uses_prior):
    monkeypatch.setenv(ufp.US_FACTOR_DOWN_DAYS_MIN_ENV, env_value)
    resolved = ufp.resolve_us_residual_params(_PARAMS)
    if expected_uses_prior:
        assert resolved.min_down_days == _PARAMS.min_down_days
    else:
        assert resolved.min_down_days == 7
    assert resolved.min_symbols == _PARAMS.min_symbols       # 미설정 축은 prior 그대로
    # 전체 창 파라미터는 절대 건드리지 않는다(승계 = 사본, 재정의 아님).
    assert (resolved.lookback_days, resolved.skip_days, resolved.beta_window) == (
        _PARAMS.lookback_days, _PARAMS.skip_days, _PARAMS.beta_window
    )


def test_computation_ssot_is_the_kernel_not_an_injected_seam():
    """계산 SSOT = 커널 함수 직접 호출. 주입 seam(``compute_residual_map``)은 제거됐다.

    seam 이 남아 있으면 "다른 함수를 먹여 국장과 다른 수학을 돌리는" 이원화 경로가 열린다.
    ``residual_params`` 미지정도 커널 기본값(KR prior)으로 떨어져야 한다 — 미장 전용 숫자 0.
    """
    from stockbot.market_data import factor_momentum as kernel

    assert ufp.compute_residual_momentum_map is kernel.compute_residual_momentum_map
    with pytest.raises(TypeError):
        ufp.UsFactorMomentumProvider("20260904", compute_residual_map=object())
    default_params = ufp.UsFactorMomentumProvider(
        "20260904", apply_env_overrides=False,
    )._params
    assert default_params == kernel.ResidualMomentumParams()


# --------------------------------------------------------------------------- #
# S11-g: 조정기준 봉합면 컷(원장 날짜 파일 stitching → 분할 배수 점프)
# --------------------------------------------------------------------------- #
def test_a_split_sized_jump_omits_that_symbol_with_a_stated_reason():
    """분할 배수 점프가 남은 심볼은 창을 통째로 버린다 — 잔차는 일별 수익의 누적이라
    하루가 12개월 합을 뒤집는다. 다른 심볼의 판정은 그대로다(격리)."""
    dates = _dates(_NEED + 40)
    panel = dict(_panel_for(dates, n_symbols=24, seed=0.0004))
    clean = ufp.UsFactorMomentumProvider(
        max(dates), residual_params=_PARAMS, bars_by_symbol=panel,
        history_calendar_days=len(dates) + 10,
        benchmark_fetch=lambda: ("S&P500(SPY)", _fake_market(dates)),
        apply_env_overrides=False,
    )
    clean_counts = clean.counts()

    victim = "SYM000"
    rows = list(panel[victim])
    half = len(rows) // 2
    # 2:1 분할이 봉합면에 남은 모습(log 0.69 >= 컷 0.4).
    panel[victim] = tuple(
        r if index < half else DailyBar(
            date=r.date, open=r.open / 2, high=r.high / 2, low=r.low / 2,
            close=r.close / 2, volume=r.volume,
        )
        for index, r in enumerate(rows)
    )
    dirty = ufp.UsFactorMomentumProvider(
        max(dates), residual_params=_PARAMS, bars_by_symbol=panel,
        history_calendar_days=len(dates) + 10,
        benchmark_fetch=lambda: ("S&P500(SPY)", _fake_market(dates)),
        apply_env_overrides=False,
    )
    counts = dirty.counts()
    assert counts["corporate_action_dropped"] == 1
    assert counts["rated"] == clean_counts["rated"] - 1
    assert dirty.get_residual_momentum(victim) is None
    assert dirty.tags(victim) == ()
    evidence = dirty.source_evidence()
    assert "adjusted-basis jump" in (evidence.blank_reason or "")
    assert f"cadrop1@{ufp.CORPORATE_ACTION_LOG_RETURN_LIMIT}" in (evidence.revision or "")


def test_the_jump_guard_is_the_us_ssot_not_a_local_copy():
    """임계·판정을 이 모듈이 다시 짜지 않는다(사본 = 이원화)."""
    from stockbot.strategies import us_core_screen

    assert ufp.has_corporate_action_jump is us_core_screen.has_corporate_action_jump
    assert (
        ufp.CORPORATE_ACTION_LOG_RETURN_LIMIT
        is us_core_screen.CORPORATE_ACTION_LOG_RETURN_LIMIT
    )
