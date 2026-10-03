"""S8 A conformance — `strategies/schema/*.json` (계약 SSOT) vs `stockcore` (Rust runtime).

`STRATEGY.md` §3-5 schema-first 3층의 ③ conformance report 에 해당한다:
① 기계 판독 target contract schema = `strategies/schema/semantic_abi.v1.json`
② runtime 구현 = 계약을 선언한 crate(`rust/stock-domain` 도메인 어휘 · `rust/stock-strategy` 컴파일러 계약; PyO3 합집합 노출 = `rust/stock-py` → `stockcore`)
③ 이 파일 = 둘의 대조.

`stockcore` 는 maturin 으로 빌드해야 존재한다(`rust/stock-py` README). 미설치면 이 모듈 전체가
명시 skip 되고, 스키마 단독 불변식은 `test_schema_*` 로 따로 검사한다(skip 되지 않는다).
"""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path
from typing import Any

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCHEMA_DIR = REPO_ROOT / "strategies" / "schema"
ABI_SCHEMA_PATH = SCHEMA_DIR / "semantic_abi.v1.json"
PACKAGE_SCHEMA_PATH = SCHEMA_DIR / "strategy_package.v1.json"
DOMAIN_PACKAGE_RS = REPO_ROOT / "rust" / "stock-domain" / "src" / "package.rs"
# lowering 이 도메인 9 필드 위에 얹는 필드 (IN-0075 호환성 매트릭스 포함).
_LOWERING_OWNED_MANIFEST_FIELDS = {
    "normalized_hash",
    "dependency_versions",
    "runtime_compatibility",
    "ir_hash",
}

# semantic_abi.v1.json 의 enum 항목 id. 전부 stockcore.enum_values(id) 로 런타임 대조한다.
_ENUM_ITEM_IDS = (
    "family.enum",
    "quality.enum",
    "discovery_axis.enum",
    "data_authority.enum",
    "data_trigger.enum",
    "candidate.fsm",
    "entry.fsm",
    "execution.fsm",
    "reconcile.fsm",
    "exec_mode",
    "clock.enum",
    "market.enum",
    "timeframe.enum",
    "human_command.fsm",
    "candidate.terminal_reason.enum",
    "feature.value_kind.enum",
    "scenario.revision_kind.enum",
    "capital.reservation_class",
    "capital.reservation_saga",
)
_BOUND_ENUMS = {"family.enum": "families", "quality.enum": "qualities"}
_ARROW_ITEM_IDS = ("arrow.bars", "arrow.features", "arrow.candidates", "arrow.decisions")

# strategy_package.v1.json 의 $defs 이름 → 값을 소유한 semantic_abi.v1.json 항목 id.
# 어휘를 두 파일에 적어 두면 한쪽만 고쳐도 아무도 모른다 — 3방향(package schema ↔ ABI schema ↔
# stockcore)으로 묶어 둔다.
_PACKAGE_DEF_TO_ABI_ITEM = {
    "family": "family.enum",
    "timeframe": "timeframe.enum",
    "data_authority": "data_authority.enum",
    "data_trigger": "data_trigger.enum",
    "discovery_axis": "discovery_axis.enum",
}
# 문법이 확정된 절 — 선언 밖 키가 조용히 통과하면 안 된다.
_CLOSED_PACKAGE_DEFS = (
    "identity",
    "data_contract",
    "capability_requirement",
    "discovery",
    "scenario",
    "invalidation",
    "entry",
)
# 정본이 아직 세부 키를 정하지 않은 절만 열어 둔다.
_OPEN_PACKAGE_DEFS = ("open_policy_section",)

# `stockcore.contract_items()` 합집합에 기여하는 crate. 새 crate 가 계약을 선언하면 여기에
# 더하고, 여기 없는 이름이 나오면 합집합 구성이 바뀐 것이므로 실패해야 한다.
_CONTRACT_CRATES = {"stock-domain", "stock-strategy"}

_STATUS_ORDER = {
    "PROPOSED": 0,
    "LOCKED_TARGET": 1,
    "IMPLEMENTED": 2,
    "VERIFIED": 3,
    "DEPRECATED": 4,
}
_CODE_RE = re.compile(r"^[A-Z][A-Z0-9_]*$")


def _load(path: Path) -> dict[str, Any]:
    return json.loads(path.read_text(encoding="utf-8"))


@pytest.fixture(scope="module")
def abi_schema() -> dict[str, Any]:
    return _load(ABI_SCHEMA_PATH)


