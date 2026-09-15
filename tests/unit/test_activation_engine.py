"""Tests for the ActivationEngine state machine + condition orchestration."""
from __future__ import annotations

from pathlib import Path

from stockbot.entry.activation import (
    ActivationContext,
    ActivationEngine,
    ActivationState,
    ConditionOutcome,
    RvolBandClassifier,
    RvolBandParams,
)

# --------------------------------------------------------------------------- #
# fakes
# --------------------------------------------------------------------------- #

class _FixedCondition:
    """An ActivationCondition that always returns a configured outcome."""

    def __init__(self, name: str, outcome: ConditionOutcome) -> None:
        self.name = name
        self._outcome = outcome

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        return self._outcome


def _rvol(tmp_path: Path, params: RvolBandParams | None = None) -> RvolBandClassifier:
    return RvolBandClassifier(tmp_path / "rvol.jsonl", params)


def _ctx(**kw) -> ActivationContext:
    base = {
        "symbol": "005930",
        "candidate_type": "SWING_BREAKOUT",
        "activation_required": ("rvol_confirm",),
        "raw_rvol": 2.0,
        "signals": {},
    }
    base.update(kw)
    return ActivationContext(**base)


# --------------------------------------------------------------------------- #
# rvol_confirm: CONFIRMED / WEAK (cold-start thresholds: high 1.5, low 1.2)
# --------------------------------------------------------------------------- #

def test_confirmed_rvol_activates(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(raw_rvol=2.0))  # >= 1.5 -> CONFIRMED
    assert res.state is ActivationState.ACTIVATED
    assert res.activated is True
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.PASS
    assert res.rvol_band == "rvol_confirmed"
    assert res.unmet == ()


def test_weak_rvol_stays_pending(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(raw_rvol=1.0))  # < 1.2 -> WEAK
    assert res.state is ActivationState.ACTIVATION_PENDING
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL
    assert res.unmet == ("rvol_confirm",)
    assert res.rvol_band == "rvol_weak"


# --------------------------------------------------------------------------- #
# rvol_confirm: SOFT_ZONE corroboration (per candidate_type)
# --------------------------------------------------------------------------- #

def test_soft_zone_passes_when_corroboration_passes(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={"orb_hold": _FixedCondition("orb_hold", ConditionOutcome.PASS)},
        corroboration_map={"SWING_BREAKOUT": "orb_hold"},
    )
    res = eng.evaluate(_ctx(candidate_type="SWING_BREAKOUT", raw_rvol=1.3))  # 1.2..1.5 SOFT
    assert res.rvol_band == "rvol_soft_zone"
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.PASS
    assert res.state is ActivationState.ACTIVATED


def test_soft_zone_fails_when_corroboration_fails(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={"orb_hold": _FixedCondition("orb_hold", ConditionOutcome.FAIL)},
        corroboration_map={"SWING_BREAKOUT": "orb_hold"},
    )
    res = eng.evaluate(_ctx(candidate_type="SWING_BREAKOUT", raw_rvol=1.3))
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL
    assert res.state is ActivationState.ACTIVATION_PENDING


def test_soft_zone_fails_when_no_corroboration_configured(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(raw_rvol=1.3))  # SOFT_ZONE, no corroboration for type
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL
    assert res.state is ActivationState.ACTIVATION_PENDING


def test_soft_zone_corroboration_condition_not_wired_is_na_then_fail(tmp_path: Path):
    # corroboration named but the condition object is missing -> NA -> rvol_confirm FAIL
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={},
        corroboration_map={"SWING_BREAKOUT": "orb_hold"},
    )
    res = eng.evaluate(_ctx(candidate_type="SWING_BREAKOUT", raw_rvol=1.3))
    assert res.outcomes["rvol_confirm"] is ConditionOutcome.FAIL


# --------------------------------------------------------------------------- #
# multiple required conditions
# --------------------------------------------------------------------------- #

def test_all_required_pass_activates(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={
            "spread_ok": _FixedCondition("spread_ok", ConditionOutcome.PASS),
            "vwap_control": _FixedCondition("vwap_control", ConditionOutcome.PASS),
        },
        corroboration_map={},
    )
    res = eng.evaluate(_ctx(
        raw_rvol=2.0,
        activation_required=("rvol_confirm", "spread_ok", "vwap_control"),
    ))
    assert res.state is ActivationState.ACTIVATED
    assert res.unmet == ()


def test_one_failing_condition_blocks_activation(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={
            "spread_ok": _FixedCondition("spread_ok", ConditionOutcome.PASS),
            "vwap_control": _FixedCondition("vwap_control", ConditionOutcome.FAIL),
        },
        corroboration_map={},
    )
    res = eng.evaluate(_ctx(
        raw_rvol=2.0,
        activation_required=("rvol_confirm", "spread_ok", "vwap_control"),
    ))
    assert res.state is ActivationState.ACTIVATION_PENDING
    assert res.unmet == ("vwap_control",)


def test_unwired_required_condition_is_na_and_pending(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(
        raw_rvol=2.0,
        activation_required=("rvol_confirm", "sector_alignment"),
    ))
    assert res.outcomes["sector_alignment"] is ConditionOutcome.NA
    assert res.state is ActivationState.ACTIVATION_PENDING
    assert res.unmet == ("sector_alignment",)


def test_empty_required_activates_trivially(tmp_path: Path):
    eng = ActivationEngine(_rvol(tmp_path), conditions={}, corroboration_map={})
    res = eng.evaluate(_ctx(activation_required=()))
    assert res.state is ActivationState.ACTIVATED
    assert res.rvol_band is None  # rvol_confirm not required -> not gated


