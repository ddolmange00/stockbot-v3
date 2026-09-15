"""지도 해설 방법론 계약(``desk_methodology.v1``)의 **드리프트 락**.

이 테스트는 "값이 예쁘게 나오나"를 보지 않는다. 계약이 존재하는 이유가 **해설 화면의 수치와
코드 상수가 갈라지지 않는 것**이므로, 여기서 단정하는 실값들이 곧 잠금장치다 — 계층 모듈의
상수를 바꾸면 이 파일이 함께 red 가 되고, 그때 해설(atlas)도 함께 갱신하게 된다.

두 축을 나눠 검증한다.
  ① **조립 무결**: 아홉 서브트리 전부 ``error`` 없이 조립된다(한 계층 import 가 깨지면 그
     서브트리만 비고 나머지는 산다 — 그 fail-soft 자체도 검증한다).
  ② **실값 대조**: 각 값이 **1차 출처 모듈에서 직접 읽은 값과 같다**. 리터럴을 다시 적어
     비교하면 그것도 복붙이므로, 원본 모듈을 import 해 대조한다(핵심 대표값 몇 개만 숫자를
     명시해 "계약이 이 숫자였다"는 사실을 기록한다).
"""
from __future__ import annotations

import json
from typing import Any

import pytest

from stockbot.analysis import desk_methodology
from stockbot.analysis.desk_methodology import (
    SCHEMA,
    SECTION_KEYS,
    build_desk_methodology,
    reset_cache,
)


@pytest.fixture(scope="module")
def doc() -> dict[str, Any]:
    return build_desk_methodology()


class TestEnvelope:
    def test_every_subtree_assembles_without_error(self, doc):
        broken = {
            key: value["error"]
            for key, value in doc.items()
            if isinstance(value, dict) and "error" in value
        }
        assert not broken, f"방법론 서브트리 조립 실패: {broken}"
        assert doc["schema"] == SCHEMA == "desk_methodology.v1"
        assert doc["generated_at_utc"].endswith("+00:00")
        assert set(SECTION_KEYS) <= set(doc)
        assert SECTION_KEYS == (
            "kr_scan", "kr_entry", "kr_screen", "external_context", "selection",
            "manage_ladder", "us_scan", "us_screen", "horizon_scoring",
        )

    def test_payload_is_json_serializable_and_read_only_per_call(self, doc):
        json.dumps(doc, ensure_ascii=False)  # frozenset/tuple 잔재가 있으면 여기서 터진다
        first = build_desk_methodology()
        first["kr_scan"]["engines"]["total"] = -1
        assert build_desk_methodology()["kr_scan"]["engines"]["total"] > 0, (
            "호출자가 캐시를 오염시킬 수 있으면 다음 요청이 오염된 값을 낸다"
        )

    def test_a_broken_layer_only_blanks_its_own_subtree(self, monkeypatch):
        """fail-soft 실효 검증 — 한 계층이 터져도 전체 500 이 아니라 그 서브트리만 사유를 낸다."""
        def _boom() -> dict[str, Any]:
            raise RuntimeError("engine registry unavailable")

        monkeypatch.setattr(
            desk_methodology, "_SECTIONS",
            (("kr_scan", _boom), ("kr_entry", desk_methodology._kr_entry)),
        )
        reset_cache()
        try:
            payload = build_desk_methodology()
            assert payload["kr_scan"] == {
                "error": "RuntimeError: engine registry unavailable",
            }
            assert "error" not in payload["kr_entry"]
        finally:
            reset_cache()


