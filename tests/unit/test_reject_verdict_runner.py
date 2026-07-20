"""Track2 forward verdict 로더 + 실행기 테스트 (from_dict / 오염 가드 / EOD verdict).

검증:
- RejectRecord(+GateOutcome/UniverseBaseline) to_dict↔from_dict round-trip
- load_reject_records: clean cohort 채택 / 오염(git_sha·policy 불일치·unknown) fail-closed 제외
  / (scan_id, symbol) dedup / from_dict 실패 skip / expected_git_sha=unknown 거부
- run_eod_verdicts: forward provider → EOD verdict(MISSED/GOOD/UNKNOWN)
- KrxDailyForwardProvider: 정상 (high,low) / 빈·예외 fail-soft None
- _kst_trade_date: UTC reject_time → KST 거래일 경계
"""
from __future__ import annotations

import json

import pandas as pd
import pytest
from trade.learn.measurement.reject_tracker import verdict_runner as verdict_runner_module
from trade.learn.measurement.reject_tracker.loader import load_reject_records
from trade.learn.measurement.reject_tracker.models import (
    GATES_IN_ORDER,
    Gate,
    GateOutcome,
    GateResult,
    RejectRecord,
    UniverseBaseline,
    Verdict,
    VerdictParams,
)
from trade.learn.measurement.reject_tracker.verdict_runner import (
    BatchedKrxDailyForwardProvider,
    DailyForwardProvider,
    ForwardFetchError,
    KrxDailyForwardProvider,
    _infer_premarket_git_sha,
    _is_premarket_eod_eligible,
    _kst_trade_date,
    _load_accepted_symbols,
    compute_universe_baseline,
    run_eod_verdicts,
)
from trade.observe.providers.krx_ohlcv import OhlcvSnapshotRow
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.utils.atomic_json import append_jsonl

GOOD_SHA = "7d21a53cab12"
POLICY = "scout_score_v0"
# 08:30 KST = 전일 23:30 UTC → KST 거래일은 다음 UTC날짜. UTC→KST 변환 경계 검증용.
REF_T = "2026-06-01T23:30:00+00:00"  # = 2026-06-02 08:30 KST


def _chain(blocked: Gate) -> tuple[GateOutcome, ...]:
    outcomes = []
    for g in GATES_IN_ORDER:
        if g.order < blocked.order:
            outcomes.append(GateOutcome(g, GateResult.PASS))
        elif g is blocked:
            outcomes.append(GateOutcome(g, GateResult.BLOCK, "blocked"))
        else:
            outcomes.append(GateOutcome(g, GateResult.NOT_EVALUATED))
    return tuple(outcomes)


def _record(
    *,
    symbol: str = "005930",
    scan_id: str = "scan1",
    git_sha: str | None = GOOD_SHA,
    policy: str | None = POLICY,
    blocked: Gate = Gate.SCOUT_SCORE,
    ref: float = 1000.0,
    reject_time: str = REF_T,
) -> RejectRecord:
    ctx: dict[str, str] = {"scan_mode": "PREMARKET"}
    if git_sha is not None:
        ctx["git_sha"] = git_sha
    if policy is not None:
        ctx["selection_policy"] = policy
    return RejectRecord(
        symbol=symbol, market="KR", reject_time=reject_time, scan_id=scan_id,
        reference_price=ref, blocked_gate=blocked, gate_outcomes=_chain(blocked),
        reject_context=ctx,
    )


# ── from_dict round-trip ────────────────────────────────────────────────────

def test_reject_record_round_trip():
    rec = _record(
        ref=1234.5,
        blocked=Gate.RANK_QUOTA,
    )
    rec2 = RejectRecord.from_dict(rec.to_dict())
    assert rec2 == rec


def test_round_trip_with_baseline_and_snapshots():
    base = UniverseBaseline(universe_size=100, accepted_count=10, rejected_count=90)
    rec = RejectRecord(
        symbol="000660", market="KR", reject_time=REF_T, scan_id="s2",
        reference_price=500.0, blocked_gate=Gate.SCOUT_SCORE,
        gate_outcomes=_chain(Gate.SCOUT_SCORE),
        soft_score_snapshot={"scout_score": 0.4, "rvol": 1.2},
        reject_context={"git_sha": GOOD_SHA, "selection_policy": POLICY},
        archetype="VCP", tier_attempted="T1", universe_baseline=base,
    )
    rec2 = RejectRecord.from_dict(rec.to_dict())
    assert rec2 == rec
    assert rec2.universe_baseline == base


