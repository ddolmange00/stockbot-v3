"""PER_STOCK tag registry (signal_unit_registry) — drift guard + invariant.

이 레지스트리는 multi-tag stratified edge 측정 family의 SSOT. day-stratified 측정은 PER_STOCK 태그만
유효(DAY_LEVEL breadth/regime은 within-day contrast 없음). 이 테스트가 family 무결성 + DAY_LEVEL 미포함을 고정.
"""
from __future__ import annotations

from stockbot.learning.measurement.reject_tracker import signal_unit_registry as reg


def test_per_stock_tags_unique_nonempty_strings():
    tags = reg.PER_STOCK_TAGS
    assert len(tags) == len(set(tags))                         # no duplicates
    assert all(isinstance(t, str) and t.strip() for t in tags)  # non-empty strings


_FAMILIES = {
    "momentum", "flow", "fundamental", "news", "intraday_micro",
    "chart_pattern", "breakout_volume", "reversion", "overhead_supply", "limit_up",
    "trend_template", "momentum_pullback", "screener", "theme",
}


def test_family_groups_partition_per_stock_tags():
    # every PER_STOCK tag has exactly one family; families are disjoint and cover the set.
    grouped = (
        reg.MOMENTUM_TAGS + reg.FLOW_TAGS + reg.FUNDAMENTAL_TAGS
        + reg.NEWS_TAGS + reg.INTRADAY_MICRO_TAGS
        + reg.CHART_PATTERN_TAGS + reg.BREAKOUT_VOLUME_TAGS + reg.REVERSION_TAGS
        + reg.OVERHEAD_SUPPLY_TAGS + reg.LIMIT_UP_TAGS + reg.TREND_TEMPLATE_TAGS
        + reg.MPL_TAGS + reg.SCREENER_TAGS + reg.THEME_TAGS
    )
    assert set(grouped) == set(reg.PER_STOCK_TAGS)
    assert len(grouped) == len(reg.PER_STOCK_TAGS)             # disjoint (no tag in two families)
    for tag in reg.PER_STOCK_TAGS:
        assert reg.TAG_FAMILY[tag] in _FAMILIES


def test_family_of_known_and_unknown():
    assert reg.family_of(reg.PER_STOCK_TAGS[0]) == reg.TAG_FAMILY[reg.PER_STOCK_TAGS[0]]
    assert reg.family_of("NOT_A_REAL_TAG") == "unregistered"


def test_tags_are_the_real_sourced_constants():
    # 원칙 A: the registry holds the producing modules' actual constants, not re-typed literals.
    from stockbot.strategies.signals.enrich.flow import TAG_FOREIGN_BROKER_NET_BUY
    from stockbot.strategies.signals.enrich.fundamentals import TAG_FUND_QUALITY_STRONG
    from stockbot.strategies.signals.enrich.momentum import TAG_RS_LEADER

    assert TAG_RS_LEADER in reg.PER_STOCK_TAGS and reg.TAG_FAMILY[TAG_RS_LEADER] == "momentum"
    assert TAG_FOREIGN_BROKER_NET_BUY in reg.PER_STOCK_TAGS
    assert reg.TAG_FAMILY[TAG_FOREIGN_BROKER_NET_BUY] == "flow"
    assert TAG_FUND_QUALITY_STRONG in reg.PER_STOCK_TAGS


def test_counter_trend_registered_with_the_rs_leader_contract():
    """역행 강도(S9-b)는 RS_LEADER 와 **동일 계약**으로 momentum family 에 등록된다.

    동일 계약의 뜻: ①1차 출처 상수 import(리터럴 재작성 0 = drift-guard 를 import 로 충족·원칙 A)
    ②PER_STOCK 측정 family 멤버 → ``measure_tag_edges`` 기본 태그 집합에 자동 포함 ③가중 0
    (등록은 측정 자격일 뿐 랭킹/진입/사이징 채널이 아니다).
    """
    from stockbot.strategies.signals.enrich.momentum import (
        TAG_COUNTER_TREND_LAGGARD,
        TAG_COUNTER_TREND_LEADER,
        TAG_RS_LEADER,
    )

    for tag in (TAG_COUNTER_TREND_LEADER, TAG_COUNTER_TREND_LAGGARD):
        assert tag in reg.PER_STOCK_TAGS
        assert reg.TAG_FAMILY[tag] == reg.TAG_FAMILY[TAG_RS_LEADER] == "momentum"
    # 전체 창 잔차 축과 **별 축**(포함관계 아님) — 둘 다 독립 등록되어 각각 측정된다.
    from stockbot.strategies.signals.enrich.momentum import TAG_RESIDUAL_MOMENTUM_LEADER

    assert TAG_RESIDUAL_MOMENTUM_LEADER in reg.PER_STOCK_TAGS
    assert TAG_RESIDUAL_MOMENTUM_LEADER != TAG_COUNTER_TREND_LEADER


