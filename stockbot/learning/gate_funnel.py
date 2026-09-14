"""SH-3.6 1단계 — 진입 게이트 **유지율 r** 계측(관측 전용·trade-inert).

왜 이 모듈이 필요한가(flow_V2/entry/plan.md §SH-3.6): 전환 판정표 49행의 유지율 r 이 전 게이트
`미측정`이다. 원인은 사유 원장(``entry_deny.v1``)이 **armed-but-denied 만** 담아 분모(그 게이트가
없었다면 통과했을 후보 수)가 원장 안에 없다는 것이다. r 없이는 √n 환산(필요 엣지 증가분
``1/√r - 1``)이 성립하지 않고, 따라서 이진 게이트 → 사이즈 스케일러 전환을 판정할 수 없다.

**이 모듈이 메우는 공백은 진입 단계뿐이다.** 스캔 단계(universe·data_quality·scout·stock_status·
classifier·specialist·rank_quota)는 이미 분모가 있다 — ``data/observe/reject_records/<mkt>_<date>.jsonl``
의 ``universe_baseline.universe_size`` + 행별 ``blocked_gate``
(:mod:`trade.learn.measurement.reject_tracker.models`). 같은 사실을 두 번 생산하지 않는다(원칙 3).
집계는 ``scripts/report_gate_funnel.py`` 가 두 소스를 한 표로 합친다.

남은 공백 = 진입 틱의 세 단계다. 어느 것도 후보별 통과 수를 영속하지 않는다:

==================  ==========================================  ===============================
stage               분자(기존 관측)                              분모(여기서 신설)
==================  ==========================================  ===============================
``activation``      ``EntryEvalRow.unmet``(조건별 미충족)        평가된 후보 수
``entry_confirm``   ``EntryEvalRow.entry_confirm_hold``(X-1/X-3) 평가된 후보 수
``entry_gate``      ``entry_deny.v1``(BLOCK/REJECT)             제출 시도까지 간 후보 수
==================  ==========================================  ===============================

설계 계약(위반하면 이 계측이 측정 대상을 오염시킨다):

1. **매매 무접촉.** tally 함수는 순수(입력 = 이미 계산된 관측 행)고, sink 는 결정이 전부 끝난 뒤
   pass 끝에서 1회 호출된다. 게이트 임계·판정·주문 경로를 읽지도 쓰지도 않는다.
2. **fail-soft.** write 실패는 절대 전파하지 않는다(:meth:`GateFunnelLedger.record`). 다만
   ``except: pass`` 는 금지 — 사유를 로거로 남기고, 유실 건수를 **다음 성공 행의
   ``write_failures_before``** 에 실어 표본 구멍이 조용히 정상으로 보이지 않게 한다(PRINCIPLES §3-O②).
3. **pass 단위 집계.** 후보별 1행이 아니라 pass 별 1행이다 — 5초 틱에 후보별로 append 하면 원장이
   사건 수가 아니라 **틱 수**를 세게 된다(``deny_ledger.record_once_per_day`` 가 같은 함정을 이미
   겪었다). r = Σpassed / Σentered 는 pass 집계로 그대로 복원된다.
4. **사유 카운터는 귀속 전용.** activation 은 한 후보가 여러 조건에 동시 미충족일 수 있어
   ``Σdenied ≥ entered - passed`` 다. r 은 항상 ``passed/entered`` 로만 계산한다(사유 합으로 r 을
   역산하면 과대 차단으로 읽힌다).
"""
from __future__ import annotations

from collections import Counter
from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Protocol

from stockbot.shared.paths import gate_funnel_log_path
from stockbot.shared.utils.log_partition import append_dated_jsonl
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

SCHEMA_VERSION = "gate_funnel.v1"

# stage 축 — plan.md SH-3.6 표의 게이트가 걸리는 진입 단계. 스캔 단계는 reject_records 소관이라
# 여기 없다(중복 생산 금지·모듈 docstring).
FUNNEL_STAGE_ACTIVATION = "activation"
FUNNEL_STAGE_ENTRY_CONFIRM = "entry_confirm"
FUNNEL_STAGE_ENTRY_GATE = "entry_gate"
FUNNEL_STAGES = (
    FUNNEL_STAGE_ACTIVATION,
    FUNNEL_STAGE_ENTRY_CONFIRM,
    FUNNEL_STAGE_ENTRY_GATE,
)


class _EvalLike(Protocol):
    """:class:`trade.infra.runtime.observe_loop.EntryEvalRow` 의 이 모듈이 읽는 부분집합.

    구조적 타입으로 받는 이유 = ``trade.learn`` → ``trade.infra.runtime`` import 순환 회피 + 테스트가
    런타임 전체를 세우지 않고 가짜 후보로 카운트를 검증할 수 있게 하기 위함이다."""

    activated: bool
    unmet: tuple[str, ...]
    entry_confirm_hold: str | None