@pytest.fixture(scope="module")
def abi_items(abi_schema: dict[str, Any]) -> dict[str, dict[str, Any]]:
    items = abi_schema["items"]
    by_id = {item["id"]: item for item in items}
    assert len(by_id) == len(items), "semantic_abi.v1.json 에 중복 id 가 있다"
    return by_id


@pytest.fixture(scope="module")
def stockcore():
    return pytest.importorskip(
        "stockcore",
        reason="stock-py wheel 미설치 — rust/stock-py maturin develop 필요",
    )


# --------------------------------------------------------------------------- #
# 스키마 단독 (stockcore 없이도 실행된다)
# --------------------------------------------------------------------------- #


def test_schema_files_parse_and_declare_sources(abi_schema: dict[str, Any]) -> None:
    assert abi_schema["schema_version"] == "semantic_abi.v1"
    package_schema = _load(PACKAGE_SCHEMA_PATH)
    assert package_schema["$schema"] == "https://json-schema.org/draft/2020-12/schema"
    for item in abi_schema["items"]:
        assert item["status"] in _STATUS_ORDER, item
        # 정본 절 번호 없는 항목 = 지어낸 항목이므로 금지.
        assert item["source"].strip(), f"{item['id']} 에 source 가 없다"


def test_schema_enum_items_are_well_formed(abi_items: dict[str, Any]) -> None:
    """계약 enum 19종이 모두 존재하고 값이 대문자 스네이크·중복 없음."""
    for item_id in _ENUM_ITEM_IDS:
        item = abi_items[item_id]
        values = item["values"]
        assert values, f"{item_id} values 가 비었다"
        assert len(set(values)) == len(values), f"{item_id} values 중복"
        for value in values:
            assert _CODE_RE.match(value), f"{item_id} 값 {value!r} 이 code() 형식이 아니다"


def test_package_schema_capital_policy_is_reference_only() -> None:
    """authoring 절은 정책 참조만 갖는다 — 구체 금액은 runtime CapitalRequest 소관(IN-0012 P0-3)."""
    package_schema = _load(PACKAGE_SCHEMA_PATH)
    branches = package_schema["$defs"]["capital_policy"]["oneOf"]
    kinds = [branch["properties"]["kind"]["const"] for branch in branches]
    assert kinds == ["RISK_BASED", "TARGET_WEIGHT", "FIXED_NOTIONAL"]
    risk_based = next(b for b in branches if b["properties"]["kind"]["const"] == "RISK_BASED")
    assert "loss_definition_ref" in risk_based["required"]
    assert "risk_budget_policy_ref" in risk_based["required"]
    target_weight = next(
        b for b in branches if b["properties"]["kind"]["const"] == "TARGET_WEIGHT"
    )
    # TARGET_WEIGHT 에 R 계열 필드 강제 금지 (STRATEGY.md §3-5).
    assert "loss_definition_ref" not in target_weight["properties"]
    assert "tranche_policy_ref" not in target_weight["properties"]
    # authoring 에는 Money 가 없다 — 어느 분기도 raw/scale 금액 객체를 받지 않는다.
    assert "money" not in package_schema["$defs"]
    for branch in branches:
        assert branch["additionalProperties"] is False, branch["title"]
        for name, prop in branch["properties"].items():
            if name == "kind":
                continue
            assert prop.get("$ref") == "#/$defs/policy_ref" or prop.get("type") == "integer", (
                f"capital_policy.{branch['title']}.{name} 이 참조도 정수도 아니다"
            )


def test_package_schema_top_level_sections() -> None:
    """strategy.toml 최상위 10절 필수 + 선언 밖 키 금지 (STRATEGY.md §3-5)."""
    package_schema = _load(PACKAGE_SCHEMA_PATH)
    assert package_schema["additionalProperties"] is False
    assert set(package_schema["required"]) == {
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
    }
    # price_stop 없이도 invalidation >= 1 (STRATEGY.md §3-5).
    assert package_schema["$defs"]["scenario"]["properties"]["invalidation"]["minItems"] == 1