def test_counter_trend_reaches_the_default_edge_measurement_family():
    """등록의 **소비자**가 실재함을 고정: 태그 edge 리포트의 기본 태그 집합 = PER_STOCK_TAGS."""
    import inspect

    from stockbot.learning.measurement.reject_tracker import tag_edge_report
    from stockbot.strategies.signals.enrich.momentum import TAG_COUNTER_TREND_LEADER

    default_tags = inspect.signature(tag_edge_report.measure_tag_edges).parameters["tags"].default
    assert default_tags is reg.PER_STOCK_TAGS
    assert TAG_COUNTER_TREND_LEADER in default_tags


def test_day_level_signals_excluded_invariant():
    # market breadth / regime are DAY_LEVEL / FILE_LEVEL — must NOT be in the per-stock measurement family
    # (their value is identical on every candidate that day → no within-day contrast). breadth.py keeps
    # them out of engine_votes deliberately; this guards against a future regression re-adding them here.
    for forbidden in (
        "MARKET_BREADTH", "BREADTH_HEALTH", "MARKET_REGIME", "REGIME_RISK_ON", "REGIME_RISK_OFF",
    ):
        assert forbidden not in reg.PER_STOCK_TAGS


def test_expected_family_counts():
    # locks the current curated family sizes. A change here is intentional curation, not silent drift.
    assert len(reg.MOMENTUM_TAGS) == 10       # 8 + 역행 강도 COUNTER_TREND_LEADER/LAGGARD(S9-b)
    assert len(reg.FLOW_TAGS) == 14  # S12-c +6
    assert len(reg.FUNDAMENTAL_TAGS) == 13  # S12-e +6
    assert len(reg.NEWS_TAGS) == 1
    assert len(reg.INTRADAY_MICRO_TAGS) == 7
    assert len(reg.CHART_PATTERN_TAGS) == 16          # the owner's "차트패턴 16종"
    assert len(reg.BREAKOUT_VOLUME_TAGS) == 10
    assert len(reg.REVERSION_TAGS) == 1
    assert len(reg.OVERHEAD_SUPPLY_TAGS) == 3   # 매물대 HEAVY/LIGHT/CLEAR
    assert len(reg.LIMIT_UP_TAGS) == 3          # 상한가 거리 NEAR/MID/FAR
    assert len(reg.TREND_TEMPLATE_TAGS) == 3    # Minervini Trend Template PASS/NEAR/FAIL
    assert len(reg.MPL_TAGS) == 3               # 급등일-되돌림 눌림 T1/T2/T3
    assert len(reg.THEME_TAGS) == 2             # 뉴스 테마 멤버/대장주(THEME_CLUSTER_MEMBER·THEME_LEADER_CANDIDATE)
    assert len(reg.SCREENER_TAGS) == 15         # 6 + A1~A3·B3 (4) + 배치2 (5: SUPPLY·SQUEEZE·PEAD·52W·SECTOR_ROT)
    assert len(reg.PER_STOCK_TAGS) == 101       # 87 + 역행 강도 2(S9-b) + 수급/공매도 6(S12-c) + 거버넌스 6(S12-e)


# ── drift guard for the detector tags (no adapter constant → verified against parsed source) ──────────

