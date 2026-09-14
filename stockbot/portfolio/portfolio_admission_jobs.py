"""KP-3b 포트폴리오 **편입/재목표/제거** typed job — 데스크 요청 → worker 단일 writer 가 원장에 적용.

## 왜 job 인가 (원장 2-writer 를 구조로 없앤다)

목표 원장(``portfolio_targets.json`` + ``portfolio_events.jsonl``)의 쓰기 경로는 read-modify-write 다:
현재 목표를 읽고 → 한 종목을 더하거나 빼고 → revision 을 올려 저장한다. 데스크(웹 프로세스)와
worker 가 **둘 다** 그 사이클을 돌면 :func:`~trade.shared.contracts.portfolio_ledger.save_target_set`
의 revision 가드가 TOCTOU 로 뚫린다(둘 다 rev 3 을 읽고 둘 다 rev 4 를 쓰면 한 쪽 편입이 조용히
사라진다 — KP-2b 검수 이연 ②).

그래서 이 모듈은 요청을 **파일 마커**로만 만든다: 데스크는 ``portfolio_admission_jobs/<id>.json`` 에
PENDING 을 쓰고(원장 무접촉), 워커 프로세스 하나가 그것을 읽어 원장에 적용한다(``analysis_jobs``
형제 관례). "워커는 하나뿐"은 문서가 아니라 **커널이 강제**한다 — 워커 기동 시 ``flock`` 배타 락
(``scripts/ops/stock_analysis_worker.acquire_single_writer_lock``)을 잡고 실패하면 즉시 종료한다.

## 부분 커밋 자가 치유 (저널 append 와 스냅샷 save 사이의 크래시)

두 write 사이에서 죽으면 스냅샷이 없거나 뒤처진 상태로 남는다. 그 상태에서 같은 종목을 다시
요청하면 "이미 목표에 있다" 검사가 **빈 스냅샷**을 보고 통과해 중복 ADD 가 저널에 쌓인다(영구 오염).
그래서 매 적용의 첫 단계에서 저널을 읽어 스냅샷이 뒤처졌으면
:func:`~trade.shared.contracts.portfolio_ledger.rebuild_target_set_from_journal` 로 복원한 뒤
이어서 적용한다(:func:`_resolve_current_targets`) — 크래시 창이 다음 요청에서 스스로 닫힌다.

## 재목표(RETARGET)의 방향 선언 — job 층은 원장을 읽지 않는다

비중 변경은 증액이냐 감축이냐에 따라 계약이 다르다(증액 = ADMIT 어휘 + admission 필수 · 감축 =
REMOVE 어휘). 그런데 요청을 만드는 시점의 job 층은 **현재 비중을 모른다** — 알려면 원장을 읽어야
하고, 그것을 데스크 프로세스에서 하면 위의 2-writer 회피가 무너진다(읽기만 해도 화면이 본 값과
워커가 적용할 값이 갈라진다). 그래서 요청은 방향을 **선언**한다:

  · ``analysis_revision`` 을 들고 오면 = **증액 선언**(리서치 재평가 근거 동봉 · 사유는 ADMIT 어휘)
  · 들고 오지 않으면 = **감축 선언**(사유는 REMOVE 어휘 · 빈 사유 거부)

워커는 그 선언을 원장의 실제 현재 비중과 대조해 **뒤집혔으면 거부**한다(:func:`_apply_retarget`).
화면이 4% 를 보고 2% 로 감축을 눌렀는데 그 사이 목표가 1% 가 됐다면 그 요청은 실제로는 증액이고,
증액에 필요한 근거가 없다 — 조용히 적용하면 "감축 사유가 붙은 증액"이 원장에 남는다.

## 🔴 매도 입력 하드 차단 (계약 라벨 차단의 **집행** 층 — KP-2b 검수 이연 ①)

계약(``portfolio_ledger.FORBIDDEN_REMOVE_INPUTS``)은 평단·수익률 순위를 **사유 라벨**에서 막지만,
그 값을 계산에 쓰는 것까지 막지는 못한다고 스스로 명시한다. 그 최종 집행이 여기다 — 이 모듈의
job 생성·적용 함수 **시그니처에 평단·pnl·수익률 관련 인자가 하나도 없다**. 제거 결정에 그 값을
넣으려면 함수 시그니처를 바꿔야 하고, 그 변경은
``tests/unit/test_portfolio_admission_jobs.py::test_the_sell_path_signatures_cannot_take_pnl_or_cost_basis_inputs``
가 즉시 잡는다(기관 트레이더도 매도에서 연 -80bp 를 잃고 원인이 그 현저성 휴리스틱이다 —
Akepanidtaworn, Journal of Finance 2023 [C]).

## 🔴 계획 없는 편입 금지 (KP-5a — 계획된 익절이 성립하는 유일한 근거)

ADMIT 은 :class:`~trade.shared.contracts.portfolio_ledger.ExitThesis` **없이는 만들어지지 않는다**.
계약(``PortfolioTarget.exit_thesis``)은 ``None`` 을 허용하지만(구 저널 재구성 보존) 이 경로는 거부한다 —
계약은 관대하고 경로는 엄격하다. 이유: owner 는 "수익 좋으면 익절"을 원하는데 매도 입력 하드 차단은
그대로다(아래 §매도 입력). 둘을 동시에 만족시키는 길은 **살 때 조건을 정해 원장에 박는 것** 하나뿐이고,
그래야 팔 때 평단·수익률 순위를 입력으로 쓸 일이 없다(§운용 철학 재정의 2항). 계획 없는 편입은 곧
계획 없는 매도를 낳는다.

계획은 ``TARGET_ADD`` 사건에도 실려 저널만으로 목표를 복원할 수 있고(부분 커밋 자가 치유), RETARGET 은
계획을 **선택적으로 갱신**한다(안 실으면 기존 계획이 그대로 보존된다 — 비중 변경이 계획을 지우지
않는다). 도달 판정·익절 집행은 여기가 아니라 KP-5b 소관이다.

## 경계

주문·제안을 만들지 않는다(집행 = KP-3d). 여기서 일어나는 일은 "무엇을 얼마 비중으로 들고 갈지"의
**목표** 기록뿐이고, 그 목표를 사기 위한 주문은 이 파일이 아는 바가 아니다.

동일가중 규율: 신규 편입 비중은 :data:`~trade.shared.contracts.portfolio_ledger.DEFAULT_CORE_TARGET_WEIGHT_FRAC`
(4% = 1/25) **고정**이고 요청이 그것을 고르지 않는다. RETARGET 은 그 고정값에서 벗어나는 유일한
경로이며 owner 재량 조정용이다 — 기계적 재정규화(편입 때마다 전 종목 1/N 재계산)는 여전히 하지
않는다(계약 모듈 :data:`DEFAULT_CORE_TARGET_WEIGHT_FRAC` 주석의 cascade 금지 근거 그대로).
"""
from __future__ import annotations

