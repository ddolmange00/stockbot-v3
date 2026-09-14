"""factor_normalize 단위테스트 — day/swing 스코어링 S2 (정규화·결합 순수함수·flow/04)."""
from __future__ import annotations

from stockbot.strategies.ranking.factor_normalize import combine_profile, normalize_batch

# ── normalize_batch (횡단면 mid-rank percentile) ─────────────────────────────


def test_normalize_batch_mid_rank_monotone():
    vals = {f"S{i}": float(i) for i in range(40)}  # 0..39, N=40 >= 30
    out = normalize_batch(vals)
    assert out["S0"] < out["S20"] < out["S39"]            # 단조(낮은 값 = 낮은 pct)
    assert all(0.0 <= v <= 100.0 for v in out.values())   # 0~100 범위


def test_normalize_batch_below_min_obs_all_none():
    vals = {f"S{i}": float(i) for i in range(10)}  # N=10 < 30
    assert all(v is None for v in normalize_batch(vals).values())


def test_normalize_batch_zero_dispersion_all_none():
    vals = {f"S{i}": 5.0 for i in range(40)}  # 전부 동일 → 변별 불가
    assert all(v is None for v in normalize_batch(vals).values())


def test_normalize_batch_finite_only():
    vals: dict[str, float | None] = {f"S{i}": float(i) for i in range(35)}
    vals["NAN"] = float("nan")
    vals["INF"] = float("inf")
    vals["NONE"] = None
    vals["BOOL"] = True  # bool은 숫자 아님(날조 차단)
    out = normalize_batch(vals)
    assert out["NAN"] is None and out["INF"] is None
    assert out["NONE"] is None and out["BOOL"] is None
    assert out["S0"] is not None  # finite 입력은 정상 랭크


def test_normalize_batch_deterministic():
    vals = {f"S{i}": float((i * 7) % 13) for i in range(40)}
    assert normalize_batch(vals) == normalize_batch(vals)


# ── combine_profile (available-weight 재정규화 가중평균) ──────────────────────


def test_combine_profile_weighted_average():
    per_factor = {"a": {"X": 80.0, "Y": 20.0}, "b": {"X": 60.0, "Y": 40.0}}
    out = combine_profile(per_factor, {"a": 1.0, "b": 1.0})  # equal-within-family
    assert out["X"] == 70.0   # (80+60)/2
    assert out["Y"] == 30.0


def test_combine_profile_available_weight_renorm():
    # X는 a만 측정(b None) → available weight로만 정규화(N/A를 0으로 안 채움 = 안 끌어내림)
    per_factor = {"a": {"X": 80.0}, "b": {"X": None}}
    out = combine_profile(per_factor, {"a": 0.5, "b": 0.5}, min_coverage=0.4)
    assert out["X"] == 80.0


def test_combine_profile_coverage_below_min_none():
    # X는 a(0.3)만 available → coverage 0.3 < 0.6 → None(honest)
    per_factor = {"a": {"X": 80.0}, "b": {"X": None}, "c": {"X": None}}
    out = combine_profile(per_factor, {"a": 0.3, "b": 0.3, "c": 0.4})
    assert out["X"] is None


def test_combine_profile_ignores_nonpositive_weight():
    # 음수 weight 무시(음수 penalty는 S3 composite 후 bounded subtraction)
    per_factor = {"a": {"X": 80.0}, "neg": {"X": 10.0}}
    out = combine_profile(per_factor, {"a": 1.0, "neg": -1.0})
    assert out["X"] == 80.0
