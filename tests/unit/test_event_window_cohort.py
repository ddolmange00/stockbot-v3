"""L4 이벤트 창 코호트 — 창 안/밖 진입의 net R 비교기 회귀 락.

잠그는 계약:
  ① 팔 배정은 **스탬프가 말한 사실**로만 한다 — 스탬프 부재는 창 밖이 아니라 표본 제외
  ② 값은 계획이 아니라 실체결 net R(``TRADE_CLOSED`` 의 realized_r_multiple)이고, alpha 비자격
     청산(risk/data/manual)은 두 팔 어디에도 안 들어간다
  ③ 표본 하한 미만이면 ``UNDETECTABLE_AT_THIS_N`` — 부분 표본의 평균으로 방향을 말하지 않는다
  ④ 종류별 팔은 그 종류의 창 안 vs 어떤 창에도 없음만 비교한다(처치 혼합 금지)
  ⑤ 부재·손상·구스키마는 서로 다른 status(빈 카드 위장 금지)이고 API 가 그것을 그대로 낸다
  ⑥ 워커 슬롯은 주입된 루트 안에서만 쓰고 하루 1회 스탬프로 재실행을 막는다
"""
from __future__ import annotations

import importlib.util
import json
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from stockbot.learning.exit_attribution.journal_writer import TRADE_EVENTS_STEM
from stockbot.learning.measurement.event_window_cohort import (
    ARM_INSIDE,
    ARM_OUTSIDE,
    EVENT_WINDOW_COHORT_FILENAME,
    VERDICT_MEASURED,
    VERDICT_UNDETECTABLE,
    EventWindowCohortContract,
    EventWindowCohortError,
    build_event_window_cohort_report,
    settle_event_window_cohort,
)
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
from stockbot.surface.dashboard.app import create_app

_REPO = Path(__file__).resolve().parents[2]
_WORKER = _REPO / "scripts/ops/stock_analysis_worker.py"
_NOW = datetime(2026, 9, 6, 6, 0, tzinfo=UTC)


def _events(
    trade_id: str,
    *,
    net_r: float,
    would_block: list[str] | None,
    stamped: bool = True,
    exit_reason: ExitReason = ExitReason.TAKE_PROFIT,
    at: datetime = _NOW,
) -> list[TradeEvent]:
    """1 거래 = ENTRY_SNAPSHOT + TRADE_CLOSED. 스탬프는 진입 동결 feature_snapshot 에 산다."""
    entry_meta = (
        {"event_window": {
            "schema": "event_window_stamp.v1", "market": "KR",
            "would_block": list(would_block or []), "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0, "applied_to_entry": False,
        }}
        if stamped else {}
    )
    entry = EntrySnapshot(
        trade_id=trade_id, symbol="005930", market=Market.KOSPI, side=TradeSide.LONG,
        entry_decision_ts=at.isoformat(), target_qty=10,
        entry_avg_fill_price_krw=1000.0, initial_stop_price_krw=900.0,
        initial_risk_per_share_krw=100.0, setup_archetype="breakout",
        feature_snapshot=({"entry_meta": entry_meta} if entry_meta else {}),
    )
    outcome = ClosedOutcome(
        exit_reason=exit_reason, exit_tier=ExitTier.FINAL, closed_qty=10,
        exit_decision_ts=(at + timedelta(hours=2)).isoformat(),
        pnl=PnlAttribution(realized_r_multiple=net_r),
    )
    return [
        TradeEvent(
            event_id=f"{trade_id}-entry", event_type=TradeEventType.ENTRY_SNAPSHOT,
            trade_id=trade_id, ts=at.isoformat(), payload=entry.to_dict(),
        ),
        TradeEvent(
            event_id=f"{trade_id}-closed", event_type=TradeEventType.TRADE_CLOSED,
            trade_id=trade_id, ts=(at + timedelta(hours=2)).isoformat(),
            payload=outcome.to_dict(),
        ),
    ]


def _population(inside: int, outside: int, *, kind: str = "FOMC") -> list[TradeEvent]:
    """창 안 평균 -1.0R · 창 밖 평균 +1.0R(짝수 개면 정확). 분산이 0 이면 t 는 정직하게 None 이라
    표본마다 ±0.2R 을 번갈아 준다 — 실원장의 산포를 흉내내되 평균은 계약대로 고정한다."""
    events: list[TradeEvent] = []
    for i in range(inside):
        events += _events(
            f"in{i}", net_r=-1.0 + (0.2 if i % 2 else -0.2),
            would_block=[kind], at=_NOW + timedelta(days=i),
        )
    for i in range(outside):
        events += _events(
            f"out{i}", net_r=1.0 + (0.2 if i % 2 else -0.2),
            would_block=[], at=_NOW + timedelta(days=100 + i),
        )
    return events


def _report(events, **kw):
    return build_event_window_cohort_report(
        events, generated_at_utc=_NOW.isoformat(), **kw,
    )