def test_domain_manifest_fields_are_a_subset_of_the_schema_manifest() -> None:
    """stock-domain `PackageManifest`(9) ⊂ `$defs/manifest`(13) (GPT-AUTO-CHECK-0009).

    두 계약은 같지 않다 — lowering 이 정규화 IR·본문 다이제스트·고정 의존 판본·IN-0075 호환성
    매트릭스를 더 얹는다. 같다고 고정하면 스키마가 산출물을 거부하고, 부분집합조차 아니면 도메인
    필드가 기계 판독 계약 밖으로 빠진 것이다. 그래서 '부분집합 + 차집합은 lowering 소유 4 필드'로
    양쪽을 다 막는다.
    """
    source = DOMAIN_PACKAGE_RS.read_text(encoding="utf-8")
    body = re.search(r"pub struct PackageManifest \{(.*?)\n\}", source, flags=re.DOTALL)
    assert body, f"{DOMAIN_PACKAGE_RS} 에서 PackageManifest 정의를 찾지 못했다"
    domain_fields = re.findall(r"^\s*pub (\w+): ", body.group(1), flags=re.MULTILINE)
    assert len(domain_fields) == len(set(domain_fields)) == 9, domain_fields

    manifest = _load(PACKAGE_SCHEMA_PATH)["$defs"]["manifest"]
    properties = set(manifest["properties"])
    assert set(domain_fields) <= properties, set(domain_fields) - properties
    assert properties - set(domain_fields) == _LOWERING_OWNED_MANIFEST_FIELDS
    # 선언된 필드는 전부 필수이고, 선언 밖 필드는 통과하지 못한다.
    assert sorted(manifest["required"]) == sorted(properties)
    assert manifest["additionalProperties"] is False


def test_package_schema_closed_and_open_sections() -> None:
    """문법 확정 절은 닫고, 열린 절은 x-open-until 로 이유를 남긴다 (IN-0012 P1-2)."""
    defs = _load(PACKAGE_SCHEMA_PATH)["$defs"]
    for name in _CLOSED_PACKAGE_DEFS:
        assert defs[name]["additionalProperties"] is False, f"$defs.{name} 이 열려 있다"
        assert "x-open-until" not in defs[name], name
    for name in _OPEN_PACKAGE_DEFS:
        assert defs[name]["additionalProperties"] is True, name
        assert defs[name]["x-open-until"] == "S8 C", name


# --------------------------------------------------------------------------- #
# (a)~(g) schema <-> stockcore 대조
# --------------------------------------------------------------------------- #


def test_a_abi_version(stockcore) -> None:
    assert stockcore.abi_version() == "semantic_abi.v1"


def test_b_enum_values_match_schema(stockcore, abi_items: dict[str, Any]) -> None:
    assert len(_ENUM_ITEM_IDS) == 19
    for item_id in _ENUM_ITEM_IDS:
        runtime_values = list(stockcore.enum_values(item_id))
        assert runtime_values == abi_items[item_id]["values"], (
            f"{item_id}: schema != stockcore.enum_values({item_id!r})"
        )
    for item_id, func_name in _BOUND_ENUMS.items():
        assert list(getattr(stockcore, func_name)()) == list(stockcore.enum_values(item_id))
    with pytest.raises(ValueError):
        stockcore.enum_values("not.an.enum")


def test_b2_enum_item_ids_are_the_same_set_in_both_directions(
    stockcore, abi_items: dict[str, Any]
) -> None:
    """schema ↔ runtime enum 목록 양방향 (S8 D 계약 승격).

    단방향 대조는 '스키마가 선언했는데 런타임에 없는' enum 만 잡는다. 런타임이 `enum_values` 로
    노출하는데 `semantic_abi.v1.json` 에 없는 enum 은 계약 SSOT 누락이고, 그쪽이 더 조용하다 —
    아무도 모르는 사이에 어휘가 둘로 갈린다. 그래서 런타임이 자기 목록을 내놓고 집합으로 맞춘다.
    """
    runtime_ids = list(stockcore.enum_item_ids())
    assert len(runtime_ids) == len(set(runtime_ids)), "runtime enum id 중복"
    assert set(runtime_ids) == set(_ENUM_ITEM_IDS), (
        "runtime enum 목록과 테스트 목록 불일치: "
        f"{sorted(set(runtime_ids) ^ set(_ENUM_ITEM_IDS))}"
    )
    # 런타임이 아는 enum 은 전부 스키마 항목이어야 한다(값까지 test_b 가 대조).
    missing = sorted(item_id for item_id in runtime_ids if item_id not in abi_items)
    assert not missing, f"runtime enum 인데 semantic_abi.v1.json 에 없는 id: {missing}"
    # 반대 방향: `.enum`/`.fsm` 로 선언된 IMPLEMENTED 항목은 전부 런타임이 노출해야 한다.
    # (`capital_policy`·`capital_request` 처럼 tagged union 의 kind 를 values 로 적은 항목은
    #  enum 계약이 아니므로 이름 규약으로 갈라 본다.)
    schema_enums = {
        item_id
        for item_id, item in abi_items.items()
        if item["status"] == "IMPLEMENTED"
        and isinstance(item.get("values"), list)
        and (item_id.endswith(".enum") or item_id.endswith(".fsm"))
    }
    unexposed = sorted(schema_enums - set(runtime_ids))
    assert not unexposed, f"schema 가 값을 선언했는데 enum_values 가 모르는 id: {unexposed}"


