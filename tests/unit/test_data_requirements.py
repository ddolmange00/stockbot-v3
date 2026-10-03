"""DAT-0 요구 입력표 계약 — 가동 생산자만, 발명 금지.

이 테스트가 red 면 표가 현실과 갈렸다는 뜻이다:
① 선언한 생산자·소비자가 전부 실재한다(``module:attr`` import · 저장소 파일 경로)
② 퇴역한 구 모듈(``RETIRED_MODULES``)·구 스캔 후보 파일을 생산자로 다시 들이지 않는다
③ 축 id 는 시장 안에서 유일하고, 두 시장 모두 축이 있다
④ dataclass 불변식(어휘 밖 값·빈 소비자·키 규칙·lag)
"""
from __future__ import annotations

import pytest

from stockbot.market_data.data_requirements import (
    DATA_AXES,
    EV_BARS_COVERAGE,
    EV_RUNNER_CANDIDATES,
    FRESH_SESSION,
    SOURCE_KIS,
    STAGE_SCAN,
    DataAxis,
    Evidence,
    axes_for,
    axes_without_producer,
    requirements_summary,
    requirements_table,
    resolve_producer,
)
from stockbot.shared.legacy_retirement import RETIRED_MODULES


def _references() -> list[tuple[str, str]]:
    return [(a.id, ref) for a in DATA_AXES for ref in (a.producer, *a.consumers)]


def test_every_declared_producer_and_consumer_is_real() -> None:
    unresolved = []
    for axis_id, ref in _references():
        try:
            resolve_producer(ref)
        except Exception as exc:
            unresolved.append((axis_id, ref, f"{type(exc).__name__}: {exc}"))
    assert not unresolved, f"요구 입력표의 경로가 실재하지 않음: {unresolved}"


def test_no_retired_producer_is_measured_again() -> None:
    retired = []
    for axis_id, ref in _references():
        module = ref.partition(":")[0] if ":" in ref and not ref.endswith((".py", ".rs")) else ""
        if any(module == name or module.startswith(f"{name}.") for name in RETIRED_MODULES):
            retired.append((axis_id, ref))
        if "candidates" in ref or "stockbot.app.scan" in ref:
            retired.append((axis_id, ref))
    assert not retired, f"퇴역 생산자를 다시 잰다: {retired}"


def test_axis_ids_are_unique_per_market_and_both_markets_are_measured() -> None:
    for market in ("KR", "US"):
        ids = [a.id for a in axes_for(market=market)]
        assert ids and len(ids) == len(set(ids))
    assert axes_without_producer() == ()
    summary = requirements_summary()
    assert summary["axis_count"] == len(DATA_AXES) and summary["axes_without_producer"] == []
    assert all(task.startswith("STOCK ") for task in summary["tasks"])
    assert len(requirements_table()["axes"]) == len(DATA_AXES)


def test_dataclass_refuses_values_outside_the_vocabulary() -> None:
    good = {
        "id": "scan.x", "stage": STAGE_SCAN, "producer": "scripts/ops/ingest_daily.py",
        "task": "STOCK Ingest D1 KR", "consumers": ("rust/stock-host/src/composition/runner.rs",),
        "freshness": FRESH_SESSION, "source": SOURCE_KIS, "market": "KR",
        "evidence": Evidence(EV_BARS_COVERAGE, ("krx_openapi", "ALL")),
    }
    DataAxis(**good)
    for change in ({"stage": "nope"}, {"source": "nope"}, {"freshness": "nope"}, {"market": "both"},
                   {"consumers": ()}, {"task": " "}, {"lag_sessions": 2}):
        with pytest.raises(ValueError):
            DataAxis(**{**good, **change})
    with pytest.raises(ValueError):
        Evidence("nope", ("x",))
    with pytest.raises(ValueError):
        Evidence(EV_BARS_COVERAGE)
    with pytest.raises(ValueError):
        Evidence(EV_RUNNER_CANDIDATES, ("x",))