class _SubmissionLike(Protocol):
    """:class:`stockbot.app.runtime.order_loop.EntrySubmissionRow` 의 읽는 부분집합."""

    submitted: bool
    action: str
    reason: str


@dataclass(frozen=True)
class GateFunnelTally:
    """한 stage 의 pass 집계. ``entered`` ≥ ``passed`` 불변식은 생성 시 강제(계측 버그 fail-loud).

    ``denied`` = 사유별 귀속 카운터(활성화처럼 한 후보가 여러 사유에 걸리면 합이 탈락 수보다 클 수
    있다 — 모듈 docstring 계약 4)."""

    stage: str
    entered: int
    passed: int
    denied: dict[str, int] = field(default_factory=dict)

    def __post_init__(self) -> None:
        if self.stage not in FUNNEL_STAGES:
            raise ValueError(f"stage must be one of {FUNNEL_STAGES}, got {self.stage!r}")
        if self.entered < 0 or self.passed < 0:
            raise ValueError(f"entered/passed must be >= 0, got {self.entered}/{self.passed}")
        if self.passed > self.entered:
            raise ValueError(f"passed({self.passed}) > entered({self.entered}) for {self.stage!r}")

    @property
    def denied_rows(self) -> int:
        """탈락한 후보 수(사유 카운터 합이 아니라 행 기준 — r 의 여집합)."""
        return self.entered - self.passed

    def to_dict(self) -> dict[str, Any]:
        return {
            "stage": self.stage,
            "entered": self.entered,
            "passed": self.passed,
            "denied": dict(sorted(self.denied.items())),
        }


def tally_activation(evals: Iterable[_EvalLike]) -> GateFunnelTally:
    """activation 단계 집계 — 분모 = 평가된 후보 전체, 분자 = ``activated``.

    사유 = ``unmet`` 의 조건 이름(plan.md B7~B14 의 activation 필수조건 축과 같은 어휘)."""
    entered = 0
    passed = 0
    denied: Counter[str] = Counter()
    for ev in evals:
        entered += 1
        if ev.activated:
            passed += 1
            continue
        for name in ev.unmet:
            denied[str(name)] += 1
    return GateFunnelTally(FUNNEL_STAGE_ACTIVATION, entered, passed, dict(denied))


def tally_entry_confirm(evals: Iterable[_EvalLike]) -> GateFunnelTally:
    """entry_confirm(X-1/X-3 발화 틱 확인) 집계 — 분모 = 평가된 후보 전체.

    ``evaluate_entry_confirm`` 은 dry-run 경로에서 **무조건** 호출되므로(observe_loop ``_dry_run_entry``·
    order_loop ``_evaluate_and_submit_entry``) 평가된 행 전부가 분모다. ``entry_confirm_hold`` 가
    None = PASS. ⚠️ X-1(RVOL·거래대금)은 breakout-family 에만 걸리므로 **사유별** r 을 원하면 분모를
    그 family 로 좁혀야 한다 — stage r 은 전 후보 기준이다(집계 스크립트가 이 주석을 표에 인쇄)."""
    entered = 0
    passed = 0
    denied: Counter[str] = Counter()
    for ev in evals:
        entered += 1
        hold = ev.entry_confirm_hold
        if hold is None:
            passed += 1
        else:
            denied[str(hold)] += 1
    return GateFunnelTally(FUNNEL_STAGE_ENTRY_CONFIRM, entered, passed, dict(denied))


def tally_entry_gate(submissions: Iterable[_SubmissionLike]) -> GateFunnelTally:
    """entry_gate(RiskEngine hard-block + decider REJECT + 사이징) 집계.

    분모 = 진입 평가까지 도달한 후보(``EntrySubmissionRow`` 가 만들어진 전부), 분자 = 실제 제출.
    사유 = ``"<action>:<reason>"``(BLOCK 의 HardBlockCode·REJECT 사유·``no_submit``/``submit_error``)
    — deny 원장의 action/reason 축과 같은 어휘라 두 소스를 교차 검증할 수 있다."""
    entered = 0
    passed = 0
    denied: Counter[str] = Counter()
    for sub in submissions:
        entered += 1
        if sub.submitted:
            passed += 1
        else:
            denied[f"{sub.action}:{sub.reason}"] += 1
    return GateFunnelTally(FUNNEL_STAGE_ENTRY_GATE, entered, passed, dict(denied))


@dataclass(frozen=True)
class GateFunnelRecord:
    """한 pass·한 stage 의 영속 행(``gate_funnel.v1``).

    ``source`` = ``"order"``(라이브 order_tick) | ``"observe"``(관측 pass). ``write_failures_before``
    = 이 행 직전까지 이 sink 가 **잃은 행 수**(0 = 무결) — 표본 구멍을 행 자신이 들고 다닌다."""

    at_utc: str
    trading_date: str
    source: str
    run_id: str | None
    tally: GateFunnelTally
    write_failures_before: int = 0

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": SCHEMA_VERSION,
            "at_utc": self.at_utc,
            "trading_date": self.trading_date,
            "source": self.source,
            "run_id": self.run_id,
            "write_failures_before": self.write_failures_before,
            **self.tally.to_dict(),
        }


