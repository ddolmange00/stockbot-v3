"""S8 C stage 2 동치 검사 — Rust `schema_validate` 와 `strategy_package.v1.json` 이 같은 문서를 받는가.

Rust 쪽은 JSON Schema 검증기 의존 없이 typed serde + 수동 절별 검증으로 stage 2 를 구현한다
(`rust/stock-strategy/src/schema.rs`). 그래서 "스키마가 정본"이라는 말이 유지되려면 **같은 fixture 를
JSON Schema 2020-12 로도 돌려 accept/reject 가 일치하는지** 대조해야 한다. 이 파일이 그 대조다.

대조 대상:
① authoring fixture 2개(`strategies/packages/*/1.0.0/strategy.toml`) → 스키마 통과
② 거부 corpus(`rust/stock-strategy/tests/fixtures/reject/*.toml`) → 스키마도 거부.
   단 `reject_corpus.rs` 의 `CAPABILITY_STAGE_REJECTS` 에 실린 것은 **스키마가 통과시키는 게 정답**이다 —
   미선언 입력(TF·guard 식별자)은 스키마가 표현하지 못하고 Rust `CAPABILITY_CHECK` 가 거부한다
   (`aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0005.md` P0). 두 집합을 갈라서 각각 단정한다.
③ 거부 corpus 파일 목록 == `tests/common/reject_corpus.rs` 의 `REJECTS` 목록(한쪽에만 있는 fixture 금지)
④ **실제 lowering 산출 `manifest.json`** → `$defs/manifest` 통과, 필드가 빠지거나 남으면 거부.
   Python 에서 Rust 를 부를 수 없으므로 fixture
   (`rust/stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.manifest.json`)를 읽는다.
   그 파일이 현재 산출과 byte 동일하다는 보증은 Rust 쪽
   `golden_lower.rs::the_manifest_fixture_is_the_current_artifact` 가 담당한다(갱신 절차도 그 주석에).
   이 축은 `GPT-AUTO-CHECK-0009` P0 — 컴파일러가 내는 13 필드를 스키마가 9 필드로 거부하던 드리프트다.

TOML → JSON 변환 규칙(명시): `scenario.coordinates.stop` / `target` 의 `"NONE"` 은 **가격 스탑/목표
부재 센티널**이며 JSON 투영에서 `null` 이다(TOML 에 null 리터럴이 없다). 그 외 값은 변환하지 않는다.

`jsonschema` 가 없으면 이 파일은 **skip 하지 않고 fail** 한다 — 미설치를 통과로 위장하지 않는다.
스키마 없이도 가능한 구조 검사(①의 10절 존재·③ 목록 대조)는 jsonschema 와 무관하게 실행된다.
"""

from __future__ import annotations

import json
import re
import tomllib
from pathlib import Path
from typing import Any

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCHEMA_PATH = REPO_ROOT / "strategies" / "schema" / "strategy_package.v1.json"
PACKAGE_DIR = REPO_ROOT / "strategies" / "packages"
REJECT_DIR = REPO_ROOT / "rust" / "stock-strategy" / "tests" / "fixtures" / "reject"
# 거부 corpus 목록의 단일 출처 (golden_schema.rs·golden_acceptance_s04_acc.rs 가 함께 읽는다).
REJECT_LIST_RS = (
    REPO_ROOT / "rust" / "stock-strategy" / "tests" / "common" / "reject_corpus.rs"
)
# lowering 이 실제로 낸 manifest.json (Rust golden 이 현재 산출과 byte 동일임을 강제한다).
MANIFEST_FIXTURE = (
    REPO_ROOT
    / "rust"
    / "stock-strategy"
    / "tests"
    / "fixtures"
    / "accept"
    / "S04_SWING_BREAKOUT_declared_only.manifest.json"
)
# 루트 스키마를 통째로 등록할 때 쓰는 내부 식별자 (파일에 $id 가 없어 참조 기준점을 여기서 준다).
SCHEMA_URI = "urn:stockbot:strategy_package.v1"

