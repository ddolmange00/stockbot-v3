"""Track2 forward verdict 로더 + 실행기 테스트 (from_dict / 오염 가드 / EOD verdict).

검증:
- RejectRecord(+GateOutcome/UniverseBaseline) to_dict↔from_dict round-trip
- load_reject_records: clean cohort 채택 / 오염(git_sha·policy 불일치·unknown) fail-closed 제외
  / (scan_id, symbol) dedup / from_dict 실패 skip / expected_git_sha=unknown 거부
- run_eod_verdicts: forward provider → EOD verdict(MISSED/GOOD/UNKNOWN)
- ArchiveForwardSource(DK-18 S8-c): 로컬 봉 아카이브 단일 소스 — 스냅샷 캐시/깨진 봉 None/
  결손 fail-loud/휴장 빈 스냅샷/as-of 이후 PENDING (네트워크·KRX 로그인 0)
- _kst_trade_date: UTC reject_time → KST 거래일 경계
"""
from __future__ import annotations

import json
from datetime import datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource
from stockbot.learning.measurement.reject_tracker import verdict_runner as verdict_runner_module
from stockbot.learning.measurement.reject_tracker.loader import load_reject_records
from stockbot.learning.measurement.reject_tracker.models import (
    GATES_IN_ORDER,
    Gate,
    GateOutcome,
    GateResult,
    RejectRecord,
    UniverseBaseline,
    Verdict,
    VerdictParams,
)
from stockbot.learning.measurement.reject_tracker.verdict_runner import (
    ArchiveForwardSource,
    DailyForwardProvider,
    ForwardFetchError,
    _infer_premarket_git_sha,
    _is_premarket_eod_eligible,
    _kst_trade_date,
    _load_accepted_symbols,
    compute_universe_baseline,
    run_eod_verdicts,
)
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.utils.atomic_json import append_jsonl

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


# ── ArchiveForwardSource (로컬 봉 아카이브 단일 소스, DK-18 S8-c) ─────────────
#
# 구 테스트는 pykrx 프레임 stub 을 KRX provider 에 꽂았다. MDC 계정 폐기로 그 경로가 사라졌으므로
# 이제는 **fake MarketQuery**(무네트워크·무DB)를 ArchiveBarSource 에 주입해 같은 계약을 검증한다.

_KST_TZ = ZoneInfo("Asia/Seoul")


def _ts(yyyymmdd: str) -> int:
    return int(
        datetime.strptime(yyyymmdd, "%Y%m%d").replace(tzinfo=_KST_TZ).timestamp()
    )


class _FakeMarketQuery:
    """marketdata.query.MarketQuery 의 읽기 계약만 흉내내는 무DB 스텁.

    ``rows`` = {YYYYMMDD: {market: {6자리티커: (high, low, close)}}} — 아카이브 횡단면은
    ``A`` 접두 심볼로 저장되므로 여기서도 접두를 붙여 경계 변환(접두 제거)까지 태운다.
    """

    def __init__(
        self,
        rows: dict[str, dict[str, dict[str, tuple[float, float, float]]]],
        *,
        calendar: tuple[str, ...] = (),
        bars: dict[str, tuple] | None = None,
    ) -> None:
        self.rows = rows
        self.calendar = calendar or tuple(sorted(rows))
        self._bars = bars or {}
        self.cross_section_calls: list[tuple[str, str]] = []
        self.closed = False

    def trading_days(self, start_ts: int, end_ts: int, *, code: str = "U001") -> list[int]:
        return [_ts(d) for d in self.calendar if start_ts <= _ts(d) <= end_ts]

    def cross_section(
        self, ts: int, *, market: str | None = None, instrument: str | None = "ST",
        tradable_only: bool = True,
    ) -> list[dict]:
        date = datetime.fromtimestamp(ts, _KST_TZ).strftime("%Y%m%d")
        self.cross_section_calls.append((date, market))
        day = self.rows.get(date, {}).get(market, {})
        return [
            {
                "symbol": "A" + ticker, "open": 1000.0, "high": hi, "low": lo,
                "close": close, "volume": 100_000_000.0, "tradable": 1, "source": "krx",
                "market_cap": 1.0e12, "turnover": 1.0e11,
            }
            for ticker, (hi, lo, close) in day.items()
        ]

    def bars(self, symbol: str, timeframe: str, **_kwargs) -> list:
        return list(self._bars.get(symbol, ()))

    def close(self) -> None:
        self.closed = True


