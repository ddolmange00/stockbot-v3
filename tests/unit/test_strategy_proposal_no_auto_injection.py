"""KN-1 항구 불변식 — 전략 제안은 **제안까지**이고 자동으로 가동되지 않는다.

owner 규율(PLAN.md §KN): 로컬 LLM 은 읽기·추출·제안 생성만 하고, 어휘 신설(엔진·검색식·playbook)은
사람 승인 + 검수를 거친 코드 변경으로만 일어난다. 이 파일은 그 규율을 **문서가 아니라 기계로**
지킨다 — 미래에 누군가 "제안을 읽어 카탈로그에 자동 등록"을 배선하면 여기서 깨진다.

정적 AST 스캔이며 import 부작용이 없다(스캐너·러너를 켜지 않는다).
"""
from __future__ import annotations

import ast
from pathlib import Path

from stockbot.strategies.engine_registry import ENGINE_REGISTRY
from stockbot.strategies.ranking.screeners import SCREENER_TAGS
from stockbot.strategies.strategy_spec import PLAYBOOKS, STRATEGY_REGISTRY

_REPO = Path(__file__).resolve().parents[2]
_SCAN_ROOTS = ("stockbot", "scripts")

# 제안 계약·저장소를 다루도록 **의도된** 모듈. 새 소비자가 생기면 이 목록을 손으로 늘려야 하고,
# 그 순간 "왜 이 모듈이 제안을 읽는가"를 사람이 답하게 된다(조용한 배선 차단).
_ALLOWED_CONSUMERS = {
    "stockbot/analysis/strategy_extraction.py",
    "stockbot/analysis/strategy_proposal_store.py",
    "stockbot/analysis/broker_report_intake.py",
    "stockbot/strategies/catalog_match.py",
    # KN-2(2026-08-05): 제안을 **참고 지식**(STRATEGY_NOTE)으로 재사용한다. 읽기 전용이며 카탈로그·
    # 엔진에는 손대지 않는다 — 지식은 advisor 프롬프트의 자료일 뿐 실행 경로가 아니다
    # (그 경계는 tests/unit/test_knowledge_injection_guards.py 가 따로 강제한다).
    "stockbot/analysis/knowledge_base.py",
    "stockbot/surface/dashboard/app.py",
}

# 주문·리스크·러너 경로 — 제안이 여기 닿으면 "제안이 매매를 움직인다"가 된다.
_ORDER_PATH_PREFIXES = (
    "stockbot/execute/", "stockbot/risk/", "stockbot/infra/runtime/", "stockbot/app/runner.py",
    "stockbot/app/scan/scan_runner.py", "stockbot/entry/", "stockbot/position/",
)

_PROPOSAL_MODULES = (
    "stockbot.shared.contracts.strategy_proposal",
    "stockbot.analysis.strategy_proposal_store",
    "stockbot.analysis.strategy_extraction",
)


def _python_files() -> list[Path]:
    files: list[Path] = []
    for root in _SCAN_ROOTS:
        base = _REPO / root
        if base.is_dir():
            files.extend(
                path for path in base.rglob("*.py")
                if ".claude" not in path.parts and "__pycache__" not in path.parts
            )
    return files