def parse_funnel_record(d: Mapping[str, Any]) -> GateFunnelRecord:
    """to_dict round-trip 역함수(집계 스크립트·테스트용)."""
    return GateFunnelRecord(
        at_utc=str(d["at_utc"]),
        trading_date=str(d.get("trading_date", "")),
        source=str(d.get("source", "")),
        run_id=(str(d["run_id"]) if d.get("run_id") is not None else None),
        tally=GateFunnelTally(
            stage=str(d["stage"]),
            entered=int(d["entered"]),
            passed=int(d["passed"]),
            denied={str(k): int(v) for k, v in (d.get("denied") or {}).items()},
        ),
        write_failures_before=int(d.get("write_failures_before", 0)),
    )


class GateFunnelLedger:
    """pass 단위 funnel 집계의 fail-soft jsonl sink.

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(order=``data/ledger/<mode>``·shadow=
    ``counterfactual``) — ``entry_deny.jsonl``·``risk_score.jsonl`` 형제 위치라 파티션 firewall 을
    그대로 승계한다. ``append_dated_jsonl`` 이 일자 파티션(``gate_funnel-<date>.jsonl``)으로 라우팅."""

    def __init__(self, base_dir: str | Path) -> None:
        self._base_log = gate_funnel_log_path(base_dir)
        self._write_failures = 0

    @property
    def write_failures(self) -> int:
        """이 프로세스에서 유실한 행 수(0 = 무결). 다음 성공 행에 실려 원장에도 남는다."""
        return self._write_failures

    def record(
        self,
        tally: GateFunnelTally,
        *,
        trading_date: str,
        source: str,
        run_id: str | None = None,
        at_utc: str | None = None,
    ) -> bool:
        """1행 append — 기록 성공 True / 실패 False. **예외를 절대 전파하지 않는다**(계약 2).

        빈 pass(``entered == 0``)는 쓰지 않는다 — 후보 0인 틱이 정규장 대부분이라 그대로 쓰면 원장이
        r 이 아니라 틱 수로 가득 찬다(계약 3)."""
        if tally.entered == 0:
            return False
        rec = GateFunnelRecord(
            at_utc=at_utc or utc_now_iso(),
            trading_date=trading_date,
            source=source,
            run_id=run_id,
            tally=tally,
            write_failures_before=self._write_failures,
        )
        try:
            append_dated_jsonl(self._base_log, rec.to_dict())
        except Exception as exc:  # fail-soft: 계측 실패가 매매 pass 를 절대 깨지 않는다
            self._write_failures += 1
            log.warning(
                "gate_funnel_write_failed",
                extra={
                    "stage": tally.stage,
                    "source": source,
                    "error_type": type(exc).__name__,
                    "write_failures": self._write_failures,
                },
            )
            return False
        return True


def record_entry_funnel(
    ledger: GateFunnelLedger | None,
    *,
    evals: Iterable[_EvalLike],
    submissions: Iterable[_SubmissionLike] | None,
    trading_date: str,
    source: str,
    run_id: str | None = None,
) -> int:
    """한 pass 의 진입 단계 전부를 기록 — 기록된 행 수 반환. 호출부 1줄 계약(배선 중복 방지).

    ``ledger is None``(미배선 테스트/직접 구성 런타임) = 무동작·0. ``submissions is None`` = 주문
    경로가 없는 관측 pass → ``entry_gate`` stage 생략(없는 사실을 0 으로 날조하지 않는다).
    tally 산출 자체의 예외(입력 행이 계약을 깬 경우)도 여기서 삼킨다 — 계측이 pass 를 깨지 않는다."""
    if ledger is None:
        return 0
    rows = list(evals)
    written = 0
    try:
        tallies = [tally_activation(rows), tally_entry_confirm(rows)]
        if submissions is not None:
            tallies.append(tally_entry_gate(submissions))
    except Exception as exc:  # 계측 산출 실패도 매매 pass 무접촉(사유는 남긴다)
        log.warning(
            "gate_funnel_tally_failed",
            extra={"source": source, "error_type": type(exc).__name__},
        )
        return 0
    for tally in tallies:
        if ledger.record(tally, trading_date=trading_date, source=source, run_id=run_id):
            written += 1
    return written


__all__ = [
    "FUNNEL_STAGES",
    "FUNNEL_STAGE_ACTIVATION",
    "FUNNEL_STAGE_ENTRY_CONFIRM",
    "FUNNEL_STAGE_ENTRY_GATE",
    "SCHEMA_VERSION",
    "GateFunnelLedger",
    "GateFunnelRecord",
    "GateFunnelTally",
    "parse_funnel_record",
    "record_entry_funnel",
    "tally_activation",
    "tally_entry_confirm",
    "tally_entry_gate",
]