class TestKrScan:
    def test_universe_and_scout_thresholds_match_their_owners(self, doc):
        from stockbot.markets.kr.sources import krx_universe as universe
        from stockbot.strategies.signals.route import cheap_scout_runner as scout

        block = doc["kr_scan"]["universe"]
        assert block["min_market_cap_krw"] == universe.KR_MIN_MARKET_CAP_KRW == 100_000_000_000
        # 거래대금 하한은 **적용값**(재교정 원장) — 상수는 폴백/기준으로 따로 낸다. 해설이 상수만
        # 보여주면 스캔이 실제로 쓰는 값과 어긋난다(2026-09-06 유동성 하한 재교정).
        assert block["fixed_min_turnover_krw"] == universe.KR_MIN_TURNOVER_KRW == 5_000_000_000
        assert block["min_turnover_krw"] == block["liquidity_floor"]["value_krw"]
        assert block["liquidity_floor"]["reason"]  # 값에는 언제나 사람이 읽는 사유가 붙는다
        assert block["liquidity_floor"]["ledger_path"].endswith("kr_liquidity_floor.json")
        assert block["measurement_min_market_cap_krw"] == universe.KR_MEASUREMENT_MIN_MARKET_CAP_KRW
        assert block["measurement_min_turnover_krw"] == universe.KR_MEASUREMENT_MIN_TURNOVER_KRW

        s = doc["kr_scan"]["scout"]
        assert s["rvol_min"] == scout.DEFAULT_SCOUT_RVOL_MIN == 1.5
        assert s["score_min"] == scout.DEFAULT_SCOUT_SCORE_MIN == 40.0
        assert s["rescue_level_min"] == scout.DEFAULT_SCOUT_RESCUE_LEVEL_MIN
        assert s["rescue_rvol_min"] == scout.DEFAULT_SCOUT_RESCUE_RVOL_MIN
        # 가중 합 1.0(rvol 0.5 + level 0.5)과 RVOL 정규화 상한 10 — 사설 상수는 출처를 동봉한다.
        assert s["rvol_weight"] + s["level_weight"] == pytest.approx(1.0)
        assert s["rvol_normalize_cap"] == scout.RVOL_NORMALIZE_CAP == 10.0
        assert s["private_sources"]["rvol_weight"].endswith(":_RVOL_WEIGHT")

    def test_classifier_defaults_are_the_dataclass_defaults(self, doc):
        from stockbot.strategies.classify.candidate_type_classifier import ClassifierParams

        params = ClassifierParams()
        block = doc["kr_scan"]["classifier"]
        # STR-3: 단타 유형 임계 3종(rvol_momentum_min·rvol_orb_min·vwap_tolerance_pct)은 삭제됐다.
        for field in (
            "gap_pct_threshold", "rvol_event_min",
            "level_proximity_min", "near_level_atr_mult",
        ):
            assert block[field] == getattr(params, field), field
        assert block["rvol_event_min"] == 5.0

    def test_top_n_defaults_are_read_from_the_runner_sources(self, doc):
        block = doc["kr_scan"]["top_n"]
        # 모듈 상수가 아니라 호출 기본 인자다 — 그 사실을 계약이 스스로 밝힌다.
        assert block["source_kind"] == "call_default_ast_extracted"
        assert block["live_defaults"] == [60]
        assert block["measurement_defaults"] == [30]
        assert block["env_key"] == "SCAN_TOP_N"

    def test_engine_counts_are_live_len_not_a_hardcoded_number(self, doc):
        from stockbot.strategies.engine_registry import ENGINE_REGISTRY

        engines = doc["kr_scan"]["engines"]
        assert engines["total"] == len(ENGINE_REGISTRY) == 58
        assert sum(engines["by_category"].values()) == engines["total"]
        assert sum(engines["by_role"].values()) == engines["total"]
        assert set(engines["by_category"]) == {"always", "daily", "enrich"}
        assert set(engines["by_role"]) == {"cohort_axis", "context", "entry_setup", "infra"}

    def test_scan_vocabulary_mirrors_the_candidate_schema(self, doc):
        from stockbot.shared.contracts.candidate_schema import (
            ACTIVATION_CONDITIONS,
            CANDIDATE_TYPE_ORDER,
            RISK_FLAGS,
        )

        vocab = doc["kr_scan"]["vocabulary"]
        assert vocab["candidate_types"] == list(CANDIDATE_TYPE_ORDER)
        assert vocab["activation_conditions"] == sorted(ACTIVATION_CONDITIONS)
        assert vocab["risk_flags"] == sorted(RISK_FLAGS)
        assert "kospi_trend_ok" in vocab["deprecated_activation_conditions"]

    def test_screener_count_and_entry_labels_are_registry_derived(self, doc):
        from stockbot.strategies.labels import EntryStrategyLabel
        from stockbot.strategies.ranking.screeners import SCREENER_TAGS

        assert doc["kr_scan"]["screener_count"] == len(SCREENER_TAGS) == 13
        labels = doc["kr_scan"]["entry_strategy_labels"]
        assert labels == [label.value for label in EntryStrategyLabel]
        assert labels[0] == "SUPPORT_WAIT" and "TRENDLINE_WAIT" in labels
        assert len(labels) == 7