# ① 스탬프 판독 ─────────────────────────────────────────────────────────────
def test_absent_stamp_is_not_the_outside_arm() -> None:
    """스탬프 부재를 '창 밖'으로 강등하면 대조군이 배선 이전 기록으로 오염된다."""
    report = _report(_events("t1", net_r=0.5, would_block=None, stamped=False))

    assert report.population["eligible_trades"] == 1
    assert report.population["stamped_trades"] == 0
    assert report.population["unstamped_trades"] == 1
    assert all(arm.n_trades == 0 for arm in report.arms)


def test_an_empty_would_block_list_is_the_control_arm() -> None:
    """빈 목록 = '확인했는데 창이 없었다' — 그것이 대조군이다."""
    report = _report(_events("t1", net_r=0.5, would_block=[]))
    by_arm = {arm.arm: arm for arm in report.arms}

    assert by_arm[ARM_OUTSIDE].n_trades == 1
    assert by_arm[ARM_INSIDE].n_trades == 0
    assert report.population["stamped_trades"] == 1


def test_a_malformed_stamp_is_excluded_not_guessed() -> None:
    events = _events("t1", net_r=0.5, would_block=[])
    payload = dict(events[0].payload)
    payload["feature_snapshot"] = {"entry_meta": {"event_window": {"schema": "x"}}}
    events[0] = TradeEvent(
        event_id=events[0].event_id, event_type=events[0].event_type,
        trade_id=events[0].trade_id, ts=events[0].ts, payload=payload,
    )

    report = _report(events)

    assert report.population["unstamped_trades"] == 1
    assert all(arm.n_trades == 0 for arm in report.arms)


# ② net R 자격 ──────────────────────────────────────────────────────────────
def test_alpha_excluded_exits_never_enter_either_arm() -> None:
    """뮤테이션: risk/data/manual 청산이 새면 두 팔의 평균이 전략과 무관한 값으로 흔들린다."""
    report = _report(
        _events("t1", net_r=-3.0, would_block=["FOMC"], exit_reason=ExitReason.RISK_GOVERNOR_FLATTEN)
        + _events("t2", net_r=1.0, would_block=["FOMC"], at=_NOW + timedelta(days=1)),
    )
    by_arm = {arm.arm: arm for arm in report.arms}

    assert by_arm[ARM_INSIDE].n_trades == 1
    assert by_arm[ARM_INSIDE].mean_net_r == pytest.approx(1.0)


def test_open_trades_are_not_measured() -> None:
    entry = _events("t1", net_r=1.0, would_block=["FOMC"])[0]

    report = _report([entry])

    assert report.population["closed_trades"] == 0
    assert all(arm.n_trades == 0 for arm in report.arms)


# ③ 표본 하한 ───────────────────────────────────────────────────────────────
def test_a_thin_arm_is_undetectable_and_says_why() -> None:
    report = _report(_population(inside=2, outside=40))

    assert report.verdict == VERDICT_UNDETECTABLE
    assert report.delta_mean_net_r is None            # 부분 표본으로 차이를 말하지 않는다
    assert "10건" in report.blank_reason
    inside = next(arm for arm in report.arms if arm.arm == ARM_INSIDE)
    assert inside.conclusion == VERDICT_UNDETECTABLE
    assert inside.n_trades == 2                        # 진행도는 숨기지 않는다


def test_both_arms_over_the_floor_are_measured_with_a_newey_west_t() -> None:
    report = _report(_population(inside=12, outside=12))
    by_arm = {arm.arm: arm for arm in report.arms}

    assert report.verdict == VERDICT_MEASURED
    assert report.delta_mean_net_r == pytest.approx(-2.0)
    assert by_arm[ARM_INSIDE].mean_net_r == pytest.approx(-1.0)
    assert by_arm[ARM_INSIDE].win_rate == pytest.approx(0.0)
    assert by_arm[ARM_OUTSIDE].win_rate == pytest.approx(1.0)
    assert by_arm[ARM_INSIDE].t_newey_west is not None
    assert by_arm[ARM_INSIDE].conclusion.startswith("SIGNIFICANT")
    assert by_arm[ARM_INSIDE].t_iid is not None


def test_raising_the_floor_pulls_the_verdict_back_to_undetectable() -> None:
    """뮤테이션: 하한이 실제로 판정을 지배한다(장식이 아니다)."""
    report = _report(
        _population(inside=12, outside=12), contract=EventWindowCohortContract(min_trades=50),
    )

    assert report.verdict == VERDICT_UNDETECTABLE


def test_the_contract_refuses_a_non_zero_weight() -> None:
    with pytest.raises(EventWindowCohortError, match="weight 0"):
        EventWindowCohortContract(weight=0.1)


