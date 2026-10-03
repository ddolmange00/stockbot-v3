"""KN-3 — 지식 성장 시계열(두뇌 곡선 재료)과 요약의 데이터 축을 실제 함수로 검증한다.

(구 데스크 9101 의 desk.html 화면 구조 검증은 그 화면과 함께 삭제됐다 — STR-25.)
"""
from __future__ import annotations

from stockbot.analysis.knowledge_base import growth_series, knowledge_summary, register_knowledge
from stockbot.shared.contracts.knowledge_item import (
    KNOWLEDGE_KIND_STRATEGY_NOTE,
    KNOWLEDGE_KIND_SYMBOL_THESIS,
    KnowledgeItem,
)

# ── 성장 시계열(두뇌 곡선 재료) ───────────────────────────────────────────────


def _item(item_id: str, day: str, kind: str = KNOWLEDGE_KIND_SYMBOL_THESIS) -> KnowledgeItem:
    return KnowledgeItem(
        item_id=item_id, kind=kind, title="t", content="c", source="s",
        registered_at=f"{day}T01:00:00+00:00",
        symbol="005930" if kind == KNOWLEDGE_KIND_SYMBOL_THESIS else None,
    )


def test_growth_series_is_cumulative_by_registration_day():
    series = growth_series([
        _item("a" * 32, "2026-08-01"), _item("b" * 32, "2026-08-01"),
        _item("c" * 32, "2026-08-03", KNOWLEDGE_KIND_STRATEGY_NOTE),
    ])
    assert series == [
        {"date": "2026-08-01", "added": 2, "total": 2},
        {"date": "2026-08-03", "added": 1, "total": 3},
    ]


def test_growth_series_is_empty_without_knowledge():
    assert growth_series([]) == []


def test_summary_carries_growth_and_first_registration(tmp_path):
    register_knowledge(_item("d" * 32, "2026-08-02"), knowledge_root=tmp_path)
    body = knowledge_summary(tmp_path)
    assert body["growth"] == [{"date": "2026-08-02", "added": 1, "total": 1}]
    assert body["first_registered_at"].startswith("2026-08-02")
    assert len(body["recent"]) == 1        # 피드는 최근 10건까지
