"""KP-2b 포트폴리오 목표 원장 계약 테스트 — 네트워크 0·전역 파일 미접촉(tmp_path).

잠그는 계약:
  · 편입은 **리서치 산출물 provenance 필수**(없으면 목표 자체를 만들 수 없다)
  · 매도 입력 하드 차단: 수익률 순위·평단 대비·미실현손익은 어떤 kind 에서도 사유가 될 수 없다
  · 집중 불변식: 단일종목 ≤ 10% · 5% 초과 합 ≤ 40%(UCITS) · satellite 합 ≤ 50%(core 하한) · 총합 ≤ 1.0
  · 저장/판독: revision 후퇴 금지 · 손상(UNREADABLE)을 "목표 없음"(MISSING)으로 강등 금지
  · 사건 저널 append-only 왕복 · 스냅샷 대조용 revision 각인
  · 드리프트 5/25 밴드: IN_BAND / BAND_EXCEEDED(상대·절대) / NOT_HELD / UNTARGETED
  · CORE sleeve 가 candidate_schema 어휘와 한 자리에서만 정의된다
"""
from __future__ import annotations

import json
from datetime import datetime
from pathlib import Path

import pytest

from stockbot.shared.contracts import portfolio_ledger as pl
from stockbot.shared.paths import portfolio_events_path, portfolio_targets_path
from stockbot.shared.utils.time_utils import market_trading_date

_ASOF = "2026-08-03T02:00:00+00:00"
_MODE = "counterfactual"


def _admission(**overrides) -> pl.PortfolioAdmission:
    base = {
        "source": "COMPANY_ANALYSIS",
        "asof_utc": _ASOF,
        "analysis_revision": "rev-2026-08-03T01:00:00Z",
    }
    base.update(overrides)
    return pl.PortfolioAdmission(**base)


def _target(
    symbol: str,
    weight: float,
    *,
    sleeve: str = "CORE",
    reasons=("core_accumulation",),
    added_date: str = "2026-08-03",
):
    return pl.PortfolioTarget(
        symbol=symbol,
        sleeve=sleeve,
        target_weight_frac=weight,
        admission=_admission(),
        added_date=added_date,
        reason_codes=tuple(reasons),
    )


def _target_set(*targets, revision: int = 1) -> pl.PortfolioTargetSet:
    return pl.PortfolioTargetSet(
        revision=revision, asof_utc=_ASOF, mode=_MODE, targets=tuple(targets)
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 편입 게이트 — provenance 없이는 목표가 없다
# ══════════════════════════════════════════════════════════════════════════════════════

def test_a_target_cannot_exist_without_research_provenance():
    with pytest.raises(pl.PortfolioLedgerError) as err:
        pl.PortfolioAdmission(source="COMPANY_ANALYSIS", asof_utc=_ASOF)
    assert "analysis_revision" in str(err.value)

    with pytest.raises(pl.PortfolioLedgerError):
        pl.PortfolioTarget(
            symbol="005930", sleeve="CORE", target_weight_frac=0.05,
            admission=None, added_date="2026-08-03", reason_codes=("core_accumulation",),
        )


def test_admission_source_must_match_the_identity_it_names():
    """CANDIDATE_FILE 이라면서 candidate_run_id 가 없으면 근거를 되짚을 수 없다."""
    with pytest.raises(pl.PortfolioLedgerError) as err:
        pl.PortfolioAdmission(
            source="CANDIDATE_FILE", asof_utc=_ASOF, analysis_revision="rev-1"
        )
    assert "candidate_run_id" in str(err.value)

    ok = pl.PortfolioAdmission(
        source="CANDIDATE_FILE", asof_utc=_ASOF, candidate_run_id="scan-2026-08-03-0900"
    )
    assert pl.PortfolioAdmission.from_dict(ok.to_dict()) == ok


def test_admission_timestamp_must_be_timezone_aware():
    with pytest.raises(pl.PortfolioLedgerError):
        _admission(asof_utc="2026-08-03T02:00:00")     # naive = 어느 시각인지 복원 불가


def test_unknown_admission_source_is_rejected():
    with pytest.raises(pl.PortfolioLedgerError):
        _admission(source="MY_GUT")


def test_timestamps_are_normalized_to_utc_so_string_sort_is_time_sort():
    """+09:00 원문을 그대로 두면 문자열 정렬 소비자가 같은 순간을 뒤집어 읽는다."""
    kst = _admission(asof_utc="2026-08-03T11:00:00+09:00")
    utc = _admission(asof_utc="2026-08-03T02:00:00+00:00")

    assert kst.asof_utc == utc.asof_utc == "2026-08-03T02:00:00+00:00"
    assert pl.PortfolioAdmission.from_dict(kst.to_dict()) == kst      # 정규화 후 왕복 안정
    event = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_REMOVE, symbol="005930", mode=_MODE, revision=2,
        asof_utc="2026-08-03T11:00:00+09:00", reason_codes=("data_integrity",),
        weight_after_frac=0.0,
    )
    later = "2026-08-03T03:00:00+00:00"
    assert event.asof_utc < later                                     # 문자열 비교 = 시간 비교
    assert _target_set(_target("005930", 0.05)).asof_utc.endswith("+00:00")


def test_dates_must_be_zero_padded_calendar_dates():
    with pytest.raises(pl.PortfolioLedgerError, match="calendar date"):
        _target("005930", 0.05, added_date="2026-8-3")
    with pytest.raises(pl.PortfolioLedgerError, match="calendar date"):
        _target("005930", 0.05, added_date="2026-02-30")     # 존재하지 않는 날짜
    with pytest.raises(pl.PortfolioLedgerError, match="calendar date"):
        _target("005930", 0.05, added_date="2026-08-03 ")


def test_symbols_with_stray_whitespace_are_rejected_not_trimmed():
    """조용히 다듬으면 '005930 ' 과 '005930' 이 두 키로 갈라져 NOT_HELD + UNTARGETED 가 동시에 뜬다."""
    with pytest.raises(pl.PortfolioLedgerError, match="whitespace"):
        _target("005930 ", 0.05)
    with pytest.raises(pl.PortfolioLedgerError, match="whitespace"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_REMOVE, symbol=" 005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=("data_integrity",), weight_after_frac=0.0,
        )
    with pytest.raises(pl.PortfolioLedgerError, match="whitespace"):
        pl.compute_drift(_target_set(_target("005930", 0.05)), {"005930 ": 50.0}, 1_000.0)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1-b. mode 오염 차단 (파티션 = 원장 격리 경계)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_ledger_modes_match_the_runner_partition_enum():
    """drift lock: stockbot/shared 는 infra 를 import 못 해 값을 **사본**으로 들고 있다."""
    from stockbot.app.runtime.run_mode import RunMode

    assert {m.value for m in RunMode} == set(pl.LEDGER_MODES)


# allowlist 밖(대소문자·오타·공백) → "must be one of" · 빈 문자열 → 앞단 문자열 검증에서 거부.
_MODE_REJECT = r"must be (one of|a non-empty)"


@pytest.mark.parametrize("bad", ["Live", "COUNTERFACTUAL", "shadow", "live ", ""])
def test_unknown_or_case_variant_modes_are_rejected_everywhere(bad, tmp_path):
    """대소문자 무시 파일시스템(darwin)에서 'Live' 와 'live' 는 **같은 파일**에 섞여 append 된다."""
    with pytest.raises(pl.PortfolioLedgerError, match=_MODE_REJECT):
        pl.PortfolioTargetSet(revision=1, asof_utc=_ASOF, mode=bad, targets=())
    with pytest.raises(pl.PortfolioLedgerError, match=_MODE_REJECT):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_REMOVE, symbol="005930", mode=bad, revision=1,
            asof_utc=_ASOF, reason_codes=("data_integrity",), weight_after_frac=0.0,
        )
    with pytest.raises(pl.PortfolioLedgerError, match=_MODE_REJECT):
        pl.load_target_set(mode=bad, ledger_dir=tmp_path)
    with pytest.raises(pl.PortfolioLedgerError, match=_MODE_REJECT):
        pl.load_ledger_events(mode=bad, ledger_dir=tmp_path)


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 매도 입력 하드 차단 (Akepanidtaworn JF 2023)
# ══════════════════════════════════════════════════════════════════════════════════════

@pytest.mark.parametrize("forbidden", sorted(pl.FORBIDDEN_REMOVE_INPUTS))
def test_selling_on_pnl_rank_or_cost_basis_is_hard_blocked(forbidden):
    """수익률 순위·평단 대비는 '미등록 어휘'가 아니라 **금지 입력**이다 — 전용 사유로 거부한다."""
    with pytest.raises(pl.PortfolioLedgerError) as err:
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_REMOVE, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=(forbidden,), weight_after_frac=0.0,
        )
    message = str(err.value)
    assert "하드 차단" in message and "Akepanidtaworn" in message
    assert forbidden in message


