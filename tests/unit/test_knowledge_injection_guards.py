"""KN-2 항구 불변식 — 지식 주입은 **프롬프트까지**이고 advisor 권한을 늘리지 않는다.

owner 목적은 "로컬 AI 가 매매할 때 성숙해지는 것"이지 advisor 에게 권한을 주는 것이 아니다. 지식이
아무리 쌓여도 advisor 는 여전히 주문을 내지 못하고, 출력 어휘·검증은 그대로다. 이 파일은 그것을
문서가 아니라 **기계로** 지킨다.

축 넷:
  ①주입은 사용자 payload 의 격리 블록 한 자리 — 시스템 프롬프트는 손대지 않는다.
  ②출력 검증기(허용 어휘·스키마)는 지식을 모른다(코드가 지식 모듈을 import 하지 않는다).
  ③지식 0건이면 블록 자체가 없다(빈 블록 금지).
  ④주문·리스크·집행 경로는 지식 모듈을 import 하지 않는다.
"""
from __future__ import annotations

import ast
from pathlib import Path

from stockbot.analysis.interpretation_brief import (
    _SYSTEM_PROMPT,
    refresh_interpretation_brief,
)
from stockbot.analysis.knowledge_base import REFERENCE_BLOCK_KEY, register_knowledge
from stockbot.shared.contracts.knowledge_item import (
    KNOWLEDGE_KIND_SYMBOL_THESIS,
    KnowledgeItem,
)
from stockbot.shared.utils.atomic_json import write_json

_REPO = Path(__file__).resolve().parents[2]
_NOW = "2026-08-05T00:00:00+00:00"
_ORDER_PATH_PREFIXES = (
    "stockbot/execute/", "stockbot/risk/", "stockbot/position/", "stockbot/entry/",
    "stockbot/app/runtime/order_loop.py", "stockbot/app/runtime/observe_loop.py",
)
_KNOWLEDGE_MODULES = {
    "stockbot.analysis.knowledge_base",
    "stockbot.analysis.knowledge_history",
    "stockbot.shared.contracts.knowledge_item",
}


def _knowledge(tmp_path, **over) -> KnowledgeItem:
    base = {
        "item_id": "d" * 32, "kind": KNOWLEDGE_KIND_SYMBOL_THESIS,
        "title": "삼성전자 논지", "content": "HBM 증설로 이익 개선",
        "source": "a" * 64, "registered_at": _NOW, "symbol": "005930",
        "published_date": "2026-08-05",
    }
    base.update(over)
    item, reason = register_knowledge(KnowledgeItem(**base), knowledge_root=tmp_path)
    assert reason is None
    return item


def _imported(path: Path) -> set[str]:
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    names: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            names.update(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.module:
            names.add(node.module)
    return names


# ── ① 주입 자리 ──────────────────────────────────────────────────────────────


def test_interpretation_brief_injects_only_into_the_user_facts(tmp_path):
    _knowledge(tmp_path)
    observe = tmp_path / "observe"
    observe.mkdir()
    write_json(observe / "surface_snapshot.json", {
        "candidates": {"market_context": {"kospi": {"trend_state": "UP"}}, "created_at_utc": _NOW},
        "us_market": {"quotes": [{"symbol": "SPX"}], "kst_date": "2026-08-05"},
    })
    captured: dict[str, object] = {}

    def fake_generate(_model, facts):
        captured["facts"] = facts
        return {}  # 스키마 불일치 → 브리핑은 폐기되지만 입력은 이미 잡혔다

    refresh_interpretation_brief(
        tmp_path / "state", observe, generate_fn=fake_generate, knowledge_root=tmp_path,
    )
    facts = captured["facts"]
    assert REFERENCE_BLOCK_KEY in facts
    assert facts[REFERENCE_BLOCK_KEY]["항목"][0]["제목"] == "삼성전자 논지"
    assert "HBM" not in _SYSTEM_PROMPT       # 판단 규칙은 시스템이 소유(지식과 분리)


def test_no_knowledge_means_no_block_at_all(tmp_path):
    observe = tmp_path / "observe"
    observe.mkdir()
    write_json(observe / "surface_snapshot.json", {
        "candidates": {"market_context": {"kospi": {"trend_state": "UP"}}, "created_at_utc": _NOW},
        "us_market": {"quotes": [{"symbol": "SPX"}], "kst_date": "2026-08-05"},
    })
    captured: dict[str, object] = {}

    def fake_generate(_model, facts):
        captured["facts"] = facts
        return {}

    refresh_interpretation_brief(
        tmp_path / "state", observe, generate_fn=fake_generate,
        knowledge_root=tmp_path / "empty",
    )
    assert REFERENCE_BLOCK_KEY not in captured["facts"]


# ── ③④ 경로 경계 ────────────────────────────────────────────────────────────


def test_order_and_manage_paths_never_import_knowledge():
    offenders: list[str] = []
    for root in ("stockbot",):
        base = _REPO / root
        if not base.is_dir():
            continue
        for path in base.rglob("*.py"):
            rel = path.relative_to(_REPO).as_posix()
            if not rel.startswith(_ORDER_PATH_PREFIXES):
                continue
            if _imported(path) & _KNOWLEDGE_MODULES:
                offenders.append(rel)
    assert offenders == [], f"주문·관리 경로가 지식을 import 한다: {offenders}"


def test_knowledge_consumers_are_a_declared_set():
    """지식을 읽는 자리는 해석 브리핑 프롬프트 + 저장/게시 관측뿐이다(새 소비자는 손으로 등재).

    포지션 조언·편입 초안·종목 리서치 조언(주입 지점 1·3·4)과 그 표시(구 데스크 9101)는
    STR-25 에서 구 데스크와 함께 삭제됐다.
    """
    expected = {
        "stockbot/analysis/broker_report_intake.py",     # 축적(생산)
        "stockbot/analysis/knowledge_base.py",           # 저장소 자신
        "stockbot/analysis/knowledge_index.py",          # 재생성 가능한 FTS5/vector 검색 캐시
        "stockbot/analysis/knowledge_publication.py",    # 참고 원문 캡처/게시 대조, 선정·주문 권한 없음
        "stockbot/analysis/knowledge_history.py",        # 등록 원문/게시 관측 보존, 선정·주문 권한 없음
        "stockbot/analysis/interpretation_brief.py",     # 주입 지점(해석 브리핑)
    }
    consumers: set[str] = set()
    for root in ("stockbot", "scripts"):
        base = _REPO / root
        if not base.is_dir():
            continue
        for path in base.rglob("*.py"):
            if "__pycache__" in path.parts:
                continue
            if _imported(path) & _KNOWLEDGE_MODULES:
                consumers.add(path.relative_to(_REPO).as_posix())
    assert consumers <= expected, (
        f"등재되지 않은 지식 소비자: {sorted(consumers - expected)}"
    )