def test_b3_cancel_and_capital_vocabularies_are_promoted(stockcore) -> None:
    """S8 D 계약 승격 — PENDING_CANCEL + 자본 예약 2축 (GPT-REPLY-8c-0002 ①②)."""
    order_states = list(stockcore.enum_values("execution.fsm"))
    assert "PENDING_CANCEL" in order_states
    # cancel 요청은 terminal 이 아니므로 CANCELLED 를 대체하지 않는다 — 둘 다 존재해야 한다.
    assert "CANCELLED" in order_states
    assert list(stockcore.enum_values("capital.reservation_class")) == [
        "HARD_RESERVED",
        "CONDITIONAL_CLAIM",
        "OPPORTUNISTIC",
    ]
    saga = list(stockcore.enum_values("capital.reservation_saga"))
    # class 어휘가 saga 축에 섞이지 않는다(두 축 분리 = 대표님 결정 ②).
    assert not set(saga) & set(stockcore.enum_values("capital.reservation_class"))
    # user_version 2 의 옛 4어휘 중 재사용하지 않는 두 단어는 saga 에 없다.
    assert "RESERVED" not in saga and "CONSUMED" not in saga


def test_c_implemented_items_exist_in_runtime(stockcore, abi_items: dict[str, Any]) -> None:
    runtime = {row["id"]: row["status"] for row in stockcore.contract_items()}
    schema_implemented = {
        item_id for item_id, item in abi_items.items() if item["status"] == "IMPLEMENTED"
    }
    missing = sorted(schema_implemented - set(runtime))
    assert not missing, (
        "schema 가 IMPLEMENTED 로 선언했는데 stockcore.contract_items() 합집합에 없는 id: "
        f"{missing}"
    )
    too_low = sorted(
        item_id
        for item_id in schema_implemented
        if _STATUS_ORDER[runtime[item_id]] < _STATUS_ORDER["IMPLEMENTED"]
    )
    assert not too_low, f"runtime status 가 IMPLEMENTED 미만인 id: {too_low}"
    # 반대 방향: runtime 이 구현했다고 선언했는데 schema 에 없는 계약은 SSOT 누락이다.
    unregistered = sorted(set(runtime) - schema_implemented)
    assert not unregistered, (
        "contract_items() 에 있는데 semantic_abi.v1.json 에 IMPLEMENTED 로 없는 id: "
        f"{unregistered}"
    )


def test_c2_contract_items_are_a_crate_union(stockcore) -> None:
    """`contract_items()` = crate 별 선언의 합집합 (S8 C 2차 ②).

    계약은 한 crate 가 독점하지 않는다 — 도메인 어휘는 `stock-domain`, 컴파일러 계약은
    `stock-strategy` 가 선언하고 `stockcore` 가 합친다. 두 crate 가 같은 id 를 선언하면 주인이
    둘이 되므로 합집합에 중복이 없어야 하고, 어느 crate 가 무엇을 구현했는지 런타임이 말할 수
    있어야 추적행렬(`contract_trace.v1.json` 의 `crate`)과 대조가 성립한다.
    """
    plain = stockcore.contract_items()
    by_crate = stockcore.contract_items_by_crate()
    assert [row["id"] for row in by_crate] == [row["id"] for row in plain]
    assert [row["status"] for row in by_crate] == [row["status"] for row in plain]
    ids = [row["id"] for row in by_crate]
    assert len(ids) == len(set(ids)), "합집합에 중복 id"
    assert ids == sorted(ids), "합집합이 id 순이 아니다(출력 비결정)"
    crates = {row["crate"] for row in by_crate}
    assert crates == _CONTRACT_CRATES, sorted(crates ^ _CONTRACT_CRATES)