class TestKrPlaybookParams:
    """대표 전략 캡션 파라미터 — 엔진 모듈이 값의 소유자다(캡션이 숫자를 갖지 않는다)."""

    def test_vcp_and_supply_streak_match_their_dataclasses(self, doc):
        from stockbot.strategies.signals.flow_signals.supply_flow import SupplyFlowParams
        from stockbot.strategies.signals.specialists.vcp import VcpParams

        vcp = doc["kr_scan"]["playbooks"]["vcp"]
        assert vcp["min_contractions"] == VcpParams().min_contractions == 2
        assert vcp["base_window_bars"] == VcpParams().base_window == 130
        assert vcp["high_lookback_bars"] == VcpParams().high_lookback == 252
        assert vcp["min_bars"] == VcpParams().min_bars == 253

        supply = doc["kr_scan"]["playbooks"]["supply_streak"]
        assert supply["min_streak_days"] == SupplyFlowParams().min_streak == 3
        assert supply["streak_cap_days"] == SupplyFlowParams().streak_cap == 5

    def test_orb_bands_match_the_engine_owners(self, doc):
        from stockbot.strategies.signals.enrich import intraday as enrich_intraday
        from stockbot.strategies.signals.specialists.intraday_signals import IntradayParams

        params = IntradayParams()
        orb = doc["kr_scan"]["playbooks"]["orb"]
        # 트리거는 5분 레인지(09:05), 15분은 측정 레벨 — 둘을 뒤집으면 해설이 거짓이 된다.
        assert orb["range_end_trigger_5m"] == enrich_intraday._ORB_RANGE_END_5M.isoformat()
        assert orb["range_end_trigger_5m"] == "09:05:00"
        assert orb["range_end_measurement_15m"] == params.orb_range_end.isoformat() == "09:15:00"
        assert orb["volume_lookback_bars"] == params.orb_vol_lookback == 14
        assert orb["volume_surge_mult"] == params.orb_vol_surge_mult == 2.0
        assert orb["min_turnover_krw"] == params.orb_min_turnover_krw == 5_000_000_000.0
        assert orb["qualify_above_pct"] == enrich_intraday._ORB_QUALIFY_ABOVE_PCT == 3.5

        # STR-3: VWAP 추격/눌림 자격 밴드는 그 셋업(S05·S03d)과 함께 삭제됐다 — 해설 블록도 없다.
        assert "vwap" not in doc["kr_scan"]["playbooks"]

    def test_the_two_turnover_thresholds_are_labelled_apart(self, doc):
        """L1-6: 같은 이름의 두 "거래대금 임계"를 라벨·사유로 분리한다.

        하나는 월별 재교정되는 **일** 유동성 하한(유니버스·발화), 다른 하나는 고정된 ORB **장중**
        임계다. 라벨이 없으면 재교정 후 "50억이라 적혀 있는데 스캔은 28억"으로 읽혀 해설이
        거짓말처럼 보인다.
        """
        universe_block = doc["kr_scan"]["universe"]
        orb = doc["kr_scan"]["playbooks"]["orb"]
        assert universe_block["min_turnover_label"] == "유니버스·발화 하한(월별 재교정)"
        assert orb["min_turnover_label"] == "ORB 장중 거래대금 임계(고정)"
        assert universe_block["min_turnover_label"] != orb["min_turnover_label"]
        # 각 값에 근거 한 줄(사람 문장)이 붙는다 — 값만 있으면 왜 다른지 알 수 없다.
        assert "월별" in universe_block["min_turnover_reason"]
        assert "장중" in orb["min_turnover_reason"]
        for text in (universe_block["min_turnover_reason"], orb["min_turnover_reason"]):
            assert "()" not in text  # 운영 식별자(함수 호출 표기) 금지

    def test_momentum_pullback_tiers_render_the_real_bucket_bounds(self, doc):
        from stockbot.strategies.signals.specialists.momentum_pullback import MomentumPullbackParams

        params = MomentumPullbackParams()
        block = doc["kr_scan"]["playbooks"]["momentum_pullback"]
        assert block["tier1_range_pct"] == "8~15"
        assert block["tier2_range_pct"] == "15~30"
        assert block["tier3_range_pct"] == "33~55"
        # 표시 문자열이 실제 경계에서 나왔는지(환산은 생산자 몫) 역산해 잠근다.
        assert block["tier1_range_pct"] == (
            f"{params.t1_lo * 100:g}~{params.t1_hi * 100:g}"
        )
        assert block["tier3_range_pct"] == (
            f"{params.t3_lo * 100:g}~{params.t3_hi * 100:g}"
        )
        assert block["surge_pct"] == params.surge_pct == 0.15
        assert block["surge_vol_mult"] == params.surge_vol_mult == 5.0