AUTHORING_FIXTURES = (
    PACKAGE_DIR / "S04_SWING_BREAKOUT" / "1.0.0" / "strategy.toml",
    PACKAGE_DIR / "ACC_HIDDEN_GEM" / "1.0.0" / "strategy.toml",
)
REQUIRED_SECTIONS = (
    "identity",
    "data_contract",
    "discovery",
    "scenario",
    "entry",
    "capital_policy",
    "position_policy",
    "exit_policy",
    "execution_requirements",
    "validation_contract",
)
# 가격 스탑·목표 부재를 authoring TOML 에서 표현하는 센티널 (STRATEGY.md §3-5 "price_stop: NONE").
NONE_SENTINEL = "NONE"
_MISSING_JSONSCHEMA = (
    "jsonschema 가 .venv 에 없어 strategy_package.v1.json(2020-12) 대조를 실행하지 못했다. "
    "이 테스트는 skip 하지 않고 실패로 남긴다 "
    "(설치: .venv/Scripts/python.exe -m pip install jsonschema)."
)


def _capability_stage_names() -> list[str]:
    """스키마는 통과하고 Rust `CAPABILITY_CHECK` 가 거부하는 fixture 이름."""
    return _rust_names(r"pub const CAPABILITY_STAGE_REJECTS: \[&str; \d+\] = \[(.*?)\];")


def _load_document(path: Path) -> dict[str, Any]:
    """TOML 원본을 스키마가 보는 JSON 문서로 바꾼다 (센티널 변환 외 가공 없음)."""
    document = tomllib.loads(path.read_text(encoding="utf-8"))
    coordinates = document.get("scenario", {}).get("coordinates")
    if isinstance(coordinates, dict):
        for axis in ("stop", "target"):
            if coordinates.get(axis) == NONE_SENTINEL:
                coordinates[axis] = None
    return document


def _schema_validator() -> Any:
    try:
        from jsonschema import Draft202012Validator
    except ModuleNotFoundError:
        pytest.fail(_MISSING_JSONSCHEMA)

    schema = json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    return Draft202012Validator(schema)


def _manifest_validator() -> Any:
    """`$defs/manifest` 만 검증하는 validator.

    부분 스키마를 떼어 내면 그 안의 `#/$defs/sha256_hex` 가 풀리지 않는다 — 루트 문서를 그대로
    registry 에 올리고 `$ref` 로 한 정의만 가리킨다.
    """
    try:
        from jsonschema import Draft202012Validator
        from referencing import Registry, Resource
    except ModuleNotFoundError:
        pytest.fail(_MISSING_JSONSCHEMA)

    schema = json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    registry = Registry().with_resource(SCHEMA_URI, Resource.from_contents(schema))
    return Draft202012Validator(
        {"$ref": f"{SCHEMA_URI}#/$defs/manifest"}, registry=registry
    )


def test_authoring_fixtures_declare_the_ten_required_sections() -> None:
    """jsonschema 없이도 성립하는 구조 검사 — 절 이름과 센티널 변환."""
    for path in AUTHORING_FIXTURES:
        document = _load_document(path)
        assert tuple(sorted(document)) == tuple(sorted(REQUIRED_SECTIONS)), path

    swing = _load_document(AUTHORING_FIXTURES[0])
    accumulate = _load_document(AUTHORING_FIXTURES[1])
    assert swing["scenario"]["coordinates"]["stop"] == "base_low"
    # ACCUMULATE 는 종목별 하드 스탑이 없다 (STRATEGY.md §7-2) → JSON 투영에서 null.
    assert accumulate["scenario"]["coordinates"]["stop"] is None
    assert accumulate["capital_policy"]["kind"] == "TARGET_WEIGHT"
    assert {item["kind"] for item in accumulate["scenario"]["invalidation"]} == {
        "THESIS",
        "CAPITAL_PLAN",
        "DATA_VALIDITY",
    }


def _rust_names(block_pattern: str) -> list[str]:
    """`reject_corpus.rs` 의 한 배열 리터럴에서 fixture 이름만 뽑는다."""
    source = REJECT_LIST_RS.read_text(encoding="utf-8")
    block = re.search(block_pattern, source, flags=re.DOTALL)
    assert block, block_pattern
    return sorted(re.findall(r'"([a-z0-9_]+)"', block.group(1)))


def test_reject_corpus_matches_the_rust_golden_list() -> None:
    """한쪽에만 있는 fixture 는 조용히 검사되지 않는다 — 두 목록을 같게 강제한다."""
    on_disk = sorted(path.stem for path in REJECT_DIR.glob("*.toml"))
    source = REJECT_LIST_RS.read_text(encoding="utf-8")
    listed = _rust_names(r"pub const REJECTS:.*?= rejects!\[(.*?)\];")
    assert on_disk == listed
    assert f"const REJECTS: [(&str, &str); {len(on_disk)}]" in source

    # CAPABILITY_CHECK 단계 거부 목록은 corpus 의 부분집합이어야 한다.
    capability_stage = _capability_stage_names()
    assert set(capability_stage) <= set(on_disk)
    assert (
        f"const CAPABILITY_STAGE_REJECTS: [&str; {len(capability_stage)}]" in source
    )

    for path in REJECT_DIR.glob("*.toml"):
        first_line = path.read_text(encoding="utf-8").splitlines()[0]
        assert first_line.startswith("# expect: "), path
        assert first_line.removeprefix("# expect: ").strip(), path