def _imported_modules(tree: ast.AST) -> set[str]:
    names: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            names.update(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.module:
            names.add(node.module)
    return names


def test_catalog_registries_are_immutable_containers():
    """런타임에 카탈로그를 늘릴 수 없다 — append/add 로 전략을 몰래 켜는 경로 자체가 없다."""
    assert isinstance(ENGINE_REGISTRY, tuple)
    assert isinstance(STRATEGY_REGISTRY, tuple)
    assert isinstance(SCREENER_TAGS, tuple)
    assert isinstance(PLAYBOOKS, frozenset)


def test_only_declared_modules_touch_strategy_proposals():
    consumers: set[str] = set()
    for path in _python_files():
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
        if _imported_modules(tree) & set(_PROPOSAL_MODULES):
            consumers.add(path.relative_to(_REPO).as_posix())
    assert consumers == _ALLOWED_CONSUMERS, (
        "전략 제안 소비자가 바뀌었습니다. 자동 주입이 아닌지 확인하고 목록을 갱신하세요: "
        f"추가 {sorted(consumers - _ALLOWED_CONSUMERS)} · 사라짐 "
        f"{sorted(_ALLOWED_CONSUMERS - consumers)}"
    )


def test_order_path_never_imports_strategy_proposals():
    """제안은 관측·표시 계층에서 끝난다 — 주문·리스크·진입·관리 경로가 읽지 않는다."""
    offenders: list[str] = []
    for path in _python_files():
        rel = path.relative_to(_REPO).as_posix()
        if not rel.startswith(_ORDER_PATH_PREFIXES):
            continue
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
        if _imported_modules(tree) & set(_PROPOSAL_MODULES):
            offenders.append(rel)
    assert offenders == []


def test_proposal_writers_only_write_proposal_records():
    """제안 경로의 모든 write 는 제안/리포트 기록 경로로만 나간다(카탈로그 파일 write 0)."""
    allowed_targets = {
        "strategy_proposal_path", "broker_report_path", "kis_sector_master_cache_path",
    }
    for rel in ("stockbot/analysis/strategy_extraction.py",
                "stockbot/analysis/strategy_proposal_store.py",
                "stockbot/analysis/broker_report_intake.py"):
        tree = ast.parse((_REPO / rel).read_text(encoding="utf-8"), filename=rel)
        for node in ast.walk(tree):
            if not isinstance(node, ast.Call):
                continue
            func = node.func
            name = func.id if isinstance(func, ast.Name) else getattr(func, "attr", "")
            if name not in {"write_json", "write_text", "write_bytes"}:
                continue
            # 두 형상을 구분한다: ``write_json(경로, 문서)`` 는 첫 인자가 대상이고,
            # ``경로.write_bytes(payload)`` 는 메서드를 소유한 객체가 대상이다.
            target_node = (
                func.value if isinstance(func, ast.Attribute) and name != "write_json"
                else (node.args[0] if node.args else None)
            )
            if isinstance(target_node, ast.Call):
                # 경로 헬퍼 호출이어야 한다(리터럴 경로·문자열 조립 금지).
                target = target_node.func.id if isinstance(target_node.func, ast.Name) else getattr(
                    target_node.func, "attr", "",
                )
                assert target in allowed_targets, f"{rel}: 예상 밖 write 대상 {target}"
            else:
                # 업로드 저장(인박스)·임시파일만 예외 — 변수 경로는 이름으로 확인한다.
                assert isinstance(target_node, (ast.Name, ast.Attribute)), (
                    f"{rel}: write 대상 불명"
                )
                target_name = getattr(target_node, "id", getattr(target_node, "attr", ""))
                assert target_name in {"tmp", "destination", "path", "record_path"}, (
                    f"{rel}: 예상 밖 write 대상 {target_name}"
                )


def test_catalog_source_files_are_never_written_by_the_proposal_path():
    """엔진·검색식·playbook 정의 파일 이름이 제안 경로의 write 문자열에 등장하지 않는다."""
    catalog_files = ("engine_registry", "screeners.py", "strategy_spec")
    for rel in ("stockbot/analysis/strategy_extraction.py",
                "stockbot/analysis/strategy_proposal_store.py",
                "stockbot/strategies/catalog_match.py",
                "stockbot/surface/dashboard/app.py"):
        source = (_REPO / rel).read_text(encoding="utf-8")
        for marker in catalog_files:
            for line in source.splitlines():
                if marker in line and any(
                    token in line for token in ("write", "open(", "w+", '"w"', "'w'")
                ):
                    raise AssertionError(f"{rel}: 카탈로그 파일 write 의심 — {line.strip()[:120]}")