def _parse_detected_tags_by_file() -> dict[str, set[str]]:
    """Re-derive each adapter's emitted ``*_DETECTED`` tags from source (AST for the ``_breakout_vote``
    convention {prefix}_DETECTED — positional OR ``tag=`` keyword — + a quote-agnostic literal regex for
    direct/context emissions). Ground truth the registry literals are checked against — a new/renamed
    detector tag breaks the assertion below. Assumption (current adapter convention): the prefix/tag is a
    string LITERAL; a variable-prefix emission would not be parseable here and is not used today."""
    import ast
    import pathlib
    import re

    def _breakout_prefix(node: ast.Call) -> str | None:
        if not (isinstance(node, ast.Call) and getattr(node.func, "id", None) == "_breakout_vote"):
            return None
        if len(node.args) >= 2 and isinstance(node.args[1], ast.Constant):  # positional (engine, tag, ...)
            return node.args[1].value
        for kw in node.keywords:                                            # tag= keyword form
            if kw.arg == "tag" and isinstance(kw.value, ast.Constant):
                return kw.value.value
        return None

    adir = pathlib.Path("stockbot/strategies/signals/specialists/adapters")
    out: dict[str, set[str]] = {}
    for f in sorted(adir.glob("*.py")):
        if f.name.startswith("_"):
            continue
        src = f.read_text(encoding="utf-8")
        tags: set[str] = set()
        for node in ast.walk(ast.parse(src)):
            prefix = _breakout_prefix(node) if isinstance(node, ast.Call) else None
            if prefix is not None:
                tags.add(f"{prefix}_DETECTED")
        tags.update(re.findall(r'["\']([A-Z][A-Z_0-9]*_DETECTED)["\']', src))  # both quote styles
        if tags:
            out[f.stem] = tags
    return out


def test_detector_tags_match_adapter_source():
    parsed = _parse_detected_tags_by_file()
    assert set(reg.CHART_PATTERN_TAGS) == parsed["chart_patterns"]
    assert set(reg.BREAKOUT_VOLUME_TAGS) == parsed["breakout_volume"]
    assert set(reg.REVERSION_TAGS) == parsed["reversion"]
    # and the union of registered detector tags == all *_DETECTED the adapters actually emit (no orphan).
    all_detected = set().union(*parsed.values())
    registered = set(reg.CHART_PATTERN_TAGS) | set(reg.BREAKOUT_VOLUME_TAGS) | set(reg.REVERSION_TAGS)
    assert registered == all_detected


def test_detector_tags_are_per_stock_not_diagnostic():
    # _DETECTED = a real pattern-present signal; NOT_EVALUATED / EVALUATED_FALSE / NEAR are diagnostics
    # or refinements and must NOT be in the family.
    detector = set(reg.CHART_PATTERN_TAGS) | set(reg.BREAKOUT_VOLUME_TAGS) | set(reg.REVERSION_TAGS)
    assert all(t.endswith("_DETECTED") for t in detector)
    assert not any("NOT_EVALUATED" in t or "EVALUATED_FALSE" in t or "_NEAR" in t for t in detector)


def test_us_producer_tags_are_registered_in_the_same_momentum_family():
    """미장 생산자(U-B)가 내는 태그 전량이 **같은 등록부·같은 family** 에 있다(어휘 이원화 0).

    미장 어댑터는 계층 경계(``test_us_layer_boundary``) 때문에 KR 태그 상수를 import 하지 못하고
    리터럴을 들고 있다 — 그 리터럴이 등록부와 갈리는 순간 US 태그는 ``measure_tag_edges`` 기본
    집합에서 조용히 빠져 **영원히 측정되지 않는다**. 여기서 그 경로를 잠근다.
    """
    from stockbot.markets.us.sources.us_factor_provider import US_FACTOR_TAGS
    from stockbot.strategies.signals.enrich.momentum import TAG_RS_LEADER

    assert US_FACTOR_TAGS, "US 생산자 태그 목록이 비었다"
    for tag in US_FACTOR_TAGS:
        assert tag in reg.PER_STOCK_TAGS
        assert reg.TAG_FAMILY[tag] == reg.TAG_FAMILY[TAG_RS_LEADER] == "momentum"


def test_us_producer_measurement_contract_equals_the_kr_frozen_contract():
    """US 등록 계약 = KR 이 데이터와 함께 동결한 계약 그대로(사후 지표 갈아타기 차단).

    primary = +21 거래일 · NEXT_OPEN_TO_CLOSE · rank-IC(Spearman) · 월 12관측 · |t| >= 2 ·
    대조군 = 같은 스캔의 태그 없는 후보. 두 시장이 다른 지표를 쓰면 비교 근거가 사라진다.
    """
    from stockbot.learning.measurement.candidate_grade_forward import CONTROL_SAME_SCAN_PEERS
    from stockbot.markets.us.sources.us_factor_provider import (
        US_COUNTER_TREND_CONTROL,
        US_COUNTER_TREND_MEASUREMENT_CONTRACT,
    )
    from stockbot.shared.contracts.candidate_schema import GradeMeasurementContract

    assert GradeMeasurementContract() == US_COUNTER_TREND_MEASUREMENT_CONTRACT
    assert US_COUNTER_TREND_CONTROL == CONTROL_SAME_SCAN_PEERS
