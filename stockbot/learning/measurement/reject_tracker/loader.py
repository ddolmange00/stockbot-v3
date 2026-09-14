"""reject jsonl 로더 — 오염 cohort fail-closed 가드 (Track2 forward verdict 입구).

reject 영속(scan_runner→GateChainRecorder)이 매 record에 reject_context=
{selection_policy, git_sha, scan_mode}를 각인한다. forward verdict 측정은 **같은 코드버전·
같은 랭킹정책** cohort만 비교해야 의미가 있다(pre-Stage-1 날조 reject나 정책 변경 전후 혼합
= 오염). 이 로더가 fail-closed로 격리한다:
  - git_sha != expected           → 제외(다른 코드버전)
  - selection_policy != expected  → 제외(다른 랭킹 정책)
  - git_sha == "unknown"          → 제외(provenance 불명, git 불가 환경 산출물)

dedup: (scan_id, symbol) first-wins. 같은 scan이 같은 종목을 두 번 reject = 버그/중복 append
방어(append_jsonl은 lock-free라 수동 재실행이 스케줄과 겹치면 중복 가능 — PHASES Codex 가드).
다른 거래일 같은 종목은 scan_id가 달라 보존된다.
"""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from stockbot.learning.measurement.reject_tracker.models import RejectRecord
from stockbot.shared.utils.atomic_json import read_jsonl
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_UNKNOWN_GIT_SHA = "unknown"


@dataclass(frozen=True)
class LoadResult:
    """로드 결과 + 제외 회계(silent drop 금지 — 무엇이 왜 빠졌는지 표면화)."""

    records: tuple[RejectRecord, ...]
    excluded_contaminated: int   # cohort 불일치 / provenance 불명
    excluded_duplicate: int      # (scan_id, symbol) 중복
    excluded_parse_error: int    # from_dict 실패(구스키마/깨진 dict)

    @property
    def loaded_count(self) -> int:
        return len(self.records)


def _is_clean_cohort(
    rec: RejectRecord, expected_git_sha: str, expected_selection_policy: str
) -> bool:
    ctx = rec.reject_context
    git_sha = ctx.get("git_sha")
    if not git_sha or git_sha == _UNKNOWN_GIT_SHA:
        return False  # provenance 불명 = fail-closed 제외
    if git_sha != expected_git_sha:
        return False
    return ctx.get("selection_policy") == expected_selection_policy


def load_reject_records(
    path: str | Path,
    *,
    expected_git_sha: str,
    expected_selection_policy: str,
) -> LoadResult:
    """reject jsonl → 검증·정제된 RejectRecord 목록.

    오염 cohort fail-closed 제외 + (scan_id, symbol) dedup(first-wins) + from_dict 실패 skip.
    파일 부재 → 빈 결과. JSON 라인 자체 손상은 read_jsonl이 raise(데이터 무결성 표면화).

    expected_git_sha=="unknown"/빈값은 거부(ValueError) — provenance 없는 cohort를 의도 측정
    하려는 설정 오류 방지(불명 데이터로 결론 금지, 원칙 A).
    """
    if not expected_git_sha or expected_git_sha == _UNKNOWN_GIT_SHA:
        raise ValueError("expected_git_sha must be a real sha (not empty/'unknown')")
    if not expected_selection_policy:
        raise ValueError("expected_selection_policy required")

    rows = read_jsonl(path)
    accepted: list[RejectRecord] = []
    seen: set[tuple[str, str]] = set()
    contaminated = duplicate = parse_error = 0

    for row in rows:
        try:
            rec = RejectRecord.from_dict(row)
        except (KeyError, ValueError, TypeError) as exc:
            parse_error += 1
            log.warning("reject_loader: skipping unparseable record: %s", exc)
            continue
        if not _is_clean_cohort(rec, expected_git_sha, expected_selection_policy):
            contaminated += 1
            continue
        key = (rec.scan_id, rec.symbol)
        if key in seen:
            duplicate += 1
            continue
        seen.add(key)
        accepted.append(rec)

    return LoadResult(
        records=tuple(accepted),
        excluded_contaminated=contaminated,
        excluded_duplicate=duplicate,
        excluded_parse_error=parse_error,
    )