@pytest.mark.parametrize("forbidden", sorted(pl.FORBIDDEN_REMOVE_INPUTS))
def test_the_block_holds_for_every_event_kind_and_for_targets(forbidden):
    """금지 라벨은 제거 경로 전용이 아니다 — **네 kind 전부**와 목표 자체에서 거부된다.

    kind 별로 나머지 계약(admission·비중)을 충족시킨 상태에서 사유만 금지어로 바꾼다 —
    그래야 다른 이유로 난 예외를 차단으로 착각하지 않는다.
    """
    with pytest.raises(pl.PortfolioLedgerError, match="하드 차단"):
        _target("005930", 0.05, reasons=(forbidden,))

    kinds = {
        pl.EVENT_TARGET_ADD: {"weight_after_frac": 0.05, "admission": _admission()},
        pl.EVENT_TARGET_REMOVE: {"weight_before_frac": 0.05, "weight_after_frac": 0.0},
        pl.EVENT_TARGET_RETARGET: {"weight_before_frac": 0.08, "weight_after_frac": 0.04},
        pl.EVENT_REBALANCE_RECORD: {"weight_before_frac": 0.05, "weight_after_frac": 0.04},
    }
    assert set(kinds) == set(pl.LEDGER_EVENT_KINDS)      # 새 kind 가 생기면 이 테스트가 먼저 깨진다
    for kind, weights in kinds.items():
        with pytest.raises(pl.PortfolioLedgerError, match="하드 차단"):
            pl.PortfolioLedgerEvent(
                kind=kind, symbol="005930", mode=_MODE, revision=3, asof_utc=_ASOF,
                reason_codes=(forbidden,), **weights,
            )


def test_a_reduction_needs_a_removal_reason_not_an_admission_reason():
    with pytest.raises(pl.PortfolioLedgerError, match="unknown reason code"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=("quality_composite",),
            weight_before_frac=0.08, weight_after_frac=0.04,
        )
    reduced = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
        asof_utc=_ASOF, reason_codes=("momentum_bottom_decile",),
        weight_before_frac=0.08, weight_after_frac=0.04,
    )
    assert reduced.weight_after_frac == 0.04


def test_an_add_event_requires_admission_and_a_positive_target():
    with pytest.raises(pl.PortfolioLedgerError, match="admission"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_ADD, symbol="005930", mode=_MODE, revision=1,
            asof_utc=_ASOF, reason_codes=("core_accumulation",), weight_after_frac=0.05,
        )
    with pytest.raises(pl.PortfolioLedgerError, match="weight_after_frac"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_ADD, symbol="005930", mode=_MODE, revision=1,
            asof_utc=_ASOF, reason_codes=("core_accumulation",), admission=_admission(),
        )


def test_a_rebalance_record_cannot_delete_a_target():
    """after=0 은 정의상 제거다 — REBALANCE_RECORD 로 흘리면 REMOVE 사유 검증을 통째로 우회한다."""
    with pytest.raises(pl.PortfolioLedgerError) as err:
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_REBALANCE_RECORD, symbol="005930", mode=_MODE, revision=3,
            asof_utc=_ASOF, weight_before_frac=0.08, weight_after_frac=0.0,
        )
    assert "TARGET_REMOVE" in str(err.value)


def test_a_retarget_cannot_create_a_target_from_zero():
    """before=0 은 신규 편입이다 — RETARGET 으로 흘리면 admission 없이 목표가 생긴다."""
    with pytest.raises(pl.PortfolioLedgerError) as err:
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=("quality_composite",),
            weight_before_frac=0.0, weight_after_frac=0.05,
        )
    assert "TARGET_ADD" in str(err.value)


def test_raising_a_target_needs_research_provenance_like_an_add():
    with pytest.raises(pl.PortfolioLedgerError, match="admission"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=("quality_composite",),
            weight_before_frac=0.04, weight_after_frac=0.08,
        )
    raised = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
        asof_utc=_ASOF, reason_codes=("quality_composite",), admission=_admission(),
        weight_before_frac=0.04, weight_after_frac=0.08,
    )
    assert raised.weight_after_frac == 0.08
    # 감축은 리서치 재평가 없이도 가능하다(위험 축소 방향은 자유 — 사유 어휘만 REMOVE 로 강제).
    assert pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
        asof_utc=_ASOF, reason_codes=("liquidity_degraded",),
        weight_before_frac=0.08, weight_after_frac=0.04,
    ).admission is None


def test_target_weights_are_capped_but_recorded_holdings_are_not():
    """목표(ADD/RETARGET)는 진입 캡 10% 에 묶이고, 리밸런스 기록의 보유 비중은 승자가 자란 15% 도 담는다."""
    for kind, weights in (
        (pl.EVENT_TARGET_ADD, {"weight_after_frac": 0.15, "admission": _admission()}),
        (pl.EVENT_TARGET_RETARGET, {
            "weight_before_frac": 0.08, "weight_after_frac": 0.15, "admission": _admission(),
        }),
    ):
        with pytest.raises(pl.PortfolioLedgerError, match="must be <="):
            pl.PortfolioLedgerEvent(
                kind=kind, symbol="005930", mode=_MODE, revision=1, asof_utc=_ASOF,
                reason_codes=("quality_composite",), **weights,
            )
    grown = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_REBALANCE_RECORD, symbol="005930", mode=_MODE, revision=5,
        asof_utc=_ASOF, weight_before_frac=0.15, weight_after_frac=0.10,
    )
    assert grown.weight_before_frac == 0.15


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 집중·자본버킷 불변식
# ══════════════════════════════════════════════════════════════════════════════════════

def test_single_name_cap_is_ten_percent():
    with pytest.raises(pl.PortfolioLedgerError, match="target_weight_frac"):
        _target("005930", 0.11)
    assert _target("005930", pl.SINGLE_NAME_ENTRY_CAP_FRAC).target_weight_frac == 0.10


def test_the_default_admission_weight_fills_exactly_twenty_five_names(tmp_path):
    """KP-3b 편입 기본 4% = 동일가중 25종목의 1/25 — 만석이 정확히 총합 1.0(계약 상한과 일치).

    이 상수가 흔들리면 편입 경로가 조용히 다른 포트폴리오를 만든다: 크면 25종목 전에 총합 계약이
    거부하고(만석 전에 편입 불가), 작으면 25종목을 다 채워도 현금이 남는다(§KP ③ 동일가중 20~25).
    26번째가 거부되는 것은 계약의 총합 상한이 집행하는 사실이다(재정규화 cascade 를 쓰지 않는 이유 =
    감축 사유가 REMOVE 어휘에 없다 — 상수 주석).
    """
    weight = pl.DEFAULT_CORE_TARGET_WEIGHT_FRAC
    assert 0.0 < weight <= pl.SINGLE_NAME_ENTRY_CAP_FRAC
    assert weight <= pl.CONCENTRATED_NAME_FRAC        # 4% ≤ 5% → UCITS 합산 대상이 아니다
    assert round(weight * 25, 10) == 1.0

    full = _target_set(*[_target(f"{i:06d}", weight) for i in range(1, 26)])
    assert len(full.targets) == 25

    with pytest.raises(pl.PortfolioLedgerError, match="총합"):
        _target_set(*[_target(f"{i:06d}", weight) for i in range(1, 27)])


def test_zero_or_negative_target_is_not_a_target():
    for bad in (0.0, -0.01):
        with pytest.raises(pl.PortfolioLedgerError):
            _target("005930", bad)


def test_concentrated_names_are_capped_at_forty_percent_in_total():
    """5% 초과 종목 5개 x 9% = 45% > 40% (UCITS 5/10/40 앵커)."""
    with pytest.raises(pl.PortfolioLedgerError) as err:
        _target_set(*[_target(f"0000{i}", 0.09) for i in range(5)])
    assert "5/10/40" in str(err.value)

    # 40% 정확히는 통과(경계 포함) — 8% x 5 = 40%.
    assert len(_target_set(*[_target(f"0000{i}", 0.08) for i in range(5)]).targets) == 5


def test_satellite_target_sum_is_capped_at_the_core_reserve():
    """강제되는 것은 **satellite 목표 합 ≤ 50%** 다(11 x 5% = 55% 거부, 10 x 5% = 50% 통과)."""
    satellites = [
        _target(f"1000{i}", 0.05, sleeve="DAY", reasons=("satellite_tactical",))
        for i in range(11)
    ]
    with pytest.raises(pl.PortfolioLedgerError) as err:
        _target_set(*satellites)
    assert "satellite" in str(err.value)

    ok = _target_set(*satellites[:10])
    assert ok.weight_by_bucket()[pl.CAPITAL_BUCKET_SATELLITE] == pytest.approx(0.50)
    assert pl.CAPITAL_BUCKET_CORE not in ok.weight_by_bucket()


def test_core_investment_floor_is_not_enforced_by_this_contract():
    """정직화 lock: **core 투자비중 ≥ 50% 는 검증하지 않는다.**

    core 0%·satellite 50% 목표 집합은 이 계약을 **통과한다**(위 테스트의 ``ok`` 가 바로 그것).
    축적 초기의 sparse 목표(현금 대부분)를 거부하지 않기 위한 설계 판정이고, core 를 실제로 채우는
    것은 KP-3 적립 루프의 진행형 목표다. 미배분 잔여는 dry powder 가 아니라 적립 대기분이다.
    """
    core_zero = _target_set(*[
        _target(f"1000{i}", 0.05, sleeve="DAY", reasons=("satellite_tactical",))
        for i in range(10)
    ])
    assert core_zero.weight_by_bucket().get(pl.CAPITAL_BUCKET_CORE, 0.0) == 0.0

    sparse = _target_set(_target("005930", 0.05))          # 투자 5% · 현금 95%
    assert sparse.weight_by_bucket()[pl.CAPITAL_BUCKET_CORE] == 0.05

    # 예산 헬퍼의 core 몫은 "여유분"이지 "투자된 비중"이 아니다.
    assert pl.bucket_budget_fracs()[pl.CAPITAL_BUCKET_CORE] == pytest.approx(0.96)


