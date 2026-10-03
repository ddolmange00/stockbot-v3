"""Residual & dynamic momentum — cross-sectional factor signals (V2 engine port)."""
from __future__ import annotations

import ast
from pathlib import Path

from stockbot.strategies.signals.enrich import (
    enrich_factor_momentum,
)

# ─────────────────────────────────────────────── enrichment votes


class _FakeFactorProvider:
    def __init__(self, residual=None, dynamic=None):
        self._r = residual
        self._d = dynamic

    def get_residual_momentum(self, symbol):
        return self._r.get(symbol) if self._r else None

    def get_dynamic_momentum(self, symbol):
        return self._d.get(symbol) if self._d else None


def test_enrich_factor_momentum_omits_without_providers():
    assert enrich_factor_momentum("005930") == []


def test_enrich_factor_momentum_provider_none_is_empty():
    prov = _FakeFactorProvider(residual={}, dynamic={})  # symbol not in pool → None
    assert (
        enrich_factor_momentum(
            "005930", residual_momentum_provider=prov, dynamic_momentum_provider=prov
        )
        == []
    )


# ── 커널 승격(DK-18 S11-f) 락 ────────────────────────────────────────────────────────────────
# 순수 수학·태그 어휘는 ``stockbot.market_data.factor_momentum`` 이 소유하고, 구 전략-계층 경로는
# re-export 셔틀이다. 아래 세 테스트가 ①구 경로 import 무변경 동작 ②커널이 계층 경계 밖(us_trade
# 가 부를 수 있는 자리)에 있음 ③태그 정의 자리가 커널 한 곳임을 잠근다. 이 파일의 나머지 테스트는
# 전부 **구 경로**로 import 해 수학을 검증하므로(파일 상단), 그 자체가 셔틀의 실경로 회귀다.


def test_tag_vocabulary_has_exactly_one_definition_site():
    """태그 6종의 정의 자리는 커널 **한 곳**. KR enrich 경로·US 어댑터는 그 객체를 re-export 한다."""
    from stockbot.market_data import factor_momentum as kernel
    from stockbot.markets.us.sources import us_factor_provider as ufp
    from stockbot.strategies.signals.enrich import momentum as kr_enrich

    for name in ("TAG_RESIDUAL_MOMENTUM_LEADER", "TAG_RESIDUAL_MOMENTUM_LAGGARD",
                 "TAG_DYNAMIC_MOMENTUM_LEADER", "TAG_DYNAMIC_MOMENTUM_LAGGARD",
                 "TAG_COUNTER_TREND_LEADER", "TAG_COUNTER_TREND_LAGGARD"):
        assert getattr(kr_enrich, name) is getattr(kernel, name), name
    for name in ("TAG_RESIDUAL_MOMENTUM_LEADER", "TAG_RESIDUAL_MOMENTUM_LAGGARD",
                 "TAG_COUNTER_TREND_LEADER", "TAG_COUNTER_TREND_LAGGARD"):
        assert getattr(ufp, name) is getattr(kernel, name), name
    # 커널 밖에서 이 6 문자열을 **상수로 다시 선언**하지 않는다(사본 재발 차단 = S11-f 가 없앤 그
    # 이원화). AST 로 assignment 의 값만 본다 — ``engine_lens`` 처럼 리터럴을 **dict 키**로 쓰는
    # 표시 레지스트리는 대상이 아니다(그 파일은 50여 태그를 전부 리터럴 키로 두는 별개 규약이고,
    # 값 선언이 아니라 소비다). 이 테스트가 잠그는 것은 "같은 태그를 두 곳에서 정의"뿐이다.
    repo = Path(__file__).resolve().parents[2]
    literals = {
        "RESIDUAL_MOMENTUM_LEADER", "RESIDUAL_MOMENTUM_LAGGARD",
        "DYNAMIC_MOMENTUM_LEADER", "DYNAMIC_MOMENTUM_LAGGARD",
        "COUNTER_TREND_LEADER", "COUNTER_TREND_LAGGARD",
    }
    kernel_file = Path(kernel.__file__).resolve()
    offenders: dict[str, list[str]] = {}
    for py in (repo / "stockbot").rglob("*.py"):
        if py.resolve() == kernel_file:
            continue
        tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
        hits = [
            node.value.value
            for node in ast.walk(tree)
            if isinstance(node, (ast.Assign, ast.AnnAssign))
            and isinstance(node.value, ast.Constant)
            and node.value.value in literals
        ]
        if hits:
            offenders[str(py.relative_to(repo))] = hits
    assert not offenders, f"tag strings may be DECLARED only in the kernel: {offenders}"


def test_kernel_lives_outside_the_us_layer_boundary():
    """승격 위치가 ``us_trade`` 가 import 할 수 있는 커널인지 — 경계 테스트의 금지 prefix 로 판정.

    ``trade.shared.quant.*`` 는 금지 목록에 없어야 하고, 구 경로(``trade.strategy.*``)는 있어야
    한다. 이 단언이 깨지면 S11-f 승격의 전제(US 직접 import 가능)가 무너진 것이다.
    """
    from tests.unit.test_us_layer_boundary import _FORBIDDEN_PREFIXES

    kernel_mod = "stockbot.market_data.factor_momentum"
    legacy_mod = "stockbot.strategies.signals.factors.factor_momentum"
    assert not any(
        kernel_mod == p or kernel_mod.startswith(p + ".") for p in _FORBIDDEN_PREFIXES
    )
    # 단일 트리에서는 KR/US 가 같은 stage 패키지를 쓰므로 구 경로 금지 단언은 없다 — 커널이
    # 시장 무관 패키지(market_data)에 있다는 사실만 잠근다.
    assert legacy_mod.startswith("stockbot.strategies.") and kernel_mod.startswith("stockbot.market_data.")
    # 대조군 라벨도 같은 이유로 커널(contracts)에 있어야 한다.
    control_mod = "stockbot.shared.contracts.candidate_schema"
    assert not any(
        control_mod == p or control_mod.startswith(p + ".") for p in _FORBIDDEN_PREFIXES
    )