class TestKrEntry:
    def test_conviction_and_size_multipliers_match_the_defaults(self, doc):
        from stockbot.entry.conviction import ConvictionParams
        from stockbot.shared.quant.risk_sizer import SizeMultParams

        conviction, context = ConvictionParams(), SizeMultParams()
        block = doc["kr_entry"]["conviction"]
        assert block["grade_a_min"] == conviction.grade_a_min == 3
        assert block["grade_b_min"] == conviction.grade_b_min == 1
        assert (block["risk_mult_a"], block["risk_mult_b"], block["risk_mult_c"]) == (1.5, 1.0, 0.5)
        assert block["playbook_tier2_min"] == conviction.playbook_tier2_min == 75.0
        assert block["extension_penalty_min_pct"] == conviction.extension_penalty_min_pct
        # 구 6축(confluence·trend·sector)은 플레이북 채점 축과 같은 사실이라 삭제됐다 —
        # 데스크 문서가 없어진 파라미터를 계속 말하면 화면이 코드보다 오래된 규칙을 가르친다.
        assert "confluence_min_count" not in block
        assert "extension_bonus_max_pct" not in block

        # STR-14: 곱수 체인 블록의 소유자는 risk_sizer.SizeMultParams 다(구 context_multiplier 폐기).
        ctx = doc["kr_entry"]["size_multiplier"]
        assert ctx["vol_target_annual_pct"] == context.vol_target_annual_pct == 12.0
        assert ctx["regime_mult_bear_breakout"] == context.regime_mult_bear_breakout
        assert (ctx["chain_clamp_lo"], ctx["chain_clamp_hi"]) == (0.25, 2.0)

    def test_block_vocabularies_are_enum_walks(self, doc):
        from stockbot.risk.models import HardBlockCode, SoftPenaltyCode

        hard, soft = doc["kr_entry"]["hard_blocks"], doc["kr_entry"]["soft_penalties"]
        assert hard["codes"] == [code.name for code in HardBlockCode]
        assert soft["codes"] == [code.name for code in SoftPenaltyCode]
        # count 는 **문서가 실은 목록** 기준으로 센다. ``len(HardBlockCode)`` 와 비교하면 위 줄과
        # 같은 사실을 두 번 말하는 동어반복이고, 문서가 codes 를 흘려도 잡지 못한다.
        assert hard["count"] == len(hard["codes"]) == 17   # STR-5: 누적 DD hard block 삭제
        assert soft["count"] == len(soft["codes"]) == 7
        assert "KILL_SWITCH_ON" in hard["codes"] and "RR_TOO_LOW" in hard["codes"]

    def test_sleeve_limits_come_from_risk_params_not_a_comment(self, doc):
        from stockbot.risk.risk_engine import RiskParams

        risk = RiskParams()
        block = doc["kr_entry"]["sleeve_limits"]
        assert block["source_kind"] == "dataclass_default"
        assert "max_stop_pct_day" not in block      # STR-3: 단타 상한 삭제
        assert block["max_stop_pct_swing"] == risk.max_stop_pct_swing == 0.08
        assert "min_rr_day" not in block            # STR-3: 단타 최소 R:R 삭제
        assert block["min_rr_swing"] == risk.min_rr_swing == 3.0
        assert block["min_rr_absolute_floor"] == risk.min_rr_ratio == 1.5
        assert doc["kr_entry"]["portfolio_limits"]["portfolio_heat_limit_pct"] == (
            risk.portfolio_heat_limit_pct
        )


