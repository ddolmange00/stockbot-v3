"""KP-3b 편입/재목표/제거 job 테스트 — 네트워크 0 · 전역 파일 미접촉(tmp_path 만).

잠그는 계약:
  · 매도 경로 **시그니처 lock**: 편입/재목표/제거 함수가 평단·pnl 순위·미실현손익을 인자로 받지
    않는다(계약의 라벨 차단이 못 막는 층 — KP-2b 검수 이연 ①의 해소 지점)
  · ADMIT·RETARGET 증액 provenance **실존 확인**: 저장된 CompanyAnalysis 가 없거나 revision 이
    다르면 거부(목표 상향도 리서치 재평가 위에서만)
  · RETARGET 방향 선언 ↔ 원장 실제 방향 **대조**: 화면이 본 비중이 그 사이 바뀌어 방향이 뒤집혔으면
    적용하지 않는다(감축 사유가 붙은 증액이 원장에 남지 않는다)
  · 원장 쓰기 순서 = **저널 append → 스냅샷 save**(중간 크래시는 GAP 으로 보이고 조용히 어긋나지 않는다)
  · 계약 위반(캡·중복·손상 원장)은 job 을 FAILED 로 남기고 **원장을 건드리지 않는다**
  · worker 가 실제로 이 드레인을 부른다(생산자→소비자 배선 — §3-O)
"""
from __future__ import annotations

import inspect
import json
from pathlib import Path
from types import SimpleNamespace

import pytest

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.portfolio import portfolio_admission_jobs as paj
from stockbot.portfolio.portfolio_admission_jobs import (
    PortfolioAdmissionJob,
    PortfolioAdmissionJobError,
    PortfolioAdmissionJobStatus,
    PortfolioAdmissionJobStore,
    PortfolioAdmissionKind,
    apply_portfolio_admission_job,
    drain_portfolio_admission_jobs,
    submit_portfolio_admission,
)
from stockbot.shared.contracts import portfolio_ledger as pl
from stockbot.shared.paths import (
    portfolio_admission_job_path,
    portfolio_events_path,
    portfolio_targets_path,
)
from tests.unit.test_company_analysis import _analysis

_MODE = "counterfactual"
_SYMBOL = "005930"
_REQUESTED_AT = "2026-08-04T01:00:00+00:00"


@pytest.fixture
def dirs(tmp_path) -> tuple[Path, Path, Path]:
    """(state, observe, ledger) — 실물 계층과 같은 분리(요청 마커·분석 산출·원장)."""
    return tmp_path / "state", tmp_path / "observe", tmp_path / "ledger"


def _save_analysis(observe: Path, *, revision: str | None = None, symbol: str | None = None):
    """저장된 CompanyAnalysis fixture. ``symbol`` 을 주면 identity·evidence 를 그 종목으로 바꾼다."""
    from dataclasses import replace

    analysis = _analysis()
    if revision is not None:
        analysis = replace(analysis, revision=revision)
    if symbol is not None:
        analysis = replace(
            analysis,
            identity=replace(analysis.identity, symbol=symbol),
            evidence=replace(analysis.evidence, symbol=symbol),
        )
    CompanyAnalysisStore(observe).save(analysis)
    return analysis


def _thesis(**over) -> pl.ExitThesis:
    """편입 계획 fixture(KP-5a). ADMIT 은 이것 없이는 요청 자체가 만들어지지 않는다."""
    base = {
        "target_price_krw": 92000.0,
        "target_action": pl.EXIT_ACTION_TRIM_TO_HALF,
        "thesis_note": "HBM 증설 사이클 초입 · 산업내 밸류 상위",
        "invalidation_note": "HBM 수주 취소 또는 분기 영업이익 2개 분기 연속 감소",
        "review_horizon_days": pl.DEFAULT_REVIEW_HORIZON_DAYS,
    }
    base.update(over)
    return pl.ExitThesis(**base)


def _admit(state: Path, **over):
    kwargs = {
        "kind": "ADMIT", "symbol": _SYMBOL, "actor": "desk", "mode": _MODE,
        "analysis_revision": _analysis().revision, "requested_at": _REQUESTED_AT,
        "exit_thesis": _thesis(),
    }
    kwargs.update(over)
    return submit_portfolio_admission(state, **kwargs)


def _remove(state: Path, **over):
    kwargs = {
        "kind": "REMOVE", "symbol": _SYMBOL, "actor": "desk", "mode": _MODE,
        "reason_codes": ("thesis_invalidated",), "requested_at": _REQUESTED_AT,
    }
    kwargs.update(over)
    return submit_portfolio_admission(state, **kwargs)


def _retarget_up(state: Path, **over):
    """증액 요청 = 분석 revision 동봉(사유는 job 층 기본값 = 편입과 같은 어휘)."""
    kwargs = {
        "kind": "RETARGET", "symbol": _SYMBOL, "actor": "desk", "mode": _MODE,
        "target_weight_frac": 0.06, "analysis_revision": _analysis().revision,
        "requested_at": _REQUESTED_AT,
    }
    kwargs.update(over)
    return submit_portfolio_admission(state, **kwargs)


def _retarget_down(state: Path, **over):
    """감축 요청 = 근거 없음 + REMOVE 어휘 사유(사유 없는 감축은 거부된다)."""
    kwargs = {
        "kind": "RETARGET", "symbol": _SYMBOL, "actor": "desk", "mode": _MODE,
        "target_weight_frac": 0.02, "reason_codes": ("fundamental_deterioration",),
        "requested_at": _REQUESTED_AT,
    }
    kwargs.update(over)
    return submit_portfolio_admission(state, **kwargs)


def _targets(ledger: Path):
    return pl.load_target_set(mode=_MODE, ledger_dir=ledger)


def _events(ledger: Path):
    return pl.load_ledger_events(mode=_MODE, ledger_dir=ledger)


def _seed_targets(ledger: Path, *weights: tuple[str, float], revision: int = 1) -> None:
    """기존 목표 상태를 심는다 — **저널 사건 + 스냅샷을 짝으로**.

    스냅샷만 심으면 실제 writer 가 만들 수 없는 상태가 된다(worker 는 언제나 저널 append → 스냅샷
    save 순서다). 그 상태는 정합 센서가 "저널 편입 이력이 없는 목표"로 GAP 을 내고, KP-3d 부터
    worker 가 그런 GAP 위에서는 적용을 거부한다(저널 밖 스냅샷에 새 revision 고착 방지). 그래서
    픽스처도 두 원장을 함께 심는다 — 테스트가 현실에 없는 상태를 검증하지 않게.
    """
    admission = pl.PortfolioAdmission(
        source="COMPANY_ANALYSIS", asof_utc="2026-08-03T01:00:00+00:00",
        analysis_revision="rev-seed",
    )
    for symbol, weight in weights:
        pl.append_ledger_event(
            pl.PortfolioLedgerEvent(
                kind=pl.EVENT_TARGET_ADD, symbol=symbol, mode=_MODE, revision=revision,
                asof_utc="2026-08-03T02:00:00+00:00", reason_codes=("core_accumulation",),
                weight_after_frac=weight, admission=admission, sleeve="CORE",
            ),
            ledger_dir=ledger,
        )
    pl.save_target_set(
        pl.PortfolioTargetSet(
            revision=revision, asof_utc="2026-08-03T02:00:00+00:00", mode=_MODE,
            targets=tuple(
                pl.PortfolioTarget(
                    symbol=symbol, sleeve="CORE", target_weight_frac=weight,
                    admission=admission, added_date="2026-08-03",
                    reason_codes=("core_accumulation",),
                )
                for symbol, weight in weights
            ),
        ),
        ledger_dir=ledger,
    )


_SEED_STAMP = "2026-08-03T02:00:00+00:00"


def _new_events(ledger: Path) -> tuple:
    """픽스처가 심은 사건을 뺀 **새로 기록된** 사건들.

    ``_seed_targets`` 가 저널+스냅샷을 짝으로 심으므로 "원장 무접촉" 단언은 이제 "새 사건 0" 이다
    (구 단언 ``events == ()`` 는 씨앗까지 세어 항상 실패한다).
    """
    return tuple(e for e in _events(ledger).events if e.asof_utc != _SEED_STAMP)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 🔴 매도 입력 하드 차단 (시그니처 lock — KP-2b 검수 이연 ①)
