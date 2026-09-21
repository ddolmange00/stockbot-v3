"""S8 C — 저장 프리미티브의 production 호출자는 한 곳뿐이어야 한다.

`rust/stock-domain/src/sqlite/registry.rs` 의 세 함수는 저장 계층이다. 행을 쓰고
포인터를 옮길 뿐, **써도 되는가** 에 대해 아무 의견이 없다:

| 프리미티브 | 저장 계층이 하는 일 | 그 위에서만 내릴 수 있는 판정 |
|---|---|---|
| `activate_cas` | deployment_set·member 를 쓰고 active_pointer 를 옮김 | `VerifiedPackage` 타입 게이트 · IN-0075 호환성 · RETIRED 소유 게이트 |
| `insert_package_record` | 신원과 바이트 문자열을 한 행에 저장 | 그 둘이 **같은 패키지인지** (`store::register` 가 재-lowering 으로 증명) |
| `append_research_event` | package_id 에 대한 연구 상태를 append | 그 id 가 방금 등록한 그 패키지인지 |

따라서 production 코드가 이들을 직접 부르면 게이트를 통째로 우회한 활성화·등록이
가능해진다(GPT-PROPOSAL-8c-0001 "Immediate implementation implications" 3,
GPT-AUTO-CHECK-8c-0002 "S8 C residual hardening"). Rust 테스트는 자기 crate 소스만
`include_str!` 할 수 있어 이 경계를 crate 하나 안에서만 강제할 수 있으므로
(`golden_registry_activation.rs` 의 `the_storage_primitive_has_exactly_one_caller_in_this_crate`·
`the_raw_package_writers_have_exactly_one_caller_in_this_crate`),
저장소 전체 대조는 여기서 한다.
"""

from __future__ import annotations

import re
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
RUST_ROOT = REPO_ROOT / "rust"

# 정의부. 자기 자신을 호출자로 세지 않기 위해 따로 이름 붙인다.
_DEFINITION = RUST_ROOT / "stock-domain" / "src" / "sqlite" / "registry.rs"

# 유일하게 허용되는 production 호출자.
_CANONICAL_CALLER = RUST_ROOT / "stock-strategy" / "src" / "registry" / "store.rs"

# 경계를 강제하는 저장 프리미티브 전부.
_PRIMITIVES = ("activate_cas", "insert_package_record", "append_research_event")


def _call(primitive: str) -> re.Pattern[str]:
    """호출 형태만 센다. `[`registry::activate_cas`]` 같은 rustdoc 링크는 호출이 아니다."""
    return re.compile(rf"\b{primitive}\s*\(")


def _rust_sources() -> list[Path]:
    """`rust/` 의 `.rs` 전량 (빌드 산출물 `target/` 제외)."""
    return [
        path
        for path in RUST_ROOT.rglob("*.rs")
        if "target" not in path.relative_to(RUST_ROOT).parts
    ]


def _call_sites(primitive: str) -> dict[Path, int]:
    """`<primitive>(` 를 호출하는 파일 → 호출 줄 수."""
    pattern = _call(primitive)
    found: dict[Path, int] = {}
    for path in _rust_sources():
        calls = sum(
            1 for line in path.read_text(encoding="utf-8").splitlines() if pattern.search(line)
        )
        if calls:
            found[path] = calls
    return found


def _is_test_source(path: Path) -> bool:
    """crate 의 `tests/` 통합 테스트인지."""
    return "tests" in path.relative_to(RUST_ROOT).parts


def test_rust_sources_are_discoverable() -> None:
    """탐색이 0건이면 아래 단정들이 공허하게 통과한다."""
    sources = _rust_sources()
    assert len(sources) > 20, f"rust/ 소스 탐색 결과가 비정상적으로 적다: {len(sources)}"
    assert _DEFINITION in sources
    assert _CANONICAL_CALLER in sources


def test_every_primitive_is_defined_where_this_test_thinks_it_is() -> None:
    """정의부가 옮겨가면 정의부 제외가 조용히 무효가 된다 — 그 전에 여기서 실패한다."""
    definition = _DEFINITION.read_text(encoding="utf-8")
    for primitive in _PRIMITIVES:
        assert f"pub fn {primitive}(" in definition, (
            f"{primitive} 가 {_DEFINITION.relative_to(REPO_ROOT)} 에 정의돼 있지 않다"
        )


def test_each_storage_primitive_has_exactly_one_production_caller() -> None:
    """정의부를 뺀 production 호출자는 `stock-strategy` 의 store.rs 하나뿐이다."""
    for primitive in _PRIMITIVES:
        callers = {
            path
            for path in _call_sites(primitive)
            if path != _DEFINITION and not _is_test_source(path)
        }
        assert callers == {_CANONICAL_CALLER}, (
            f"{primitive} 는 VerifiedPackage·custody 게이트를 거치지 않는 저장 프리미티브다. "
            f"허용 호출자 밖에서 호출됨: "
            f"{sorted(str(p.relative_to(REPO_ROOT)) for p in callers)}"
        )


def test_the_canonical_caller_calls_each_of_them_once() -> None:
    """단일 호출자 안에서도 호출은 각각 한 번이다.

    `write_transaction`(리스 펜싱) 안인지까지는 Rust 골든이 본다 — 그쪽은 소스를
    `include_str!` 로 읽어 괄호 균형으로 블록 범위를 계산할 수 있고, 여기서 같은
    파서를 두 번 쓰면 정의가 두 개가 된다.
    """
    source = _CANONICAL_CALLER.read_text(encoding="utf-8").splitlines()
    for primitive in _PRIMITIVES:
        pattern = _call(primitive)
        lines = [line for line in source if pattern.search(line)]
        assert len(lines) == 1, f"store.rs 안 {primitive} 호출이 1개가 아니다: {lines}"


def test_activate_cas_is_called_inside_a_write_transaction() -> None:
    """`activate_cas` 호출은 한 줄에 `write_transaction` 과 함께 있다.

    포인터를 옮기는 유일한 호출이므로 리스 펜싱 밖으로 나가는 것을 여기서도 막는다.
    나머지 두 프리미티브는 여러 줄 클로저 안에 있어 줄 단위로 단정할 수 없다 —
    그 containment 는 Rust 골든이 본다.
    """
    lines = [
        line
        for line in _CANONICAL_CALLER.read_text(encoding="utf-8").splitlines()
        if _call("activate_cas").search(line)
    ]
    assert len(lines) == 1, f"store.rs 안 호출이 1개가 아니다: {lines}"
    assert "write_transaction" in lines[0], (
        f"호출이 write_transaction(리스 펜싱) 밖에 있다: {lines[0]}"
    )


def test_every_other_call_site_is_a_test() -> None:
    """나머지 호출은 저장 계층 자체를 겨누는 골든 테스트여야 한다."""
    for primitive in _PRIMITIVES:
        others = {
            path
            for path in _call_sites(primitive)
            if path not in {_DEFINITION, _CANONICAL_CALLER}
        }
        assert others, (
            f"{primitive} 의 저장 계층 골든이 사라졌다면 이 경계는 더 이상 검증되지 않는다"
        )
        for path in others:
            assert _is_test_source(path), (
                f"{path.relative_to(REPO_ROOT)} 는 테스트가 아니면서 {primitive} 를 호출한다"
            )