def _abi_dict() -> dict[str, str]:
    return {
        "schema_version": "semantic_abi.v1",
        "strategy_id": "S04_SWING_BREAKOUT",
        "strategy_version": "0.1.0",
        "grammar_version": "0.1.0",
        "feature_contract_version": "0.1.0",
        "scenario_factory_version": "0.1.0",
        "pm_policy_version": "0.1.0",
        "capital_policy_compatibility": "0.1.0",
        "execution_semantics_version": "0.1.0",
        "unknown_policy": "ABSTAIN_ENTRY",
        "numeric_semantics": "fixed_point_tick",
        "time_semantics": "pit4",
        "ordering_key_spec": "engine_delivery_seq",
        "family_classifier_version": "0.1.0",
        "transition_commit_policy_version": "0.1.0",
    }


def test_d_fingerprint_is_deterministic_and_sensitive(stockcore) -> None:
    abi = _abi_dict()
    first = stockcore.fingerprint(abi, "data.rev.1")
    assert first == stockcore.fingerprint(dict(abi), "data.rev.1")
    assert re.fullmatch(r"[0-9a-f]{64}", first), first
    # 독립 축 하나만 바꿔도 지문이 달라져야 surgical ablation 이 가능하다.
    changed = dict(abi, family_classifier_version="0.2.0")
    assert stockcore.fingerprint(changed, "data.rev.1") != first
    assert stockcore.fingerprint(abi, "data.rev.2") != first


def test_d_fingerprint_framing_defeats_separator_injection(stockcore) -> None:
    """구분자 주입으로 서로 다른 ABI 가 같은 지문을 갖지 못한다.

    프레이밍 없이 ``key=value\\n`` 만 이으면 아래 두 ABI 의 직렬화 바이트가 완전히 같아진다.
    길이 프레이밍(``{len}:{value}``)이 있어야 다른 지문이 나온다 — 지문이 충돌하면 서로 다른
    의미의 판단이 같은 실험으로 집계된다.
    """
    collide_a = dict(
        _abi_dict(), strategy_id="x\nstrategy_version=y", strategy_version="z"
    )
    collide_b = dict(_abi_dict(), strategy_id="x", strategy_version="y\nstrategy_version=z")
    assert stockcore.fingerprint(collide_a, "r") != stockcore.fingerprint(collide_b, "r")


def _reference_package_hash(
    normalizer_version: str,
    normalized_source: str,
    deps: list[tuple[str, str]],
    compiler_version: str,
) -> str:
    """스펙 §8-1 프레이밍의 Python 독립 구현 (len = UTF-8 바이트 길이)."""

    def framed(value: str) -> str:
        return f"{len(value.encode('utf-8'))}:{value}"

    payload = f"normalizer={normalizer_version}\n"
    payload += f"source={framed(normalized_source)}\n"
    for name, version in sorted(deps):
        payload += f"dep={framed(name)}={framed(version)}\n"
    payload += f"compiler={framed(compiler_version)}"
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def test_e_package_hash_matches_python_reference(stockcore) -> None:
    normalized = 'name = "s04"\nversion = "0.1.0"\n'
    deps = [("stock-domain", "0.1.0"), ("arrow", "58.0.0")]
    compiler_version = "0.1.0"
    expected = _reference_package_hash(
        stockcore.normalizer_version(), normalized, deps, compiler_version
    )
    assert stockcore.package_hash(normalized, deps, compiler_version) == expected
    # 프레이밍이 dep 이름/버전 경계를 지킨다: ("a=1", "2") 와 ("a", "1=2") 는 달라야 한다.
    left = stockcore.package_hash(normalized, [("a=1", "2")], compiler_version)
    right = stockcore.package_hash(normalized, [("a", "1=2")], compiler_version)
    assert left != right


def test_e2_normalizer_version_is_declared(stockcore) -> None:
    assert stockcore.normalizer_version() == "toml-1.1.6/sorted-keys/v1"


def test_f_round_to_tick(stockcore) -> None:
    assert stockcore.round_to_tick(105, 2, 5, "DOWN") == 105
    assert stockcore.round_to_tick(107, 2, 5, "UP") == 110
    assert stockcore.round_to_tick(107, 2, 5, "DOWN") == 105
    assert stockcore.round_to_tick(107, 2, 5, "NEAREST") == 105
    assert stockcore.round_to_tick(108, 2, 5, "NEAREST") == 110
    with pytest.raises(ValueError):
        stockcore.round_to_tick(105, 2, 0, "DOWN")
    with pytest.raises(ValueError):
        stockcore.round_to_tick(105, 2, 5, "SIDEWAYS")