def test_rvol_band_none_when_rvol_not_required(tmp_path: Path):
    eng = ActivationEngine(
        _rvol(tmp_path),
        conditions={"spread_ok": _FixedCondition("spread_ok", ConditionOutcome.PASS)},
        corroboration_map={},
    )
    res = eng.evaluate(_ctx(activation_required=("spread_ok",)))
    assert res.rvol_band is None
    assert res.state is ActivationState.ACTIVATED


# --------------------------------------------------------------------------- #
# DEFAULT_CORROBORATION_MAP integrity (guards against schema drift)
# --------------------------------------------------------------------------- #

def test_default_corroboration_map_covers_all_candidate_types():
    from stockbot.entry.activation.defaults import DEFAULT_CORROBORATION_MAP
    from stockbot.shared.contracts.candidate_schema import CANDIDATE_TYPES
    assert set(DEFAULT_CORROBORATION_MAP) == set(CANDIDATE_TYPES)


def test_default_corroboration_map_uses_valid_conditions_excluding_rvol():
    from stockbot.entry.activation.defaults import DEFAULT_CORROBORATION_MAP
    from stockbot.shared.contracts.candidate_schema import ACTIVATION_CONDITIONS
    for cond in DEFAULT_CORROBORATION_MAP.values():
        assert cond in ACTIVATION_CONDITIONS
        assert cond != "rvol_confirm"  # rvol cannot corroborate itself


# --------------------------------------------------------------------------- #
# RVOL 관측 적재 — 적응형 임계의 유일한 공급원 (2026-07-21 배선 누락 사고 회귀 락)
# --------------------------------------------------------------------------- #

def _rvol_log_lines(tmp_path: Path) -> list[dict]:
    """날짜 파티션까지 포함해 rvol 로그 전량을 읽는다."""
    import json as _json

    out: list[dict] = []
    for p in sorted(tmp_path.glob("rvol*.jsonl")):
        out.extend(_json.loads(ln) for ln in p.read_text(encoding="utf-8").splitlines() if ln.strip())
    return out


def test_rvol_observation_is_recorded(tmp_path: Path):
    """평가 한 번이 표본 1건을 남긴다.

    사고: 저장소 전체에 record() 호출부가 0건이라 로그가 영원히 비었고 분류기가 항상 cold start →
    고정 fallback 임계(1.5/1.2)로만 동작했다(적응형 p65/p45 설계가 죽어 있었음).
    """
    eng = ActivationEngine(
        _rvol(tmp_path), conditions={}, corroboration_map={},
        trading_date_fn=lambda: "2026-07-21",
    )
    eng.evaluate(_ctx(raw_rvol=2.0))
    rows = _rvol_log_lines(tmp_path)
    assert len(rows) == 1, "RVOL 관측이 적재되지 않음 — 적응형 임계가 영원히 cold start"
    assert rows[0]["value"] == 2.0 and rows[0]["symbol"] == "005930"
    assert rows[0]["trading_date"] == "2026-07-21"


def test_rvol_observation_deduped_per_symbol_per_day(tmp_path: Path):
    """같은 날 같은 종목은 1건만 — 매 패스 적재하면 자주 폴링된 종목이 백분위를 지배한다
    (2026-07-20 실측: 36종목이 4,904 평가를 만들었다)."""
    eng = ActivationEngine(
        _rvol(tmp_path), conditions={}, corroboration_map={},
        trading_date_fn=lambda: "2026-07-21",
    )
    for _ in range(50):
        eng.evaluate(_ctx(raw_rvol=2.0))
    eng.evaluate(_ctx(symbol="000660", raw_rvol=3.0))
    rows = _rvol_log_lines(tmp_path)
    assert len(rows) == 2, f"종목당 1건이어야 하는데 {len(rows)}건 — 분포 왜곡"
    assert {r["symbol"] for r in rows} == {"005930", "000660"}


def test_rvol_dedup_resets_on_new_trading_day(tmp_path: Path):
    """날짜가 바뀌면 다시 적재된다(하루치 단면이 매일 쌓여야 롤링 윈도가 국면을 따라간다)."""
    date = {"v": "2026-07-21"}
    eng = ActivationEngine(
        _rvol(tmp_path), conditions={}, corroboration_map={},
        trading_date_fn=lambda: date["v"],
    )
    eng.evaluate(_ctx(raw_rvol=2.0))
    date["v"] = "2026-07-22"
    eng.evaluate(_ctx(raw_rvol=2.5))
    rows = _rvol_log_lines(tmp_path)
    assert len(rows) == 2
    assert {r["trading_date"] for r in rows} == {"2026-07-21", "2026-07-22"}


def test_rvol_record_failure_never_breaks_activation(tmp_path: Path):
    """적재는 학습용이지 판단 입력이 아니다 — 실패해도 진입 평가는 정상 진행(fail-soft)."""

    class _BoomClassifier:
        def record(self, *a, **k):
            raise OSError("disk full")

        def classify(self, raw_rvol, candidate_type):
            return _rvol(tmp_path).classify(raw_rvol, candidate_type)

    eng = ActivationEngine(
        _BoomClassifier(), conditions={}, corroboration_map={},
        trading_date_fn=lambda: "2026-07-21",
    )
    res = eng.evaluate(_ctx(raw_rvol=2.0))  # 예외가 새어나오면 실패
    assert res.state is ActivationState.ACTIVATED