def test_authoring_fixtures_validate_against_json_schema() -> None:
    validator = _schema_validator()
    for path in AUTHORING_FIXTURES:
        errors = sorted(validator.iter_errors(_load_document(path)), key=str)
        assert not errors, f"{path}: {[error.message for error in errors]}"


def test_reject_corpus_is_rejected_by_json_schema() -> None:
    validator = _schema_validator()
    capability_stage = set(_capability_stage_names())
    accepted = [
        path.name
        for path in sorted(REJECT_DIR.glob("*.toml"))
        if path.stem not in capability_stage and validator.is_valid(_load_document(path))
    ]
    assert not accepted, (
        "Rust stage 2 가 거부하는 문서를 JSON Schema 가 통과시켰다 — 두 구현이 갈라졌다: "
        f"{accepted}"
    )


def test_capability_stage_rejects_are_valid_documents_for_the_schema() -> None:
    """미선언 입력 거부는 스키마의 층이 아니다 — 스키마는 통과시키는 것이 정답이다."""
    validator = _schema_validator()
    for name in _capability_stage_names():
        document = _load_document(REJECT_DIR / f"{name}.toml")
        errors = sorted(validator.iter_errors(document), key=str)
        assert not errors, f"{name}: {[error.message for error in errors]}"


def test_emitted_manifest_validates_against_the_manifest_schema() -> None:
    """컴파일러가 방금 낸 매니페스트를 정본 스키마가 거부하면 계약이 갈라진 것이다."""
    manifest = json.loads(MANIFEST_FIXTURE.read_text(encoding="utf-8"))
    validator = _manifest_validator()
    errors = sorted(validator.iter_errors(manifest), key=str)
    assert not errors, f"{MANIFEST_FIXTURE.name}: {[error.message for error in errors]}"

    definition = json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))["$defs"]["manifest"]
    assert sorted(manifest) == sorted(definition["required"])
    assert sorted(manifest) == sorted(definition["properties"])
    # 열어 두는 것은 해결이 아니다 (GPT-AUTO-CHECK-0009 P0 ④).
    assert definition["additionalProperties"] is False
    assert sorted(manifest["runtime_compatibility"]) == [
        "execution_semantics",
        "max_runtime_abi",
        "min_runtime_abi",
        "required_feature_contract",
    ]


def test_manifest_schema_rejects_missing_extra_and_malformed_fields() -> None:
    """통과 경로만 보면 '무엇이든 통과시키는 스키마'와 구분되지 않는다 — 거부 경로도 확인한다."""
    manifest = json.loads(MANIFEST_FIXTURE.read_text(encoding="utf-8"))
    validator = _manifest_validator()

    for field in sorted(manifest):
        without = {key: value for key, value in manifest.items() if key != field}
        assert not validator.is_valid(without), f"{field} 가 빠진 매니페스트를 통과시켰다"
    assert not validator.is_valid({**manifest, "zz_unknown": "x"})

    matrix = manifest["runtime_compatibility"]
    for axis in sorted(matrix):
        broken = {key: value for key, value in matrix.items() if key != axis}
        assert not validator.is_valid({**manifest, "runtime_compatibility": broken}), axis
    assert not validator.is_valid(
        {**manifest, "runtime_compatibility": {**matrix, "zz_unknown": "x"}}
    )

    # 값의 모양도 계약이다 — 다이제스트 자리에 아무 문자열, 빈 의존 맵, 빈 축은 거부.
    assert not validator.is_valid({**manifest, "ir_hash": "not-a-digest"})
    assert not validator.is_valid({**manifest, "normalized_hash": ""})
    assert not validator.is_valid({**manifest, "dependency_versions": {}})
    assert not validator.is_valid({**manifest, "dependency_versions": {"compiler": ""}})
    assert not validator.is_valid({**manifest, "created_at_ns": "1758400000000000000"})
    assert not validator.is_valid(
        {**manifest, "runtime_compatibility": {**matrix, "min_runtime_abi": ""}}
    )