def test_gate_outcome_round_trip():
    o = GateOutcome(Gate.DATA_QUALITY, GateResult.BLOCK, "stale")
    assert GateOutcome.from_dict(o.to_dict()) == o


def test_universe_baseline_round_trip_with_forward_fields():
    b = UniverseBaseline(100, 10, 90, universe_hit_count=5, accepted_hit_count=3)
    assert UniverseBaseline.from_dict(b.to_dict()) == b


# ── loader: 오염 cohort fail-closed ──────────────────────────────────────────

def _write(path, records):
    for r in records:
        append_jsonl(path, r.to_dict())


def test_loader_accepts_clean_cohort(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930"), _record(symbol="000660")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 2
    assert res.excluded_contaminated == 0


def test_loader_excludes_wrong_git_sha(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", git_sha="OTHERSHA999")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 0
    assert res.excluded_contaminated == 1


def test_loader_excludes_unknown_git_sha(tmp_path):
    """git_sha=='unknown'(provenance 불명)은 expected와 무관하게 제외."""
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", git_sha="unknown")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 0
    assert res.excluded_contaminated == 1


def test_loader_excludes_wrong_selection_policy(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", policy="magic_weights_v0")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 0
    assert res.excluded_contaminated == 1


def test_loader_excludes_missing_context(tmp_path):
    """reject_context에 git_sha/policy 키 자체가 없으면 제외(구버전 reject)."""
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", git_sha=None, policy=None)])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 0
    assert res.excluded_contaminated == 1


def test_loader_dedups_scan_id_symbol(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", scan_id="s1"), _record(symbol="005930", scan_id="s1")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 1
    assert res.excluded_duplicate == 1


def test_loader_keeps_same_symbol_different_scan(tmp_path):
    """다른 scan(다른 날)의 같은 종목은 보존."""
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", scan_id="s1"), _record(symbol="005930", scan_id="s2")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 2


def test_loader_skips_unparseable_row(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930")])
    append_jsonl(p, {"symbol": "BAD", "garbage": True})  # from_dict KeyError
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 1
    assert res.excluded_parse_error == 1


def test_loader_missing_file_empty(tmp_path):
    res = load_reject_records(
        tmp_path / "nope.jsonl", expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY
    )
    assert res.loaded_count == 0


def test_loader_rejects_unknown_expected_sha(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record()])
    with pytest.raises(ValueError, match="expected_git_sha"):
        load_reject_records(p, expected_git_sha="unknown", expected_selection_policy=POLICY)


def test_loader_rejects_empty_expected_policy(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record()])
    with pytest.raises(ValueError, match="expected_selection_policy"):
        load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy="")


# ── _kst_trade_date: UTC → KST 거래일 ────────────────────────────────────────

def test_kst_trade_date_crosses_utc_midnight():
    """23:30 UTC(06-01) → 08:30 KST(06-02). KST 거래일은 06-02."""
    assert _kst_trade_date("2026-06-01T23:30:00+00:00", "KR") == "20260602"


def test_kst_trade_date_naive_raises():
    with pytest.raises(ValueError, match="tz-aware"):
        _kst_trade_date("2026-06-02T08:30:00", "KR")


# ── run_eod_verdicts ─────────────────────────────────────────────────────────

class _FakeForward:
    def __init__(self, table: dict[str, tuple[float, float]]):
        self._t = table

    def get_daily_high_low(self, symbol, date_yyyymmdd):
        return self._t.get(symbol)


def test_run_eod_missed_when_upside_exceeds():
    rec = _record(symbol="005930", ref=1000.0)
    # high=1100 = +10% ≥ missed(5%) → MISSED
    fwd = _FakeForward({"005930": (1100.0, 990.0)})
    pairs = run_eod_verdicts([rec], fwd, VerdictParams())
    assert pairs[0][1].verdict is Verdict.MISSED_OPPORTUNITY


def test_run_eod_good_when_flat_and_drops():
    rec = _record(symbol="005930", ref=1000.0)
    # high=1010 = +1% ≤ good(2%), low=950 = -5% ≤ -3% → GOOD_REJECT
    fwd = _FakeForward({"005930": (1010.0, 950.0)})
    pairs = run_eod_verdicts([rec], fwd, VerdictParams())
    assert pairs[0][1].verdict is Verdict.GOOD_REJECT


def test_run_eod_unknown_without_forward():
    rec = _record(symbol="005930")
    fwd = _FakeForward({})  # 데이터 없음 → None → UNKNOWN
    pairs = run_eod_verdicts([rec], fwd, VerdictParams())
    assert pairs[0][1].verdict is Verdict.UNKNOWN


# ── KrxDailyForwardProvider fail-soft ────────────────────────────────────────

def _ohlcv_df(high: float, low: float):
    return pd.DataFrame(
        {"시가": [1000.0], "고가": [high], "저가": [low], "종가": [1050.0], "거래량": [10000.0]},
        index=pd.to_datetime(["2026-06-02"]),
    )


def test_krx_forward_returns_high_low():
    p = KrxDailyForwardProvider(fetch_fn=lambda s, e, t: _ohlcv_df(1100.0, 950.0))
    assert p.get_daily_high_low("005930", "20260602") == (1100.0, 950.0)


def test_krx_forward_empty_returns_none():
    p = KrxDailyForwardProvider(fetch_fn=lambda s, e, t: pd.DataFrame())
    assert p.get_daily_high_low("005930", "20260602") is None


def test_krx_forward_exception_returns_none():
    def boom(s, e, t):
        raise RuntimeError("krx down")

    p = KrxDailyForwardProvider(fetch_fn=boom)
    assert p.get_daily_high_low("005930", "20260602") is None


# ── BatchedKrxDailyForwardProvider (by_ticker 1콜/거래일) ──────────────────────

def _ticker_df(rows: dict[str, tuple[float, float]]):
    """{ticker: (high, low)} → parse_ohlcv_by_ticker_frame 필수컬럼 프레임."""
    tickers = list(rows)
    return pd.DataFrame(
        {
            "시가": [1000.0 for _ in tickers],
            "고가": [rows[t][0] for t in tickers],
            "저가": [rows[t][1] for t in tickers],
            "종가": [1050.0 for _ in tickers],
            "거래량": [10000.0 for _ in tickers],
            "시가총액": [1.0e12 for _ in tickers],
        },
        index=tickers,
    )


def test_batched_forward_serves_high_low_from_snapshot():
    # 거래일별 단일 fetch — KOSPI에 005930, KOSDAQ에 035720
    def fetch(date, market):
        if market == "KOSPI":
            return _ticker_df({"005930": (1100.0, 950.0)})
        return _ticker_df({"035720": (220.0, 180.0)})

    p = BatchedKrxDailyForwardProvider(fetch_fn=fetch)
    assert p.get_daily_high_low("005930", "20260604") == (1100.0, 950.0)
    assert p.get_daily_high_low("035720", "20260604") == (220.0, 180.0)
    assert p.get_daily_high_low("999999", "20260604") is None  # 미존재 → None


def test_batched_forward_caches_per_date():
    calls: list[tuple[str, str]] = []

    def fetch(date, market):
        calls.append((date, market))
        return _ticker_df({"005930": (1100.0, 950.0)})

    p = BatchedKrxDailyForwardProvider(fetch_fn=fetch)
    p.get_daily_high_low("005930", "20260604")
    p.get_daily_high_low("005930", "20260604")  # 같은 날 재조회 → 추가 fetch 0
    p.get_daily_high_low("000660", "20260604")
    # 거래일 1개 x market 2개 = 2콜만(종목 수와 무관)
    assert calls == [("20260604", "KOSPI"), ("20260604", "KOSDAQ")]


def test_batched_forward_one_market_fails_other_still_served():
    def fetch(date, market):
        if market == "KOSPI":
            raise RuntimeError("kospi mdc 5xx")
        return _ticker_df({"035720": (220.0, 180.0)})

    p = BatchedKrxDailyForwardProvider(fetch_fn=fetch)
    assert p.get_daily_high_low("035720", "20260604") == (220.0, 180.0)


def test_batched_forward_non_finite_returns_none():
    import math as _m

    def fetch(date, market):
        if market == "KOSPI":
            return _ticker_df({"005930": (_m.nan, 950.0)})  # 비유한 high
        return _ticker_df({})

    p = BatchedKrxDailyForwardProvider(fetch_fn=fetch)
    assert p.get_daily_high_low("005930", "20260604") is None


def test_batched_forward_inverted_high_low_returns_none():
    # 깨진 봉(high < low) → None (inverted로 verdict 만들지 않음)
    def fetch(date, market):
        if market == "KOSPI":
            return _ticker_df({"005930": (900.0, 1100.0)})  # high < low
        return _ticker_df({})

    p = BatchedKrxDailyForwardProvider(fetch_fn=fetch)
    assert p.get_daily_high_low("005930", "20260604") is None


def test_batched_forward_all_markets_fail_raises():
    # 전 market 실패 → 빈 결과를 '기회 없음'으로 위장하지 않고 fail-loud
    def boom(date, market):
        raise RuntimeError("krx down")

    p = BatchedKrxDailyForwardProvider(fetch_fn=boom)
    with pytest.raises(ForwardFetchError, match="all forward markets failed"):
        p.get_daily_high_low("005930", "20260604")


def test_batched_forward_all_markets_empty_raises():
    """로그인 차단이 빈 frame으로 위장돼도 성공으로 계수하지 않는다."""
    p = BatchedKrxDailyForwardProvider(fetch_fn=lambda date, market: _ticker_df({}))

    with pytest.raises(ForwardFetchError, match="all forward markets failed"):
        p.get_daily_high_low("005930", "20260604")


def test_batched_forward_failed_market_not_cached_allows_retry():
    # 첫 호출 전체 실패→raise(미캐시), 둘째 호출 복구 시 정상 fetch
    calls = {"n": 0}

    def flaky(date, market):
        calls["n"] += 1
        if calls["n"] <= 2:  # 첫 라운드(KOSPI+KOSDAQ) 실패
            raise RuntimeError("transient")
        return _ticker_df({"005930": (1100.0, 950.0)})

    p = BatchedKrxDailyForwardProvider(fetch_fn=flaky)
    with pytest.raises(ForwardFetchError):
        p.get_daily_high_low("005930", "20260604")
    # 미캐시 → 재시도가 다시 fetch
    assert p.get_daily_high_low("005930", "20260604") == (1100.0, 950.0)


class _FakeKisDailyBackend:
    def __init__(
        self,
        rows: dict[str, OhlcvSnapshotRow],
        history_rows: tuple[DailyBar, ...] = (),
        *,
        sweep_complete: bool = True,
    ) -> None:
        self.rows = rows
        self.history_rows = history_rows
        self.sweep_complete = sweep_complete
        self.calls: list[tuple[str, str]] = []

    def by_ticker(self, date: str, submarket: str) -> dict[str, OhlcvSnapshotRow]:
        self.calls.append((date, submarket))
        return self.rows

    def history(self, start: str, end: str, ticker: str):
        return self.history_rows


def _snapshot_row(symbol: str, *, high: float, low: float) -> OhlcvSnapshotRow:
    return OhlcvSnapshotRow(
        ticker=symbol,
        open=1000.0,
        high=high,
        low=low,
        close=1050.0,
        volume=10_000.0,
        market_cap_krw=1.0e12,
    )


def test_kis_daily_adapter_satisfies_protocol_and_handles_missing_symbol():
    backend = _FakeKisDailyBackend(
        {"005930": _snapshot_row("005930", high=1100.0, low=950.0)}
    )
    adapter = verdict_runner_module.KisDailyForwardProvider(backend)

    assert isinstance(adapter, DailyForwardProvider)
    assert adapter.get_daily_high_low("005930", "20260604") == (1100.0, 950.0)
    assert adapter.get_daily_high_low("999999", "20260604") is None
    assert backend.calls == [("20260604", "KR"), ("20260604", "KR")]


def test_kis_daily_adapter_rejects_partial_universe_snapshot():
    backend = _FakeKisDailyBackend(
        {"005930": _snapshot_row("005930", high=1100.0, low=950.0)},
        sweep_complete=False,
    )
    adapter = verdict_runner_module.KisDailyForwardProvider(backend)

    with pytest.raises(ForwardFetchError, match="partial universe"):
        adapter.get_snapshot("20260604")


def test_krx_failure_falls_back_to_kis_and_produces_known_verdict():
    kis = verdict_runner_module.KisDailyForwardProvider(
        _FakeKisDailyBackend(
            {"005930": _snapshot_row("005930", high=1100.0, low=950.0)}
        )
    )
    krx = BatchedKrxDailyForwardProvider(
        fetch_fn=lambda date, market: _ticker_df({}),
        require_all_markets=True,
    )
    source = verdict_runner_module.KrxFirstKisForwardSource(krx, kis)

    pairs = run_eod_verdicts([_record(symbol="005930", ref=1000.0)], source, VerdictParams())

    assert pairs[0][1].verdict is Verdict.MISSED_OPPORTUNITY


def test_kis_unconfigured_does_not_attempt_fallback():
    attempts = {"n": 0}

    def forbidden_fallback(path: str, today: str):
        attempts["n"] += 1
        raise AssertionError("KIS fallback must remain opt-in")

    source = verdict_runner_module.build_forward_source(
        kis_env_file=None,
        today_yyyymmdd="20260604",
        kis_source_factory=forbidden_fallback,
        krx_by_ticker_fetch_fn=lambda date, market: _ticker_df({}),
    )
    with pytest.raises(ForwardFetchError, match="all forward markets failed"):
        source.get_daily_high_low("005930", "20260604")

    assert attempts["n"] == 0


def test_kis_opt_in_is_built_lazily_only_after_krx_failure():
    attempts = {"n": 0}
    kis = verdict_runner_module.KisDailyForwardProvider(
        _FakeKisDailyBackend(
            {"005930": _snapshot_row("005930", high=1100.0, low=950.0)}
        )
    )

    def build_kis(path: str, today: str):
        attempts["n"] += 1
        return kis

    healthy = verdict_runner_module.build_forward_source(
        kis_env_file="/opaque/trade.env",
        today_yyyymmdd="20260604",
        kis_source_factory=build_kis,
        krx_by_ticker_fetch_fn=lambda date, market: _ticker_df(
            {"005930": (1090.0, 960.0)}
        ),
    )
    assert healthy.get_daily_high_low("005930", "20260604") == (1090.0, 960.0)
    assert attempts["n"] == 0

    blocked = verdict_runner_module.build_forward_source(
        kis_env_file="/opaque/trade.env",
        today_yyyymmdd="20260604",
        kis_source_factory=build_kis,
        krx_by_ticker_fetch_fn=lambda date, market: _ticker_df({}),
    )
    assert blocked.get_daily_high_low("005930", "20260604") == (1100.0, 950.0)
    assert blocked.get_daily_high_low("005930", "20260604") == (1100.0, 950.0)
    assert attempts["n"] == 1


def test_krx_history_exception_falls_back_to_same_kis_source():
    def broken_history(start: str, end: str, symbol: str):
        raise RuntimeError("KRX history blocked")

    expected = (
        DailyBar("20260604", open=1000.0, high=1100.0, low=950.0, close=1050.0, volume=10_000.0),
    )
    krx = BatchedKrxDailyForwardProvider(history_fetch_fn=broken_history)
    kis = verdict_runner_module.KisDailyForwardProvider(
        _FakeKisDailyBackend({}, history_rows=expected)
    )
    source = verdict_runner_module.KrxFirstKisForwardSource(krx, kis)

    assert source.get_daily_history("20260601", "20260605", "005930") == expected


# ── _is_premarket_eod_eligible (intraday look-ahead 게이트) ───────────────────

def test_premarket_reject_is_eod_eligible():
    # 2026-06-03T23:30 UTC = 2026-06-04 08:30 KST (장 시작 전) → True
    assert _is_premarket_eod_eligible("2026-06-03T23:30:00+00:00", "KR") is True


def test_intraday_reject_not_eod_eligible():
    # 2026-06-04T01:00 UTC = 2026-06-04 10:00 KST (장중) → False (look-ahead 오염)
    assert _is_premarket_eod_eligible("2026-06-04T01:00:00+00:00", "KR") is False


def test_session_open_boundary_not_eligible():
    # 정확히 09:00 KST = 2026-06-04T00:00 UTC → False (09:00 이후 고가 포함 가능)
    assert _is_premarket_eod_eligible("2026-06-04T00:00:00+00:00", "KR") is False


def test_premarket_eligible_naive_raises():
    with pytest.raises(ValueError, match="tz-aware"):
        _is_premarket_eod_eligible("2026-06-04T08:30:00", "KR")


# ── universe baseline (분모) ──────────────────────────────────────────────────

def _ohlcv_full_df(rows: dict[str, tuple[float, float, float]]):
    """{ticker: (high, low, close)} → parse_ohlcv_by_ticker_frame 필수컬럼 프레임."""
    tickers = list(rows)
    return pd.DataFrame(
        {
            "시가": [1000.0 for _ in tickers],
            "고가": [rows[t][0] for t in tickers],
            "저가": [rows[t][1] for t in tickers],
            "종가": [rows[t][2] for t in tickers],
            # 유동(close*volume=turnover 큼) → size-aware 왕복비용 무시가능 → verdict-로직 의도 보존.
            # thin-name이 size-aware 비용으로 verdict 뒤집히는 검증은 test_reject_tracker의 전용 테스트.
            "거래량": [100_000_000.0 for _ in tickers],
            "시가총액": [1.0e12 for _ in tickers],
        },
        index=tickers,
    )


def test_compute_universe_baseline_hit_and_accepted():
    # forward 06-04: A 고가 +10%(hit), B 고가 +2%(miss). reference 06-02 종가 100.
    # 06-03 휴장(빈) → resolver가 06-02로 후방 probe. accepted={A}.
    def fetch(date, market):
        if market != "KOSPI":  # KOSDAQ 비움(단일 market 표본)
            return _ohlcv_full_df({})
        if date == "20260604":
            return _ohlcv_full_df({"A": (110.0, 95.0, 108.0), "B": (102.0, 98.0, 101.0)})
        if date == "20260603":
            return _ohlcv_full_df({})  # 휴장
        if date == "20260602":
            return _ohlcv_full_df({"A": (101.0, 99.0, 100.0), "B": (101.0, 99.0, 100.0)})
        return _ohlcv_full_df({})

    base = compute_universe_baseline(
        ["20260604"], {"A"}, VerdictParams(), markets=("KOSPI",),
        fetch_fn=fetch, min_reference_symbols=1,
    )
    assert base is not None
    assert base.universe_size == 2          # A, B
    assert base.universe_hit_count == 1     # A만 +10% ≥ 5
    assert base.accepted_count == 1         # A
    assert base.accepted_hit_count == 1     # A hit


def test_compute_universe_baseline_no_reference_returns_none():
    # forward만 있고 직전 거래일이 max_back 내 전부 휴장 → reference 없음 → None
    def fetch(date, market):
        if market == "KOSPI" and date == "20260604":
            return _ohlcv_full_df({"A": (110.0, 95.0, 108.0)})
        return _ohlcv_full_df({})  # 그 외 전부 빈(휴장 가정)

    base = compute_universe_baseline(
        ["20260604"], set(), VerdictParams(), markets=("KOSPI",),
        fetch_fn=fetch, min_reference_symbols=1,
    )
    assert base is None


def test_compute_universe_baseline_skips_symbol_without_reference():
    # forward에 있지만 reference에 없는 종목은 기저율 표본에서 제외(날조 금지)
    def fetch(date, market):
        if market != "KOSPI":
            return _ohlcv_full_df({})
        if date == "20260604":
            return _ohlcv_full_df({"A": (110.0, 95.0, 108.0), "NEW": (200.0, 150.0, 190.0)})
        if date == "20260602":
            return _ohlcv_full_df({"A": (101.0, 99.0, 100.0)})  # NEW 신규상장(reference 없음)
        return _ohlcv_full_df({})

    base = compute_universe_baseline(
        ["20260604"], set(), VerdictParams(), markets=("KOSPI",),
        fetch_fn=fetch, min_reference_symbols=1,
    )
    assert base is not None
    assert base.universe_size == 1          # A만(NEW 제외)
    assert base.universe_hit_count == 1


# ── _load_accepted_symbols ───────────────────────────────────────────────────

def test_load_accepted_symbols_from_candidate_file(tmp_path):
    p = tmp_path / "cands.json"
    p.write_text(json.dumps({
        "market": "KR",
        "candidates": [{"symbol": "005930"}, {"symbol": "000660"}, {"no_symbol": True}]
    }))
    assert _load_accepted_symbols(str(p), market="KR") == {"005930", "000660"}


def test_load_accepted_symbols_market_mismatch_fail_closed(tmp_path):
    # 파일 market != cohort market → accepted set 무시(엉뚱한 스캔 혼입 방지)
    p = tmp_path / "cands.json"
    p.write_text(json.dumps({"market": "US", "candidates": [{"symbol": "AAPL"}]}))
    assert _load_accepted_symbols(str(p), market="KR") == set()


def test_load_accepted_symbols_missing_file_empty(tmp_path):
    assert _load_accepted_symbols(str(tmp_path / "nope.json"), market="KR") == set()


def test_load_accepted_symbols_none_arg_empty():
    assert _load_accepted_symbols(None, market="KR") == set()


# ── _infer_premarket_git_sha (launchd 자동화: 파일에서 코호트 sha 추론) ─────────

# 08:30 KST(premarket) vs 10:00 KST(intraday) reject_time
_PREMARKET_T = "2026-06-03T23:30:00+00:00"  # = 06-04 08:30 KST
_INTRADAY_T = "2026-06-04T01:00:00+00:00"   # = 06-04 10:00 KST


def test_infer_premarket_git_sha_picks_premarket_cohort(tmp_path):
    # 한 파일에 premarket(SHA_A)+intraday(SHA_B 다수) 섞여도 premarket sha를 골라야 함
    p = tmp_path / "r.jsonl"
    _write(p, [
        _record(symbol="005930", git_sha="SHA_A", reject_time=_PREMARKET_T),
        _record(symbol="000660", git_sha="SHA_A", reject_time=_PREMARKET_T),
        _record(symbol="035720", git_sha="SHA_B", reject_time=_INTRADAY_T),
        _record(symbol="012345", git_sha="SHA_B", reject_time=_INTRADAY_T),
        _record(symbol="067890", git_sha="SHA_B", reject_time=_INTRADAY_T),
    ])
    assert _infer_premarket_git_sha(str(p), "KR") == "SHA_A"


def test_infer_premarket_git_sha_none_when_only_intraday(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="035720", git_sha="SHA_B", reject_time=_INTRADAY_T)])
    assert _infer_premarket_git_sha(str(p), "KR") is None


