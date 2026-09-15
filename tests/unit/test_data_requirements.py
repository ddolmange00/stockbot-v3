"""DAT-0 요구 입력표 계약 — 발명 금지·표 드리프트 금지.

이 테스트가 red 면 표가 **현실과 갈렸다**는 뜻이다. 커버리지:
① 선언된 생산자·소비자 경로가 전부 실재하는가(importlib 해석 — 존재하지 않는 경로 = 발명)
② 채점 단계 축 = ``playbook_score.AXIS_SCORERS`` 와 **정확히 일치**하는가(축을 새로 만들면 표도 는다)
③ 관리 단계 축 = ``ManageContext`` dataclass 필드와 **정확히 일치**하는가
④ ``producer=None`` 축은 "왜 없는가"를 적었는가
⑤ dataclass 불변식(어휘 밖 값·빈 소비자·빈 증거 키 거부)
"""
from __future__ import annotations

import dataclasses

import pytest

from stockbot.market_data.data_requirements import (
    DATA_AXES,
    EV_KEY_LEVEL,
    EV_NONE,
    FRESH_DAILY_ONCE,
    SOURCE_DERIVED,
    STAGE_MANAGE,
    STAGE_SCAN,
    STAGE_SCORE,
    DataAxis,
    Evidence,
    axes_for,
    axes_without_producer,
    axis_by_id,
    requirements_table,
    resolve_producer,
    score_axis_id,
)
from stockbot.position.models import ManageContext
from stockbot.strategies.ranking.playbook_score import AXIS_SCORERS


def test_every_declared_producer_resolves_to_real_code() -> None:
    """생산자 경로는 전부 import 로 해석돼야 한다 — 존재하지 않는 경로를 적는 것이 '발명'이다."""
    unresolved: list[tuple[str, str, str]] = []
    for axis in DATA_AXES:
        if axis.producer is None:
            continue
        try:
            resolve_producer(axis.producer)
        except Exception as exc:
            unresolved.append((axis.id, axis.producer, f"{type(exc).__name__}: {exc}"))
    assert not unresolved, f"요구 입력표의 생산자 경로가 실재하지 않음: {unresolved}"


def test_every_declared_consumer_resolves_to_real_code() -> None:
    """소비자도 같은 규율 — '아무도 안 읽는 데이터'와 '오타난 소비자'를 구분하려면 둘 다 실재해야 한다."""
    unresolved: list[tuple[str, str, str]] = []
    for axis in DATA_AXES:
        for consumer in axis.consumers:
            try:
                resolve_producer(consumer)
            except Exception as exc:
                unresolved.append((axis.id, consumer, f"{type(exc).__name__}: {exc}"))
    assert not unresolved, f"요구 입력표의 소비자 경로가 실재하지 않음: {unresolved}"


def test_score_stage_axes_match_playbook_scorers_exactly() -> None:
    """채점 축이 늘거나 줄면 요구 입력표도 같은 커밋에서 는다(한쪽만 바뀌면 red)."""
    declared = {a.id for a in axes_for(stage=STAGE_SCORE)}
    expected = {score_axis_id(name) for name in AXIS_SCORERS}
    assert declared == expected, (
        f"채점 축 드리프트 — 표에만 있음: {sorted(declared - expected)} · "
        f"채점기에만 있음: {sorted(expected - declared)}"
    )


def test_manage_stage_axes_match_manage_context_fields_exactly() -> None:
    """관리 입력축이 늘면 표도 는다 — 새 축이 채움률 측정 밖에 남지 않게."""
    declared = {a.id for a in axes_for(stage=STAGE_MANAGE)}
    expected = {f"{STAGE_MANAGE}.{f.name}" for f in dataclasses.fields(ManageContext)}
    assert declared == expected, (
        f"관리 축 드리프트 — 표에만 있음: {sorted(declared - expected)} · "
        f"ManageContext 에만 있음: {sorted(expected - declared)}"
    )


def test_axes_without_producer_explain_why() -> None:
    """생산자 부재 축은 반드시 사유를 적는다 — 빈 칸은 '조사 안 했음'과 구분되지 않는다."""
    for axis in axes_without_producer():
        assert axis.note.strip(), f"{axis.id}: producer=None 인데 사유 note 가 비었다"


def test_premarket_range_is_declared_producerless() -> None:
    """S07 이 ``ScoreAxis(absent=True)`` 로 선언한 축은 표에서도 생산자 부재여야 한다(이원화 금지)."""
    axis = axis_by_id(score_axis_id("premarket_range"))
    assert axis is not None
    assert axis.producer is None


def test_axis_ids_are_unique_and_stage_prefixed() -> None:
    ids = [a.id for a in DATA_AXES]
    assert len(ids) == len(set(ids))
    for axis in DATA_AXES:
        assert axis.id.startswith(f"{axis.stage}."), f"{axis.id}: 단계 접두사 불일치"


def test_axes_for_market_includes_both() -> None:
    kr = axes_for(market="KR")
    assert any(a.market == "both" for a in kr)
    assert all(a.market in ("KR", "both") for a in kr)
    us = axes_for(market="US")
    assert all(a.market in ("US", "both") for a in us)


def test_requirements_table_is_json_shaped() -> None:
    table = requirements_table()
    assert table["axis_count"] == len(DATA_AXES)
    assert sum(table["stage_counts"].values()) == len(DATA_AXES)
    assert isinstance(table["axes_without_producer"], list)


@pytest.mark.parametrize(
    "kwargs",
    [
        {"stage": "nope"},
        {"source": "nope"},
        {"freshness": "nope"},
        {"market": "nope"},
        {"consumers": ()},
    ],
)
def test_data_axis_rejects_vocabulary_violations(kwargs: dict) -> None:
    base = {
        "id": "scan.t",
        "stage": STAGE_SCAN,
        "producer": "stockbot.shared.paths:candidates_dir",
        "consumers": ("stockbot.shared.paths:candidates_dir",),
        "freshness": FRESH_DAILY_ONCE,
        "source": SOURCE_DERIVED,
        "market": "KR",
        "evidence": Evidence(EV_KEY_LEVEL, ("x",)),
    }
    with pytest.raises(ValueError):
        DataAxis(**{**base, **kwargs})


def test_evidence_requires_keys_unless_absent_imprint() -> None:
    with pytest.raises(ValueError):
        Evidence(EV_KEY_LEVEL, ())
    with pytest.raises(ValueError):
        Evidence(EV_NONE, ("x",))
    assert Evidence(EV_NONE).keys == ()


def test_resolve_producer_rejects_malformed_spec() -> None:
    with pytest.raises(ValueError):
        resolve_producer("stockbot.shared.paths")