def test_total_weight_cannot_exceed_one():
    """레버리지 1.0배 고정 — 5% 이하 종목만 써서 UCITS 캡을 비켜간 뒤에도 총합은 막힌다(5% x 21)."""
    with pytest.raises(pl.PortfolioLedgerError, match="총합"):
        _target_set(*[_target(f"200{i:02d}", 0.05) for i in range(21)])

    assert len(_target_set(*[_target(f"200{i:02d}", 0.05) for i in range(20)]).targets) == 20


def test_duplicate_symbols_are_rejected():
    with pytest.raises(pl.PortfolioLedgerError, match="duplicate"):
        _target_set(_target("005930", 0.05), _target("005930", 0.03))


def test_capital_bucket_map_covers_every_sleeve():
    from stockbot.shared.contracts.candidate_schema import SLEEVES

    assert set(pl.SLEEVE_CAPITAL_BUCKET) == set(SLEEVES)
    assert pl.SLEEVE_CAPITAL_BUCKET["CORE"] == pl.CAPITAL_BUCKET_CORE
    assert {pl.SLEEVE_CAPITAL_BUCKET["DAY"], pl.SLEEVE_CAPITAL_BUCKET["SWING"]} == {
        pl.CAPITAL_BUCKET_SATELLITE
    }


def test_core_sleeve_passes_candidate_schema_vocabulary():
    """CORE 는 어휘 한 곳(candidate_schema.SLEEVES)에서만 정의된다 — 스캐너는 emit 하지 않는다."""
    from stockbot.scenario.thesis_classifier import _derive_eligible_sleeves
    from stockbot.shared.contracts.candidate_schema import SLEEVES

    assert "CORE" in SLEEVES
    assert _target("005930", 0.05, sleeve="CORE").capital_bucket == pl.CAPITAL_BUCKET_CORE
    emitted = set(_derive_eligible_sleeves(
        ("SWING_BREAKOUT", "SWING_BREAKOUT", "EVENT_DRIVEN", "GAP_FOLLOW"),
        ("BREAKOUT_RETEST", "ORB_BREAK"),
    ))
    assert emitted <= SLEEVES and "CORE" not in emitted


def test_satellite_budget_is_overridable_and_bounded():
    default = pl.bucket_budget_fracs()
    assert default[pl.CAPITAL_BUCKET_SATELLITE] == pl.SATELLITE_DEFAULT_FRAC
    assert default[pl.CAPITAL_BUCKET_CORE] == pytest.approx(1.0 - pl.SATELLITE_DEFAULT_FRAC)
    assert pl.bucket_budget_fracs(satellite_frac=0.07)[pl.CAPITAL_BUCKET_CORE] == pytest.approx(0.93)
    assert pl.bucket_budget_fracs(satellite_frac=0.0)[pl.CAPITAL_BUCKET_CORE] == 1.0   # 단타 off
    with pytest.raises(pl.PortfolioLedgerError):
        pl.bucket_budget_fracs(satellite_frac=0.51)      # core 하한 침범
    with pytest.raises(pl.PortfolioLedgerError):
        pl.bucket_budget_fracs(satellite_frac=-0.01)


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 저장 / 판독 (revision 후퇴 금지 · 손상 강등 금지)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_target_set_round_trips_through_the_ledger(tmp_path):
    original = _target_set(
        _target("005930", 0.08),
        _target("035720", 0.04, sleeve="SWING", reasons=("satellite_tactical", "value_composite")),
    )
    path = pl.save_target_set(original, ledger_dir=tmp_path)

    assert path == tmp_path / _MODE / "portfolio_targets.json"
    read = pl.load_target_set(mode=_MODE, ledger_dir=tmp_path)
    assert read.status == pl.LEDGER_PRESENT and read.present
    assert read.target_set == original
    assert read.target_set.by_symbol()["035720"].capital_bucket == pl.CAPITAL_BUCKET_SATELLITE


def test_missing_ledger_is_no_targets_yet_not_an_error(tmp_path):
    read = pl.load_target_set(mode=_MODE, ledger_dir=tmp_path)

    assert read.status == pl.LEDGER_MISSING
    assert read.target_set is None and read.error is None


def test_a_corrupt_ledger_is_never_downgraded_to_empty_targets(tmp_path):
    path = tmp_path / _MODE / "portfolio_targets.json"
    path.parent.mkdir(parents=True)
    path.write_text("{ broken", encoding="utf-8")

    read = pl.load_target_set(mode=_MODE, ledger_dir=tmp_path)
    assert read.status == pl.LEDGER_UNREADABLE
    assert read.target_set is None and "손상" in read.error

    with pytest.raises(pl.PortfolioLedgerError, match="덮어쓰지 않는다"):
        pl.save_target_set(_target_set(_target("005930", 0.05)), ledger_dir=tmp_path)
    assert path.read_text(encoding="utf-8") == "{ broken"      # 원본 보존


def test_a_contract_violating_ledger_is_unreadable_not_empty(tmp_path):
    """손편집으로 단일종목 캡을 넘긴 파일 = 손상과 같은 등급(빈 목표로 강등 금지)."""
    path = tmp_path / _MODE / "portfolio_targets.json"
    path.parent.mkdir(parents=True)
    payload = _target_set(_target("005930", 0.08)).to_dict()
    payload["targets"][0]["target_weight_frac"] = 0.90
    path.write_text(json.dumps(payload), encoding="utf-8")

    read = pl.load_target_set(mode=_MODE, ledger_dir=tmp_path)
    assert read.status == pl.LEDGER_UNREADABLE and "계약 위반" in read.error


def test_revision_cannot_move_backwards(tmp_path):
    pl.save_target_set(_target_set(_target("005930", 0.05), revision=7), ledger_dir=tmp_path)

    with pytest.raises(pl.PortfolioLedgerError, match="revision 후퇴 금지"):
        pl.save_target_set(_target_set(_target("005930", 0.05), revision=6), ledger_dir=tmp_path)

    stored = pl.load_target_set(mode=_MODE, ledger_dir=tmp_path).target_set
    assert stored.targets[0].target_weight_frac == 0.05      # 거부된 저장이 파일을 건드리지 않았다


def test_the_same_revision_cannot_point_at_different_targets(tmp_path):
    """사건 저널은 revision 으로만 스냅샷을 지목한다 — 같은 번호가 두 내용이면 대조가 영구히 깨진다."""
    original = _target_set(_target("005930", 0.05), revision=7)
    pl.save_target_set(original, ledger_dir=tmp_path)

    pl.save_target_set(original, ledger_dir=tmp_path)        # 멱등 재저장은 허용
    assert pl.load_target_set(mode=_MODE, ledger_dir=tmp_path).target_set == original

    with pytest.raises(pl.PortfolioLedgerError, match="revision 을 올린다"):
        pl.save_target_set(_target_set(_target("005930", 0.06), revision=7), ledger_dir=tmp_path)
    assert pl.load_target_set(mode=_MODE, ledger_dir=tmp_path).target_set == original


def test_partitions_do_not_share_a_ledger(tmp_path):
    pl.save_target_set(_target_set(_target("005930", 0.05)), ledger_dir=tmp_path)
    live = pl.PortfolioTargetSet(
        revision=1, asof_utc=_ASOF, mode="live", targets=(_target("035720", 0.03),)
    )
    pl.save_target_set(live, ledger_dir=tmp_path)

    assert pl.load_target_set(mode=_MODE, ledger_dir=tmp_path).target_set.targets[0].symbol == "005930"
    assert pl.load_target_set(mode="live", ledger_dir=tmp_path).target_set.targets[0].symbol == "035720"


def test_traversal_unsafe_mode_is_rejected(tmp_path):
    """allowlist 가 먼저 걸러내고(계약 층), 경로 헬퍼의 traversal 검증이 뒤를 받친다(경로 층)."""
    from stockbot.shared.paths import portfolio_events_path, portfolio_targets_path

    for bad in ("../escape", "a/b", "", "."):
        with pytest.raises(ValueError):
            pl.load_target_set(mode=bad, ledger_dir=tmp_path)
        with pytest.raises(ValueError):
            portfolio_targets_path(tmp_path, mode=bad)
        with pytest.raises(ValueError):
            portfolio_events_path(tmp_path, mode=bad)


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 사건 저널 (append-only · revision 각인)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_events_append_and_round_trip(tmp_path):
    add = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_ADD, symbol="005930", mode=_MODE, revision=1, asof_utc=_ASOF,
        reason_codes=("quality_composite", "core_accumulation"),
        weight_after_frac=0.08, admission=_admission(), note="첫 편입",
    )
    remove = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_REMOVE, symbol="035720", mode=_MODE, revision=2, asof_utc=_ASOF,
        reason_codes=("thesis_invalidated",), weight_before_frac=0.04, weight_after_frac=0.0,
    )
    path = pl.append_ledger_event(add, ledger_dir=tmp_path)
    pl.append_ledger_event(remove, ledger_dir=tmp_path)

    assert path == tmp_path / _MODE / "portfolio_events.jsonl"
    assert len(path.read_text(encoding="utf-8").strip().splitlines()) == 2

    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert log.error is None and log.malformed == 0
    assert log.events == (add, remove)
    assert [e.revision for e in log.events] == [1, 2]       # 스냅샷 대조용 각인