def _archive_source(
    rows: dict[str, dict[str, dict[str, tuple[float, float, float]]]],
    **kwargs,
) -> tuple[ArchiveForwardSource, _FakeMarketQuery]:
    q = _FakeMarketQuery(rows, **kwargs)
    return ArchiveForwardSource(ArchiveBarSource(query=q)), q


def test_archive_forward_serves_high_low_from_both_submarkets():
    src, _q = _archive_source({
        "20260604": {
            "KOSPI": {"005930": (1100.0, 950.0, 1050.0)},
            "KOSDAQ": {"035720": (220.0, 180.0, 200.0)},
        }
    })

    assert src.get_daily_high_low("005930", "20260604") == (1100.0, 950.0)
    assert src.get_daily_high_low("035720", "20260604") == (220.0, 180.0)
    assert src.get_daily_high_low("999999", "20260604") is None  # 미존재 → None


def test_archive_forward_caches_per_date():
    src, q = _archive_source({
        "20260604": {
            "KOSPI": {"005930": (1100.0, 950.0, 1050.0)},
            "KOSDAQ": {"035720": (220.0, 180.0, 200.0)},
        }
    })
    assert src.as_of == "20260604"   # as-of 확정(캘린더 후방 probe)까지 마친 뒤 계수 시작
    q.cross_section_calls.clear()

    src.get_daily_high_low("005930", "20260604")
    src.get_daily_high_low("005930", "20260604")  # 같은 날 재조회 → 추가 조회 0
    src.get_daily_high_low("035720", "20260604")

    # 거래일 1개 x 하위시장 2개 = 2회만(종목 수와 무관)
    assert q.cross_section_calls == [("20260604", "KOSPI"), ("20260604", "KOSDAQ")]


def test_archive_forward_non_finite_returns_none():
    src, _q = _archive_source({
        "20260604": {"KOSPI": {"005930": (float("nan"), 950.0, 1050.0)}, "KOSDAQ": {}}
    })
    assert src.get_daily_high_low("005930", "20260604") is None


def test_archive_forward_inverted_high_low_returns_none():
    # 깨진 봉(high < low) → None (inverted로 verdict 만들지 않음)
    src, _q = _archive_source({
        "20260604": {"KOSPI": {"005930": (900.0, 1100.0, 1000.0)}, "KOSDAQ": {}}
    })
    assert src.get_daily_high_low("005930", "20260604") is None


def test_archive_forward_missing_trading_day_rows_raises():
    """거래일인데 0행 = 아카이브 결손 → 빈 스냅샷을 '기회 없음'으로 위장하지 않고 fail-loud."""
    src, _q = _archive_source(
        {
            "20260603": {"KOSPI": {}, "KOSDAQ": {}},   # 거래일인데 0행 = 결손
            "20260604": {"KOSPI": {"005930": (1100.0, 950.0, 1050.0)}, "KOSDAQ": {}},
        },
        calendar=("20260603", "20260604"),
    )
    assert src.as_of == "20260604"  # 결손일 뒤에 데이터가 있으므로 미도래(PENDING)가 아니다
    with pytest.raises(ForwardFetchError, match="no KR cross-section rows"):
        src.get_snapshot("20260603")


def test_archive_forward_non_trading_day_is_empty_not_an_error():
    """휴장일은 결손이 아니다 — 빈 스냅샷(그 날 skip)이지 fail-loud 대상이 아니다."""
    src, _q = _archive_source(
        {"20260604": {"KOSPI": {"005930": (1100.0, 950.0, 1050.0)}, "KOSDAQ": {}}},
        calendar=("20260602", "20260604"),
    )
    # 20260603 = as-of 이전이지만 캘린더에 없는 날(휴장) → 결손이 아니라 빈 스냅샷
    assert src.get_snapshot("20260603") == {}


def test_archive_forward_beyond_as_of_is_pending_not_empty():
    """아카이브 최신일 이후 = 미도래(PENDING). 0(기회 없음)으로 강등하지 않는다."""
    src, _q = _archive_source(
        {"20260604": {"KOSPI": {"005930": (1100.0, 950.0, 1050.0)}, "KOSDAQ": {}}},
        calendar=("20260604", "20260605"),
    )

    assert src.as_of == "20260604"
    assert src.is_pending("20260605") is True
    assert src.is_pending("20260604") is False
    with pytest.raises(ForwardFetchError, match="beyond the archive as-of"):
        src.get_snapshot("20260605")