def test_f2_fixed_scale_bound_is_shared(stockcore, abi_items: dict[str, Any]) -> None:
    """scale 상한이 스키마와 Rust 에서 같은 값이고, 넘으면 오류다 (IN-0012 P1-1)."""
    max_scale = stockcore.max_scale()
    assert max_scale == abi_items["numeric.fixed"]["max_scale"] == 18
    assert stockcore.round_to_tick(1, max_scale, 1, "DOWN") == 1
    with pytest.raises(ValueError):
        stockcore.round_to_tick(1, max_scale + 1, 1, "DOWN")


def test_g_normalize_source_is_order_and_comment_invariant(stockcore) -> None:
    first = """
# 주석은 정규화에서 사라진다
schema_version = "0.1.0"

[identity]
version = "0.1.0"
strategy_id = "S04_SWING_BREAKOUT"
"""
    second = """schema_version = "0.1.0"
[identity]
strategy_id = "S04_SWING_BREAKOUT"   # 키 순서가 달라도 같은 정규화 결과
version = "0.1.0"
"""
    assert stockcore.normalize_source(first) == stockcore.normalize_source(second)
    # 줄바꿈 판본(체크아웃 설정)이 package_hash 를 바꾸면 안 된다 (스펙 §8-1).
    assert stockcore.normalize_source(first.replace("\n", "\r\n")) == stockcore.normalize_source(
        first
    )
    with pytest.raises(ValueError):
        stockcore.normalize_source("this is = = not toml")


def test_arrow_schemas_match_schema_fields_and_types(
    stockcore, abi_items: dict[str, Any]
) -> None:
    for item_id in _ARROW_ITEM_IDS:
        payload = json.loads(stockcore.arrow_schema_json(item_id))
        item = abi_items[item_id]
        assert [f["name"] for f in payload["fields"]] == item["fields"], item_id
        assert [f["data_type"] for f in payload["fields"]] == item["field_types"], item_id
    with pytest.raises(ValueError):
        stockcore.arrow_schema_json("arrow.orders")


def test_arrow_lifecycle_and_value_kind_columns(stockcore, abi_items: dict[str, Any]) -> None:
    """Candidate 종료 사실과 피처 값 종류가 열로 실재하는지 (IN-0013 P0 · IN-0012 P1-3)."""
    candidates = {
        f["name"]: f for f in json.loads(stockcore.arrow_schema_json("arrow.candidates"))["fields"]
    }
    assert candidates["discovery_epoch"]["data_type"] == "UInt32"
    # 종료 사실은 CLOSED 행에만 있으므로 nullable 이어야 한다 — 0/빈 문자열로 위장 금지.
    assert candidates["terminal_reason"]["nullable"] is True
    assert candidates["ended_at_engine_ns"]["nullable"] is True
    assert set(abi_items["candidate.fsm"]["values"]) >= {"CLOSED"}

    features = {
        f["name"]: f for f in json.loads(stockcore.arrow_schema_json("arrow.features"))["fields"]
    }
    # 값 종류는 항상 있어야 f64 피처가 가격 계산으로 새지 않는다.
    assert features["value_kind"]["nullable"] is False
    assert features["value_raw"]["data_type"] == "Int64"
    assert features["value_scale"]["data_type"] == "UInt8"
    assert features["value"]["nullable"] is True


def test_candidate_identity_example_decomposes_to_declared_fields(
    stockcore, abi_items: dict[str, Any]
) -> None:
    """candidate_id 가 identity 6요소로 되돌려지는지 (STRATEGY.md §3-5)."""
    item = abi_items["candidate.identity"]
    parts = dict(stockcore.candidate_id_parts(item["example"]))
    assert sorted(parts) == sorted(item["fields"])
    # instrument_id 만 ':' 를 포함할 수 있으므로 오른쪽부터 분해돼야 한다.
    assert parts["instrument_id"] == "KRX:005930"
    assert parts["strategy_version"] == "0.1.0"
    assert parts["horizon"] in abi_items["scenario.envelope"]["horizon_values"]
    assert parts["discovery_epoch"].isdigit()
    # format 문자열이 실제 조립 규칙과 같은지 — 자리표시자를 값으로 채우면 example 이 나온다.
    rebuilt = item["format"]
    for key, value in parts.items():
        rebuilt = rebuilt.replace("{" + key + "}", value)
    assert rebuilt == item["example"]
    # 정규 표기가 아닌 id 는 부분 파싱하지 않고 거부한다.
    for bad in ("", "005930", "KRX:005930:S04:base:DAYS", "KRX:005930:S04@0.1.0:ba@d:DAYS:1"):
        with pytest.raises(ValueError):
            stockcore.candidate_id_parts(bad)