def test_a_broken_journal_line_is_counted_not_hidden(tmp_path):
    event = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_REBALANCE_RECORD, symbol="005930", mode=_MODE, revision=3,
        asof_utc=_ASOF, weight_before_frac=0.08, weight_after_frac=0.06,
    )
    path = pl.append_ledger_event(event, ledger_dir=tmp_path)
    with path.open("a", encoding="utf-8") as out:
        out.write(json.dumps({"schema": pl.PORTFOLIO_EVENT_SCHEMA, "kind": "NOPE"}) + "\n")

    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert log.events == (event,) and log.malformed == 1 and log.error is None


def test_a_rebalance_record_is_a_record_not_an_order(tmp_path):
    """밴드 복귀 기록은 사유 없이도 성립한다(기계적 복귀 ≠ thesis 변경). 주문 생성은 KP-3."""
    event = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_REBALANCE_RECORD, symbol="005930", mode=_MODE, revision=4,
        asof_utc=_ASOF, weight_before_frac=0.095, weight_after_frac=0.08,
    )
    assert event.reason_codes == ()
    with pytest.raises(pl.PortfolioLedgerError, match="weight_"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_REBALANCE_RECORD, symbol="005930", mode=_MODE, revision=4,
            asof_utc=_ASOF, weight_before_frac=0.095,
        )


def test_missing_journal_is_an_empty_log_not_an_error(tmp_path):
    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert log.events == () and log.malformed == 0 and log.error is None


def _rebalance(revision: int, *, mode: str = _MODE, symbol: str = "005930"):
    return pl.PortfolioLedgerEvent(
        kind=pl.EVENT_REBALANCE_RECORD, symbol=symbol, mode=mode, revision=revision,
        asof_utc=_ASOF, weight_before_frac=0.08, weight_after_frac=0.06,
    )


def test_a_crash_truncated_tail_never_costs_the_earlier_history(tmp_path):
    """append 중 프로세스가 죽으면 마지막 줄이 잘린다 — 그 한 줄 때문에 앞 이력을 잃으면 안 된다."""
    first, second = _rebalance(1), _rebalance(2)
    path = pl.append_ledger_event(first, ledger_dir=tmp_path)
    pl.append_ledger_event(second, ledger_dir=tmp_path)
    with path.open("a", encoding="utf-8") as out:
        out.write('{"schema": "portfolio_ledger_event.v1", "kind": "TARGET_A')   # 개행 없이 절단

    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert log.error is None
    assert log.events == (first, second) and log.malformed == 1


def test_corruption_in_the_middle_of_the_journal_is_not_partially_parsed(tmp_path):
    """절단으로는 생길 수 없는 손상(중간 줄) = 파일 전체를 신뢰할 수 없다 — 부분 파싱 금지."""
    path = pl.append_ledger_event(_rebalance(1), ledger_dir=tmp_path)
    pl.append_ledger_event(_rebalance(2), ledger_dir=tmp_path)
    lines = path.read_text(encoding="utf-8").splitlines()
    path.write_text("\n".join([lines[0], '{"kind": "TARG', lines[1]]) + "\n", encoding="utf-8")

    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert log.events == () and log.error is not None and "중간이 깨졌다" in log.error


def test_events_from_another_partition_are_counted_not_mixed_in(tmp_path):
    """대소문자 무시 FS 에서 다른 파티션 줄이 같은 파일에 섞여도 조용히 합류시키지 않는다."""
    ours = _rebalance(1)
    path = pl.append_ledger_event(ours, ledger_dir=tmp_path)
    with path.open("a", encoding="utf-8") as out:
        out.write(json.dumps(_rebalance(2, mode="live").to_dict(), ensure_ascii=False) + "\n")

    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert log.events == (ours,) and log.mode_mismatch == 1 and log.malformed == 0


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 드리프트 (5/25 밴드 · 순수 계산)
# ══════════════════════════════════════════════════════════════════════════════════════

def _drift(target_set, holdings, equity=1_000.0, **kwargs):
    return {row.symbol: row for row in pl.compute_drift(target_set, holdings, equity, **kwargs)}


def test_drift_inside_the_relative_band_is_in_band():
    """목표 8% → 상대 밴드 2%p. 현재 9% = 드리프트 +1%p → IN_BAND."""
    rows = _drift(_target_set(_target("005930", 0.08)), {"005930": 90.0})

    row = rows["005930"]
    assert row.status == pl.DRIFT_IN_BAND
    assert (row.target_frac, row.current_frac) == (0.08, 0.09)
    assert row.drift_pp == pytest.approx(1.0)
    assert row.band_pp == pytest.approx(2.0)      # min(5.0, 8 x 0.25)


def test_the_relative_band_binds_first_under_the_single_name_cap():
    """목표 8% → 밴드 2%p. 현재 11% = +3%p 초과인데 절대 5%p 로는 안 걸린다(상대가 먼저)."""
    row = _drift(_target_set(_target("005930", 0.08)), {"005930": 110.0})["005930"]

    assert row.status == pl.DRIFT_BAND_EXCEEDED
    assert row.drift_pp == pytest.approx(3.0) and row.band_pp == pytest.approx(2.0)


def test_the_absolute_band_binds_when_the_relative_band_is_widened():
    """상대 밴드를 넓히면(caller-override) 바깥 가드인 절대 5%p 가 판정한다."""
    target_set = _target_set(_target("005930", 0.10))
    inside = _drift(target_set, {"005930": 140.0}, rel_band_frac=1.0)["005930"]
    outside = _drift(target_set, {"005930": 160.0}, rel_band_frac=1.0)["005930"]

    assert inside.band_pp == pytest.approx(5.0) and inside.status == pl.DRIFT_IN_BAND
    assert outside.drift_pp == pytest.approx(6.0) and outside.status == pl.DRIFT_BAND_EXCEEDED


def test_a_target_with_no_holding_is_not_held():
    rows = _drift(_target_set(_target("005930", 0.08)), {})

    assert rows["005930"].status == pl.DRIFT_NOT_HELD
    assert rows["005930"].drift_pp == pytest.approx(-8.0)     # 부호 보존 = 언더웨이트


def test_a_holding_with_no_target_is_untargeted():
    rows = _drift(_target_set(_target("005930", 0.08)), {"005930": 80.0, "035720": 30.0})

    assert rows["035720"].status == pl.DRIFT_UNTARGETED
    assert rows["035720"].sleeve is None and rows["035720"].target_frac == 0.0
    assert rows["005930"].status == pl.DRIFT_IN_BAND
    assert list(rows) == ["005930", "035720"]                # 심볼 오름차순(결정론)


def test_symbols_with_neither_target_nor_holding_produce_no_row():
    rows = _drift(_target_set(_target("005930", 0.08)), {"005930": 80.0, "035720": 0.0})

    assert set(rows) == {"005930"}


def test_drift_refuses_undefined_inputs():
    target_set = _target_set(_target("005930", 0.08))

    for bad_equity in (0.0, -1.0, float("nan")):
        with pytest.raises(pl.PortfolioLedgerError):
            pl.compute_drift(target_set, {"005930": 80.0}, bad_equity)
    with pytest.raises(pl.PortfolioLedgerError, match="음수 보유가치"):
        pl.compute_drift(target_set, {"005930": -80.0}, 1_000.0)
    with pytest.raises(pl.PortfolioLedgerError):
        pl.compute_drift(target_set, {"005930": float("inf")}, 1_000.0)
    with pytest.raises(pl.PortfolioLedgerError, match="PortfolioTargetSet"):
        pl.compute_drift({"005930": 0.08}, {"005930": 80.0}, 1_000.0)      # 계약 타입 아님
    with pytest.raises(pl.PortfolioLedgerError, match="mapping"):
        pl.compute_drift(target_set, [("005930", 80.0)], 1_000.0)


def test_drift_rows_project_the_desk_four_column_standard():
    row = _drift(_target_set(_target("005930", 0.08)), {"005930": 90.0})["005930"]
    payload = row.to_dict()

    assert {"target_frac", "current_frac", "drift_pp", "status", "exceeds_band"} <= set(payload)
    assert payload["current_value_krw"] == 90.0 and payload["sleeve"] == "CORE"


def test_exceeds_band_is_independent_of_status():
    """status 로만 필터하면(== BAND_EXCEEDED) 최대 언더웨이트(NOT_HELD)를 통째로 놓친다."""
    rows = _drift(
        _target_set(_target("005930", 0.08), _target("000660", 0.06)),
        {"005930": 90.0, "035720": 30.0},          # 000660 = 목표만 있고 보유 0
    )

    in_band = rows["005930"]
    assert in_band.status == pl.DRIFT_IN_BAND and in_band.exceeds_band is False

    not_held = rows["000660"]
    assert not_held.status == pl.DRIFT_NOT_HELD
    assert not_held.drift_pp == pytest.approx(-6.0) and not_held.exceeds_band is True

    untargeted = rows["035720"]
    assert untargeted.status == pl.DRIFT_UNTARGETED
    assert untargeted.band_pp == 0.0 and untargeted.exceeds_band is True

    # 적립 루프가 실제로 쓰는 필터 = exceeds_band(status 3종이 전부 섞여 있어도 놓치지 않는다).
    assert {r.symbol for r in rows.values() if r.exceeds_band} == {"000660", "035720"}


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. 저널 ↔ 스냅샷 정합 센서 (KP-3a — 판정만·값 수정 0)
# ══════════════════════════════════════════════════════════════════════════════════════