# ══════════════════════════════════════════════════════════════════════════════════════

# 매도 결정에 절대 들어오면 안 되는 인자 이름들(어간 매칭 — ``avg_entry_price`` 같은 변형도 잡는다).
_FORBIDDEN_PARAM_STEMS = (
    "avg_entry", "entry_price", "cost_basis", "pnl", "profit", "loss",
    "unrealized", "realized", "return_pct", "price_vs_avg", "gain",
)


@pytest.mark.parametrize("func", [
    submit_portfolio_admission,
    apply_portfolio_admission_job,
    drain_portfolio_admission_jobs,
    paj._apply_remove,
    paj._apply_retarget,     # 감축도 매도 결정이다 — 같은 잣대로 잠근다
])
def test_the_sell_path_signatures_cannot_take_pnl_or_cost_basis_inputs(func) -> None:
    """제거 경로 함수의 **시그니처**에 수익률·평단 계열 인자가 하나도 없다.

    원장 계약은 그 값들을 **사유 라벨**에서만 막는다고 스스로 명시한다(누군가 평단을 보고 판 뒤
    사유만 ``thesis_invalidated`` 로 적을 수 있다). 최종 집행은 "그 값을 애초에 받지 않는 시그니처"
    이고 이 테스트가 그것을 잠근다 — 기관 트레이더도 매도에서 연 -80bp 를 잃고 원인이 그
    현저성 휴리스틱이다(Akepanidtaworn, Journal of Finance 2023 [C]).
    """
    names = set(inspect.signature(func).parameters)
    offenders = sorted(
        name for name in names
        if any(stem in name.lower() for stem in _FORBIDDEN_PARAM_STEMS)
    )
    assert not offenders, f"{func.__name__} 시그니처에 매도 금지 입력이 있다: {offenders}"


def test_the_job_record_itself_carries_no_price_or_pnl_field() -> None:
    """job 레코드(영속 형상)에도 가격·손익 필드가 없다 — 시그니처만 막고 payload 로 흘리면 같다."""
    offenders = sorted(
        name for name in PortfolioAdmissionJob.__dataclass_fields__
        if any(stem in name.lower() for stem in _FORBIDDEN_PARAM_STEMS)
    )
    assert not offenders, f"job 레코드에 매도 금지 입력이 있다: {offenders}"


@pytest.mark.parametrize("forbidden", sorted(pl.FORBIDDEN_REMOVE_INPUTS))
def test_forbidden_sell_inputs_are_rejected_at_request_time_with_their_own_message(
    dirs, forbidden,
) -> None:
    """금지 입력은 **요청 즉시**(워커 적용 전) 전용 메시지로 거부된다 — unknown 과 섞이지 않는다."""
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError) as exc:
        _remove(state, reason_codes=(forbidden,))

    assert "하드 차단" in str(exc.value) and forbidden in str(exc.value)
    assert "unknown reason code" not in str(exc.value)


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 요청 계약
# ══════════════════════════════════════════════════════════════════════════════════════

def test_admit_defaults_to_core_sleeve_and_the_contract_default_weight(dirs) -> None:
    state, _observe, _ledger = dirs

    job = _admit(state)

    assert job.kind is PortfolioAdmissionKind.ADMIT
    assert job.sleeve == pl.CAPITAL_BUCKET_CORE
    assert job.target_weight_frac == pl.DEFAULT_CORE_TARGET_WEIGHT_FRAC
    assert job.reason_codes == paj.DEFAULT_ADMIT_REASON_CODES
    assert job.status is PortfolioAdmissionJobStatus.PENDING
    assert portfolio_admission_job_path(state, job.request_id).exists()


def test_admit_without_analysis_provenance_is_rejected(dirs) -> None:
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="analysis_revision"):
        _admit(state, analysis_revision=None)


def test_remove_requires_a_reason_from_the_removal_vocabulary(dirs) -> None:
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="must not be empty"):
        _remove(state, reason_codes=())
    with pytest.raises(PortfolioAdmissionJobError, match="unknown reason code"):
        _remove(state, reason_codes=("core_accumulation",))     # 편입 어휘로는 못 뺀다


def test_remove_cannot_smuggle_admission_or_a_weight(dirs) -> None:
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="analysis_revision"):
        _remove(state, analysis_revision="rev-1")
    with pytest.raises(PortfolioAdmissionJobError, match="target_weight_frac"):
        _remove(state, target_weight_frac=0.04)


def test_admit_weight_cannot_exceed_the_single_name_entry_cap(dirs) -> None:
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="단일종목 진입 캡"):
        _admit(state, target_weight_frac=pl.SINGLE_NAME_ENTRY_CAP_FRAC + 0.01)


def test_retarget_requires_an_explicit_weight_inside_the_cap(dirs) -> None:
    """재목표 요청의 본체는 "얼마로" 다 — 기본값으로 채우지 않고, 0 은 제거라 거부한다."""
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="RETARGET target_weight_frac"):
        _retarget_up(state, target_weight_frac=None)
    with pytest.raises(PortfolioAdmissionJobError, match="0 으로 만드는 것은 제거"):
        _retarget_down(state, target_weight_frac=0.0)
    with pytest.raises(PortfolioAdmissionJobError, match="단일종목 진입 캡"):
        _retarget_up(state, target_weight_frac=pl.SINGLE_NAME_ENTRY_CAP_FRAC + 0.01)


def test_retarget_increase_carries_its_analysis_revision_and_the_default_admit_reason(
    dirs,
) -> None:
    """증액 = 편입과 대칭이다: 근거는 분석 revision 이 지고 사유 라벨은 같은 기본값을 쓴다."""
    state, _observe, _ledger = dirs

    job = _retarget_up(state)

    assert job.kind is PortfolioAdmissionKind.RETARGET
    assert job.target_weight_frac == 0.06
    assert job.analysis_revision == _analysis().revision
    assert job.reason_codes == paj.DEFAULT_ADMIT_REASON_CODES
    assert job.status is PortfolioAdmissionJobStatus.PENDING
    assert portfolio_admission_job_path(state, job.request_id).exists()


def test_retarget_reduction_requires_a_reason_from_the_removal_vocabulary(dirs) -> None:
    """감축은 기본 사유가 없다 — 무엇을 근거로 줄였는지가 그 요청의 본체다."""
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="감축 reason_codes must not be empty"):
        _retarget_down(state, reason_codes=())
    with pytest.raises(PortfolioAdmissionJobError, match="RETARGET 감축"):
        _retarget_down(state, reason_codes=("core_accumulation",))     # 편입 어휘로는 못 줄인다


def test_retarget_increase_rejects_the_removal_vocabulary(dirs) -> None:
    """증액 사유는 ADMIT 어휘다 — 어느 어휘가 걸린 건지 메시지가 직접 말한다."""
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="RETARGET 증액") as exc:
        _retarget_up(state, reason_codes=("thesis_invalidated",))

    assert "core_accumulation" in str(exc.value)     # 허용 어휘를 그대로 보여준다


@pytest.mark.parametrize("forbidden", sorted(pl.FORBIDDEN_REMOVE_INPUTS))
def test_forbidden_sell_inputs_are_also_blocked_on_a_reduction(dirs, forbidden) -> None:
    """감축은 매도 결정이다 — 제거와 **같은** 하드 차단이 요청 즉시 걸린다."""
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError) as exc:
        _retarget_down(state, reason_codes=(forbidden,))

    assert "하드 차단" in str(exc.value) and "unknown reason code" not in str(exc.value)


@pytest.mark.parametrize("field,value", [
    ("mode", "Live"),           # 대소문자 변형 = 다른 파티션(원장 갈라짐)
    ("mode", "shadow"),
    ("sleeve", "GROWTH"),
])
def test_partition_and_sleeve_vocabularies_are_closed(dirs, field, value) -> None:
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError):
        _admit(state, **{field: value})