def test_candidates_schema_carries_identity_columns(stockcore, abi_items: dict[str, Any]) -> None:
    """registry 투영이 identity 6요소를 모두 복원할 수 있어야 한다 (STRATEGY.md §3-5)."""
    fields = {
        f["name"]: f for f in json.loads(stockcore.arrow_schema_json("arrow.candidates"))["fields"]
    }
    for name in ("structural_scope", "horizon"):
        assert fields[name]["data_type"] == "Utf8"
        assert fields[name]["nullable"] is False
    assert fields["discovery_epoch"]["nullable"] is False
    identity = set(abi_items["candidate.identity"]["fields"])
    assert identity <= set(fields), sorted(identity - set(fields))


def test_scenario_envelope_declares_coordinates_and_policy_version(
    abi_items: dict[str, Any],
) -> None:
    """좌표 6축 + policy_version 이 계약에 있는지 (STRATEGY.md §4)."""
    env = abi_items["scenario.envelope"]
    assert "coordinates" in env["fields"]
    assert "policy_version" in env["fields"]
    assert env["coordinate_fields"] == [
        "entry", "stop", "target", "wait_label", "expiry_at_ns", "structure_floor",
    ]
    # 6번째 축 = invalidation(가격 + 어휘), envelope 의 별도 필드다. structure_floor 는 그 가격 쪽
    # (셋업 구조 레벨, 선택) — 좌표 struct 에 실려 진입 포지션이 동결한다.
    assert "invalidation" in env["fields"]


def test_capital_request_declares_account_level_inputs(abi_items: dict[str, Any]) -> None:
    """Capital Brain 이 승인·축소·보류를 판단할 공통 입력 (STRATEGY.md §3-5)."""
    fields = abi_items["capital_request"]["fields"]
    for name in ("horizon", "requested_capital", "exposure_notional"):
        assert name in fields, name


def test_position_pin_declares_single_lot_owner(abi_items: dict[str, Any]) -> None:
    """lot 당 관리자 1 (STRATEGY.md §3-5) — package schema 와 ABI 항목이 같은 필드를 선언한다."""
    abi_fields = abi_items["package.v1"]["position_pin_fields"]
    assert "management_owner_strategy" in abi_fields
    pin = _load(PACKAGE_SCHEMA_PATH)["$defs"]["position_pin"]
    assert sorted(pin["required"]) == sorted(abi_fields)
    assert sorted(pin["properties"]) == sorted(abi_fields)


def test_package_schema_scenario_declares_six_coordinates() -> None:
    """authoring scenario 절이 좌표 6축 + policy_version 을 요구한다 (STRATEGY.md §4)."""
    defs = _load(PACKAGE_SCHEMA_PATH)["$defs"]
    scenario = defs["scenario"]
    assert "policy_version" in scenario["required"]
    assert "coordinates" in scenario["required"]
    assert "invalidation" in scenario["required"]
    coords = defs["scenario_coordinates"]
    assert sorted(coords["required"]) == ["entry", "expiry", "stop", "target", "wait_label"]
    assert coords["additionalProperties"] is False
    # stop/target 은 없을 수 있다(trail_mode·ACCUMULATE) — 다만 키 자체는 선언을 강제한다.
    for name in ("stop", "target"):
        assert {"type": "null"} in coords["properties"][name]["oneOf"], name
    assert "oneOf" not in coords["properties"]["entry"]


def test_writer_lease_declares_fencing_token(stockcore, abi_items: dict[str, Any]) -> None:
    """펜싱 토큰이 계약 필드로 선언돼 있어야 뒤늦은 writer 를 거를 수 있다 (IN-0012 P0-5)."""
    assert "lease_token" in abi_items["sqlite.writer_lease"]["fields"]
    runtime = {row["id"]: row["status"] for row in stockcore.contract_items()}
    assert runtime["sqlite.writer_lease"] == "IMPLEMENTED"