def _add_event(symbol: str, weight: float, *, revision: int, mode: str = _MODE):
    return pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_ADD, symbol=symbol, mode=mode, revision=revision, asof_utc=_ASOF,
        reason_codes=("core_accumulation",), weight_after_frac=weight, admission=_admission(),
    )


def _remove_event(symbol: str, *, revision: int, before: float):
    return pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_REMOVE, symbol=symbol, mode=_MODE, revision=revision, asof_utc=_ASOF,
        reason_codes=("thesis_invalidated",), weight_before_frac=before, weight_after_frac=0.0,
    )


def _retarget_event(symbol: str, *, revision: int, before: float, after: float):
    return pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_RETARGET, symbol=symbol, mode=_MODE, revision=revision,
        asof_utc=_ASOF, reason_codes=("core_accumulation",),
        weight_before_frac=before, weight_after_frac=after, admission=_admission(),
    )


def _reconcile(target_set, *events, revision: int | None = None, log=None):
    """스냅샷(또는 None=미설정) + 사건들 → 정합 판정. 파일 IO 없이 계약 타입만 조립한다."""
    read = (
        pl.TargetSetRead(status=pl.LEDGER_MISSING, path=Path("portfolio_targets.json"))
        if target_set is None else
        pl.TargetSetRead(
            status=pl.LEDGER_PRESENT, path=Path("portfolio_targets.json"), target_set=target_set,
        )
    )
    return pl.reconcile_targets_with_journal(
        read, log if log is not None else pl.PortfolioEventLog(events=tuple(events))
    )


def test_no_targets_and_no_events_is_a_match_not_a_gap():
    """아직 아무것도 안 한 정상 초기 상태 — 이것을 GAP 으로 울리면 센서가 매일 거짓말을 한다."""
    out = _reconcile(None)

    assert out.status == pl.TARGETS_RECONCILE_MATCH and out.note is None
    assert out.targets_status == pl.LEDGER_MISSING
    assert out.diverged is False


def test_a_replayed_journal_that_matches_the_snapshot_is_a_match():
    target_set = _target_set(_target("005930", 0.04), _target("000660", 0.06), revision=3)
    out = _reconcile(
        target_set,
        _add_event("005930", 0.04, revision=1),
        _add_event("035720", 0.05, revision=2),
        _remove_event("035720", revision=3, before=0.05),
        _add_event("000660", 0.06, revision=3),
    )

    assert out.status == pl.TARGETS_RECONCILE_MATCH and out.note is None
    assert out.replayed_symbol_count == 2 and out.event_count == 4
    assert out.snapshot_revision == 3 and out.journal_max_revision == 3


def test_a_snapshot_behind_the_journal_revision_is_a_gap():
    """사건은 났는데 스냅샷이 안 갱신됐다 = KP-2a 유형(파생 투영이 조용히 뒤처진다)."""
    target_set = _target_set(_target("005930", 0.04), revision=1)
    out = _reconcile(
        target_set,
        _add_event("005930", 0.04, revision=1),
        _retarget_event("005930", revision=2, before=0.04, after=0.06),
    )

    assert out.status == pl.TARGETS_RECONCILE_GAP
    assert out.snapshot_revision == 1 and out.journal_max_revision == 2
    assert "따라오지 않았다" in out.note
    # 비중 불일치도 같은 판정 안에서 열거된다(심볼은 맞는데 숫자가 다른 층).
    assert out.weight_mismatches == (("005930", 0.06, 0.04),)


def test_an_added_target_absent_from_the_snapshot_is_a_gap():
    out = _reconcile(
        _target_set(_target("005930", 0.04), revision=2),
        _add_event("005930", 0.04, revision=1),
        _add_event("000660", 0.04, revision=2),
    )

    assert out.status == pl.TARGETS_RECONCILE_GAP
    assert out.missing_from_snapshot == ("000660",) and out.unexpected_in_snapshot == ()
    assert "000660" in out.note


def test_a_snapshot_target_with_no_admission_history_is_a_gap():
    out = _reconcile(
        _target_set(_target("005930", 0.04), _target("000660", 0.04), revision=1),
        _add_event("005930", 0.04, revision=1),
    )

    assert out.status == pl.TARGETS_RECONCILE_GAP
    assert out.unexpected_in_snapshot == ("000660",) and out.missing_from_snapshot == ()


def test_targets_without_any_journal_history_are_a_gap_not_a_match():
    """저널이 SSOT 인데 비어 있고 스냅샷에만 목표가 있다 = 저널 유실 또는 사건 없는 쓰기."""
    out = _reconcile(_target_set(_target("005930", 0.04), revision=1))

    assert out.status == pl.TARGETS_RECONCILE_GAP
    assert out.unexpected_in_snapshot == ("005930",)


def test_a_journal_with_targets_but_no_snapshot_file_is_a_gap():
    """목표 MISSING + 편입 사건 존재 = 스냅샷이 사라졌거나 한 번도 안 쓰였다(정상 초기 아님)."""
    out = _reconcile(None, _add_event("005930", 0.04, revision=1))

    assert out.status == pl.TARGETS_RECONCILE_GAP
    assert out.targets_status == pl.LEDGER_MISSING
    assert out.missing_from_snapshot == ("005930",)
    assert out.snapshot_revision is None and out.journal_max_revision == 1


def test_a_removed_target_still_in_the_snapshot_is_a_gap():
    out = _reconcile(
        _target_set(_target("005930", 0.04), revision=2),
        _add_event("005930", 0.04, revision=1),
        _remove_event("005930", revision=2, before=0.04),
    )

    assert out.status == pl.TARGETS_RECONCILE_GAP
    assert out.unexpected_in_snapshot == ("005930",) and out.replayed_symbol_count == 0


def test_a_rebalance_record_does_not_change_the_replayed_target_set():
    """REBALANCE_RECORD 의 before/after 는 **보유 비중**이다 — 목표에 섞으면 밴드 복귀가 목표 상향이 된다."""
    out = _reconcile(
        _target_set(_target("005930", 0.04), revision=2),
        _add_event("005930", 0.04, revision=1),
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_REBALANCE_RECORD, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, weight_before_frac=0.09, weight_after_frac=0.05,
        ),
    )

    assert out.status == pl.TARGETS_RECONCILE_MATCH
    assert out.weight_mismatches == () and out.replayed_symbol_count == 1


def test_journal_history_contradictions_are_enumerated_as_a_gap():
    """ADD 이력 없는 RETARGET = 저널 자체가 모순 — 재생을 멈추지도, 조용히 넘기지도 않는다."""
    out = _reconcile(
        _target_set(_target("005930", 0.06), revision=1),
        _retarget_event("005930", revision=1, before=0.04, after=0.06),
    )

    assert out.status == pl.TARGETS_RECONCILE_GAP
    assert len(out.journal_anomalies) == 1
    assert "TARGET_ADD 이력 없이" in out.journal_anomalies[0]
    # 재생은 계속되므로 비중 자체는 반영된다(모순만 별도로 열거).
    assert out.missing_from_snapshot == () and out.weight_mismatches == ()


def test_a_broken_journal_is_unknown_never_a_match():
    out = _reconcile(
        _target_set(_target("005930", 0.04), revision=1),
        log=pl.PortfolioEventLog(error="포트폴리오 원장 저널 3 줄 JSON 손상"),
    )

    assert out.status == pl.TARGETS_RECONCILE_UNKNOWN
    assert "JSON 손상" in out.note


def test_malformed_or_truncated_journal_lines_suspend_the_verdict():
    """못 읽은 사건을 없는 것으로 세면 '스냅샷에만 있다'는 거짓 GAP 이 난다 — 판정 보류."""
    out = _reconcile(
        _target_set(_target("005930", 0.04), revision=1),
        log=pl.PortfolioEventLog(
            events=(_add_event("005930", 0.04, revision=1),), malformed=1,
        ),
    )

    assert out.status == pl.TARGETS_RECONCILE_UNKNOWN
    assert "판독 불가 줄 1건" in out.note


def test_events_from_another_partition_suspend_the_verdict():
    out = _reconcile(
        _target_set(_target("005930", 0.04), revision=1),
        log=pl.PortfolioEventLog(
            events=(_add_event("005930", 0.04, revision=1),), mode_mismatch=2,
        ),
    )

    assert out.status == pl.TARGETS_RECONCILE_UNKNOWN
    assert "다른 파티션 사건 2건" in out.note


def test_a_foreign_mode_event_in_the_log_is_a_wiring_bug_not_a_gap():
    """호출자가 서로 다른 파티션의 스냅샷·저널을 붙였다 — GAP 으로 울리면 원장을 의심하게 된다."""
    out = _reconcile(
        _target_set(_target("005930", 0.04), revision=1),
        _add_event("005930", 0.04, revision=1, mode="live"),
    )

    assert out.status == pl.TARGETS_RECONCILE_UNKNOWN
    assert "배선 확인" in out.note


