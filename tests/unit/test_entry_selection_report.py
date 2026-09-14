"""M-harness offline — entry_selection_report (real-path vs enter-at-open expectancy).

E2E(실 로직·mock 0): real-path = ShadowBook 이 counterfactual 파티션에 실제 기록한 trade_events,
baseline = load_and_replay 가 candidate 파일 전 후보를 open 진입(fetch_fn 주입=결정론 forward OHLC).
comparator 는 두 기산출을 조합하고 gross_r_lift 를 계산한다(재구현 0 — §7-8③).
"""
from __future__ import annotations

from datetime import UTC, datetime

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.measurement.entry_selection_report import (
    EntrySelectionReport,
    build_entry_selection_report,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.utils.atomic_json import write_json

_TS = "2026-06-26T01:00:00+00:00"  # 금요일(SH-10: 관리 패스는 거래일 세션만)
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_NOW_ISO = "2026-12-31T10:00:00+00:00"  # 전 forward 세션 완료(look-ahead 게이트 통과)
_RUN = "counterfactual-20260626010000-ab12"


# ── real-path 픽스처 (ShadowBook E2E — test_shadow_trade_summary 동형) ──────────────
def _cand(symbol="005930", *, stop=70000.0) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=stop,
    )


def _snap(symbol="005930", *, price=72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _real_partition(tmp_path):
    """진입 후 stop-out 1건(gross_r<0) 을 실제 기록한 counterfactual 파티션 반환."""
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    book = ShadowBook(log_dir, run_id=_RUN)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # <stop → stop-out
    return log_dir


# ── baseline 픽스처 (candidate 파일 + 결정론 forward OHLC) ──────────────────────────
class _FrameStub:
    """pandas-like frame stub(backtest_overfitting_runner fetch 계약 — .empty/.columns/.index/[col])."""

    def __init__(self, rows: list[dict]):
        self._rows = rows
        self.empty = not rows
        self.columns = ["시가", "고가", "저가", "종가", "거래량"]
        self.index = [r["date"] for r in rows]

    def __getitem__(self, col: str):
        return {r["date"]: r[col] for r in self._rows}


def _bar(date, o, h, low, c, v=100_000_000.0):
    return {"date": date, "시가": o, "고가": h, "저가": low, "종가": c, "거래량": v}


def _make_fetch(history):
    def fetch_fn(start, end, ticker):
        return _FrameStub([b for b in history.get(ticker, []) if start <= b["date"] <= end])
    return fetch_fn


def _baseline_candidate_file(tmp_path):
    """1 후보(scenario_stop) candidate 파일 + 그 심볼의 forward OHLC history 반환."""
    path = tmp_path / "KR_PREMARKET_2026-06-27.json"
    write_json(path, {
        "schema_version": "candidate.v1", "market": "KR",
        "trading_date": "2026-06-27",
        "created_at_utc": "2026-06-26T23:40:00+00:00",  # 09:00 KST 전 = look-ahead safe
        "candidates": [{"symbol": "005930", "rank": 1, "engine_votes": ["T1"],
                        "scenario_stop": 68000.0}],
    })
    history = {"005930": [
        _bar("20260626", 69500, 70200, 69000, 70000),  # PRIOR 세션(reference/turnover 기준 — 필수)
        _bar("20260627", 70000, 71000, 69000, 70500),  # entry 세션(open=진입가)
        _bar("20260630", 70500, 72000, 70000, 71500),
        _bar("20260701", 71500, 73000, 71000, 72500),
        _bar("20260702", 72500, 74000, 72000, 73500),
    ]}
    return str(path), history


# ── 테스트 ────────────────────────────────────────────────────────────────────
def test_report_wires_both_sides_and_computes_lift(tmp_path):
    """real-path(선택층) + enter-at-open(무선택) 조합 → gross_r_lift = real_avg - baseline_mean."""
    log_dir = _real_partition(tmp_path)
    cand_path, history = _baseline_candidate_file(tmp_path)
    report = build_entry_selection_report(
        partition_dir=log_dir, candidate_paths=[cand_path], now_iso=_NOW_ISO,
        forward_days=3, fetch_fn=_make_fetch(history),
    )
    assert isinstance(report, EntrySelectionReport)
    # real-path: 1 청산 loss(gross<0)
    assert report.real_n_closed == 1
    assert report.real_avg_gross_r is not None and report.real_avg_gross_r < 0
    assert sum(report.real_exit_reasons.values()) == 1
    # baseline: 후보 1개 open 진입(campaign 성립)
    assert report.baseline_n_campaigns >= 1
    # lift = real - baseline (round 4) — 조합 산식 검증
    assert report.gross_r_lift == round(
        report.real_avg_gross_r - report.baseline_mean_gross_r, 4)


def test_dates_filter_scopes_real_path(tmp_path):
    """dates 필터는 real-path 만 좁힌다(baseline 은 caller 의 candidate_paths). 범위 밖 → real 0·lift None."""
    log_dir = _real_partition(tmp_path)
    cand_path, history = _baseline_candidate_file(tmp_path)
    fetch = _make_fetch(history)
    # 진입일 포함 → real 계수
    incl = build_entry_selection_report(
        partition_dir=log_dir, candidate_paths=[cand_path], now_iso=_NOW_ISO,
        dates=["2026-06-26"], forward_days=3, fetch_fn=fetch)
    assert incl.real_n_closed == 1 and incl.gross_r_lift is not None
    assert incl.dates == ("2026-06-26",)
    # 범위 밖 → real 0건 → avg None → lift None(정직·날조 0 아님)
    excl = build_entry_selection_report(
        partition_dir=log_dir, candidate_paths=[cand_path], now_iso=_NOW_ISO,
        dates=["2099-01-01"], forward_days=3, fetch_fn=fetch)
    assert excl.real_n_closed == 0
    assert excl.real_avg_gross_r is None and excl.gross_r_lift is None


def test_offline_empty_partition_baseline_only(tmp_path):
    """봇 미가동(파티션 부재) → real 0·lift None, baseline 은 여전히 산출(offline-honest)."""
    (tmp_path / "counterfactual").mkdir()
    cand_path, history = _baseline_candidate_file(tmp_path)
    report = build_entry_selection_report(
        partition_dir=tmp_path / "counterfactual", candidate_paths=[cand_path],
        now_iso=_NOW_ISO, forward_days=3, fetch_fn=_make_fetch(history))
    assert report.real_n_closed == 0 and report.gross_r_lift is None
    assert report.baseline_n_campaigns >= 1
    d = report.to_dict()
    assert d["real_path"]["n_closed"] == 0 and d["gross_r_lift"] is None
    assert d["enter_at_open_baseline"]["n_campaigns"] >= 1


# ── CLI 봉 소스 배선 (DK-18 S8-d) ─────────────────────────────────────────────
#
# S8-c 가 `build_signal_paths` 의 "인자 없으면 pykrx(MDC 로그인)" 암묵 기본값을 삭제하고
# fail-loud 로 바꿨다. 이 CLI 는 봉 소스를 아예 안 넘겨 ValueError 로 죽는 상태였다.

def test_cli_requires_an_explicit_bar_archive():
    """봉 소스 없이 도는 측정기를 만들지 않는다(fail-closed)."""
    import pytest

    from stockbot.learning.measurement import entry_selection_report as mod

    with pytest.raises(SystemExit):
        mod.main(["--dates", "2026-06-27"])


def test_cli_feeds_the_archive_history_seam_into_the_baseline(tmp_path, monkeypatch, capsys):
    """`--bars-archive` → ArchiveBarSource.history_fn → baseline(load_and_replay) 까지 흐른다."""
    from stockbot.learning.measurement import entry_selection_report as mod
    from stockbot.learning.measurement import manage_resim_replay as replay_mod
    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource
    from tests.unit.test_reject_verdict_runner import _FakeMarketQuery

    _baseline_candidate_file(tmp_path)
    monkeypatch.setattr(replay_mod, "candidates_dir", lambda: tmp_path)

    query = _FakeMarketQuery({})
    seen: list[str] = []
    history_calls: list[str] = []

    def factory(db_path=None, **kwargs):
        seen.append(str(db_path))
        src = ArchiveBarSource(query=query)
        original = src.history_fn

        def spy(start: str, end: str, ticker: str):
            history_calls.append(ticker)
            return original(start, end, ticker)

        src.history_fn = spy  # 인스턴스 속성이 바운드 메서드를 가린다
        return src

    monkeypatch.setattr(
        "stockbot.learning.measurement.archive_bar_source.ArchiveBarSource", factory
    )

    rc = mod.main([
        "--dates", "2026-06-27",
        "--bars-archive", "/opaque/kr.sqlite3",
        "--state-root", str(tmp_path / "state"),
        "--log-root", str(tmp_path / "ledger"),
    ])

    assert rc == 0
    assert seen == ["/opaque/kr.sqlite3"]
    # 아카이브에 봉이 0건이라 baseline 은 코호트 0 이지만, seam 은 실제로 호출됐다.
    assert history_calls == ["005930"]
    assert query.closed is True
    assert "enter-at-open" in capsys.readouterr().out