def test_infer_premarket_git_sha_missing_file_none(tmp_path):
    assert _infer_premarket_git_sha(str(tmp_path / "nope.jsonl"), "KR") is None


def test_baseline_partial_market_coverage_skips_date():
    # 한 market(KOSDAQ) fetch가 raise → full coverage 실패 → 그 forward date skip → None
    def fetch(date, market):
        if market == "KOSDAQ":
            raise RuntimeError("kosdaq mdc down")
        return _ohlcv_full_df({"A": (110.0, 95.0, 108.0)})

    base = compute_universe_baseline(
        ["20260604"], set(), VerdictParams(), fetch_fn=fetch, min_reference_symbols=1
    )
    assert base is None  # forward coverage 불완전 → 표본 0 → None


def test_baseline_unmeasurable_accepted_kept_as_unknown():
    # accepted "GHOST"가 forward에 없음(거래정지) → 조용한 제외 대신 UNKNOWN으로 accepted_count 보존
    def fetch(date, market):
        if market != "KOSPI":
            return _ohlcv_full_df({})
        if date == "20260604":
            return _ohlcv_full_df({"A": (110.0, 95.0, 108.0)})  # GHOST 없음
        if date == "20260602":
            return _ohlcv_full_df({"A": (101.0, 99.0, 100.0)})
        return _ohlcv_full_df({})

    base = compute_universe_baseline(
        ["20260604"], {"A", "GHOST"}, VerdictParams(), markets=("KOSPI",), fetch_fn=fetch,
        min_reference_symbols=1,
    )
    assert base is not None
    assert base.accepted_count == 2          # A(측정) + GHOST(UNKNOWN) — 조용히 안 줄음
    assert base.accepted_hit_count == 1      # A만 hit, GHOST는 UNKNOWN(hit 아님)
    assert base.universe_size == 2           # A(측정) + GHOST(UNKNOWN 표현)