def test_an_unreadable_snapshot_is_unknown_not_a_gap(tmp_path):
    read = pl.TargetSetRead(
        status=pl.LEDGER_UNREADABLE, path=tmp_path / "portfolio_targets.json",
        error="포트폴리오 목표 원장 손상/판독 불가.",
    )
    out = pl.reconcile_targets_with_journal(
        read, pl.PortfolioEventLog(events=(_add_event("005930", 0.04, revision=1),))
    )

    assert out.status == pl.TARGETS_RECONCILE_UNKNOWN
    assert "손상" in out.note and out.targets_status == pl.LEDGER_UNREADABLE


def test_the_sensor_reads_the_real_files_end_to_end(tmp_path):
    """파일에 실제로 쓰인 원장 두 개를 그대로 대조한다(계약 타입 조립이 아니라 producer→consumer)."""
    target_set = _target_set(_target("005930", 0.04), revision=1)
    pl.save_target_set(target_set, ledger_dir=tmp_path)
    pl.append_ledger_event(_add_event("005930", 0.04, revision=1), ledger_dir=tmp_path)

    out = pl.reconcile_targets_with_journal(
        pl.load_target_set(mode=_MODE, ledger_dir=tmp_path),
        pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path),
    )
    assert out.status == pl.TARGETS_RECONCILE_MATCH

    # 저널만 더 나아간 상태(스냅샷 미갱신) = 실제 결함 형태 그대로 재현.
    pl.append_ledger_event(_add_event("000660", 0.04, revision=2), ledger_dir=tmp_path)
    out2 = pl.reconcile_targets_with_journal(
        pl.load_target_set(mode=_MODE, ledger_dir=tmp_path),
        pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path),
    )
    assert out2.status == pl.TARGETS_RECONCILE_GAP
    assert out2.missing_from_snapshot == ("000660",)
    payload = out2.to_dict()
    assert payload["missing_from_snapshot"] == ["000660"] and payload["status"] == "GAP"


def test_the_sensor_never_touches_either_ledger(tmp_path):
    """센서는 판정이지 수정이 아니다 — 두 파일의 바이트가 그대로여야 한다."""
    pl.save_target_set(_target_set(_target("005930", 0.04), revision=1), ledger_dir=tmp_path)
    pl.append_ledger_event(_add_event("000660", 0.04, revision=2), ledger_dir=tmp_path)
    targets_path = portfolio_targets_path(tmp_path, mode=_MODE)
    events_path = portfolio_events_path(tmp_path, mode=_MODE)
    before = (targets_path.read_bytes(), events_path.read_bytes())

    pl.reconcile_targets_with_journal(
        pl.load_target_set(mode=_MODE, ledger_dir=tmp_path),
        pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path),
    )

    assert (targets_path.read_bytes(), events_path.read_bytes()) == before


def test_the_sensor_rejects_inputs_that_are_not_contract_reads():
    with pytest.raises(pl.PortfolioLedgerError, match="TargetSetRead"):
        pl.reconcile_targets_with_journal({"status": "PRESENT"}, pl.PortfolioEventLog())
    with pytest.raises(pl.PortfolioLedgerError, match="PortfolioEventLog"):
        pl.reconcile_targets_with_journal(
            pl.TargetSetRead(status=pl.LEDGER_MISSING, path=Path("x")), []
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 8. 저널 → 스냅샷 재구성 (KP-3b — 부분 커밋 자가 치유의 순수 함수)
# ══════════════════════════════════════════════════════════════════════════════════════
# 센서(§7)가 "어긋났다"를 판정한다면 이 함수는 그것을 **복원**한다. 복원이 없으면 크래시 창에서
# 같은 종목의 재요청이 중복 ADD 를 만든다(빈 스냅샷을 보고 "없는 종목"으로 통과).

def _rebuild_add(symbol: str, weight: float, *, revision: int, sleeve: str = "CORE",
                 asof: str = _ASOF, reasons=("core_accumulation",)):
    return pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_ADD, symbol=symbol, mode=_MODE, revision=revision, asof_utc=asof,
        reason_codes=tuple(reasons), weight_after_frac=weight, admission=_admission(),
        sleeve=sleeve,
    )


def test_a_journal_rebuilds_the_snapshot_it_lost():
    events = (
        _rebuild_add("005930", 0.04, revision=1),
        _rebuild_add("000660", 0.06, revision=2),
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_REMOVE, symbol="005930", mode=_MODE, revision=3, asof_utc=_ASOF,
            reason_codes=("thesis_invalidated",), weight_before_frac=0.04, weight_after_frac=0.0,
        ),
    )

    rebuilt = pl.rebuild_target_set_from_journal(events, mode=_MODE)

    assert rebuilt.revision == 3 and rebuilt.mode == _MODE
    assert sorted(rebuilt.by_symbol()) == ["000660"]
    target = rebuilt.by_symbol()["000660"]
    assert target.target_weight_frac == 0.06 and target.sleeve == "CORE"
    assert target.admission.analysis_revision == "rev-2026-08-03T01:00:00Z"
    # 편입일은 사건 시각의 KR 달력일 — 원래 편입 때 쓴 값과 **같은 산식**이지 추측이 아니다.
    assert target.added_date == market_trading_date("KR", datetime.fromisoformat(_ASOF))


def test_rebuild_applies_retargets_and_ignores_rebalance_records():
    events = (
        _rebuild_add("005930", 0.04, revision=1),
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=("quality_composite",),
            weight_before_frac=0.04, weight_after_frac=0.07, admission=_admission(),
        ),
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_REBALANCE_RECORD, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, weight_before_frac=0.09, weight_after_frac=0.07,
        ),
    )

    rebuilt = pl.rebuild_target_set_from_journal(events, mode=_MODE)

    # 리밸런스 기록의 before/after 는 **보유** 비중이라 목표를 바꾸지 않는다(0.07 유지).
    assert rebuilt.by_symbol()["005930"].target_weight_frac == 0.07


def test_rebuild_refuses_to_guess_a_missing_sleeve():
    """구 사건(sleeve 없음)은 자본 버킷을 알 수 없다 — 추측하면 satellite 상한 검증이 통째로 어긋난다."""
    legacy = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_ADD, symbol="005930", mode=_MODE, revision=1, asof_utc=_ASOF,
        reason_codes=("core_accumulation",), weight_after_frac=0.04, admission=_admission(),
    )

    with pytest.raises(pl.PortfolioLedgerError, match="sleeve"):
        pl.rebuild_target_set_from_journal((legacy,), mode=_MODE)


@pytest.mark.parametrize("events,match", [
    ((), "재구성할 사건이 없다"),
    (
        (
            pl.PortfolioLedgerEvent(
                kind=pl.EVENT_TARGET_REMOVE, symbol="005930", mode=_MODE, revision=1,
                asof_utc=_ASOF, reason_codes=("data_integrity",), weight_after_frac=0.0,
            ),
        ),
        "목표가 없는데 TARGET_REMOVE",
    ),
])
def test_rebuild_is_fail_loud_on_an_incoherent_journal(events, match):
    with pytest.raises(pl.PortfolioLedgerError, match=match):
        pl.rebuild_target_set_from_journal(events, mode=_MODE)


def test_rebuild_rejects_a_duplicate_add_instead_of_silently_keeping_one():
    events = (_rebuild_add("005930", 0.04, revision=1), _rebuild_add("005930", 0.05, revision=2))

    with pytest.raises(pl.PortfolioLedgerError, match="다시 기록됐다"):
        pl.rebuild_target_set_from_journal(events, mode=_MODE)


def test_rebuild_refuses_to_merge_two_partitions():
    live = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_ADD, symbol="000660", mode="live", revision=1, asof_utc=_ASOF,
        reason_codes=("core_accumulation",), weight_after_frac=0.04, admission=_admission(),
        sleeve="CORE",
    )

    with pytest.raises(pl.PortfolioLedgerError, match="다른 파티션"):
        pl.rebuild_target_set_from_journal((_rebuild_add("005930", 0.04, revision=1), live), mode=_MODE)


def test_rebuilt_set_still_obeys_the_set_invariants():
    """저널이 캡을 깨는 상태를 담고 있으면 재구성도 실패해야 한다 — 복원이 계약 우회 경로가 되면 안 된다."""
    events = tuple(
        _rebuild_add(f"{index:06d}", 0.04, revision=index) for index in range(1, 27)
    )

    with pytest.raises(pl.PortfolioLedgerError, match="총합"):
        pl.rebuild_target_set_from_journal(events, mode=_MODE)