class TestKrScreen:
    def test_l1_weights_exposure_and_display_tags(self, doc):
        from stockbot.strategies.ranking.core_screen import (
            MISSING_DESIGN_AXES,
            CoreScreenParams,
            effective_axis_exposure,
        )

        params = CoreScreenParams()
        l1 = doc["kr_screen"]["l1"]
        assert l1["weights"] == {"value": 0.35, "quality_proxy": 0.35, "momentum": 0.20}
        assert sum(l1["weights"].values()) == pytest.approx(0.90)  # 1층은 투자 축이 빠져 0.90
        assert l1["momentum_start_days"] == params.momentum_start_days == 252
        assert l1["momentum_end_days"] == params.momentum_end_days == 147
        assert l1["min_families"] == params.min_families == 2
        assert l1["top_n"] == params.top_n == 50
        assert l1["effective_axis_exposure"] == effective_axis_exposure(params.weights)
        assert sum(l1["effective_axis_exposure"].values()) == pytest.approx(1.0)
        assert l1["missing_design_axes"] == list(MISSING_DESIGN_AXES)
        assert "annualization_tail" in l1["display_flags"]
        # 설계 1.00 중 1층이 실제로 배분한 몫 — 스냅샷 property 와 같은 규칙(가중 합)이다.
        assert l1["design_weight_covered"] == pytest.approx(0.90)
        assert l1["design_weight_covered"] == pytest.approx(sum(params.weights.values()))

    def test_l2_distributes_the_full_design_weight(self, doc):
        from stockbot.strategies.ranking.core_screen import DeepScreenParams

        l2 = doc["kr_screen"]["l2"]
        assert l2["weights"] == DeepScreenParams().weights
        assert sum(l2["weights"].values()) == pytest.approx(1.00)
        assert l2["design_weight_covered"] == pytest.approx(1.00)
        assert l2["minority_ratio_floor"] == 0.80
        assert "gross_profit_to_assets" in l2["axes"]

    def test_trigger_budget_and_forward_contract(self, doc):
        from stockbot.analysis.core_screen_analysis_trigger import AnalysisTriggerPolicy
        from stockbot.learning.measurement import core_screen_forward as forward

        trigger = doc["kr_screen"]["analysis_trigger"]
        assert trigger["top_n"] == AnalysisTriggerPolicy().top_n == 20
        assert trigger["daily_cap"] == AnalysisTriggerPolicy().daily_cap == 10

        fwd = doc["kr_screen"]["forward"]
        assert fwd["horizons"] == list(forward.DEFAULT_HORIZONS) == [5, 21, 63]
        assert fwd["quintile_count"] == forward.QUINTILE_COUNT == 5
        contract = fwd["judgment_contract"]
        assert contract["primary_basis"] == forward.BASIS_NEXT_OPEN_TO_CLOSE
        # KR 쪽 판정 계약(+21일·월 12관측·t>=2)은 상수가 아니라 docstring 이 1차 출처다 —
        # 원문은 judgment_contract.text 가 싣고, 화면이 문장에서 숫자를 긁지 않도록 **파싱한
        # 수치**는 forward 평면에 둔다(같은 값의 두 경로 = 별칭 금지). 파서가 죽으면 여기가 red 다.
        assert contract["source_kind"] == "module_docstring_parsed"
        assert "+21거래일" in contract["text"] and "12개" in contract["text"]
        assert "t ≥ 2" in contract["text"]
        assert contract["primary_horizon_days"] == 21
        assert contract["required_monthly_observations"] == 12
        assert contract["t_stat_min"] == 2
        assert contract["primary_estimator"] == "rank-IC(Spearman)"
        # 지평 목록은 상수라 forward.horizons 한 곳에만 있다(같은 값의 두 경로 = 별칭 금지).
        assert "horizons" not in contract
        # US 계약과 **같은 키·같은 값**인지 대조(두 시장의 판정 규약이 조용히 갈라지면 red).
        from stockbot.learning import us_core_screen_forward as us_forward

        us_terms = us_forward.judgment_contract_terms()
        for key in ("primary_horizon_days", "required_monthly_observations", "primary_basis"):
            assert contract[key] == us_terms[key], key