def test_a_symbol_with_stray_whitespace_is_rejected_not_trimmed() -> None:
    """계약(:func:`portfolio_ledger._symbol`)과 같은 규칙 — 조용한 normalize 는 키를 갈라놓는다."""
    with pytest.raises(PortfolioAdmissionJobError):
        PortfolioAdmissionJob(
            request_id="padmit-x", actor="desk", kind=PortfolioAdmissionKind.REMOVE,
            symbol=" 005930", mode=_MODE, requested_at=_REQUESTED_AT,
            reason_codes=("thesis_invalidated",),
        )


def test_pending_job_cannot_carry_execution_or_result_fields() -> None:
    with pytest.raises(PortfolioAdmissionJobError, match="PENDING"):
        PortfolioAdmissionJob(
            request_id="padmit-x", actor="desk", kind=PortfolioAdmissionKind.REMOVE,
            symbol=_SYMBOL, mode=_MODE, requested_at=_REQUESTED_AT,
            reason_codes=("thesis_invalidated",), applied_revision=3,
        )


def test_job_round_trips_through_json(dirs) -> None:
    state, _observe, _ledger = dirs
    job = _admit(state)

    raw = json.loads(portfolio_admission_job_path(state, job.request_id).read_text("utf-8"))

    assert PortfolioAdmissionJob.from_dict(raw) == job
    assert raw["schema_version"] == paj.SCHEMA_VERSION


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 저장소
# ══════════════════════════════════════════════════════════════════════════════════════

def test_same_request_is_idempotent_but_a_different_payload_is_fail_loud(dirs) -> None:
    state, _observe, _ledger = dirs
    first = _admit(state, request_id="padmit-fixed")

    again = _admit(state, request_id="padmit-fixed")
    assert again == first

    with pytest.raises(PortfolioAdmissionJobError, match="different payload"):
        _admit(state, request_id="padmit-fixed", symbol="000660")


def test_one_corrupt_job_file_never_hides_the_others(dirs) -> None:
    state, _observe, _ledger = dirs
    good = _admit(state, request_id="padmit-good")
    (state / "portfolio_admission_jobs" / "padmit-bad.json").write_text("{broken", "utf-8")

    catalog = PortfolioAdmissionJobStore(state).load_all()

    assert [job.request_id for job in catalog.jobs] == [good.request_id]
    assert catalog.errors and catalog.errors[0][0] == "padmit-bad.json"
    assert [job.request_id for job in PortfolioAdmissionJobStore(state).pending()] == [
        good.request_id
    ]


def test_a_terminal_job_cannot_be_restarted(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe)
    job = _admit(state)
    apply_portfolio_admission_job(state, observe, request_id=job.request_id, ledger_dir=ledger)

    store = PortfolioAdmissionJobStore(state)
    with pytest.raises(PortfolioAdmissionJobError, match="terminal job cannot start"):
        store.start(job.request_id, started_at=_REQUESTED_AT)


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 편입 적용 (worker 단일 writer)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_admit_writes_the_journal_event_and_the_snapshot_and_they_reconcile(dirs) -> None:
    state, observe, ledger = dirs
    analysis = _save_analysis(observe)
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    assert applied.applied_revision == 1
    assert applied.applied_weight_frac == pl.DEFAULT_CORE_TARGET_WEIGHT_FRAC
    read = _targets(ledger)
    assert read.status == pl.LEDGER_PRESENT
    target = read.target_set.by_symbol()[_SYMBOL]
    assert target.sleeve == "CORE"
    assert target.target_weight_frac == pl.DEFAULT_CORE_TARGET_WEIGHT_FRAC
    assert target.admission.source == "COMPANY_ANALYSIS"
    # 원장에 각인된 근거 = 실제 저장된 분석의 revision(문자열 자기주장이 아니라 실존 확인된 값).
    assert target.admission.analysis_revision == analysis.revision
    events = _events(ledger)
    assert [(e.kind, e.symbol, e.revision) for e in events.events] == [
        (pl.EVENT_TARGET_ADD, _SYMBOL, 1)
    ]
    assert events.events[0].weight_after_frac == pl.DEFAULT_CORE_TARGET_WEIGHT_FRAC
    sensor = pl.reconcile_targets_with_journal(read, events)
    assert sensor.status == pl.TARGETS_RECONCILE_MATCH


def test_admit_without_a_stored_analysis_fails_and_never_touches_the_ledger(dirs) -> None:
    """provenance 실존 확인 — 계약이 "여기서 보지 않는다"고 명시한 그 검증이 실제로 걸린다."""
    state, observe, ledger = dirs
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "종목분석" in applied.detail
    assert not portfolio_targets_path(ledger, mode=_MODE).exists()
    assert not portfolio_events_path(ledger, mode=_MODE).exists()


def test_admit_with_a_stale_analysis_revision_is_refused(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe, revision="company_analysis.v1:git:new")
    job = _admit(state, analysis_revision="company_analysis.v1:git:old")

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "revision 불일치" in applied.detail
    assert not portfolio_targets_path(ledger, mode=_MODE).exists()


def test_admitting_a_symbol_that_is_already_a_target_is_refused(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe)
    _seed_targets(ledger, (_SYMBOL, 0.04))
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "이미 목표에 있다" in applied.detail
    assert _targets(ledger).target_set.revision == 1        # 원장 무변화
    assert _new_events(ledger) == ()


def test_a_contract_violating_target_set_fails_the_job_and_leaves_the_ledger_alone(
    dirs,
) -> None:
    """목표 25종목 만석(합 100%)에서 26번째 편입은 계약이 거부한다 — 조용한 조정 없이 FAILED."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    _seed_targets(ledger, *((f"{index:06d}", 0.04) for index in range(1, 26)))
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "목표비중 총합" in applied.detail       # 계약 메시지 그대로
    assert len(_targets(ledger).target_set.targets) == 25
    assert _new_events(ledger) == ()            # 거부된 집합의 사건이 저널에 남지 않는다


def test_a_corrupt_target_ledger_is_never_overwritten_by_an_admission(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe)
    path = portfolio_targets_path(ledger, mode=_MODE)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{corrupt", encoding="utf-8")
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert path.read_text(encoding="utf-8") == "{corrupt"   # 손상 원장 위에 쓰지 않는다


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 제거 적용
# ══════════════════════════════════════════════════════════════════════════════════════

def test_remove_records_the_reason_and_drops_the_target(dirs) -> None:
    state, _observe, ledger = dirs
    _seed_targets(ledger, (_SYMBOL, 0.04), ("000660", 0.06))
    job = _remove(state, reason_codes=("fundamental_deterioration",))

    applied = apply_portfolio_admission_job(
        state, _observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    assert applied.applied_revision == 2 and applied.applied_weight_frac == 0.0
    read = _targets(ledger)
    assert sorted(read.target_set.by_symbol()) == ["000660"]
    event = _events(ledger).events[-1]
    assert event.kind == pl.EVENT_TARGET_REMOVE and event.symbol == _SYMBOL
    assert event.weight_before_frac == 0.04 and event.weight_after_frac == 0.0
    assert event.reason_codes == ("fundamental_deterioration",)


def test_removing_a_symbol_that_is_not_a_target_is_refused(dirs) -> None:
    state, _observe, ledger = dirs
    _seed_targets(ledger, ("000660", 0.04))
    job = _remove(state)

    applied = apply_portfolio_admission_job(
        state, _observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "없는 목표는 제거할 수 없다" in applied.detail
    assert _new_events(ledger) == ()


def test_removing_with_no_ledger_at_all_is_refused(dirs) -> None:
    state, _observe, ledger = dirs
    job = _remove(state)

    applied = apply_portfolio_admission_job(
        state, _observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "제거할 목표가 존재하지 않는다" in applied.detail


# ══════════════════════════════════════════════════════════════════════════════════════
# 5b. 재목표 적용 (RETARGET — 기존 목표의 비중 변경)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_retarget_increase_records_both_weights_and_replaces_only_that_target(dirs) -> None:
    """증액 = before/after 를 다 남기고 그 종목만 갈아끼운다. 나머지 목표는 손대지 않는다."""
    state, observe, ledger = dirs
    analysis = _save_analysis(observe)
    _seed_targets(ledger, (_SYMBOL, 0.04), ("000660", 0.04))
    job = _retarget_up(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    assert applied.applied_revision == 2 and applied.applied_weight_frac == 0.06
    read = _targets(ledger)
    by_symbol = read.target_set.by_symbol()
    assert sorted(by_symbol) == ["000660", _SYMBOL]
    assert by_symbol["000660"].target_weight_frac == 0.04       # 옆 목표 무변화
    changed = by_symbol[_SYMBOL]
    assert changed.target_weight_frac == 0.06
    assert changed.sleeve == "CORE" and changed.added_date == "2026-08-03"   # 편입일 보존
    assert changed.reason_codes == ("core_accumulation",)       # 편입 사유 보존
    # 증액 근거는 **실존 확인된** 새 분석 revision 으로 교체된다(자기주장 문자열이 아니다).
    assert changed.admission.analysis_revision == analysis.revision
    event = _events(ledger).events[-1]
    assert event.kind == pl.EVENT_TARGET_RETARGET and event.symbol == _SYMBOL
    assert event.weight_before_frac == 0.04 and event.weight_after_frac == 0.06
    assert event.reason_codes == paj.DEFAULT_ADMIT_REASON_CODES
    assert event.admission is not None and event.sleeve == "CORE"
    assert "증액" in event.note


def test_retarget_reduction_records_the_reason_and_keeps_the_original_admission(dirs) -> None:
    """감축에는 새 리서치 근거가 없다 — 원래 편입 근거를 그대로 두고 사유만 사건에 남긴다."""
    state, _observe, ledger = dirs
    _seed_targets(ledger, (_SYMBOL, 0.04))
    job = _retarget_down(state)

    applied = apply_portfolio_admission_job(
        state, _observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    assert applied.applied_weight_frac == 0.02
    target = _targets(ledger).target_set.by_symbol()[_SYMBOL]
    assert target.target_weight_frac == 0.02
    assert target.admission.analysis_revision == "rev-seed"     # 편입 근거 보존
    event = _events(ledger).events[-1]
    assert event.reason_codes == ("fundamental_deterioration",)
    assert event.admission is None and "감축" in event.note


def test_a_retarget_snapshot_equals_what_the_journal_would_rebuild(dirs) -> None:
    """스냅샷과 저널 재생이 **같은 목표**를 만든다 — 다르면 크래시 복원이 조용히 값을 바꿔버린다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    admit = _admit(state)
    apply_portfolio_admission_job(state, observe, request_id=admit.request_id, ledger_dir=ledger)
    job = _retarget_up(state, request_id="padmit-rt", requested_at="2026-08-04T02:00:00+00:00")

    apply_portfolio_admission_job(state, observe, request_id=job.request_id, ledger_dir=ledger)

    events = _events(ledger)
    rebuilt = pl.rebuild_target_set_from_journal(events.events, mode=_MODE)
    assert rebuilt.to_dict() == _targets(ledger).target_set.to_dict()
    assert pl.reconcile_targets_with_journal(_targets(ledger), events).status == (
        pl.TARGETS_RECONCILE_MATCH
    )