def test_archive_forward_provenance_records_as_of_and_price_basis():
    src, _q = _archive_source({
        "20260604": {"KOSPI": {"005930": (1100.0, 950.0, 1050.0)}, "KOSDAQ": {}}
    })
    prov = src.provenance()

    assert prov["bars_source"] == "local_archive_sqlite"
    assert prov["archive_as_of"] == "20260604"
    assert prov["cross_section_price_basis"] == "raw"      # reference_price 와 같은 축
    assert prov["history_price_basis"] == "adjusted"
    assert "removed" in prov["krx_mdc"]


def test_archive_forward_produces_known_verdict_end_to_end():
    src, _q = _archive_source({
        "20260602": {"KOSPI": {"005930": (1100.0, 950.0, 1050.0)}, "KOSDAQ": {}}
    })

    pairs = run_eod_verdicts([_record(symbol="005930", ref=1000.0)], src, VerdictParams())

    assert pairs[0][1].verdict is Verdict.MISSED_OPPORTUNITY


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


def test_archive_failure_falls_back_to_kis_and_produces_known_verdict():
    kis = verdict_runner_module.KisDailyForwardProvider(
        _FakeKisDailyBackend(
            {"005930": _snapshot_row("005930", high=1100.0, low=950.0)}
        )
    )
    # 아카이브가 그 거래일을 아직 수집하지 못한 상태(결손) → KIS 폴백이 메운다.
    archive, _q = _archive_source(
        {
            "20260602": {"KOSPI": {}, "KOSDAQ": {}},                     # 결손
            "20260603": {"KOSPI": {"000660": (1.0, 1.0, 1.0)}, "KOSDAQ": {}},
        },
        calendar=("20260602", "20260603"),
    )
    source = verdict_runner_module.ArchiveFirstKisForwardSource(archive, kis)

    pairs = run_eod_verdicts([_record(symbol="005930", ref=1000.0)], source, VerdictParams())

    assert pairs[0][1].verdict is Verdict.MISSED_OPPORTUNITY


def test_kis_unconfigured_does_not_attempt_fallback():
    attempts = {"n": 0}

    def forbidden_fallback(path: str, today: str):
        attempts["n"] += 1
        raise AssertionError("KIS fallback must remain opt-in")

    archive, _q = _archive_source(
        {
            "20260604": {"KOSPI": {}, "KOSDAQ": {}},                     # 결손
            "20260605": {"KOSPI": {"000660": (1.0, 1.0, 1.0)}, "KOSDAQ": {}},
        },
        calendar=("20260604", "20260605"),
    )
    source = verdict_runner_module.build_forward_source(
        archive_source=archive,
        kis_env_file=None,
        today_yyyymmdd="20260604",
        kis_source_factory=forbidden_fallback,
    )
    with pytest.raises(ForwardFetchError, match="no KR cross-section rows"):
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

    healthy_archive, _q1 = _archive_source({
        "20260604": {"KOSPI": {"005930": (1090.0, 960.0, 1000.0)}, "KOSDAQ": {}}
    })
    healthy = verdict_runner_module.build_forward_source(
        archive_source=healthy_archive,
        kis_env_file="/opaque/trade.env",
        today_yyyymmdd="20260604",
        kis_source_factory=build_kis,
    )
    assert healthy.get_daily_high_low("005930", "20260604") == (1090.0, 960.0)
    assert attempts["n"] == 0

    blocked_archive, _q2 = _archive_source(
        {
            "20260604": {"KOSPI": {}, "KOSDAQ": {}},                     # 결손
            "20260605": {"KOSPI": {"000660": (1.0, 1.0, 1.0)}, "KOSDAQ": {}},
        },
        calendar=("20260604", "20260605"),
    )
    blocked = verdict_runner_module.build_forward_source(
        archive_source=blocked_archive,
        kis_env_file="/opaque/trade.env",
        today_yyyymmdd="20260604",
        kis_source_factory=build_kis,
    )
    assert blocked.get_daily_high_low("005930", "20260604") == (1100.0, 950.0)
    assert blocked.get_daily_high_low("005930", "20260604") == (1100.0, 950.0)
    assert attempts["n"] == 1


def test_archive_history_exception_falls_back_to_same_kis_source():
    expected = (
        DailyBar("20260604", open=1000.0, high=1100.0, low=950.0, close=1050.0, volume=10_000.0),
    )

    class _BrokenHistoryArchive:
        def get_daily_history(self, start: str, end: str, symbol: str):
            raise ForwardFetchError("archive history unreadable")

    kis = verdict_runner_module.KisDailyForwardProvider(
        _FakeKisDailyBackend({}, history_rows=expected)
    )
    source = verdict_runner_module.ArchiveFirstKisForwardSource(
        _BrokenHistoryArchive(), kis
    )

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