class TestExternalContextAndSelection:
    def test_policy_is_loaded_from_the_committed_config(self, doc):
        block = doc["external_context"]
        assert block["schema"] == "external_context_policy.v1"
        assert block["authority"] == "SHADOW_DECISION"
        assert block["min_entry_coverage"] == 0.75
        assert block["llm_max_abs_delta"] == 10.0
        assert len(block["groups"]) == 7
        assert sum(g["weight"] for g in block["groups"].values()) == pytest.approx(1.0)
        assert {name for name, g in block["groups"].items() if g["mandatory_for_entry"]} == {
            "macro", "flow",
        }
        assert "50" in block["aggregate_formula"]["text"]

    def test_selection_blocks_mirror_their_owners(self, doc):
        from stockbot.analysis import desk_trader_advisor as advisor
        from stockbot.scenario.watchlist import WatchlistPolicy
        from stockbot.surface.dashboard import portfolio_reader as pr

        policy = WatchlistPolicy()
        watch = doc["selection"]["watchlist"]
        assert watch["score_cut"] is None and policy.score_cut is None
        assert watch["stale_days"] == policy.stale_days == 5
        assert watch["retention_days"] == policy.retention_days == 30
        assert watch["screener_tags"] == sorted(policy.screener_tags)

        comp = doc["selection"]["composition"]
        assert comp["authority"] == pr.COMPOSITION_AUTHORITY == "ADVISORY_ONLY"
        assert comp["slate_sector_cap"] == pr.COMPOSITION_SLATE_SECTOR_CAP == 2
        assert comp["slate_max_names"] == pr.COMPOSITION_SLATE_MAX_NAMES == 5
        assert comp["slate_scan_limit"] == pr.COMPOSITION_SLATE_SCAN_LIMIT == 50
        assert comp["defer_reasons"] == ["SECTOR_CAP", "MAX_NAMES"]

        trader = doc["selection"]["trader_plan"]
        assert trader["actions"] == sorted(advisor._ACTIONS)
        assert trader["stances"] == sorted(advisor._STANCES)
        assert trader["max_scenarios_per_sheet"] == advisor._MAX_SCENARIOS == 12
        assert trader["prompt_revision"] == advisor.PROMPT_REVISION

    def test_trader_plan_authority_is_read_from_the_producer_literals(self, doc):
        """권한 문구는 상수화돼 있지 않다 — 산출물 dict 에서 읽어 오되 두 계층을 구분해 낸다."""
        trader = doc["selection"]["trader_plan"]
        assert trader["authority"] == "SHADOW_ONLY"            # 장전 승인 manifest(결정론 선정)
        assert trader["advice_authority"] == "ADVISORY_ONLY"   # 데스크 수동 조언 산출물
        assert trader["authority_source_kind"] == "function_local_literal_ast_extracted"
        assert trader["selection_source"] == "DETERMINISTIC_RULE"
        assert trader["selection_rule"].startswith("eligible_all_candidate_rank_asc")
        assert trader["eligible_for_live"] is False
        assert trader["order_calls"] == 0
        sheet = trader["fact_sheet_authority"]
        assert sheet["mode"] == "ADVISORY_ONLY"
        assert sheet["may_create_scenario"] is False
        assert sheet["may_place_order"] is False
        assert sheet["may_bypass_risk_gate"] is False