def test_package_schema_vocabularies_match_abi_and_runtime(
    stockcore, abi_items: dict[str, Any]
) -> None:
    """package schema $defs ↔ semantic ABI ↔ stockcore 3방향 (IN-0012 P0-2 · P1-2)."""
    defs = _load(PACKAGE_SCHEMA_PATH)["$defs"]
    for def_name, item_id in _PACKAGE_DEF_TO_ABI_ITEM.items():
        package_values = defs[def_name]["enum"]
        assert package_values == abi_items[item_id]["values"], f"{def_name} != {item_id}"
        assert package_values == list(stockcore.enum_values(item_id)), (
            f"{def_name} != stockcore.enum_values({item_id!r})"
        )
    # horizon·invalidation kind 는 scenario.envelope 항목이 값을 소유한다.
    envelope = abi_items["scenario.envelope"]
    assert defs["horizon"]["enum"] == envelope["horizon_values"]
    assert defs["invalidation_kind"]["enum"] == envelope["invalidation_kind_values"]


def test_bars_schema_json_matches_schema_fields(stockcore, abi_items: dict[str, Any]) -> None:
    payload = json.loads(stockcore.bars_schema_json("D1"))
    assert [f["name"] for f in payload["fields"]] == abi_items["arrow.bars"]["fields"]
    assert [f["data_type"] for f in payload["fields"]] == abi_items["arrow.bars"]["field_types"]
    # 봉 주기는 필드 배치가 아니라 metadata 로 구분된다.
    assert payload["metadata"]["timeframe"] == "D1"
    assert json.loads(stockcore.bars_schema_json("M5"))["metadata"]["timeframe"] == "M5"
    with pytest.raises(ValueError):
        stockcore.bars_schema_json("M7")


def test_bars_v2_adds_exactly_the_row_ingest_clock(stockcore, abi_items: dict[str, Any]) -> None:
    """`bars.v2` = `bars.v1` + `ingested_at_ns` (DELIVERY_REPLAY, `STRATEGY.md` §3-6).

    두 판본은 공존한다 — v1 은 읽기 호환으로 남고 파티션은 커밋된 판본을 유지한다. 계약 SSOT 의
    v2 열 목록이 v1 목록 + 1열과 다르면 어느 한쪽이 드리프트한 것이다. runtime 의 v1 출력을
    기준으로 잡아 두면 세 곳(v1 계약·v2 계약·런타임)이 한 번에 묶인다.
    """
    bars = abi_items["arrow.bars"]
    assert bars["schema_versions"] == ["bars.v1", "bars.v2"]
    runtime_v1 = json.loads(stockcore.bars_schema_json("D1"))
    assert bars["v2_fields"] == [f["name"] for f in runtime_v1["fields"]] + ["ingested_at_ns"]
    assert bars["v2_field_types"] == [f["data_type"] for f in runtime_v1["fields"]] + ["Int64"]
    # 수신 시각을 모르는 writer 는 v1 을 쓴다 — v2 에 빈 값이 들어올 자리는 없다.
    assert "ingested_at_ns" not in bars["fields"]


def test_lake_partition_matches_schema(stockcore, abi_items: dict[str, Any]) -> None:
    """`lake.layout` 계약: symbol 디렉터리 없는 market/tf/date(+bucket) — 스키마 예시와 runtime 출력이 같아야 한다(IN-0012 P0-1 드리프트 재발 방지)."""
    spec = abi_items["lake.layout"]["partition"]
    ex = spec["example"]
    got = stockcore.bars_partition(ex["market"], ex["tf"], ex["date_iso"])
    assert got == ex["bars"]
    for forbidden in spec["forbidden_segments"]:
        assert forbidden not in got
    bucketed = stockcore.bars_partition_bucketed("KR", "M1", "2026-09-20", "KRX:005930", 16)
    assert bucketed.startswith("lake/canonical/bars/market=KR/tf=M1/date=2026-09-20/bucket=")
    assert "symbol=" not in bucketed
    consts = stockcore.lake_constants()
    assert consts["intraday_default_buckets"] == spec["intraday_default_buckets"]
    assert consts["max_buckets"] == spec["max_buckets"]
    assert consts["target_row_group_rows"] == spec["target_row_group_rows"]
    assert consts["min_file_bytes"] == spec["min_file_bytes"]
    with pytest.raises(ValueError):
        stockcore.bars_partition("KR", "D1", "20260920")
    with pytest.raises(ValueError):
        stockcore.bars_partition_bucketed("KR", "M1", "2026-09-20", "KRX:005930", 0)
    assert "symbol" not in abi_items["lake.layout"]["notes"].split("·")[0].replace("symbol 디렉터리 없음", "")