def test_the_add_event_carries_the_sleeve_so_the_journal_is_self_sufficient():
    """저널이 SSOT 인데 그것만으로 투영을 못 만들면 부분 커밋을 손으로만 고칠 수 있다."""
    event = _rebuild_add("005930", 0.04, revision=1, sleeve="DAY", reasons=("satellite_tactical",))

    assert event.to_dict()["sleeve"] == "DAY"
    assert pl.PortfolioLedgerEvent.from_dict(event.to_dict()) == event
    with pytest.raises(pl.PortfolioLedgerError, match=r"event\.sleeve"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_ADD, symbol="005930", mode=_MODE, revision=1, asof_utc=_ASOF,
            reason_codes=("core_accumulation",), weight_after_frac=0.04, admission=_admission(),
            sleeve="GROWTH",
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# KP-3d — 2-writer 방어(advisory flock)
# ══════════════════════════════════════════════════════════════════════════════════════
# 이 저널에는 이제 두 프로세스가 쓴다: 데스크 워커(TARGET_ADD/REMOVE)와 러너 core 집행기
# (REBALANCE_RECORD). 겹친 append 가 한 줄을 반으로 가르면 load_ledger_events 가 "파일 중간 손상"으로
# 전량 신뢰 불가를 내고 편입·집행이 함께 멈춘다.

def test_concurrent_appends_never_interleave_a_line(tmp_path):
    """두 스레드가 동시에 append 해도 모든 줄이 온전한 JSON 이다(줄 유실·혼선 0)."""
    import threading

    total = 60

    def _writer(prefix: str) -> None:
        for index in range(total):
            pl.append_ledger_event(
                pl.PortfolioLedgerEvent(
                    kind=pl.EVENT_REBALANCE_RECORD,
                    symbol=f"{prefix}{index:04d}",
                    mode=_MODE, revision=1, asof_utc=_ASOF,
                    weight_before_frac=0.01, weight_after_frac=0.02,
                    note="x" * 400,          # 줄을 길게 만들어 부분 write 창을 넓힌다
                ),
                ledger_dir=tmp_path,
            )

    threads = [threading.Thread(target=_writer, args=(p,)) for p in ("A", "B")]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()

    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert log.error is None, log.error
    assert log.malformed == 0 and log.mode_mismatch == 0
    assert len(log.events) == total * 2
    assert len({e.symbol for e in log.events}) == total * 2


def test_append_still_works_when_the_lock_cannot_be_taken(tmp_path, monkeypatch):
    """락을 못 걸어도 **사실은 기록한다** — 락은 손상 확률 축소 장치이지 계약의 전제가 아니다."""
    def _no_lock(*_args, **_kwargs):
        raise OSError("flock unsupported on this filesystem")

    monkeypatch.setattr(pl, "try_lock_exclusive", _no_lock, raising=True)
    pl.append_ledger_event(
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_REBALANCE_RECORD, symbol="005930", mode=_MODE, revision=1,
            asof_utc=_ASOF, weight_before_frac=0.01, weight_after_frac=0.02,
        ),
        ledger_dir=tmp_path,
    )
    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert [e.symbol for e in log.events] == ["005930"]


# ══════════════════════════════════════════════════════════════════════════════════════
# KP-3d 검수 수리 — RETARGET after=0 봉쇄 · 센서 강화 · 밴드 epsilon
# ══════════════════════════════════════════════════════════════════════════════════════

def test_retarget_to_zero_is_refused_because_replay_could_not_rebuild(tmp_path):
    """RETARGET after=0 은 계약이 거부한다 — 허용하면 저널 replay 로 스냅샷을 복원할 수 없다.

    ``_replay_target_weights`` 는 RETARGET 을 "비중 갱신"으로만 보므로 0 이 그대로 남고, 그 값으로
    ``PortfolioTarget`` 을 만들면 ``target_weight_frac > 0`` 계약이 거부해 재구성이 영구 불능이 된다.
    """
    with pytest.raises(pl.PortfolioLedgerError, match="TARGET_REMOVE"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=("thesis_invalidated",),
            weight_before_frac=0.04, weight_after_frac=0.0,
        )


def test_retarget_epsilon_change_is_not_an_event(tmp_path):
    """무변화 판정은 합계 검증과 **같은 허용오차** — float 잡음이 사건이 되지 않는다."""
    with pytest.raises(pl.PortfolioLedgerError, match="사건이 아니다"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=("core_accumulation",),
            weight_before_frac=0.04, weight_after_frac=0.04 + 1e-12,
            admission=_admission(),
        )


def _kp3d_add_event(symbol: str, weight: float, *, revision: int, sleeve: str = "CORE",
               admission=None):
    return pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_ADD, symbol=symbol, mode=_MODE, revision=revision,
        asof_utc=_ASOF, reason_codes=("core_accumulation",), weight_after_frac=weight,
        admission=admission or _admission(), sleeve=sleeve,
    )


def _kp3d_read(target_set):
    return pl.TargetSetRead(status=pl.LEDGER_PRESENT, path=Path("x"), target_set=target_set)


def test_reconcile_flags_a_snapshot_revision_ahead_of_the_journal():
    """스냅샷 revision 이 저널보다 **앞서면** GAP — 사건 없이 목표가 바뀐 것이라 복원 불가다."""
    log = pl.PortfolioEventLog(events=(_kp3d_add_event("005930", 0.04, revision=1),))
    ahead = pl.PortfolioTargetSet(
        revision=9, asof_utc=_ASOF, mode=_MODE, targets=(_target("005930", 0.04),)
    )
    verdict = pl.reconcile_targets_with_journal(_kp3d_read(ahead), log)
    assert verdict.status == pl.TARGETS_RECONCILE_GAP
    assert "복원 불가" in (verdict.note or "")


def test_reconcile_flags_a_sleeve_or_admission_mismatch():
    """비중만 같고 sleeve·근거가 다른 스냅샷은 MATCH 가 아니다(자본 버킷·근거가 바뀐 상태)."""
    log = pl.PortfolioEventLog(events=(_kp3d_add_event("005930", 0.04, revision=1, sleeve="CORE"),))
    swapped = pl.PortfolioTargetSet(
        revision=1, asof_utc=_ASOF, mode=_MODE,
        targets=(_target("005930", 0.04, sleeve="SWING"),),
    )
    verdict = pl.reconcile_targets_with_journal(_kp3d_read(swapped), log)
    assert verdict.status == pl.TARGETS_RECONCILE_GAP
    assert any("sleeve" in item for item in verdict.journal_anomalies)

    other_admission = pl.PortfolioAdmission(
        source="COMPANY_ANALYSIS", asof_utc=_ASOF, analysis_revision="rev-other",
    )
    log2 = pl.PortfolioEventLog(events=(
        _kp3d_add_event("005930", 0.04, revision=1, admission=other_admission),
    ))
    verdict2 = pl.reconcile_targets_with_journal(
        _kp3d_read(pl.PortfolioTargetSet(
            revision=1, asof_utc=_ASOF, mode=_MODE, targets=(_target("005930", 0.04),)
        )),
        log2,
    )
    assert verdict2.status == pl.TARGETS_RECONCILE_GAP
    assert any("편입근거" in item for item in verdict2.journal_anomalies)


def test_reconcile_still_matches_a_healthy_pair():
    """정상 상태(저널 = 스냅샷)는 그대로 MATCH — 강화가 거짓 GAP 을 만들지 않는다."""
    log = pl.PortfolioEventLog(events=(_kp3d_add_event("005930", 0.04, revision=1),))
    healthy = pl.PortfolioTargetSet(
        revision=1, asof_utc=_ASOF, mode=_MODE, targets=(_target("005930", 0.04),)
    )
    assert pl.reconcile_targets_with_journal(_kp3d_read(healthy), log).status == (
        pl.TARGETS_RECONCILE_MATCH
    )


def test_drift_band_boundary_is_not_an_exceedance():
    """정확히 경계 = 이탈 아님(밴드는 닫힌 구간) — float 잡음으로 매일 깜빡이지 않는다."""
    equity = 20_000_000.0
    target = pl.PortfolioTargetSet(
        revision=1, asof_utc=_ASOF, mode=_MODE, targets=(_target("005930", 0.04),)
    )
    # 밴드 = min(5%p, 4% × 25%) = 1%p → 보유 3% 가 정확히 경계.
    rows = pl.compute_drift(target, {"005930": equity * 0.03}, equity)
    assert rows[0].drift_pp == pytest.approx(-1.0)
    assert rows[0].exceeds_band is False
    # 경계를 의미 있게 넘으면 그대로 잡힌다.
    rows2 = pl.compute_drift(target, {"005930": equity * 0.029}, equity)
    assert rows2[0].exceeds_band is True


# ══════════════════════════════════════════════════════════════════════════════════════
# 11. KP-5a 퇴출 계획(ExitThesis) — 계획된 익절이 성립하는 유일한 근거
# ══════════════════════════════════════════════════════════════════════════════════════

def _thesis(**over) -> pl.ExitThesis:
    base = {
        "target_price_krw": 92000.0,
        "target_action": pl.EXIT_ACTION_TRIM_TO_HALF,
        "thesis_note": "HBM 증설 사이클 초입",
        "invalidation_note": "HBM 수주 취소",
        "review_horizon_days": pl.DEFAULT_REVIEW_HORIZON_DAYS,
    }
    base.update(over)
    return pl.ExitThesis(**base)


def _thesis_add_event(symbol="005930", weight=0.04, *, revision=1, thesis=None):
    return pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_ADD, symbol=symbol, mode=_MODE, revision=revision,
        asof_utc=_ASOF, reason_codes=("core_accumulation",), weight_after_frac=weight,
        admission=_admission(), sleeve="CORE",
        exit_thesis=_thesis() if thesis is None else thesis,
    )


@pytest.mark.parametrize("bad", [
    {"target_price_krw": 0},                      # 0 은 가격이 아니다
    {"target_price_krw": -1},
    {"target_price_krw": float("nan")},
    {"target_price_krw": "92000"},                # 문자열 금액
    {"target_action": "SELL_HALF"},               # 어휘 밖
    {"thesis_note": "   "},                       # 근거 없는 계획은 계획이 아니다
    {"invalidation_note": ""},                    # 무효화 조건 없음
    {"thesis_note": "가" * (pl.MAX_THESIS_NOTE_CHARS + 1)},
    {"review_horizon_days": 0},
    {"review_horizon_days": -5},
    {"review_horizon_days": True},                # bool 은 정수가 아니다
    {"review_horizon_days": 1.5},
    {"review_horizon_days": pl.MAX_REVIEW_HORIZON_DAYS + 1},
])
def test_an_exit_thesis_rejects_values_that_cannot_be_a_plan(bad):
    with pytest.raises(pl.PortfolioLedgerError):
        _thesis(**bad)


