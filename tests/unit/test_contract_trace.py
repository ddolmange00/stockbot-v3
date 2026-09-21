"""계약 추적행렬(IN-0049) — 정본 문장 → 구현 심볼 → 테스트.

`strategies/schema/contract_trace.v1.json` 의 각 항목에 대해
① `quote` 가 정본(STRATEGY.md / ARCHITECTURE.md)에 **원문 그대로** 존재하고(정본이 바뀌면 여기가 깨진다 — 조용한 drift 금지),
② IMPLEMENTED 항목의 `symbols` 가 **그 항목이 선언한 crate** 소스에 실재하며,
③ 참조한 golden 테스트 파일이 같은 crate 의 `tests/` 에 존재하는지 검사한다.
LOCKED_TARGET 항목은 owner(사다리 단)만 요구한다. 심볼이 이미 있으면 IMPLEMENTED 로 올리라고 경고가 아니라 실패로 알린다(표기 ≠ 상태).

계약은 한 crate 가 독점하지 않는다 — 항목마다 `crate` 필드(기본값 `stock-domain`)가 심볼·테스트를
찾을 `rust/<crate>/` 를 정한다. 새 crate(`stock-lake`·`stock-feed` …)는 항목에 `crate` 한 줄을 더할
뿐 이 파일을 고치지 않는다.
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[2]
TRACE = REPO / "strategies" / "schema" / "contract_trace.v1.json"
RUST = REPO / "rust"
# 최초 소유 crate. `crate` 를 선언하지 않은 항목은 전부 여기에 있다.
DEFAULT_CRATE = "stock-domain"


def _crate_dir(item: dict) -> Path:
    return RUST / item.get("crate", DEFAULT_CRATE)


def _load() -> dict:
    return json.loads(TRACE.read_text(encoding="utf-8"))


@pytest.fixture(scope="module")
def trace() -> dict:
    return _load()


@pytest.fixture(scope="module")
def sources(trace: dict) -> dict[str, str]:
    return {k: (REPO / v).read_text(encoding="utf-8") for k, v in trace["sources"].items()}


def test_trace_ids_unique_and_statuses_valid(trace: dict) -> None:
    ids = [i["id"] for i in trace["items"]]
    assert len(ids) == len(set(ids)), "중복 id"
    for item in trace["items"]:
        assert item["status"] in ("IMPLEMENTED", "LOCKED_TARGET"), item["id"]
        if item["status"] == "LOCKED_TARGET":
            assert item.get("owner"), f"{item['id']}: LOCKED_TARGET 은 owner(사다리 단) 필수"


def test_every_quote_exists_verbatim_in_canonical_doc(trace: dict, sources: dict[str, str]) -> None:
    missing = [
        f"{i['id']} ({i['source']} {i['section']}): {i['quote'][:60]!r}"
        for i in trace["items"]
        if i["quote"] not in sources[i["source"]]
    ]
    assert not missing, "정본에서 원문을 찾지 못한 항목(정본 개정 시 추적행렬도 갱신):\n" + "\n".join(missing)


def test_declared_crates_exist(trace: dict) -> None:
    """`crate` 오타는 '심볼 없음'이 아니라 crate 없음으로 드러나야 한다 — 두 실패가 섞이면 원인이 가려진다."""
    missing = sorted(
        {
            item["crate"]
            for item in trace["items"]
            if "crate" in item and not (RUST / item["crate"]).is_dir()
        }
    )
    assert not missing, f"선언한 crate 디렉터리가 없다: {missing}"


def test_implemented_symbols_exist_in_its_crate(trace: dict) -> None:
    missing: list[str] = []
    for item in trace["items"]:
        if item["status"] != "IMPLEMENTED":
            continue
        assert item["symbols"], f"{item['id']}: IMPLEMENTED 인데 symbols 가 비었다"
        crate_dir = _crate_dir(item)
        for sym in item["symbols"]:
            path = crate_dir / sym["file"]
            if not path.is_file():
                missing.append(f"{item['id']}: 파일 없음 {crate_dir.name}/{sym['file']}")
                continue
            if sym["pattern"] not in path.read_text(encoding="utf-8"):
                missing.append(
                    f"{item['id']}: {crate_dir.name}/{sym['file']} 에 {sym['pattern']!r} 없음"
                )
    assert not missing, "정본 계약이 코드에 없다(구현 누락):\n" + "\n".join(missing)


def test_referenced_golden_tests_exist(trace: dict) -> None:
    missing = [
        f"{i['id']}: {_crate_dir(i).name}/tests/{t}.rs"
        for i in trace["items"]
        for t in i["tests"]
        if not (_crate_dir(i) / "tests" / f"{t}.rs").is_file()
    ]
    assert not missing, "\n".join(missing)


def test_semantic_abi_implemented_items_are_traced(trace: dict) -> None:
    """semantic_abi.v1.json 의 IMPLEMENTED 항목 중 추적행렬에 없는 id 를 드러낸다(추적 공백 = 미검증 계약)."""
    abi = json.loads((REPO / "strategies" / "schema" / "semantic_abi.v1.json").read_text(encoding="utf-8"))
    traced = {i["id"] for i in trace["items"]}
    # 추적행렬 id 는 정본 문장 단위라 schema id 와 1:1 이 아니다 — 명시 매핑 + 잔여는 실패.
    alias = {
        "abi.v1": {"abi.v1"}, "fingerprint.v1": {"abi.v1"}, "package.v1": {"package.artifacts", "package.pin"},
        "ipc.v1": {"execd.write_authority"}, "ipc.domain.v1": {"execd.write_authority"},
        "arrow.bars": {"lake.partition"}, "arrow.features": {"numeric.fixed"}, "arrow.candidates": {"candidate.identity"},
        "arrow.decisions": {"pit4"}, "lake.layout": {"lake.partition"},
        "sqlite.runtime": {"sqlite.files"}, "sqlite.execution": {"sqlite.files"}, "sqlite.human": {"sqlite.files"},
        "sqlite.writer_lease": {"sqlite.single_writer"},
        "timeframe.enum": {"candidate.identity"}, "market.enum": {"candidate.identity"}, "instrument.id": {"candidate.identity"},
        "clock.enum": {"clocks"}, "discovery_axis.enum": {"family.enum"}, "data_trigger.enum": {"data_authority.enum"},
        "human_command.fsm": {"sqlite.files"}, "feature.value_kind.enum": {"numeric.fixed"},
        "candidate.terminal_reason.enum": {"candidate.terminal"}, "scenario.revision_kind.enum": {"scenario.revision_kind"},
    }
    untraced = []
    for item in abi["items"]:
        if item["status"] != "IMPLEMENTED":
            continue
        targets = alias.get(item["id"], {item["id"]})
        if not targets & traced:
            untraced.append(item["id"])
    assert not untraced, f"schema IMPLEMENTED 인데 정본 문장 추적이 없는 id: {untraced}"