class TestManageAndUs:
    def test_manage_ladder_reports_kr_us_parity_as_a_computed_fact(self, doc):
        from stockbot.execution import us_shadow_book as us
        from stockbot.position.models import ManageParams

        kr = ManageParams()
        block = doc["manage_ladder"]
        assert block["kr"]["tp1_r"] == kr.tp1_r == 1.0
        assert block["kr"]["tp1_fraction"] == kr.tp1_fraction == 0.4
        assert block["kr"]["tp2_r"] == kr.tp2_r == 2.0
        assert block["kr"]["tp2_fraction"] == kr.tp2_fraction == 0.5
        assert block["kr"]["trail_r"] == kr.trail_r
        assert block["kr"]["chandelier_mult"] == kr.chandelier_mult == 3.0
        assert (block["kr"]["arm_r"], block["kr"]["lock_r"]) == (0.35, 0.0)
        assert (block["kr"]["giveback_arm_r"], block["kr"]["giveback_frac"]) == (1.0, 0.4)
        # US 는 같은 PositionManager 에 us_manage_params(kr) 프로파일을 주입한다 — 사다리 값은
        # 동일하고, US 장부가 집행 못 하는 축만 off 로 갈린다(그 목록이 사실로 실린다).
        us_profile = us.us_manage_params(kr)
        assert block["us"]["tp1_r"] == us_profile.tp1_r == kr.tp1_r
        assert block["us"]["tp2_r"] == kr.tp2_r
        assert block["us"]["parity_with_kr"] is False
        # STR-3(단타 폐기)으로 승격 축 자체가 사라져 위임 off 목록은 3종이다.
        assert block["us"]["diverged_fields"] == [
            "pyramid_max_adds", "rescenario_enabled", "strategy_remap_enabled",
        ]

    def test_us_scan_thresholds_weights_and_active_seed_count(self, doc):
        from stockbot.strategies import us_scout as us_scout_module
        from stockbot.strategies.us_catalog import US_STRATEGY_SEEDS
        from stockbot.strategies.us_intraday import UsIntradayThresholds
        from stockbot.strategies.us_scan import UsScanConfig
        from stockbot.strategies.us_scout import FAMILY_WEIGHTS, UsScoutThresholds

        thresholds = doc["us_scan"]["thresholds"]
        assert thresholds["trend_pctile"] == UsScoutThresholds().trend_pctile == 70.0
        assert thresholds["high_prox"] == UsScoutThresholds().high_prox == 0.95
        assert doc["us_scan"]["family_weights"]["weights"] == dict(FAMILY_WEIGHTS)

        config = UsScanConfig()
        scan = doc["us_scan"]["scan_config"]
        assert (scan["top_n"], scan["swing_top_n"], scan["event_top_n"]) == (25, 20, 5)
        assert (scan["intraday_probe_top_n"], scan["intraday_top_n"]) == (10, 5)
        assert scan["min_adv_usd"] == config.min_adv_usd == 10e6
        assert scan["min_price_usd"] == config.min_price_usd == 1.0
        assert scan["sector_rs_horizon_days"] == config.sector_rs_horizon_days == 21

        momentum = doc["us_scan"]["momentum_window"]
        assert momentum["window"] == us_scout_module._MOMENTUM_WINDOW == 252
        assert momentum["skip"] == us_scout_module._MOMENTUM_SKIP == 21
        assert momentum["lowvol_window"] == us_scout_module._LOWVOL_WINDOW == 126

        # U-A: EOD base 는 고정 중립이 아니라 **일중 잠재력 prior**(분봉 예산 배분 전용)이고,
        # REGULAR 은 별도 실제 분봉 enrichment 계약을 낸다. 두 층을 함께 낸다는 계약은 그대로다.
        prior = doc["us_scan"]["intraday_prior"]
        assert prior["ranking_weight"] == FAMILY_WEIGHTS["intraday"] == 0.0
        assert prior["consumer"] == "stockbot.strategies.us_scan:_intraday_shortlist"
        assert "score_cross_section" in prior["source"]
        assert len(prior["components"]) == 3
        assert "UNMEASURED_PRIOR" in prior["component_weighting"]
        assert "intraday_quality_fixed" not in doc["us_scan"]
        intraday = doc["us_scan"]["intraday_enrichment"]
        assert intraday["phase"] == "REGULAR"
        assert intraday["thresholds"]["gap_up_pct"] == UsIntradayThresholds().gap_up_pct
        assert intraday["complete_minutes_only"] is True
        assert intraday["opening_bar_required"] is True

        seeds = doc["us_scan"]["strategy_seeds"]
        # STR-3(2026-09-15): INTRADAY_MOMENTUM 을 먹던 US-S04_VOLUME_SURGE 시드 삭제 → 3종.
        assert seeds["total"] == len(US_STRATEGY_SEEDS) == 3
        assert seeds["active_count"] == sum(
            1 for seed in US_STRATEGY_SEEDS if seed.authority == "SHADOW_ELIGIBLE"
        ) == 3
        first = seeds["seeds"][0]
        assert {"strategy_id", "playbook", "authority", "target_r", "time_stop_sessions"} <= set(first)
        assert sorted(first["match_types"]) == first["match_types"]  # 집합은 결정론적으로 편다

    def test_us_screen_params_and_frozen_judgment_contract(self, doc):
        from stockbot.learning import us_core_screen_forward as forward
        from stockbot.strategies.us_core_screen import UsCoreScreenParams

        params = doc["us_screen"]["params"]
        assert params["momentum_end_days"] == UsCoreScreenParams().momentum_end_days == 21
        assert sum(params["weights"].values()) == pytest.approx(0.90)
        contract = doc["us_screen"]["forward"]["judgment_contract"]
        assert contract == forward.judgment_contract_terms()
        assert contract["primary_horizon_days"] == 21
        assert contract["required_monthly_observations"] == 12