def test_an_exit_thesis_round_trips_and_allows_no_horizon():
    plan = _thesis()
    assert pl.ExitThesis.from_dict(plan.to_dict()) == plan
    open_ended = _thesis(review_horizon_days=None)
    assert pl.ExitThesis.from_dict(open_ended.to_dict()) == open_ended
    assert open_ended.review_horizon_days is None       # 기한 없음을 지어내지 않는다
    with pytest.raises(pl.PortfolioLedgerError, match="unknown fields"):
        pl.ExitThesis.from_dict({**plan.to_dict(), "stop_price_krw": 70000})


def test_the_default_exit_action_is_a_trim_not_a_full_exit():
    """목표가 도달을 곧 전량 청산으로 두면 §KP ③ 승자 강제매도 금지와 부딪힌다."""
    assert pl.DEFAULT_EXIT_ACTION == pl.EXIT_ACTION_TRIM_TO_HALF
    assert pl.DEFAULT_EXIT_ACTION in pl.EXIT_THESIS_ACTIONS


def test_a_planned_take_profit_is_a_removal_reason_and_not_a_forbidden_input():
    """계획된 익절(thesis_target_reached)은 '가격이 올라서 판다'와 다른 축이다."""
    assert "thesis_target_reached" in pl.REMOVE_REASONS
    assert "thesis_target_reached" not in pl.FORBIDDEN_REMOVE_INPUTS
    assert not (pl.REMOVE_REASONS & pl.FORBIDDEN_REMOVE_INPUTS)
    event = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_REMOVE, symbol="005930", mode=_MODE, revision=2,
        asof_utc=_ASOF, reason_codes=("thesis_target_reached",), weight_after_frac=0.0,
    )
    assert event.reason_codes == ("thesis_target_reached",)
    # 즉석 수익률 입력은 여전히 전용 사유로 막힌다.
    with pytest.raises(pl.PortfolioLedgerError, match="하드 차단"):
        pl.PortfolioLedgerEvent(
            kind=pl.EVENT_TARGET_REMOVE, symbol="005930", mode=_MODE, revision=2,
            asof_utc=_ASOF, reason_codes=("pnl_rank",), weight_after_frac=0.0,
        )


def test_a_target_carries_its_plan_through_json_and_old_targets_stay_readable():
    """계획은 왕복하고, 계획 없는 구 목표(None)는 계약이 그대로 읽는다(경로가 의무화를 맡는다)."""
    planned = pl.PortfolioTarget(
        symbol="005930", sleeve="CORE", target_weight_frac=0.04, admission=_admission(),
        added_date="2026-08-05", reason_codes=("core_accumulation",), exit_thesis=_thesis(),
    )
    assert pl.PortfolioTarget.from_dict(planned.to_dict()) == planned
    assert planned.to_dict()["exit_thesis"]["target_action"] == pl.EXIT_ACTION_TRIM_TO_HALF

    legacy_payload = {k: v for k, v in planned.to_dict().items() if k != "exit_thesis"}
    legacy = pl.PortfolioTarget.from_dict(legacy_payload)
    assert legacy.exit_thesis is None
    # 키가 명시적으로 None 이어도 같은 뜻이다(키를 지워 "판독에서 빠진 것"과 섞지 않는다).
    assert pl.PortfolioTarget.from_dict({**legacy_payload, "exit_thesis": None}) == legacy

    with pytest.raises(pl.PortfolioLedgerError, match="ExitThesis"):
        pl.PortfolioTarget(
            symbol="005930", sleeve="CORE", target_weight_frac=0.04, admission=_admission(),
            added_date="2026-08-05", reason_codes=("core_accumulation",),
            exit_thesis={"target_price_krw": 92000},        # dict 를 그대로 실을 수 없다
        )


@pytest.mark.parametrize("kind", [pl.EVENT_TARGET_REMOVE, pl.EVENT_REBALANCE_RECORD])
def test_a_plan_cannot_be_attached_to_a_removal_or_a_rebalance_record(kind):
    """제거는 계획의 종료이고 밴드 복귀는 계획과 무관하다 — 거기 계획을 실으면 replay 가 꼬인다."""
    kwargs = {
        "kind": kind, "symbol": "005930", "mode": _MODE, "revision": 2, "asof_utc": _ASOF,
        "exit_thesis": _thesis(),
    }
    if kind == pl.EVENT_TARGET_REMOVE:
        kwargs |= {"reason_codes": ("thesis_target_reached",), "weight_after_frac": 0.0}
    else:
        kwargs |= {"weight_before_frac": 0.06, "weight_after_frac": 0.05}
    with pytest.raises(pl.PortfolioLedgerError, match="exit_thesis"):
        pl.PortfolioLedgerEvent(**kwargs)


def test_an_add_event_round_trips_its_plan_through_the_journal(tmp_path):
    event = _thesis_add_event()
    pl.append_ledger_event(event, ledger_dir=tmp_path)
    log = pl.load_ledger_events(mode=_MODE, ledger_dir=tmp_path)
    assert log.events[0].exit_thesis == _thesis()
    assert log.malformed == 0 and log.error is None


def test_rebuilding_from_the_journal_preserves_the_plan():
    """크래시 자가치유(스냅샷 유실 → 저널 재생)가 계획을 잃으면 익절 근거가 사라진다."""
    rebuilt = pl.rebuild_target_set_from_journal((_thesis_add_event(),), mode=_MODE)
    assert rebuilt.targets[0].exit_thesis == _thesis()

    # 구 사건(계획 없음)은 계획 없는 목표로 복원된다 — 추측하지 않는다.
    legacy = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_ADD, symbol="000660", mode=_MODE, revision=1, asof_utc=_ASOF,
        reason_codes=("core_accumulation",), weight_after_frac=0.04,
        admission=_admission(), sleeve="CORE",
    )
    assert pl.rebuild_target_set_from_journal((legacy,), mode=_MODE).targets[0].exit_thesis is None


def test_a_retarget_keeps_the_plan_unless_the_event_carries_a_new_one():
    """비중만 바꾸는 재목표가 편입 때 서명한 계획을 지우면 안 된다."""
    weight_only = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2, asof_utc=_ASOF,
        reason_codes=("fundamental_deterioration",),
        weight_before_frac=0.04, weight_after_frac=0.02,
    )
    kept = pl.rebuild_target_set_from_journal((_thesis_add_event(), weight_only), mode=_MODE)
    assert kept.targets[0].exit_thesis == _thesis()
    assert kept.targets[0].target_weight_frac == 0.02

    updated_plan = _thesis(target_price_krw=110000.0, target_action=pl.EXIT_ACTION_FULL_EXIT)
    with_plan = pl.PortfolioLedgerEvent(
        kind=pl.EVENT_TARGET_RETARGET, symbol="005930", mode=_MODE, revision=2, asof_utc=_ASOF,
        reason_codes=("quality_composite",), admission=_admission(),
        weight_before_frac=0.04, weight_after_frac=0.06, exit_thesis=updated_plan,
    )
    replaced = pl.rebuild_target_set_from_journal((_thesis_add_event(), with_plan), mode=_MODE)
    assert replaced.targets[0].exit_thesis == updated_plan


def test_the_reconcile_sensor_catches_a_snapshot_that_dropped_the_plan():
    """스냅샷이 계획을 잃은 상태를 MATCH 로 넘기면 '왜 팔았나'를 되짚을 수 없다."""
    log = pl.PortfolioEventLog(events=(_thesis_add_event(),))
    without_plan = pl.PortfolioTargetSet(
        revision=1, asof_utc=_ASOF, mode=_MODE, targets=(_target("005930", 0.04),)
    )
    verdict = pl.reconcile_targets_with_journal(_kp3d_read(without_plan), log)
    assert verdict.status == pl.TARGETS_RECONCILE_GAP
    assert any("퇴출계획" in item for item in verdict.journal_anomalies)

    with_plan = pl.PortfolioTargetSet(
        revision=1, asof_utc=_ASOF, mode=_MODE,
        targets=(pl.PortfolioTarget(
            symbol="005930", sleeve="CORE", target_weight_frac=0.04, admission=_admission(),
            added_date="2026-08-03", reason_codes=("core_accumulation",), exit_thesis=_thesis(),
        ),),
    )
    assert pl.reconcile_targets_with_journal(_kp3d_read(with_plan), log).status == (
        pl.TARGETS_RECONCILE_MATCH
    )


def test_a_plan_never_carries_pnl_or_cost_basis_fields():
    """계획의 목표가는 **미래 계획**이지 매도 시점의 평단·수익률 입력이 아니다(어간 스캔)."""
    stems = ("avg_entry", "entry_price", "cost_basis", "pnl", "profit", "loss",
             "unrealized", "realized", "return_pct", "price_vs_avg", "gain")
    offenders = sorted(
        name for name in pl.ExitThesis.__dataclass_fields__
        if any(stem in name.lower() for stem in stems)
    )
    assert not offenders, f"ExitThesis 에 매도 금지 입력이 있다: {offenders}"