# ④ 종류별 팔 ───────────────────────────────────────────────────────────────
def test_a_different_window_kind_is_excluded_from_this_kinds_comparison() -> None:
    events = (
        _population(inside=11, outside=11, kind="FOMC")
        + _events("cpi1", net_r=5.0, would_block=["CPI"], at=_NOW + timedelta(days=300))
    )

    report = _report(events)
    by_kind = {row["event_kind"]: row for row in report.by_kind}

    assert sorted(by_kind) == ["CPI", "FOMC"]
    assert by_kind["FOMC"]["inside"]["n_trades"] == 11      # CPI 진입은 섞이지 않는다
    assert by_kind["FOMC"]["inside"]["mean_net_r"] == pytest.approx(-1.0182, abs=1e-4)
    assert by_kind["CPI"]["inside"]["n_trades"] == 1
    assert by_kind["CPI"]["inside"]["conclusion"] == VERDICT_UNDETECTABLE
    assert by_kind["FOMC"]["control_n_trades"] == 11


# ⑤ 영속·판독·API ───────────────────────────────────────────────────────────
def test_settle_writes_the_report_under_the_injected_observe_root(tmp_path) -> None:
    log_dir, observe = tmp_path / "ledger", tmp_path / "observe"
    log_dir.mkdir()
    path = log_dir / f"{TRADE_EVENTS_STEM}.jsonl"
    path.write_text(
        "\n".join(
            json.dumps(event.to_dict(), ensure_ascii=False)
            for event in _population(inside=11, outside=11)
        ) + "\n",
        encoding="utf-8",
    )

    report = settle_event_window_cohort(
        generated_at_utc=_NOW.isoformat(), log_dir=log_dir, observe_dir=observe,
    )

    written = json.loads((observe / EVENT_WINDOW_COHORT_FILENAME).read_text(encoding="utf-8"))
    assert written == report.to_dict()
    assert written["verdict"] == VERDICT_MEASURED
    assert written["contract"]["weight"] == 0.0
    assert written["population"]["eligible_trades"] == 22


def _client(tmp_path):
    state, logs, observe = tmp_path / "state", tmp_path / "logs", tmp_path / "observe"
    for path in (state, logs, observe):
        path.mkdir()
    api = TestClient(create_app(
        state, logs, surface_snapshot_path=observe / "surface_snapshot.json", observe_dir=observe,
    ))
    return api, observe


def test_api_separates_absent_broken_and_stale_schema(tmp_path) -> None:
    api, observe = _client(tmp_path)

    missing = api.get("/api/event_window_cohort").json()
    assert missing["status"] == "MISSING" and missing["report"] is None
    assert "워커 슬롯" in missing["blank_reason"]

    (observe / EVENT_WINDOW_COHORT_FILENAME).write_text("{broken", encoding="utf-8")
    assert api.get("/api/event_window_cohort").json()["status"] == "UNREADABLE"

    (observe / EVENT_WINDOW_COHORT_FILENAME).write_text(
        json.dumps({"schema_version": "event_window_cohort.v0"}), encoding="utf-8",
    )
    assert api.get("/api/event_window_cohort").json()["status"] == "UNSUPPORTED"


def test_api_projects_the_real_report(tmp_path) -> None:
    api, observe = _client(tmp_path)
    settle_event_window_cohort(
        generated_at_utc=_NOW.isoformat(), log_dir=tmp_path / "ledger", observe_dir=observe,
    )

    payload = api.get("/api/event_window_cohort").json()

    assert payload["status"] == "OK"
    assert payload["report"]["verdict"] == VERDICT_UNDETECTABLE   # 원장 부재 = 표본 0
    assert [arm["arm"] for arm in payload["report"]["arms"]] == [ARM_INSIDE, ARM_OUTSIDE]


# ⑥ 워커 슬롯 ───────────────────────────────────────────────────────────────
def _worker_module():
    spec = importlib.util.spec_from_file_location("event_window_slot_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def test_the_worker_slot_settles_once_a_day_under_the_injected_roots(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    state, observe, ledger = tmp_path / "state", tmp_path / "observe", tmp_path / "ledger"
    for path in (state, observe, ledger):
        path.mkdir()
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, ledger))

    assert worker._run_event_window_cohort_once(now=_NOW) is True
    assert (observe / EVENT_WINDOW_COHORT_FILENAME).exists()
    stamp = json.loads((observe / "event_window_cohort_settle.json").read_text(encoding="utf-8"))
    assert stamp["verdict"] == VERDICT_UNDETECTABLE
    # 같은 KST 날짜의 두 번째 호출은 다시 돌지 않는다.
    assert worker._run_event_window_cohort_once(now=_NOW) is False


def test_the_settle_daemon_actually_calls_the_slot() -> None:
    """배선 유지: 생산자만 만들고 부르지 않는 drift 를 소스에서 잠근다."""
    source = _WORKER.read_text(encoding="utf-8")

    assert source.count("_run_event_window_cohort_once()") == 1
    assert "event window cohort settle failed" in source