def test_retargeting_a_symbol_that_is_not_a_target_is_refused(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe)
    _seed_targets(ledger, ("000660", 0.04))
    job = _retarget_up(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "편입은 ADMIT" in applied.detail
    assert _new_events(ledger) == ()


def test_retargeting_with_no_ledger_at_all_is_refused(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe)
    job = _retarget_up(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "비중을 바꿀 목표가 존재하지 않는다" in applied.detail


def test_retarget_to_the_same_weight_is_refused_with_its_own_message(dirs) -> None:
    """계약도 ``before == after`` 를 막지만 그 메시지는 현재 비중을 말하지 않는다 — 여기서 먼저 거부한다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    _seed_targets(ledger, (_SYMBOL, 0.04))
    job = _retarget_up(state, target_weight_frac=0.04)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "이미 목표비중 0.0400" in applied.detail
    assert _new_events(ledger) == ()
    assert _targets(ledger).target_set.revision == 1        # 원장 무변화


def test_a_reduction_request_that_reality_turned_into_an_increase_is_refused(dirs) -> None:
    """화면이 4% 를 보고 2% 감축을 눌렀는데 그 사이 목표가 1% 가 됐다면 그 요청은 실제로는 증액이다.

    조용히 적용하면 **감축 사유가 붙은 증액**(리서치 근거 없는 목표 상향)이 원장에 남는다.
    """
    state, observe, ledger = dirs
    _save_analysis(observe)
    _seed_targets(ledger, (_SYMBOL, 0.01))
    job = _retarget_down(state)                       # 요청 = 0.02(감축 선언) · 실제 = 증액

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "실제로는 증액이다" in applied.detail and "0.0100" in applied.detail
    assert _new_events(ledger) == ()


def test_an_increase_request_that_reality_turned_into_a_reduction_is_refused(dirs) -> None:
    """반대 방향도 같다 — 감축은 사유가 있어야 하고 증액 요청에는 그 사유가 없다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    _seed_targets(ledger, (_SYMBOL, 0.08))
    job = _retarget_up(state)                         # 요청 = 0.06(증액 선언) · 실제 = 감축

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "실제로는 감축이다" in applied.detail
    assert _new_events(ledger) == ()


def test_an_increase_without_a_stored_analysis_fails_and_never_touches_the_ledger(dirs) -> None:
    """목표 상향도 리서치 산출물 **실존**이 전제다(편입과 같은 검증기)."""
    state, observe, ledger = dirs
    _seed_targets(ledger, (_SYMBOL, 0.04))
    job = _retarget_up(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "종목분석" in applied.detail
    assert _new_events(ledger) == ()
    assert _targets(ledger).target_set.by_symbol()[_SYMBOL].target_weight_frac == 0.04


def test_an_increase_with_a_stale_analysis_revision_is_refused(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe, revision="company_analysis.v1:git:new")
    _seed_targets(ledger, (_SYMBOL, 0.04))
    job = _retarget_up(state, analysis_revision="company_analysis.v1:git:old")

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "revision 불일치" in applied.detail
    assert _new_events(ledger) == ()


def test_an_increase_that_breaks_the_set_invariant_fails_and_leaves_the_ledger_alone(
    dirs,
) -> None:
    """25종목 만석(합 100%)에서 한 종목을 올리면 총합이 1.0 을 넘는다 — 조용한 조정 없이 FAILED."""
    state, observe, ledger = dirs
    symbol = "000001"
    _save_analysis(observe, symbol=symbol)
    _seed_targets(ledger, *((f"{index:06d}", 0.04) for index in range(1, 26)))
    job = _retarget_up(state, symbol=symbol)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "목표비중 총합" in applied.detail            # 계약 메시지 그대로
    assert _new_events(ledger) == ()
    assert _targets(ledger).target_set.by_symbol()[symbol].target_weight_frac == 0.04


def test_a_retarget_does_not_move_the_capital_bucket(dirs) -> None:
    """재목표는 비중만 다룬다 — 요청의 sleeve 로 목표를 SATELLITE 로 옮기면 상한 검증이 어긋난다."""
    state, _observe, ledger = dirs
    _seed_targets(ledger, (_SYMBOL, 0.04))
    job = _retarget_down(state, sleeve="DAY")

    applied = apply_portfolio_admission_job(
        state, _observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    target = _targets(ledger).target_set.by_symbol()[_SYMBOL]
    assert target.sleeve == "CORE" and target.capital_bucket == pl.CAPITAL_BUCKET_CORE
    assert _events(ledger).events[-1].sleeve == "CORE"


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 쓰기 순서 · 크래시 가시성
# ══════════════════════════════════════════════════════════════════════════════════════

def test_the_journal_is_written_before_the_snapshot(dirs, monkeypatch) -> None:
    """저널(SSOT)이 먼저다. 반대 순서면 근거 사건이 없는 목표가 원장에 남는다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    order: list[str] = []
    real_append, real_save = paj.append_ledger_event, paj.save_target_set
    monkeypatch.setattr(paj, "append_ledger_event", lambda *a, **k: (
        order.append("journal"), real_append(*a, **k))[1])
    monkeypatch.setattr(paj, "save_target_set", lambda *a, **k: (
        order.append("snapshot"), real_save(*a, **k))[1])
    job = _admit(state)

    apply_portfolio_admission_job(state, observe, request_id=job.request_id, ledger_dir=ledger)

    assert order == ["journal", "snapshot"]


def test_a_crash_between_the_journal_and_the_snapshot_is_visible_as_a_gap(
    dirs, monkeypatch,
) -> None:
    """스냅샷 저장이 죽어도 사건은 남고, 정합 센서가 GAP 으로 띄운다(조용한 유실 0)."""
    state, observe, ledger = dirs
    _save_analysis(observe)

    def _boom(*_args, **_kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(paj, "save_target_set", _boom)
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED and "disk full" in applied.detail
    events = _events(ledger)
    assert len(events.events) == 1                       # 사건은 남았다
    assert not portfolio_targets_path(ledger, mode=_MODE).exists()
    sensor = pl.reconcile_targets_with_journal(_targets(ledger), events)
    assert sensor.status == pl.TARGETS_RECONCILE_GAP
    assert _SYMBOL in sensor.missing_from_snapshot


def test_a_running_job_is_not_auto_retried(dirs) -> None:
    """크래시로 RUNNING 에 멈춘 job 을 자동 재적용하면 같은 사건이 저널에 두 번 들어간다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    job = _admit(state)
    PortfolioAdmissionJobStore(state).start(job.request_id, started_at=_REQUESTED_AT)

    same = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert same.status is PortfolioAdmissionJobStatus.RUNNING
    assert _events(ledger).events == ()


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. 드레인 + worker 배선
# ══════════════════════════════════════════════════════════════════════════════════════

def test_drain_applies_every_pending_request_and_isolates_failures(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe)
    ok = _admit(state, request_id="padmit-ok", requested_at="2026-08-04T01:00:00+00:00")
    bad = _admit(
        state, request_id="padmit-bad", symbol="000660",
        requested_at="2026-08-04T01:00:01+00:00",
    )

    processed = drain_portfolio_admission_jobs(state, observe, ledger_dir=ledger)

    assert [job.request_id for job in processed] == [ok.request_id, bad.request_id]
    by_id = {job.request_id: job for job in processed}
    assert by_id["padmit-ok"].status is PortfolioAdmissionJobStatus.SUCCEEDED
    assert by_id["padmit-bad"].status is PortfolioAdmissionJobStatus.FAILED  # 분석 미저장 종목
    assert sorted(_targets(ledger).target_set.by_symbol()) == [_SYMBOL]
    assert drain_portfolio_admission_jobs(state, observe, ledger_dir=ledger) == ()


# 워커 배선 검증은 §9 로 옮겼다(CR-8ⓑ): 소스 문자열 존재는 "그 줄이 실행된다"를 증명하지 않는다
# — 워커 모듈을 실제로 import 해 함수를 호출하는 테스트가 그 자리를 대신한다.


# ══════════════════════════════════════════════════════════════════════════════════════
# 8. 부분 커밋 자가 치유 (CR-1 중복 ADD 봉쇄 · CR-7 스냅샷 유실 복원)
# ══════════════════════════════════════════════════════════════════════════════════════

def _crash_between_journal_and_snapshot(dirs, monkeypatch, *, request_id: str) -> None:
    """저널 append 는 성공하고 스냅샷 save 만 실패하는 **실제 크래시 창**을 재현한다."""
    state, observe, ledger = dirs

    def _boom(*_args, **_kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(paj, "save_target_set", _boom)
    job = _admit(state, request_id=request_id)
    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )
    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    monkeypatch.undo()


def test_a_repeat_request_after_a_crash_cannot_create_a_duplicate_add(dirs, monkeypatch) -> None:
    """CR-1: 크래시로 스냅샷이 비어 있어도 재요청이 저널에 같은 종목을 두 번 넣지 못한다.

    복원이 없으면 "이미 목표에 있다" 검사가 **빈 스냅샷**을 보고 통과해 TARGET_ADD 가 2건 쌓인다
    (원장 영구 오염 — replay 가 중복 ADD 모순을 영원히 보고한다).
    """
    state, observe, ledger = dirs
    _save_analysis(observe)
    _crash_between_journal_and_snapshot(dirs, monkeypatch, request_id="padmit-crashed")
    assert not portfolio_targets_path(ledger, mode=_MODE).exists()
    assert len(_events(ledger).events) == 1

    retry = _admit(state, request_id="padmit-retry", requested_at="2026-08-04T02:00:00+00:00")
    applied = apply_portfolio_admission_job(
        state, observe, request_id=retry.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "이미 목표에 있다" in applied.detail
    # 저널은 여전히 ADD 1건(중복 없음)이고 스냅샷은 **복원**됐다 = 크래시 창이 스스로 닫혔다.
    events = _events(ledger)
    assert [(e.kind, e.symbol) for e in events.events] == [(pl.EVENT_TARGET_ADD, _SYMBOL)]
    read = _targets(ledger)
    assert read.status == pl.LEDGER_PRESENT and read.target_set.revision == 1
    assert sorted(read.target_set.by_symbol()) == [_SYMBOL]
    assert pl.reconcile_targets_with_journal(read, events).status == pl.TARGETS_RECONCILE_MATCH


def test_a_lost_snapshot_is_restored_before_the_next_request_is_applied(
    dirs, monkeypatch,
) -> None:
    """CR-7: 크래시로 사라진 목표가 다음 요청 처리에서 복원되고, 그 위에 새 편입이 얹힌다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    _save_analysis(observe, symbol="000660")
    _crash_between_journal_and_snapshot(dirs, monkeypatch, request_id="padmit-crashed")

    second = _admit(
        state, request_id="padmit-second", symbol="000660",
        requested_at="2026-08-04T02:00:00+00:00",
    )
    applied = apply_portfolio_admission_job(
        state, observe, request_id=second.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    read = _targets(ledger)
    # 크래시로 잃었던 005930 이 살아 돌아왔고(저널에서 복원) 000660 이 그 위에 붙었다.
    assert sorted(read.target_set.by_symbol()) == ["000660", _SYMBOL]
    assert read.target_set.revision == 2
    assert pl.reconcile_targets_with_journal(read, _events(ledger)).status == (
        pl.TARGETS_RECONCILE_MATCH
    )


def test_a_snapshot_behind_the_journal_is_caught_up_not_overwritten(dirs) -> None:
    """부분 커밋(스냅샷 revision < 저널 최대)도 같은 복원 경로를 탄다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    _save_analysis(observe, symbol="000660")
    first = _admit(state, request_id="padmit-1")
    apply_portfolio_admission_job(state, observe, request_id=first.request_id, ledger_dir=ledger)
    # 스냅샷만 과거로 되돌린다(= save 직전에 죽은 상태) — 저널은 그대로.
    stale = pl.PortfolioTargetSet(
        revision=0, asof_utc="2026-08-04T00:00:00+00:00", mode=_MODE, targets=(),
    )
    from stockbot.shared.utils.atomic_json import write_json

    write_json(portfolio_targets_path(ledger, mode=_MODE), stale.to_dict())

    second = _admit(
        state, request_id="padmit-2", symbol="000660",
        requested_at="2026-08-04T02:00:00+00:00",
    )
    applied = apply_portfolio_admission_job(
        state, observe, request_id=second.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    assert sorted(_targets(ledger).target_set.by_symbol()) == ["000660", _SYMBOL]


def test_a_retarget_lost_between_the_journal_and_the_snapshot_is_restored(
    dirs, monkeypatch,
) -> None:
    """RETARGET 도 같은 크래시 창을 탄다 — 다음 요청이 저널에서 **바뀐 비중까지** 복원한 뒤 적용한다.

    복원이 비중을 못 살리면 다음 요청은 옛 비중(0.04) 위에서 판정된다: 여기 마지막 요청(0.05 로
    감축)은 복원된 0.06 기준이면 감축이지만 stale 한 0.04 기준이면 **증액**이라 방향 대조에 걸려
    실패한다. 즉 SUCCEEDED 자체가 복원이 일어났다는 증거다.
    """
    state, observe, ledger = dirs
    _save_analysis(observe)
    admit = _admit(state)
    apply_portfolio_admission_job(state, observe, request_id=admit.request_id, ledger_dir=ledger)

    def _boom(*_args, **_kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(paj, "save_target_set", _boom)
    crashed = _retarget_up(state, request_id="padmit-rt-crash",
                           requested_at="2026-08-04T02:00:00+00:00")
    failed = apply_portfolio_admission_job(
        state, observe, request_id=crashed.request_id, ledger_dir=ledger
    )
    assert failed.status is PortfolioAdmissionJobStatus.FAILED
    monkeypatch.undo()
    assert _targets(ledger).target_set.revision == 1                     # 스냅샷은 뒤처졌다
    assert len(_events(ledger).events) == 2                              # 사건은 남았다

    later = _retarget_down(
        state, request_id="padmit-rt-after", target_weight_frac=0.05,
        requested_at="2026-08-04T03:00:00+00:00",
    )
    applied = apply_portfolio_admission_job(
        state, observe, request_id=later.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    read = _targets(ledger)
    assert read.target_set.by_symbol()[_SYMBOL].target_weight_frac == 0.05
    assert read.target_set.revision == 3
    events = _events(ledger)
    assert [e.kind for e in events.events] == [
        pl.EVENT_TARGET_ADD, pl.EVENT_TARGET_RETARGET, pl.EVENT_TARGET_RETARGET
    ]
    assert events.events[-1].weight_before_frac == 0.06                  # 복원된 값에서 출발했다
    assert pl.reconcile_targets_with_journal(read, events).status == pl.TARGETS_RECONCILE_MATCH


def test_a_truncated_journal_tail_blocks_the_append_instead_of_corrupting_it(dirs) -> None:
    """crash-tail 에 append 하면 그 줄과 새 줄이 한 줄로 붙어 **둘 다** 깨진다 — 그래서 거부한다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    path = portfolio_events_path(ledger, mode=_MODE)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text('{"schema": "portfolio_ledger_event.v1", "kind": "TARGET_A', encoding="utf-8")
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "판독 불가 줄" in applied.detail
    assert path.read_text(encoding="utf-8").endswith("TARGET_A")   # 원문 무손상


def test_a_worker_death_after_the_commit_leaves_a_running_job_over_an_applied_ledger(
    dirs, monkeypatch,
) -> None:
    """CR-8ⓐ: **원장은 반영됐는데 receipt 만 못 쓴** 진짜 크래시(succeed 직전 종료)를 재현한다.

    이 상태의 정직한 결말은 "job = RUNNING · 원장 = 적용됨"이고, 자동 재시도는 하지 않는다
    (재적용하면 같은 편입이 저널에 두 번 들어간다). 화면이 이 잔류를 stalled 로 표시해 봉쇄를
    푸는 것이 UI 쪽 짝이다(tests/unit/test_dashboard_routes.py 의 stalled 절).
    """
    state, observe, ledger = dirs
    _save_analysis(observe)
    job = _admit(state)

    def _die(*_args, **_kwargs):
        raise OSError("worker killed before writing the receipt")

    monkeypatch.setattr(PortfolioAdmissionJobStore, "succeed", _die)
    with pytest.raises(OSError):
        apply_portfolio_admission_job(
            state, observe, request_id=job.request_id, ledger_dir=ledger
        )
    monkeypatch.undo()

    # 원장은 온전히 적용됐고(저널+스냅샷 정합), job 만 RUNNING 으로 남았다.
    read = _targets(ledger)
    assert sorted(read.target_set.by_symbol()) == [_SYMBOL]
    assert pl.reconcile_targets_with_journal(read, _events(ledger)).status == (
        pl.TARGETS_RECONCILE_MATCH
    )
    stuck = PortfolioAdmissionJobStore(state).load(job.request_id)
    assert stuck.status is PortfolioAdmissionJobStatus.RUNNING
    # 다음 드레인은 그것을 건드리지 않는다(중복 사건 방지) — 저널은 여전히 ADD 1건.
    assert drain_portfolio_admission_jobs(state, observe, ledger_dir=ledger) == ()
    assert len(_events(ledger).events) == 1


# ══════════════════════════════════════════════════════════════════════════════════════
# 9. 워커 배선 — 단일 writer 락 · 실제 호출 경로 · 경로 정합
# ══════════════════════════════════════════════════════════════════════════════════════

def _worker_module():
    """워커 스크립트를 모듈로 로드(문자열 grep 이 아니라 **실제 함수**를 부르기 위해 — CR-8ⓑ)."""
    import importlib.util

    path = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "stock_analysis_worker.py"
    spec = importlib.util.spec_from_file_location("stock_analysis_worker_under_test", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_a_second_worker_cannot_take_the_single_writer_lock(dirs, monkeypatch) -> None:
    """CR-2: "워커는 하나뿐"을 문서가 아니라 커널(flock)이 강제한다."""
    state, observe, ledger = dirs
    worker = _worker_module()
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, ledger))

    first = worker.acquire_single_writer_lock()
    second = worker.acquire_single_writer_lock()

    assert first is not None and second is None
    # 두 번째 프로세스는 루프에 진입하지 않고 사유와 함께 즉시 종료한다.
    assert worker.main() == 1
    first.close()
    regained = worker.acquire_single_writer_lock()           # 해제 후에는 다시 잡힌다
    assert regained is not None
    regained.close()


def test_the_worker_drain_actually_applies_a_request(dirs, monkeypatch) -> None:
    """CR-8ⓑ: 소스 문자열 존재가 아니라 **워커 함수를 실제로 호출**해 원장 반영을 확인한다."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    worker = _worker_module()
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, ledger))
    _admit(state)

    processed = worker._drain_portfolio_admissions()

    assert processed == 1
    assert sorted(_targets(ledger).target_set.by_symbol()) == [_SYMBOL]


def test_the_worker_loop_calls_the_admission_drain_every_tick(monkeypatch, dirs) -> None:
    """드레인 함수를 만들어놓고 루프가 안 부르면 요청은 영원히 PENDING(§3-O 소비자 배선)."""
    worker = _worker_module()
    calls: list[int] = []
    monkeypatch.setattr(worker, "acquire_single_writer_lock", lambda: object())
    # 틱 본체(인박스 드레인·owner 요청 정산 등)는 데몬이 아니라 **동기 호출**이라 아래 starter
    # 차단으로는 막히지 않는다 — 계층 루트를 tmp 로 갈아끼워 실 data/ 를 건드리지 못하게 한다.
    # (2026-09-06 실측: 이 테스트가 실 ``data/observe/owner_requests.json`` 을 만들었다.)
    monkeypatch.setattr(worker, "worker_dirs", lambda: dirs)
    # main() 은 틱 전에 미장 유니버스 마스터도 갱신한다(SU-1) — 그 캐시는 실 data/us/observe
    # 기본 경로라 여기서 차단한다(2026-09-23 맥 러너 실측: 이 테스트가 실 트리에 universe/ 를 만들었다).
    monkeypatch.setattr(worker, "_refresh_us_universe", lambda: None)
    # 이 검증의 범위는 동기 worker tick 이다. main() 은 운영 시 surface/섹터/US scan/WS
    # daemon 도 함께 기동하므로 그대로 호출하면 pytest 프로세스 안에 실제 data 루트를 쓰는
    # 백그라운드 스레드가 남는다. 2026-08-06 전수 테스트에서 이 스레드가 약 2분 뒤
    # data/observe/surface_snapshot.json 을 덮고 US realtime 모듈 캐시까지 오염시킨 사고를
    # 재현했고, 2026-08-24 에는 **이름 열거가 낡아**(신설 슬롯 미등재) `_start_us_facts_bulk`
    # 가 실 SEC 전량 스윕 자식 프로세스를 80분간 띄워 IP 403 차단까지 만든 실사고가 났다.
    # 그래서 열거가 아니라 `_start_*` 접두 **전수 동적 차단**으로 클래스째 막는다 — 새 슬롯이
    # 생겨도 이 테스트는 절대 실 런타임을 띄우지 않는다(§3-K 열거 누락 클래스).
    starters = [name for name in dir(worker) if name.startswith("_start_")]
    assert starters, "worker daemon starter naming convention changed — re-aim this guard"
    for starter in starters:
        monkeypatch.setattr(worker, starter, lambda *a, **k: None)
    monkeypatch.setattr(worker, "_drain_watchlist", lambda: 0)
    monkeypatch.setattr(worker, "_drain_portfolio_admissions", lambda: calls.append(1))

    def _stop() -> tuple[int, bool]:
        raise KeyboardInterrupt

    monkeypatch.setattr(worker, "_run_next", _stop)

    assert worker.main() == 0
    assert calls == [1]


def test_the_analysis_drain_is_skipped_without_credentials_but_the_worker_keeps_running(
    tmp_path, monkeypatch,
) -> None:
    """CR-3: creds 부재가 **분석만** 멈춰야 한다 — 편입/제거 드레인까지 죽으면 요청이 영원히 PENDING."""
    worker = _worker_module()
    spawned: list[list[str]] = []
    monkeypatch.setattr(worker, "_ANALYZE_ENV", tmp_path / "absent.env")
    monkeypatch.setattr(worker, "run_without_console", lambda *a, **k: spawned.append(a))

    assert worker._run_next() == (0, False)
    assert spawned == []          # 자격증명 없이 analyze_stock 을 부르지 않는다(무의미한 실패 방지)


def test_idle_analysis_drain_does_not_spawn_a_python_process(tmp_path, monkeypatch) -> None:
    """PENDING 0건인 평상시에는 무거운 analyze_stock interpreter를 매 tick 만들지 않는다."""
    worker = _worker_module()
    monkeypatch.setattr(worker, "_analysis_creds_present", lambda: True)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (tmp_path, tmp_path / "o", tmp_path / "l"))
    monkeypatch.setattr(
        worker,
        "run_without_console",
        lambda *args, **kwargs: pytest.fail("idle queue must not spawn analyze_stock"),
    )

    assert worker._run_next() == (0, False)


def test_pending_analysis_drain_still_spawns_exactly_once(tmp_path, monkeypatch) -> None:
    worker = _worker_module()
    calls: list[list[str]] = []
    monkeypatch.setattr(worker, "_analysis_creds_present", lambda: True)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (tmp_path, tmp_path / "o", tmp_path / "l"))
    monkeypatch.setattr(worker.AnalyzeSymbolJobStore, "pending", lambda self: (object(),))
    monkeypatch.setattr(
        worker,
        "run_without_console",
        lambda argv, **kwargs: (
            calls.append(argv)
            or SimpleNamespace(returncode=0, stdout='{"status":"SUCCEEDED"}\n', stderr="")
        ),
    )

    assert worker._run_next() == (0, True)
    assert calls == [[worker._python(), worker._ANALYZE, "--next-pending"]]


def test_the_worker_and_the_desk_resolve_the_same_directories(monkeypatch) -> None:
    """CR-9/CR-8ⓒ: **명시 주입 없이** 두 프로세스의 기본 경로가 같은지 확인한다.

    데스크가 쓴 job 을 워커가 다른 디렉토리에서 찾으면 요청은 영원히 PENDING 이고, 워커가 쓴
    목표를 데스크가 다른 원장에서 읽으면 화면은 영원히 "목표 없음"이다.
    """
    from stockbot.shared.paths import (
        DATA_LEDGER_DIR,
        DATA_STATE_DIR,
        resolve_desk_ledger_dir,
        resolve_desk_state_dir,
    )
    from stockbot.shared.utils.env_loader import Settings

    worker = _worker_module()
    monkeypatch.setattr(worker, "_settings", lambda: Settings({}, source="<defaults>"))
    state, _observe, ledger = worker.worker_dirs()

    assert (state, ledger) == (Path(DATA_STATE_DIR), Path(DATA_LEDGER_DIR))

    override = Settings(
        {"DASHBOARD_STATE_DIR": "/tmp/desk_state", "DASHBOARD_LOG_DIR": "/tmp/desk_ledger"},
        source="<test>",
    )
    monkeypatch.setattr(worker, "_settings", lambda: override)
    state2, _observe2, ledger2 = worker.worker_dirs()

    # 데스크(stockbot.surface.dashboard.app.main)와 **같은 해석기**를 쓰므로 오버라이드가 함께 움직인다.
    assert state2 == resolve_desk_state_dir(override) == Path("/tmp/desk_state")
    assert ledger2 == resolve_desk_ledger_dir(override) == Path("/tmp/desk_ledger")


# ══════════════════════════════════════════════════════════════════════════════════════
# 10. 계약 하드닝 (CR-12 미지 필드·비중 검증 · CR-13 UTC 정규화)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_an_unknown_field_is_rejected_instead_of_silently_dropped(dirs) -> None:
    state, _observe, _ledger = dirs
    payload = _admit(state).to_dict()
    payload["target_weight_override"] = 0.09

    with pytest.raises(PortfolioAdmissionJobError, match="unknown fields"):
        PortfolioAdmissionJob.from_dict(payload)


@pytest.mark.parametrize("bad", [float("nan"), -0.01, 0.5, "0.04", True])
def test_a_succeeded_receipt_validates_its_applied_weight(bad) -> None:
    with pytest.raises(PortfolioAdmissionJobError, match="applied_weight_frac"):
        PortfolioAdmissionJob(
            request_id="padmit-x", actor="desk", kind=PortfolioAdmissionKind.REMOVE,
            symbol=_SYMBOL, mode=_MODE, requested_at=_REQUESTED_AT,
            reason_codes=("thesis_invalidated",),
            status=PortfolioAdmissionJobStatus.SUCCEEDED,
            started_at=_REQUESTED_AT, completed_at=_REQUESTED_AT,
            applied_revision=2, applied_weight_frac=bad,
        )


def test_timestamps_are_normalized_to_utc_so_string_sort_is_time_sort(dirs) -> None:
    """+09:00 과 +00:00 이 섞이면 문자열 정렬이 시간순과 어긋난다(job 목록·최근 실패가 그 정렬을 쓴다)."""
    state, _observe, _ledger = dirs

    job = _admit(state, requested_at="2026-08-04T11:00:00+09:00")

    assert job.requested_at == "2026-08-04T02:00:00+00:00"
    later = _admit(
        state, request_id="padmit-later", requested_at="2026-08-04T03:00:00+00:00",
    )
    assert job.requested_at < later.requested_at


# ══════════════════════════════════════════════════════════════════════════════════════
# KP-3d 검수 수리 — 정합 GAP fail-closed · 심볼 공백 fail-loud
# ══════════════════════════════════════════════════════════════════════════════════════

def test_a_snapshot_without_journal_history_blocks_the_worker(dirs):
    """저널 밖 스냅샷(= 복원 불가 GAP) 위에 새 revision 을 얹지 않는다.

    저널이 SSOT 인데 그것보다 앞선/근거 없는 스냅샷 위에 계속 쓰면 그 오염이 영구 고착된다.
    복원 가능한 케이스(스냅샷이 저널보다 **뒤처짐**)는 기존 자가 치유가 그대로 처리한다.
    """
    state, observe, ledger = dirs
    _save_analysis(observe)
    # 스냅샷만 심는다(저널 0건) = 실제 writer 가 만들 수 없는 상태.
    pl.save_target_set(
        pl.PortfolioTargetSet(
            revision=1, asof_utc="2026-08-03T02:00:00+00:00", mode=_MODE,
            targets=(pl.PortfolioTarget(
                symbol="000660", sleeve="CORE", target_weight_frac=0.04,
                admission=pl.PortfolioAdmission(
                    source="COMPANY_ANALYSIS", asof_utc="2026-08-03T01:00:00+00:00",
                    analysis_revision="rev-seed",
                ),
                added_date="2026-08-03", reason_codes=("core_accumulation",),
            ),),
        ),
        ledger_dir=ledger,
    )
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.FAILED
    assert "정합 GAP" in (applied.detail or "")
    assert _events(ledger).events == ()          # 원장 무접촉


def test_a_snapshot_behind_the_journal_still_self_heals(dirs):
    """뒤처진 스냅샷은 복원 가능한 정상 창이다 — 기존 자가 치유가 유지돼야 한다(과잉 차단 금지)."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    _seed_targets(ledger, ("000660", 0.04))
    # 스냅샷을 지워 "저널 append 직후 크래시" 상태를 만든다.
    portfolio_targets_path(ledger, mode=_MODE).unlink()
    job = _admit(state)

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    symbols = {t.symbol for t in _targets(ledger).target_set.targets}
    assert symbols == {"000660", _SYMBOL}        # 복원 + 신규 편입


@pytest.mark.parametrize("bad", ["005930 ", " 005930", "", "   "])
def test_a_padded_symbol_is_refused_at_request_time(dirs, bad):
    """공백을 조용히 다듬으면 화면이 보낸 값과 원장 값이 갈린다 — 요청 시점에 fail-loud."""
    state, _observe, _ledger = dirs
    with pytest.raises(PortfolioAdmissionJobError, match=r"whitespace|non-empty"):
        _admit(state, symbol=bad)


# ══════════════════════════════════════════════════════════════════════════════════════
# 12. KP-5a 편입 계획(exit thesis) 의무화 — 계획 없는 편입은 요청 자체가 생기지 않는다
# ══════════════════════════════════════════════════════════════════════════════════════

def test_an_admission_without_an_exit_thesis_is_refused_with_its_own_message(dirs) -> None:
    """계약(PortfolioTarget)은 None 을 허용하지만 **편입 경로**는 거부한다(관대한 계약·엄격한 경로)."""
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError) as exc:
        _admit(state, exit_thesis=None)

    message = str(exc.value)
    assert "exit thesis" in message and "계획 없는 편입은 계획 없는 매도" in message
    assert not list((state / "portfolio_admission_jobs").glob("*.json"))


def test_a_removal_cannot_carry_a_plan(dirs) -> None:
    """제거는 계획의 종료다 — 계획된 익절이면 사유(thesis_target_reached)로 남긴다."""
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="exit_thesis"):
        _remove(state, exit_thesis=_thesis())

    ok = _remove(state, reason_codes=("thesis_target_reached",))
    assert ok.reason_codes == ("thesis_target_reached",) and ok.exit_thesis is None


def test_a_dict_plan_is_refused_and_a_corrupt_stored_plan_says_why(dirs) -> None:
    state, _observe, _ledger = dirs

    with pytest.raises(PortfolioAdmissionJobError, match="ExitThesis"):
        _admit(state, exit_thesis={"target_price_krw": 92000})

    job = _admit(state)
    payload = job.to_dict()
    payload["exit_thesis"]["target_action"] = "SELL_EVERYTHING"      # 어휘 밖으로 손상
    with pytest.raises(PortfolioAdmissionJobError) as exc:
        PortfolioAdmissionJob.from_dict(payload)
    assert "invalid exit_thesis" in str(exc.value) and "target_action" in str(exc.value)


def test_a_job_round_trips_its_plan_through_the_marker_file(dirs) -> None:
    state, _observe, _ledger = dirs

    job = _admit(state)
    stored = PortfolioAdmissionJobStore(state).load(job.request_id)

    assert stored == job and stored.exit_thesis == _thesis()
    raw = json.loads(portfolio_admission_job_path(state, job.request_id).read_text("utf-8"))
    assert raw["exit_thesis"]["target_price_krw"] == 92000.0
    assert raw["exit_thesis"]["review_horizon_days"] == pl.DEFAULT_REVIEW_HORIZON_DAYS


def test_the_applied_target_and_the_journal_event_both_carry_the_plan(dirs) -> None:
    """계획이 목표에만 있고 저널에 없으면 크래시 복원이 그것을 잃는다(§부분 커밋 자가 치유)."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    job = _admit(state)

    apply_portfolio_admission_job(state, observe, request_id=job.request_id, ledger_dir=ledger)

    target = _targets(ledger).target_set.by_symbol()[_SYMBOL]
    assert target.exit_thesis == _thesis()
    event = _new_events(ledger)[0]
    assert event.kind == pl.EVENT_TARGET_ADD and event.exit_thesis == _thesis()
    # 저널만으로 같은 목표(계획 포함)를 다시 만들 수 있다.
    rebuilt = pl.rebuild_target_set_from_journal(_events(ledger).events, mode=_MODE)
    assert rebuilt.to_dict() == _targets(ledger).target_set.to_dict()


def test_a_crash_before_the_snapshot_restores_the_plan_from_the_journal(
    dirs, monkeypatch,
) -> None:
    """저널 append 후 스냅샷 save 전에 죽어도 계획이 되살아난다(계획 유실 = 익절 근거 유실)."""
    state, observe, ledger = dirs
    _save_analysis(observe)
    crashed = _admit(state)

    def _die(*_args, **_kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(paj, "save_target_set", _die)
    apply_portfolio_admission_job(
        state, observe, request_id=crashed.request_id, ledger_dir=ledger
    )
    monkeypatch.undo()
    assert _targets(ledger).status == pl.LEDGER_MISSING       # 스냅샷은 없고 저널만 있다

    # 다음 요청이 적용될 때 스냅샷이 저널에서 복원된다.
    follow = _admit(
        state, symbol="000660", request_id="padmit-next",
        requested_at="2026-08-04T03:00:00+00:00",
        exit_thesis=_thesis(target_price_krw=210000.0),
    )
    _save_analysis(observe, symbol="000660")
    apply_portfolio_admission_job(state, observe, request_id=follow.request_id, ledger_dir=ledger)

    by_symbol = _targets(ledger).target_set.by_symbol()
    assert by_symbol[_SYMBOL].exit_thesis == _thesis()                 # 복원된 계획
    assert by_symbol["000660"].exit_thesis.target_price_krw == 210000.0


def test_a_retarget_keeps_the_admission_plan_when_it_carries_none(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe)
    admit = _admit(state)
    apply_portfolio_admission_job(state, observe, request_id=admit.request_id, ledger_dir=ledger)
    job = _retarget_down(state, request_id="padmit-rt", requested_at="2026-08-04T02:00:00+00:00")

    applied = apply_portfolio_admission_job(
        state, observe, request_id=job.request_id, ledger_dir=ledger
    )

    assert applied.status is PortfolioAdmissionJobStatus.SUCCEEDED
    target = _targets(ledger).target_set.by_symbol()[_SYMBOL]
    assert target.target_weight_frac == 0.02
    assert target.exit_thesis == _thesis()          # 비중만 바뀌고 계획은 살아 있다
    assert _new_events(ledger)[-1].exit_thesis is None       # 갱신분만 사건에 실린다


def test_a_retarget_can_update_the_plan_and_the_journal_agrees_with_the_snapshot(dirs) -> None:
    state, observe, ledger = dirs
    _save_analysis(observe)
    admit = _admit(state)
    apply_portfolio_admission_job(state, observe, request_id=admit.request_id, ledger_dir=ledger)
    updated = _thesis(target_price_krw=120000.0, target_action=pl.EXIT_ACTION_FULL_EXIT)
    job = _retarget_up(
        state, request_id="padmit-rt", requested_at="2026-08-04T02:00:00+00:00",
        exit_thesis=updated,
    )

    apply_portfolio_admission_job(state, observe, request_id=job.request_id, ledger_dir=ledger)

    events = _events(ledger)
    assert events.events[-1].exit_thesis == updated and "계획 갱신" in events.events[-1].note
    snapshot = _targets(ledger)
    assert snapshot.target_set.by_symbol()[_SYMBOL].exit_thesis == updated
    assert pl.rebuild_target_set_from_journal(events.events, mode=_MODE).to_dict() == (
        snapshot.target_set.to_dict()
    )
    assert pl.reconcile_targets_with_journal(snapshot, events).status == (
        pl.TARGETS_RECONCILE_MATCH
    )


def test_the_plan_adds_no_pnl_or_cost_basis_input_to_the_sell_path(dirs) -> None:
    """계획 필드가 시그니처 lock 을 우회하는 통로가 되지 않는다(어간 스캔 — job 과 계약 양쪽)."""
    offenders = sorted(
        name for name in pl.ExitThesis.__dataclass_fields__
        if any(stem in name.lower() for stem in _FORBIDDEN_PARAM_STEMS)
    )
    assert not offenders, f"ExitThesis 에 매도 금지 입력이 있다: {offenders}"
    signature = sorted(
        name for name in inspect.signature(submit_portfolio_admission).parameters
        if any(stem in name.lower() for stem in _FORBIDDEN_PARAM_STEMS)
    )
    assert not signature
    # 계획을 실을 수 있는 kind 는 편입·재목표뿐이고 제거 경로는 여전히 사유만 받는다.
    assert PortfolioAdmissionJob.__dataclass_fields__["exit_thesis"].default is None