import math
import uuid
from dataclasses import dataclass, replace
from datetime import UTC, datetime
from enum import StrEnum
from pathlib import Path

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.shared.contracts.candidate_schema import SLEEVES
from stockbot.shared.contracts.company_analysis import CompanyAnalysisContractError
from stockbot.shared.contracts.portfolio_ledger import (
    ADMIT_REASONS,
    CAPITAL_BUCKET_CORE,
    DEFAULT_CORE_TARGET_WEIGHT_FRAC,
    EVENT_TARGET_ADD,
    EVENT_TARGET_REMOVE,
    EVENT_TARGET_RETARGET,
    FORBIDDEN_REMOVE_INPUTS,
    LEDGER_MISSING,
    LEDGER_MODES,
    LEDGER_UNREADABLE,
    REMOVE_REASONS,
    SINGLE_NAME_ENTRY_CAP_FRAC,
    TARGETS_RECONCILE_GAP,
    ExitThesis,
    PortfolioAdmission,
    PortfolioLedgerError,
    PortfolioLedgerEvent,
    PortfolioTarget,
    PortfolioTargetSet,
    append_ledger_event,
    load_ledger_events,
    load_target_set,
    rebuild_target_set_from_journal,
    reconcile_targets_with_journal,
    save_target_set,
)
from stockbot.shared.paths import (
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    company_analysis_path,
    portfolio_admission_job_path,
    portfolio_admission_jobs_dir,
)
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso

SCHEMA_VERSION = "portfolio_admission_job.v1"

# 편입 기본 사유. ADMIT 은 사유가 비면 이 값으로 채운다 — 데스크의 "포폴 편입" 버튼 한 번이 곧
# "core sleeve 로 장기 모아간다"는 선언이고, 그 라벨을 UI 가 매번 고르게 하면 어휘가 흔들린다.
DEFAULT_ADMIT_REASON_CODES: tuple[str, ...] = ("core_accumulation",)


class PortfolioAdmissionJobError(ValueError):
    """job 계약 위반. 원장 계약 위반(:class:`PortfolioLedgerError`)과 구분한다 — 전자는 요청이
    잘못된 것이고 후자는 그 요청이 만들 목표 집합이 불변식을 깨는 것이다."""


class PortfolioAdmissionKind(StrEnum):
    ADMIT = "ADMIT"          # 목표 신규 편입 → TARGET_ADD
    REMOVE = "REMOVE"        # 목표 제거 → TARGET_REMOVE
    RETARGET = "RETARGET"    # 기존 목표의 비중 변경 → TARGET_RETARGET


class PortfolioAdmissionJobStatus(StrEnum):
    PENDING = "PENDING"
    RUNNING = "RUNNING"
    SUCCEEDED = "SUCCEEDED"
    FAILED = "FAILED"


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise PortfolioAdmissionJobError(f"{name} is required")
    return value.strip()