def _rows(day: dict[str, tuple[float, float, float]]) -> dict[str, OhlcvSnapshotRow]:
    """{ticker: (high, low, close)} → 스냅샷 행(소스가 이미 파싱해 내는 모양).

    유동(close*volume=turnover 큼) → size-aware 왕복비용 무시가능 → verdict-로직 의도 보존.
    thin-name이 size-aware 비용으로 verdict 뒤집히는 검증은 test_reject_tracker의 전용 테스트.
    """
    return {
        t: OhlcvSnapshotRow(
            ticker=t, open=1000.0, high=hi, low=lo, close=close,
            volume=100_000_000.0, market_cap_krw=1.0e12,
        )
        for t, (hi, lo, close) in day.items()
    }


def _snapshots(days: dict[str, dict[str, tuple[float, float, float]]]):
    """날짜별 스냅샷 provider(무네트워크). 미등재 날짜 = 휴장(빈 스냅샷 → 그 날 skip)."""
    table = {date: _rows(day) for date, day in days.items()}
    return lambda date: dict(table.get(date, {}))


def test_compute_universe_baseline_hit_and_accepted():
    # forward 06-04: A 고가 +10%(hit), B 고가 +2%(miss). reference 06-02 종가 100.
    # 06-03 휴장(빈) → resolver가 06-02로 후방 probe. accepted={A}.
    snapshots = _snapshots({
        "20260604": {"A": (110.0, 95.0, 108.0), "B": (102.0, 98.0, 101.0)},
        # 20260603 미등재 = 휴장 → resolver 가 20260602 로 후방 probe
        "20260602": {"A": (101.0, 99.0, 100.0), "B": (101.0, 99.0, 100.0)},
    })

    base = compute_universe_baseline(
        ["20260604"], {"A"}, VerdictParams(),
        snapshot_provider=snapshots, min_reference_symbols=1,
    )
    assert base is not None
    assert base.universe_size == 2          # A, B
    assert base.universe_hit_count == 1     # A만 +10% ≥ 5
    assert base.accepted_count == 1         # A
    assert base.accepted_hit_count == 1     # A hit


def test_compute_universe_baseline_no_reference_returns_none():
    # forward만 있고 직전 거래일이 max_back 내 전부 휴장 → reference 없음 → None
    snapshots = _snapshots({"20260604": {"A": (110.0, 95.0, 108.0)}})

    base = compute_universe_baseline(
        ["20260604"], set(), VerdictParams(),
        snapshot_provider=snapshots, min_reference_symbols=1,
    )
    assert base is None


def test_compute_universe_baseline_skips_symbol_without_reference():
    # forward에 있지만 reference에 없는 종목은 기저율 표본에서 제외(날조 금지)
    snapshots = _snapshots({
        "20260604": {"A": (110.0, 95.0, 108.0), "NEW": (200.0, 150.0, 190.0)},
        "20260602": {"A": (101.0, 99.0, 100.0)},  # NEW 신규상장(reference 없음)
    })

    base = compute_universe_baseline(
        ["20260604"], set(), VerdictParams(),
        snapshot_provider=snapshots, min_reference_symbols=1,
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
    # 스냅샷 소스가 결손 fail-loud → 그 forward date skip → 표본 0 → None
    def unavailable(date):
        raise ForwardFetchError(f"archive has no KR cross-section rows for {date}")

    base = compute_universe_baseline(
        ["20260604"], set(), VerdictParams(),
        snapshot_provider=unavailable, min_reference_symbols=1,
    )
    assert base is None  # forward coverage 불완전 → 표본 0 → None


def test_baseline_unmeasurable_accepted_kept_as_unknown():
    # accepted "GHOST"가 forward에 없음(거래정지) → 조용한 제외 대신 UNKNOWN으로 accepted_count 보존
    snapshots = _snapshots({
        "20260604": {"A": (110.0, 95.0, 108.0)},  # GHOST 없음
        "20260602": {"A": (101.0, 99.0, 100.0)},
    })

    base = compute_universe_baseline(
        ["20260604"], {"A", "GHOST"}, VerdictParams(),
        snapshot_provider=snapshots, min_reference_symbols=1,
    )
    assert base is not None
    assert base.accepted_count == 2          # A(측정) + GHOST(UNKNOWN) — 조용히 안 줄음
    assert base.accepted_hit_count == 1      # A만 hit, GHOST는 UNKNOWN(hit 아님)
    assert base.universe_size == 2           # A(측정) + GHOST(UNKNOWN 표현)