class TestHorizonScoring:
    def test_grades_statuses_and_authority_come_from_the_module(self, doc):
        from stockbot.analysis import horizon_scoring as hs

        block = doc["horizon_scoring"]
        assert block["schema"] == hs.SCHEMA_VERSION
        assert block["authority"] == hs.AUTHORITY == "RESEARCH_ONLY_THEORY_PRIOR_NOT_EXECUTION"
        assert block["grades"]["a_min"] == hs._GRADE_A == 80.0
        assert block["grades"]["b_min"] == hs._GRADE_B == 60.0
        assert block["grades"]["grade_a_min_coverage"] == 0.75
        assert block["grades"]["private_sources"]["a_min"].endswith(":_GRADE_A")
        assert set(block["statuses"]) == {
            hs.STATUS_SCORED, hs.STATUS_INSUFFICIENT_DATA,
            hs.STATUS_BLOCKED, hs.STATUS_FUTURE_DATA_BLOCKED,
        }

    def test_axis_weights_are_extracted_not_invented(self, doc):
        block = doc["horizon_scoring"]
        assert block["axes_source_kind"] == "function_local_literals_ast_extracted"
        horizons = block["horizons"]
        assert set(horizons) == {"INTRADAY", "SWING", "LONG_TERM"}
        for name, payload in horizons.items():
            weights = payload["axes"]
            assert weights, f"{name} 축 추출 실패(추출기가 죽으면 해설이 빈다)"
            assert None not in weights.values(), f"{name} 가중 미해소: {weights}"
            assert sum(weights.values()) == pytest.approx(1.0), f"{name} 가중 합"
        assert horizons["INTRADAY"]["minimum_coverage"] == 0.75
        assert horizons["SWING"]["minimum_coverage"] == 0.60
        assert horizons["LONG_TERM"]["minimum_coverage"] == 0.60
        assert horizons["INTRADAY"]["axes"]["liquidity"] == 0.30
        assert horizons["SWING"]["axes"]["trend_structure"] == 0.30

    def test_cap_vocabulary_resolves_constant_arithmetic(self, doc):
        caps = {row["reason"]: row["max_score"] for row in doc["horizon_scoring"]["score_caps"]}
        assert "THIN_FLOAT_GAP_RISK" in caps and "CRITICAL_EXTRACTIVE_FILING_FINDING" in caps
        # ``_GRADE_A - 0.1`` 은 리터럴이 아니라 모듈 상수 연산 — 상수를 읽어 79.9 로 푼다.
        assert caps["GRADE_A_REQUIRES_BROADER_INDEPENDENT_EVIDENCE"] == pytest.approx(79.9)
        assert all(value is None or 0 < value <= 100 for value in caps.values())