def _iso(value: object, name: str) -> str:
    """tz-aware ISO-8601 → **UTC 정규화된 canonical isoformat**(원장 ``_utc_stamp`` 와 동일 규약).

    원문 오프셋을 그대로 두면(``+09:00`` 과 ``+00:00`` 이 섞이면) 문자열 정렬 소비자가 시간순을
    잘못 읽는다 — 같은 순간의 ``2026-08-04T11:00:00+09:00`` 이 ``2026-08-04T02:00:00+00:00`` 보다
    뒤로 간다. job 목록은 ``requested_at`` 문자열로 정렬되고 화면의 "최근 실패"도 ``completed_at``
    문자열로 정렬하므로, 정규화하지 않으면 순서가 시각과 어긋난다(정보 손실 0 — 같은 순간).
    """
    text = _text(value, name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise PortfolioAdmissionJobError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise PortfolioAdmissionJobError(f"{name} must include timezone")
    return parsed.astimezone(UTC).isoformat()


def _reason_codes(
    raw: object,
    vocabulary: frozenset[str],
    *,
    kind: PortfolioAdmissionKind,
    label: str | None = None,
) -> tuple[str, ...]:
    """사유 코드 검증. 금지 입력은 **미등록(unknown)과 다른 전용 메시지**로 조기 거부한다.

    원장 계약도 같은 것을 막지만 그 거부는 worker 가 job 을 적용할 때(= 사용자가 화면을 떠난 뒤)
    일어난다. 여기서 한 번 더 막아 요청 즉시 사용자에게 사유가 보이게 한다(같은 하드 차단의 앞단
    복제이지 완화가 아니다 — 뒤에서 계약이 다시 검증한다).

    ``label`` = 메시지에 쓸 요청 이름. RETARGET 은 한 kind 안에서 어휘가 둘(증액 = ADMIT · 감축 =
    REMOVE)이라 kind 이름만으로는 "무엇의 어휘인지"가 안 보인다.
    """
    if not isinstance(raw, tuple):
        raise PortfolioAdmissionJobError("reason_codes must be a tuple")
    codes: list[str] = []
    for index, item in enumerate(raw):
        code = _text(item, f"reason_codes[{index}]")
        if code in FORBIDDEN_REMOVE_INPUTS:
            raise PortfolioAdmissionJobError(
                f"reason_codes[{index}]: 매도 입력에서 수익률 순위·평단 대비는 하드 차단 — "
                f"{code!r} (Akepanidtaworn, Journal of Finance 2023 — 기관도 매도에서 연 -80bp, "
                "원인 = 현저성 휴리스틱). 제거·감축 사유는 원장 어휘로만 쓴다 — 계획된 익절이면 "
                f"편입 때 서명한 계획의 도달(thesis_target_reached)로 남긴다: {sorted(REMOVE_REASONS)}"
            )
        if code not in vocabulary:
            raise PortfolioAdmissionJobError(
                f"reason_codes[{index}] unknown reason code {code!r} for "
                f"{label or kind.value} — allowed: {sorted(vocabulary)}"
            )
        codes.append(code)
    if len(set(codes)) != len(codes):
        raise PortfolioAdmissionJobError(f"reason_codes has duplicates: {list(raw)!r}")
    return tuple(codes)


@dataclass(frozen=True)
class PortfolioAdmissionJob:
    """편입/제거 요청 1건 + terminal receipt(``AnalyzeSymbolJob`` 전이 규약 형제).

    kind 별 필수 입력:
      · ``ADMIT``     ``analysis_revision``(어떤 CompanyAnalysis revision 을 근거로 편입하나 —
        worker 가 그 revision 의 **실존**을 확인한다) + ``target_weight_frac``(요청 시점에 고정)
        + ``exit_thesis``(계획 없는 편입 금지 — 모듈 docstring §KP-5a).
      · ``REMOVE``    ``reason_codes`` 필수(빈 tuple 거부 — 사유 없는 제거는 원장이 아니다).
        ``exit_thesis`` 는 실을 수 없다(제거는 계획의 종료다).
      · ``RETARGET``  ``target_weight_frac`` 필수(0 초과 ~ 단일종목 캡 이하 — 0 은 제거이므로
        REMOVE 소관) + 방향 선언(모듈 docstring): ``analysis_revision`` 이 있으면 증액(사유 =
        ADMIT 어휘) · 없으면 감축(사유 = REMOVE 어휘, 빈 tuple 거부). ``exit_thesis`` 는 **선택**
        이고(계획 갱신) 없으면 원장의 기존 계획이 보존된다.

    ``target_weight_frac`` 을 요청에 박아두는 이유: 기본값 상수가 나중에 바뀌어도 **이미 제출된
    요청이 다른 비중으로 적용되지 않게** 하기 위해서다(요청과 적용 사이에 값이 흐르면 원장의
    "왜 4%였나"를 되짚을 수 없다).
    """

    request_id: str
    # ``actor`` 는 **표시·추적용 문자열**이지 권한 축이 아니다(서명·검증 없음). 이 데스크는 owner
    # 단독 사용이고 LLM/외부 job 제출 경로가 없어 지금은 그것으로 충분하다 — 다중 사용자나 자동
    # 제출자가 생기면 그때 권한 축(서명·역할)이 **새로 필요**하다(현 계약은 그것을 제공하지 않는다).
    actor: str
    kind: PortfolioAdmissionKind
    symbol: str
    mode: str
    requested_at: str
    sleeve: str = CAPITAL_BUCKET_CORE
    reason_codes: tuple[str, ...] = ()
    analysis_revision: str | None = None
    target_weight_frac: float | None = None
    exit_thesis: ExitThesis | None = None
    status: PortfolioAdmissionJobStatus = PortfolioAdmissionJobStatus.PENDING
    started_at: str | None = None
    completed_at: str | None = None
    applied_revision: int | None = None
    applied_weight_frac: float | None = None
    detail: str | None = None
    market: str = "KR"
    schema_version: str = SCHEMA_VERSION

    def __post_init__(self) -> None:
        if self.schema_version != SCHEMA_VERSION:
            raise PortfolioAdmissionJobError("unsupported portfolio admission job schema")
        try:
            portfolio_admission_job_path(Path("."), self.request_id)
        except ValueError as exc:
            raise PortfolioAdmissionJobError(str(exc)) from exc
        _text(self.actor, "actor")
        if not isinstance(self.kind, PortfolioAdmissionKind):
            raise PortfolioAdmissionJobError("kind must be PortfolioAdmissionKind")
        if not isinstance(self.status, PortfolioAdmissionJobStatus):
            raise PortfolioAdmissionJobError("status must be PortfolioAdmissionJobStatus")
        # 목표 원장은 KR·KRW 전용이다(계약 모듈 docstring) — 미장 목표는 us_flow 별도 트랙 소관.
        if self.market != "KR":
            raise PortfolioAdmissionJobError(
                "only KR portfolio admissions are supported (원장이 KRW 기준 — US 목표는 us_flow)"
            )
        # 심볼 규칙은 **분석 저장소 경로 검증기 재사용**이다. 6자리 숫자 정규식으로 좁히지 않는 이유는
        # 계약 모듈이 명시한 것과 같다(우선주·ETN·스팩 체계를 전수 확인하지 않았다 — 좁히면 정당한
        # 종목이 거부된다). traversal 안전만 이 검증기가 보장한다.
        try:
            company_analysis_path(Path("."), self.market, self.symbol)
        except ValueError as exc:
            raise PortfolioAdmissionJobError(str(exc)) from exc
        if self.symbol != self.symbol.strip():
            raise PortfolioAdmissionJobError(
                f"symbol must not have leading/trailing whitespace, got {self.symbol!r} "
                "(조용한 normalize 금지 — 같은 종목이 두 키로 갈라진다)"
            )
        if self.mode not in LEDGER_MODES:
            raise PortfolioAdmissionJobError(
                f"mode must be one of {sorted(LEDGER_MODES)}, got {self.mode!r}"
            )
        if self.sleeve not in SLEEVES:
            raise PortfolioAdmissionJobError(
                f"sleeve must be one of {sorted(SLEEVES)}, got {self.sleeve!r}"
            )
        # 시각은 **정규화해서 저장**한다(검증만 하고 버리면 원문 오프셋이 그대로 남아 문자열 정렬이
        # 시간순과 어긋난다 — 원장 ``_utc_stamp`` 와 같은 규약).
        object.__setattr__(self, "requested_at", _iso(self.requested_at, "requested_at"))
        for field_name in ("started_at", "completed_at"):
            value = getattr(self, field_name)
            if value is not None:
                object.__setattr__(self, field_name, _iso(value, field_name))

        if self.exit_thesis is not None and not isinstance(self.exit_thesis, ExitThesis):
            raise PortfolioAdmissionJobError(
                "exit_thesis must be an ExitThesis (dict 는 from_dict 가 계약으로 변환한다)"
            )

        if self.kind is PortfolioAdmissionKind.ADMIT:
            _text(self.analysis_revision, "analysis_revision")
            if self.exit_thesis is None:
                raise PortfolioAdmissionJobError(
                    "편입에는 exit thesis(목표가·도달 행동·무효화 조건·논지)가 필요합니다 — "
                    "계획 없는 편입은 계획 없는 매도를 낳습니다. 매도 시점에 평단·수익률로 "
                    "판단하지 않으려면 그 조건을 살 때 정해 원장에 남겨야 합니다"
                )
            weight = self.target_weight_frac
            if (
                isinstance(weight, bool)
                or not isinstance(weight, (int, float))
                or not (0.0 < float(weight) <= SINGLE_NAME_ENTRY_CAP_FRAC)
            ):
                raise PortfolioAdmissionJobError(
                    "ADMIT target_weight_frac must be > 0 and <= "
                    f"{SINGLE_NAME_ENTRY_CAP_FRAC} (단일종목 진입 캡), got {weight!r}"
                )
            codes = _reason_codes(self.reason_codes, ADMIT_REASONS, kind=self.kind)
            if not codes:
                raise PortfolioAdmissionJobError("ADMIT reason_codes must not be empty")
        elif self.kind is PortfolioAdmissionKind.RETARGET:
            weight = self.target_weight_frac
            if (
                isinstance(weight, bool)
                or not isinstance(weight, (int, float))
                or not (0.0 < float(weight) <= SINGLE_NAME_ENTRY_CAP_FRAC)
            ):
                raise PortfolioAdmissionJobError(
                    "RETARGET target_weight_frac must be > 0 and <= "
                    f"{SINGLE_NAME_ENTRY_CAP_FRAC} (단일종목 진입 캡), got {weight!r} — "
                    "0 으로 만드는 것은 제거이므로 REMOVE 로 요청한다"
                )
            # 방향 선언(모듈 docstring): 근거를 들고 오면 증액 · 아니면 감축. 실제 방향과의 대조는
            # 원장을 읽는 worker 가 한다(:func:`_apply_retarget`) — 여기서는 어휘만 가른다.
            if self.analysis_revision is None:
                codes = _reason_codes(
                    self.reason_codes, REMOVE_REASONS, kind=self.kind, label="RETARGET 감축",
                )
                if not codes:
                    raise PortfolioAdmissionJobError(
                        "RETARGET 감축 reason_codes must not be empty — 사유 없는 감축은 원장이 "
                        "아니다(증액이면 analysis_revision 을 실어 보낸다)"
                    )
            else:
                _text(self.analysis_revision, "analysis_revision")
                codes = _reason_codes(
                    self.reason_codes, ADMIT_REASONS, kind=self.kind, label="RETARGET 증액",
                )
                if not codes:
                    raise PortfolioAdmissionJobError("RETARGET 증액 reason_codes must not be empty")
        else:
            if self.analysis_revision is not None:
                raise PortfolioAdmissionJobError(
                    "REMOVE must not carry analysis_revision — 제거는 리서치 provenance 가 아니라 "
                    "제거 사유로 기록된다"
                )
            if self.target_weight_frac is not None:
                raise PortfolioAdmissionJobError(
                    "REMOVE must not carry target_weight_frac (제거 후 비중은 정의상 0)"
                )
            if self.exit_thesis is not None:
                raise PortfolioAdmissionJobError(
                    "REMOVE must not carry exit_thesis — 제거는 계획의 종료이지 갱신이 아니다"
                    "(계획된 익절이면 REMOVE 사유 thesis_target_reached 로 남긴다)"
                )
            codes = _reason_codes(self.reason_codes, REMOVE_REASONS, kind=self.kind)
            if not codes:
                raise PortfolioAdmissionJobError(
                    "REMOVE reason_codes must not be empty — 사유 없는 제거는 원장이 아니다"
                )

        if self.detail is not None and len(self.detail) > 300:
            raise PortfolioAdmissionJobError("detail exceeds 300 characters")
        result_fields = (self.applied_revision, self.applied_weight_frac)
        if self.status is PortfolioAdmissionJobStatus.PENDING:
            if self.started_at is not None or self.completed_at is not None or any(
                field is not None for field in result_fields
            ):
                raise PortfolioAdmissionJobError("PENDING job cannot carry execution/result fields")
        elif self.status is PortfolioAdmissionJobStatus.RUNNING:
            _text(self.started_at, "started_at")
            if self.completed_at is not None or any(
                field is not None for field in result_fields
            ):
                raise PortfolioAdmissionJobError("RUNNING job cannot carry terminal result fields")
        elif self.status is PortfolioAdmissionJobStatus.SUCCEEDED:
            _text(self.started_at, "started_at")
            _text(self.completed_at, "completed_at")
            if not isinstance(self.applied_revision, int) or isinstance(
                self.applied_revision, bool
            ) or self.applied_revision < 0:
                raise PortfolioAdmissionJobError(
                    "SUCCEEDED job requires the applied target-set revision"
                )
            # 적용 비중도 원장 계약과 **대칭**으로 검증한다(문자열·NaN·음수·캡 초과 거부) — receipt 의
            # 숫자가 원장이 받아줄 수 없는 값이면 화면과 원장이 다른 말을 하게 된다.
            weight = self.applied_weight_frac
            if (
                weight is None
                or isinstance(weight, bool)
                or not isinstance(weight, (int, float))
                or not math.isfinite(float(weight))
                or not (0.0 <= float(weight) <= SINGLE_NAME_ENTRY_CAP_FRAC)
            ):
                raise PortfolioAdmissionJobError(
                    "SUCCEEDED job requires a finite applied_weight_frac in "
                    f"[0, {SINGLE_NAME_ENTRY_CAP_FRAC}] (REMOVE 는 0.0), got {weight!r}"
                )
        else:  # FAILED
            _text(self.started_at, "started_at")
            _text(self.completed_at, "completed_at")
            if any(field is not None for field in result_fields):
                raise PortfolioAdmissionJobError(
                    "FAILED job cannot carry a successful ledger result"
                )
            _text(self.detail, "detail")

    def to_dict(self) -> dict[str, object]:
        return {
            "schema_version": self.schema_version,
            "request_id": self.request_id,
            "actor": self.actor,
            "kind": self.kind.value,
            "market": self.market,
            "symbol": self.symbol,
            "mode": self.mode,
            "requested_at": self.requested_at,
            "sleeve": self.sleeve,
            "reason_codes": list(self.reason_codes),
            "analysis_revision": self.analysis_revision,
            "target_weight_frac": self.target_weight_frac,
            "exit_thesis": None if self.exit_thesis is None else self.exit_thesis.to_dict(),
            "status": self.status.value,
            "started_at": self.started_at,
            "completed_at": self.completed_at,
            "applied_revision": self.applied_revision,
            "applied_weight_frac": self.applied_weight_frac,
            "detail": self.detail,
        }

    @classmethod
    def from_dict(cls, raw: object) -> PortfolioAdmissionJob:
        if not isinstance(raw, dict):
            raise PortfolioAdmissionJobError("portfolio admission job must be an object")
        # 미지 필드 거부(원장 계약 ``PortfolioTarget.from_dict`` 와 대칭). 스키마가 바뀌었는데
        # 버전을 안 올린 파일을 **조용히 부분 파싱**하면 새 필드가 무시된 채 원장에 적용된다 —
        # 예컨대 미래의 ``target_weight_override`` 를 흘리면 요청과 다른 비중이 기록된다.
        unknown = set(raw) - set(cls.__dataclass_fields__)
        if unknown:
            raise PortfolioAdmissionJobError(
                f"portfolio admission job has unknown fields: {sorted(unknown)}"
            )
        raw_thesis = raw.get("exit_thesis")
        try:
            # 계약 위반은 **원문 그대로** job 오류로 옮긴다 — 아래 광역 except 로 흘리면
            # "corrupt portfolio admission job" 한 줄이 되어 무엇이 잘못됐는지가 사라진다.
            thesis = None if raw_thesis is None else ExitThesis.from_dict(raw_thesis)
        except PortfolioLedgerError as exc:
            raise PortfolioAdmissionJobError(f"invalid exit_thesis: {exc}") from exc
        try:
            return cls(
                schema_version=raw.get("schema_version"),        # type: ignore[arg-type]
                request_id=str(raw["request_id"]),
                actor=str(raw["actor"]),
                kind=PortfolioAdmissionKind(str(raw["kind"])),
                market=str(raw["market"]),
                symbol=str(raw["symbol"]),
                mode=str(raw["mode"]),
                requested_at=str(raw["requested_at"]),
                sleeve=str(raw["sleeve"]),
                reason_codes=tuple(raw.get("reason_codes") or ()),
                analysis_revision=(
                    None if raw.get("analysis_revision") is None
                    else str(raw["analysis_revision"])
                ),
                target_weight_frac=raw.get("target_weight_frac"),
                exit_thesis=thesis,
                status=PortfolioAdmissionJobStatus(str(raw["status"])),
                started_at=None if raw.get("started_at") is None else str(raw["started_at"]),
                completed_at=(
                    None if raw.get("completed_at") is None else str(raw["completed_at"])
                ),
                applied_revision=raw.get("applied_revision"),
                applied_weight_frac=raw.get("applied_weight_frac"),
                detail=None if raw.get("detail") is None else str(raw["detail"]),
            )
        except PortfolioAdmissionJobError:
            raise
        except (KeyError, TypeError, ValueError) as exc:
            raise PortfolioAdmissionJobError(
                f"corrupt portfolio admission job: {exc}"
            ) from exc


@dataclass(frozen=True)
class PortfolioAdmissionJobCatalog:
    """디렉토리 전체 판독. 손상 파일은 **버리지 않고** ``errors`` 로 센다(파일 하나가 깨져도 나머지
    job 은 처리돼야 하고, 깨진 사실은 화면이 말해야 한다)."""

    jobs: tuple[PortfolioAdmissionJob, ...]
    errors: tuple[tuple[str, str], ...]


class PortfolioAdmissionJobStore:
    """job 파일 CRUD(``AnalyzeSymbolJobStore`` 형제). 원장은 건드리지 않는다."""

    def __init__(self, state_dir: str | Path) -> None:
        self._state_dir = Path(state_dir)

    def load(self, request_id: str) -> PortfolioAdmissionJob | None:
        raw = read_json_state(portfolio_admission_job_path(self._state_dir, request_id))
        if raw is JsonStateRead.MISSING:
            return None
        if raw is JsonStateRead.UNREADABLE:
            raise PortfolioAdmissionJobError(
                f"unreadable portfolio admission job: {request_id}"
            )
        job = PortfolioAdmissionJob.from_dict(raw)
        if job.request_id != request_id:
            raise PortfolioAdmissionJobError("job request_id does not match filename")
        return job

    def create(self, job: PortfolioAdmissionJob) -> PortfolioAdmissionJob:
        """멱등 생성. 같은 request_id 에 **다른 payload** 면 fail-loud(조용한 덮어쓰기 금지)."""
        existing = self.load(job.request_id)
        if existing is not None:
            if existing != job:
                raise PortfolioAdmissionJobError(
                    "request_id already exists with different payload"
                )
            return existing
        write_json(portfolio_admission_job_path(self._state_dir, job.request_id), job.to_dict())
        return job

    def start(self, request_id: str, *, started_at: str) -> PortfolioAdmissionJob:
        current = self.load(request_id)
        if current is None:
            raise PortfolioAdmissionJobError(f"job not found: {request_id}")
        if current.status is PortfolioAdmissionJobStatus.RUNNING:
            return current
        if current.status is not PortfolioAdmissionJobStatus.PENDING:
            raise PortfolioAdmissionJobError(f"terminal job cannot start: {request_id}")
        updated = replace(
            current, status=PortfolioAdmissionJobStatus.RUNNING, started_at=started_at
        )
        write_json(portfolio_admission_job_path(self._state_dir, request_id), updated.to_dict())
        return updated

    def succeed(
        self,
        request_id: str,
        *,
        completed_at: str,
        applied_revision: int,
        applied_weight_frac: float,
    ) -> PortfolioAdmissionJob:
        current = self.load(request_id)
        if current is None:
            raise PortfolioAdmissionJobError(f"job not found: {request_id}")
        if current.status is PortfolioAdmissionJobStatus.SUCCEEDED:
            return current
        if current.status is not PortfolioAdmissionJobStatus.RUNNING:
            raise PortfolioAdmissionJobError("only RUNNING jobs can succeed")
        updated = replace(
            current,
            status=PortfolioAdmissionJobStatus.SUCCEEDED,
            completed_at=completed_at,
            applied_revision=applied_revision,
            applied_weight_frac=applied_weight_frac,
        )
        write_json(portfolio_admission_job_path(self._state_dir, request_id), updated.to_dict())
        return updated

    def fail(self, request_id: str, *, completed_at: str, detail: str) -> PortfolioAdmissionJob:
        current = self.load(request_id)
        if current is None:
            raise PortfolioAdmissionJobError(f"job not found: {request_id}")
        if current.status is PortfolioAdmissionJobStatus.FAILED:
            return current
        if current.status is not PortfolioAdmissionJobStatus.RUNNING:
            raise PortfolioAdmissionJobError("only RUNNING jobs can fail")
        updated = replace(
            current,
            status=PortfolioAdmissionJobStatus.FAILED,
            completed_at=completed_at,
            detail=detail[:300] or "portfolio admission worker failed",
        )
        write_json(portfolio_admission_job_path(self._state_dir, request_id), updated.to_dict())
        return updated

    def load_all(self) -> PortfolioAdmissionJobCatalog:
        root = portfolio_admission_jobs_dir(self._state_dir)
        if not root.exists():
            return PortfolioAdmissionJobCatalog((), ())
        jobs: list[PortfolioAdmissionJob] = []
        errors: list[tuple[str, str]] = []
        for path in sorted(root.glob("*.json")):
            try:
                job = self.load(path.stem)
            except (OSError, PortfolioAdmissionJobError, ValueError) as exc:
                errors.append((path.name, str(exc)[:300]))
                continue
            if job is not None:
                jobs.append(job)
        return PortfolioAdmissionJobCatalog(
            tuple(sorted(jobs, key=lambda item: (item.requested_at, item.request_id))),
            tuple(errors),
        )

    def pending(self) -> tuple[PortfolioAdmissionJob, ...]:
        return tuple(
            job
            for job in self.load_all().jobs
            if job.status is PortfolioAdmissionJobStatus.PENDING
        )


def submit_portfolio_admission(
    state_dir: str | Path,
    *,
    kind: str | PortfolioAdmissionKind,
    symbol: str,
    actor: str,
    mode: str = "counterfactual",
    analysis_revision: str | None = None,
    reason_codes: tuple[str, ...] | None = None,
    sleeve: str = CAPITAL_BUCKET_CORE,
    target_weight_frac: float | None = None,
    exit_thesis: ExitThesis | None = None,
    request_id: str | None = None,
    requested_at: str | None = None,
) -> PortfolioAdmissionJob:
    """편입/재목표/제거 요청 마커 생성(원장 무접촉 · 데스크가 호출하는 유일 진입점).

    🔴 이 시그니처에는 평단·수익률 순위·미실현손익 인자가 **없다**(모듈 docstring 의 매도 입력 하드
    차단). 제거·감축 요청이 들고 갈 수 있는 것은 :data:`REMOVE_REASONS` 어휘의 사유뿐이다.

    ``exit_thesis`` 는 그 차단의 예외가 아니라 **전제**다: 목표가는 편입 시점에 정하는 **미래 계획**
    이고 매도 시점의 평단·수익률 입력이 아니다(모듈 docstring §KP-5a). ADMIT 은 필수 · RETARGET 은
    선택(갱신) · REMOVE 는 금지이며, 그 판정은 job 계약(``__post_init__``)이 한다.
    """
    resolved_kind = (
        kind if isinstance(kind, PortfolioAdmissionKind) else PortfolioAdmissionKind(str(kind))
    )
    codes = tuple(reason_codes) if reason_codes is not None else ()
    if resolved_kind is PortfolioAdmissionKind.ADMIT:
        if not codes:
            codes = DEFAULT_ADMIT_REASON_CODES
        if target_weight_frac is None:
            target_weight_frac = DEFAULT_CORE_TARGET_WEIGHT_FRAC
    elif resolved_kind is PortfolioAdmissionKind.RETARGET:
        # 증액(= 근거 동봉)만 기본 사유를 채운다 — ADMIT 과 대칭이고 어휘가 흔들리지 않는다.
        # 감축은 기본값이 없다: 무엇을 근거로 줄였는지가 그 요청의 본체다.
        # ``target_weight_frac`` 도 기본값을 채우지 않는다 — "얼마로" 가 재목표 요청 자체다.
        if analysis_revision is not None and not codes:
            codes = DEFAULT_ADMIT_REASON_CODES
    # 🔴 심볼은 **조용히 다듬지 않는다**(``portfolio_ledger._symbol`` 과 같은 규율): ``"005930 "`` 을
    # strip 해서 통과시키면 화면이 보낸 값과 원장에 남는 값이 달라지고, 반대로 원장 계약이 공백을
    # 거부하는 것과 여기가 어긋나 "요청은 성공했는데 적용은 실패"가 반복된다. 형식 문제는 요청
    # 시점에 fail-loud 로 드러낸다.
    raw_symbol = str(symbol)
    if raw_symbol != raw_symbol.strip() or not raw_symbol.strip():
        raise PortfolioAdmissionJobError(
            f"symbol must not have leading/trailing whitespace and must be non-empty, "
            f"got {symbol!r} (조용한 normalize 금지 — 원장 계약과 어휘가 갈라진다)"
        )
    job = PortfolioAdmissionJob(
        request_id=request_id or f"padmit-{uuid.uuid4().hex}",
        actor=actor,
        kind=resolved_kind,
        symbol=raw_symbol,
        mode=mode,
        requested_at=requested_at or utc_now_iso(),
        sleeve=sleeve,
        reason_codes=codes,
        analysis_revision=analysis_revision,
        target_weight_frac=target_weight_frac,
        exit_thesis=exit_thesis,
    )
    return PortfolioAdmissionJobStore(state_dir).create(job)


# ══════════════════════════════════════════════════════════════════════════════════════
# 적용 (worker 전용 — 원장 단일 writer)
# ══════════════════════════════════════════════════════════════════════════════════════

def _resolve_current_targets(
    mode: str, ledger_dir: str | Path | None
) -> PortfolioTargetSet | None:
    """현재 목표 집합을 **저널과 대조해** 해소한다. 필요하면 중단된 커밋을 먼저 복원(save)한다.

    스냅샷만 보면 안 되는 이유(CR-1·CR-7): 저널 append 와 스냅샷 save 사이에서 죽으면 스냅샷은
    ``MISSING``(또는 뒤처짐)인데 저널에는 사건이 있다. 그 상태에서 같은 종목을 다시 요청하면
    "이미 목표에 있다" 검사가 빈 스냅샷을 보고 통과해 **중복 ADD** 가 저널에 쌓인다(원장 영구 오염).
    그래서 매 적용의 첫 단계로 저널을 읽어:

      ① 스냅샷 MISSING + 저널 0건        = 진짜 첫 편입(None 반환)
      ② 스냅샷 MISSING + 저널 사건 있음  = 중단된 커밋 → 저널로 재구성해 **저장**하고 그 위에서 계속
      ③ 스냅샷 revision < 저널 최대      = 부분 커밋 → 같은 방식으로 복원
      ④ 그 외                            = 스냅샷 그대로

    저널을 **못 믿는 상태**(error·malformed·다른 파티션 혼입)면 아무것도 하지 않고 raise 한다.
    두 가지 이유가 있다: (a) 못 읽은 사건을 없는 것으로 세고 재구성하면 목표가 조용히 사라진다
    (b) crash-tail(개행 없이 끊긴 마지막 줄)에 그대로 append 하면 그 줄과 새 줄이 한 줄로 붙어
    **둘 다** 깨진다(``append_jsonl`` 은 파일 끝에 그대로 쓴다). 수리는 사람이 한다.
    """
    read = load_target_set(mode=mode, ledger_dir=ledger_dir)
    if read.status == LEDGER_UNREADABLE:
        raise PortfolioLedgerError(
            f"{read.error or '목표 원장 판독 불가.'} 손상 원장 위에 편입/제거를 쓰지 않는다."
        )
    log = load_ledger_events(mode=mode, ledger_dir=ledger_dir)
    if log.error is not None:
        raise PortfolioLedgerError(
            f"{log.error} 저널을 신뢰할 수 없어 새 사건을 append 하지 않는다."
        )
    if log.malformed or log.mode_mismatch:
        raise PortfolioLedgerError(
            f"포트폴리오 사건 저널에 판독 불가 줄 {log.malformed}건·다른 파티션 사건 "
            f"{log.mode_mismatch}건이 있다 — 절단된 꼬리에 append 하면 그 줄까지 깨지므로 수리 "
            "전에는 편입/제거를 적용하지 않는다."
        )

    # 적용 **전에** 정합 센서를 돌린다(KP-3d): 뒤처짐은 아래에서 자가 치유하지만, 그 밖의 GAP
    # (스냅샷 revision 이 저널보다 **앞섬** · 저널 이력 없는 목표 · sleeve/근거 불일치)은 저널 replay 로
    # 복원할 수 없는 오염이다. 그 위에 새 revision 을 얹으면 오염이 영구 고착되므로 여기서 멈춘다.
    verdict = reconcile_targets_with_journal(read, log)
    if verdict.status == TARGETS_RECONCILE_GAP:
        journal_max_rev = max((event.revision for event in log.events), default=None)
        snapshot_rev = read.target_set.revision if read.target_set is not None else None
        recoverable = (
            journal_max_rev is not None
            and (snapshot_rev is None or snapshot_rev < journal_max_rev)
            and not verdict.unexpected_in_snapshot
            and not verdict.journal_anomalies
        )
        if not recoverable:
            raise PortfolioLedgerError(
                f"목표 원장 정합 GAP — {verdict.note or '사유 미상'} 저널 replay 로 복원할 수 없는 "
                "어긋남이라 이 상태 위에 새 revision 을 쓰지 않는다(수리 후 재요청)."
            )

    current = read.target_set if read.status != LEDGER_MISSING else None
    journal_max = max((event.revision for event in log.events), default=None)
    behind = journal_max is not None and (
        current is None or current.revision < journal_max
    )
    if not behind:
        return current
    # 중단된 커밋 자가 치유: 저널이 SSOT 이므로 그것으로 파생 투영을 다시 만든다. 재구성이 불가능한
    # 저널(모순·구 사건)이면 rebuild 가 fail-loud 하고 job 은 그 사유로 FAILED 가 된다.
    rebuilt = rebuild_target_set_from_journal(log.events, mode=mode)
    save_target_set(rebuilt, ledger_dir=ledger_dir)
    return rebuilt


def _verified_admission(
    observe_dir: str | Path, job: PortfolioAdmissionJob, *, asof_utc: str
) -> PortfolioAdmission:
    """편입 provenance **실존 확인** — KP-2b 계약이 "여기서 보지 않는다"고 명시한 그 지점이다.

    계약(:class:`PortfolioAdmission`)이 강제하는 것은 식별자 문자열의 존재까지고, 그 revision 이
    실제 저장된 CompanyAnalysis 를 가리키는지는 배선 지점(= 여기) 소관이다. 요청이 든 revision 과
    저장소의 현재 revision 이 다르면 **거부**한다: 화면이 보던 근거와 원장에 남을 근거가 달라지면
    "왜 편입했나"를 되짚을 수 없다(재분석으로 revision 이 올라갔으면 새 화면에서 다시 요청한다).
    """
    revision = job.analysis_revision
    if revision is None:                                  # __post_init__ 이 이미 막지만 방어
        raise PortfolioLedgerError("ADMIT job has no analysis_revision")
    try:
        # 판독기는 never-raise 가 아니다: 손상 파일·계약 위반은 CompanyAnalysisContractError 로 온다
        # (파일 부재만 None). 그것을 "분석 없음"으로 강등하면 손상이 조용히 편입 거부 사유로 둔갑한다.
        analysis = CompanyAnalysisStore(observe_dir).load(job.market, job.symbol)
    except CompanyAnalysisContractError as exc:
        raise PortfolioLedgerError(
            f"{job.symbol} 종목분석 판독 실패({type(exc).__name__}) — 편입 근거를 확인할 수 없다: "
            f"{exc}"
        ) from exc
    if analysis is None:
        raise PortfolioLedgerError(
            f"{job.symbol} 의 저장된 종목분석이 없다 — 편입은 리서치 산출물 실존이 전제다"
            "(분석을 먼저 실행한다)"
        )
    if analysis.revision != revision:
        raise PortfolioLedgerError(
            f"{job.symbol} 종목분석 revision 불일치 — 요청 {revision!r} · 저장소 "
            f"{analysis.revision!r}. 재분석으로 근거가 바뀌었으니 새 분석 화면에서 다시 편입한다."
        )
    return PortfolioAdmission(
        source="COMPANY_ANALYSIS", asof_utc=asof_utc, analysis_revision=revision
    )


def _commit(
    event: PortfolioLedgerEvent,
    target_set: PortfolioTargetSet,
    *,
    ledger_dir: str | Path | None,
) -> None:
    """저널 append → 스냅샷 save. **이 순서는 고정이다.**

    저널이 SSOT 이고 스냅샷은 그 파생 투영이므로, 둘 사이에서 크래시하면 남아야 할 것은 "사건은
    났는데 투영이 아직"(스냅샷이 뒤처짐)이지 그 반대가 아니다. 반대 순서로 쓰면 사건 이력 없는
    목표(= 근거를 잃은 목표)가 원장에 남는다. 뒤처진 스냅샷은
    :func:`~trade.shared.contracts.portfolio_ledger.reconcile_targets_with_journal` 이 GAP 으로 잡아
    화면에 띄운다(KP-3a 센서) — 조용히 어긋나지 않는다.
    """
    append_ledger_event(event, ledger_dir=ledger_dir)
    save_target_set(target_set, ledger_dir=ledger_dir)


def _apply_admit(
    job: PortfolioAdmissionJob,
    *,
    observe_dir: str | Path,
    ledger_dir: str | Path | None,
    now_iso: str,
) -> tuple[int, float]:
    current = _resolve_current_targets(job.mode, ledger_dir)
    existing = current.by_symbol() if current is not None else {}
    if job.symbol in existing:
        held = existing[job.symbol]
        raise PortfolioLedgerError(
            f"{job.symbol} 은 이미 목표에 있다(비중 {held.target_weight_frac:.4f}) — 비중 변경은 "
            "RETARGET 경로 소관이고 편입은 신규 종목에만 쓴다"
        )
    weight = float(job.target_weight_frac or 0.0)
    admission = _verified_admission(observe_dir, job, asof_utc=now_iso)
    target = PortfolioTarget(
        symbol=job.symbol,
        sleeve=job.sleeve,
        target_weight_frac=weight,
        admission=admission,
        added_date=market_trading_date("KR"),
        reason_codes=job.reason_codes,
        # 계획 없는 편입은 job 계약이 이미 거부했다(모듈 docstring §KP-5a) — 여기까지 온 ADMIT 은
        # 언제나 계획을 들고 있다.
        exit_thesis=job.exit_thesis,
    )
    revision = (current.revision if current is not None else 0) + 1
    # 새 집합을 **먼저 조립**한다 = 캡·satellite 합·총합 불변식이 여기서 걸린다. 저널에 사건을 쓴 뒤
    # 집합이 거부되면 근거 없는 사건만 남으므로, 검증은 언제나 write 앞이다.
    updated = PortfolioTargetSet(
        revision=revision,
        asof_utc=now_iso,
        mode=job.mode,
        targets=((*current.targets, target) if current is not None else (target,)),
    )
    _commit(
        PortfolioLedgerEvent(
            kind=EVENT_TARGET_ADD,
            symbol=job.symbol,
            mode=job.mode,
            revision=revision,
            asof_utc=now_iso,
            reason_codes=job.reason_codes,
            weight_after_frac=weight,
            admission=admission,
            note=f"desk admission by {job.actor} (job {job.request_id})",
            # 저널만으로 스냅샷을 재구성할 수 있게 sleeve·계획을 각인한다(부분 커밋 자가 치유의 전제).
            sleeve=job.sleeve,
            exit_thesis=job.exit_thesis,
        ),
        updated,
        ledger_dir=ledger_dir,
    )
    return revision, weight


def _apply_remove(
    job: PortfolioAdmissionJob, *, ledger_dir: str | Path | None, now_iso: str
) -> tuple[int, float]:
    current = _resolve_current_targets(job.mode, ledger_dir)
    if current is None:
        raise PortfolioLedgerError(
            "목표 원장이 아직 없다 — 제거할 목표가 존재하지 않는다"
        )
    existing = current.by_symbol()
    if job.symbol not in existing:
        raise PortfolioLedgerError(
            f"{job.symbol} 은 현재 목표 집합(rev {current.revision})에 없다 — 없는 목표는 제거할 수 없다"
        )
    before = existing[job.symbol].target_weight_frac
    revision = current.revision + 1
    updated = PortfolioTargetSet(
        revision=revision,
        asof_utc=now_iso,
        mode=job.mode,
        targets=tuple(t for t in current.targets if t.symbol != job.symbol),
    )
    _commit(
        PortfolioLedgerEvent(
            kind=EVENT_TARGET_REMOVE,
            symbol=job.symbol,
            mode=job.mode,
            revision=revision,
            asof_utc=now_iso,
            reason_codes=job.reason_codes,
            weight_before_frac=before,
            weight_after_frac=0.0,
            note=f"desk removal by {job.actor} (job {job.request_id})",
            sleeve=existing[job.symbol].sleeve,
        ),
        updated,
        ledger_dir=ledger_dir,
    )
    return revision, 0.0


def _apply_retarget(
    job: PortfolioAdmissionJob,
    *,
    observe_dir: str | Path,
    ledger_dir: str | Path | None,
    now_iso: str,
) -> tuple[int, float]:
    """기존 목표의 비중 변경 → ``TARGET_RETARGET`` 사건 + 그 종목만 갈아끼운 새 목표 집합.

    세 가지가 여기서 걸린다.

    ① **목표 실존** — 없는 목표의 비중은 바꿀 수 없다(신규는 ADMIT). 편입 경로와 대칭이다.
    ② **무변화 거부** — 계약도 ``before == after`` 를 거부하지만 그 메시지는 "사건이 아니다"까지고
       사용자가 무엇을 잘못했는지는 말하지 않는다. 여기서 현재 비중을 실어 먼저 거부한다.
    ③ **방향 대조**(모듈 docstring) — 요청이 선언한 방향(근거 유무)과 원장의 실제 방향이 뒤집혔으면
       거부한다. 화면이 4% 를 보고 2% 감축을 눌렀는데 그 사이 목표가 1% 가 됐다면 그 요청은 실제로는
       증액이고 증액 근거가 없다. 계약도 결국 막지만(증액 admission 필수 · 어휘 불일치) 그 거부는
       "unknown reason code" 로 나와 **왜 막혔는지가 사라진다**.

    새 목표는 :func:`~trade.shared.contracts.portfolio_ledger.rebuild_target_set_from_journal` 의
    RETARGET 재생과 **같은 규칙**으로 조립한다(비중·admission[증액만 교체]·exit_thesis[요청이 실어준
    경우만 교체]만 바뀌고 sleeve·편입일·편입 사유는 보존) — 두 경로가 다른 목표를 만들면 크래시
    복원이 스냅샷을 조용히 바꿔버린다.
    sleeve 는 ``job.sleeve`` 가 아니라 **원장의 현재 sleeve** 를 쓴다: 재목표는 비중만 다루고 자본
    버킷 이동(CORE ↔ satellite)은 제거 후 재편입 소관이다(조용한 버킷 이동 = satellite 상한 왜곡).
    """
    current = _resolve_current_targets(job.mode, ledger_dir)
    if current is None:
        raise PortfolioLedgerError(
            "목표 원장이 아직 없다 — 비중을 바꿀 목표가 존재하지 않는다(편입은 ADMIT)"
        )
    existing = current.by_symbol()
    held = existing.get(job.symbol)
    if held is None:
        raise PortfolioLedgerError(
            f"{job.symbol} 은 현재 목표 집합(rev {current.revision})에 없다 — 목표 없음, "
            "편입은 ADMIT 경로다"
        )
    before = held.target_weight_frac
    after = float(job.target_weight_frac or 0.0)
    if after == before:
        raise PortfolioLedgerError(
            f"{job.symbol} 은 이미 목표비중 {before:.4f} 다 — 변경 없는 재목표는 사건이 아니다"
        )
    increase = after > before
    declared_increase = job.analysis_revision is not None
    if increase and not declared_increase:
        raise PortfolioLedgerError(
            f"{job.symbol} 감축 요청인데 실제로는 증액이다(현재 {before:.4f} → 요청 {after:.4f}) — "
            "화면이 본 비중이 그 사이 바뀌었다. 증액은 리서치 재평가 근거(분석 revision)가 필요하니 "
            "화면을 새로고침해 다시 요청한다"
        )
    if not increase and declared_increase:
        raise PortfolioLedgerError(
            f"{job.symbol} 증액 요청인데 실제로는 감축이다(현재 {before:.4f} → 요청 {after:.4f}) — "
            "화면이 본 비중이 그 사이 바뀌었다. 감축은 제거 사유가 필요하니 화면을 새로고침해 다시 "
            "요청한다"
        )
    # 증액 근거는 ADMIT 과 **같은 실존 확인**을 통과해야 한다(요청 revision = 저장소 현재 revision).
    admission = _verified_admission(observe_dir, job, asof_utc=now_iso) if increase else None
    target = PortfolioTarget(
        symbol=held.symbol,
        sleeve=held.sleeve,
        target_weight_frac=after,
        admission=admission or held.admission,
        added_date=held.added_date,          # 편입일은 재목표로 바뀌지 않는다
        reason_codes=held.reason_codes,      # 편입 사유는 목표에, 재목표 사유는 사건에 남는다
        # 계획은 요청이 새 것을 실어준 경우에만 갈아끼운다 — 비중만 바꾸는 재목표가 편입 때 서명한
        # 계획을 지우면 그 종목의 계획된 익절 근거가 조용히 사라진다.
        exit_thesis=job.exit_thesis or held.exit_thesis,
    )
    revision = current.revision + 1
    # 집합을 **먼저 조립**해 캡·집중·총합 불변식을 통과시킨 뒤에 쓴다(_apply_admit 과 같은 순서).
    updated = PortfolioTargetSet(
        revision=revision,
        asof_utc=now_iso,
        mode=job.mode,
        targets=tuple(target if t.symbol == job.symbol else t for t in current.targets),
    )
    _commit(
        PortfolioLedgerEvent(
            kind=EVENT_TARGET_RETARGET,
            symbol=job.symbol,
            mode=job.mode,
            revision=revision,
            asof_utc=now_iso,
            reason_codes=job.reason_codes,
            weight_before_frac=before,
            weight_after_frac=after,
            admission=admission,
            note=(
                f"desk retarget by {job.actor} ({'증액' if increase else '감축'}"
                f"{'·계획 갱신' if job.exit_thesis is not None else ''}, "
                f"job {job.request_id})"
            ),
            sleeve=held.sleeve,
            # 갱신분만 사건에 싣는다(없으면 None) — replay 의 ``event.exit_thesis or current`` 규칙과
            # 짝이라 저널 재생이 스냅샷과 같은 계획을 낸다.
            exit_thesis=job.exit_thesis,
        ),
        updated,
        ledger_dir=ledger_dir,
    )
    return revision, after


def apply_portfolio_admission_job(
    state_dir: str | Path,
    observe_dir: str | Path,
    *,
    request_id: str,
    ledger_dir: str | Path | None = None,
    now_iso: str | None = None,
) -> PortfolioAdmissionJob:
    """PENDING job 하나를 원장에 적용(worker 전용 · 단일 writer).

    🔴 시그니처 lock: 평단·수익률·미실현손익 인자가 **없다**. 제거 판단에 그 값이 필요해지는 순간
    이 함수의 시그니처를 바꿔야 하고 그 변경은 테스트가 거부한다(모듈 docstring).

    PENDING 이 아닌 job 은 그대로 반환한다 — 특히 **RUNNING 은 자동 재시도하지 않는다**: 워커가
    저널 append 와 스냅샷 save 사이에서 죽었을 수 있고, 그 상태에서 재적용하면 같은 사건이 저널에
    두 번 들어간다(정합 센서가 GAP·중복 ADD 로 띄우면 사람이 판단한다).
    """
    store = PortfolioAdmissionJobStore(state_dir)
    job = store.load(request_id)
    if job is None:
        raise PortfolioAdmissionJobError(f"job not found: {request_id}")
    if job.status is not PortfolioAdmissionJobStatus.PENDING:
        return job
    stamp = now_iso or utc_now_iso()
    running = store.start(request_id, started_at=stamp)
    try:
        if running.kind is PortfolioAdmissionKind.ADMIT:
            revision, weight = _apply_admit(
                running, observe_dir=observe_dir, ledger_dir=ledger_dir, now_iso=stamp
            )
        elif running.kind is PortfolioAdmissionKind.RETARGET:
            revision, weight = _apply_retarget(
                running, observe_dir=observe_dir, ledger_dir=ledger_dir, now_iso=stamp
            )
        else:
            revision, weight = _apply_remove(running, ledger_dir=ledger_dir, now_iso=stamp)
    except (PortfolioLedgerError, ValueError, OSError) as exc:
        # 계약 에러는 **그대로** 싣는다(조용한 조정·요약 금지 — 왜 거부됐는지가 화면에 보여야 한다).
        return store.fail(
            request_id, completed_at=utc_now_iso(), detail=f"{type(exc).__name__}: {exc}"
        )
    return store.succeed(
        request_id,
        completed_at=utc_now_iso(),
        applied_revision=revision,
        applied_weight_frac=weight,
    )


def drain_portfolio_admission_jobs(
    state_dir: str | Path | None = None,
    observe_dir: str | Path | None = None,
    *,
    ledger_dir: str | Path | None = None,
) -> tuple[PortfolioAdmissionJob, ...]:
    """PENDING 전부를 요청 순서대로 적용하고 처리한 job 들을 반환(worker 루프용).

    한 job 의 실패는 그 job 만 FAILED 로 남기고 나머지를 계속 처리한다(fail-soft). job 파일 자체가
    깨져 목록에서 빠진 것은 :meth:`PortfolioAdmissionJobStore.load_all` 의 ``errors`` 에 남는다.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    observe = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    store = PortfolioAdmissionJobStore(root)
    processed: list[PortfolioAdmissionJob] = []
    for job in store.pending():
        processed.append(apply_portfolio_admission_job(
            root, observe, request_id=job.request_id, ledger_dir=ledger_dir
        ))
    return tuple(processed)


__all__ = [
    "DEFAULT_ADMIT_REASON_CODES",
    "PortfolioAdmissionJob",
    "PortfolioAdmissionJobCatalog",
    "PortfolioAdmissionJobError",
    "PortfolioAdmissionJobStatus",
    "PortfolioAdmissionJobStore",
    "PortfolioAdmissionKind",
    "apply_portfolio_admission_job",
    "drain_portfolio_admission_jobs",
    "submit_portfolio_admission",
]
