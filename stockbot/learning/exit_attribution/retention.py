"""flow D4-S3 — 날짜파티션 retention planner (순수·결정론·I/O 무접촉).

D4-S2 가 trade_events 를 ``trade_events-YYYY-MM-DD.jsonl`` 날짜파티션으로 쓴 뒤(닫힌 날짜=immutable),
이 모듈은 *어느 파티션을 압축/삭제할지* 결정한다(순수 plan). 실제 gzip/unlink I/O 와 launchd 스케줄은
``scripts/run_retention.py`` 가 ``--apply`` 시에만 수행(dry-run 기본).

설계 불변식:
  - **trade_events 삭제 금지**(감사필수): ``TRADE_EVENTS_POLICY.delete_after_days = None`` → DELETE 액션 0.
    90일 後 gzip 압축만(가역·gunzip 복구). 압축본(.gz)은 raw-only reader 가 미포함(live cohort 에서 빠지나
    물리 보존) — "압축=아카이브"는 plan 의 결정(cohort §39·``trade_event_partition_paths`` .gz 미포함).
  - **활성 파티션 미접촉**(2중 가드): ①파일명 date >= today(오늘 파티션) ②mtime date >= today(최근 기록 —
    장수명 데몬이 닫힌-date 파티션에 append 했을 방어; S1/S2 회전으로 사실상 불가하나 defense-in-depth).
  - **legacy 미접촉**: date 없는 ``trade_events.jsonl`` 은 닫힘 판정 불가 → 절대 미선택(planner 가 매칭 안 함).
  - **멱등**: 이미 .gz 면 SKIP_COMPRESSED. DELETE 는 trade_events 무관(정책 None) — 향후 cutoff 클래스용.
"""
from __future__ import annotations

import re
from dataclasses import dataclass
from datetime import date
from enum import StrEnum
from pathlib import Path

from stockbot.learning.exit_attribution.journal_writer import TRADE_EVENTS_STEM


class RetentionOp(StrEnum):
    COMPRESS = "compress"            # 닫힌 raw 파티션 → gzip(가역·아카이브)
    DELETE = "delete"               # cutoff 초과 raw/gz 삭제(클래스별·trade_events 제외)
    KEEP = "keep"                   # retention 윈도우 내 — 유지
    SKIP_ACTIVE = "skip_active"     # 오늘 파티션 / 최근 기록 mtime — 미접촉
    SKIP_COMPRESSED = "skip_compressed"  # 이미 .gz — 압축 멱등


@dataclass(frozen=True)
class RetentionPolicy:
    """한 데이터 클래스(파일 stem)의 retention 티어. ``delete_after_days=None`` = 영구 보존(삭제 금지).

    ``separator``: 파일명 ``<stem><sep><date>.jsonl`` 구분자. 대부분 ``-``(trade_events 등),
    reject_records 는 ``<market>_<date>.jsonl`` 이라 ``_``."""

    stem: str
    compress_after_days: int
    delete_after_days: int | None  # None = NEVER delete (audit-required, e.g. trade_events)
    separator: str = "-"

    def __post_init__(self) -> None:
        if self.compress_after_days < 0:
            raise ValueError(f"compress_after_days must be >= 0, got {self.compress_after_days}")
        if self.delete_after_days is not None:
            if self.delete_after_days < 0:
                raise ValueError(f"delete_after_days must be >= 0, got {self.delete_after_days}")
            if self.delete_after_days < self.compress_after_days:
                raise ValueError(
                    "delete_after_days must be >= compress_after_days "
                    f"({self.delete_after_days} < {self.compress_after_days})"
                )


# trade_events: 무한 보존·90일 後 압축만(감사필수·삭제 금지). flow/10_exit_attribution/plan.md retention 표.
TRADE_EVENTS_POLICY = RetentionPolicy(
    stem=TRADE_EVENTS_STEM, compress_after_days=90, delete_after_days=None
)
# risk_score·rvol_band: 동적 임계 텔레메트리(30-90일·raw drop 허용). DynamicThresholdTracker 는 rolling
# window 라 최근 미압축 파티션만 읽음 → 30d後 압축·90d後 삭제가 임계 계산에 영향 없음(flow/10_exit_attribution/plan.md retention).
RISK_SCORE_POLICY = RetentionPolicy(
    stem="risk_score_log", compress_after_days=30, delete_after_days=90
)
RVOL_BAND_POLICY = RetentionPolicy(
    stem="rvol_band_log", compress_after_days=30, delete_after_days=90
)
# band_transitions(DK-18 S2-①): 진입 밴드 전이 관측 원장(ABORT 사유·마크·좌표). 수리 효과의 사후 검증
# 표본이라 삭제하지 않고 90d 後 gzip 압축만(first5m_volume 동형 — 리플레이/측정이 압축본도 읽는다).
BAND_TRANSITION_POLICY = RetentionPolicy(
    stem="band_transitions", compress_after_days=90, delete_after_days=None
)
# alerts: 운영자-주의 CRITICAL 디버그/텔레메트리(14-30일). reconciliation: 운영 감사(1-2년·삭제 아니오·압축만).
ALERTS_POLICY = RetentionPolicy(stem="alerts", compress_after_days=7, delete_after_days=30)
RECONCILIATION_POLICY = RetentionPolicy(
    stem="reconciliation_log", compress_after_days=30, delete_after_days=None
)
DEFAULT_POLICIES: tuple[RetentionPolicy, ...] = (
    TRADE_EVENTS_POLICY,
    RISK_SCORE_POLICY,
    RVOL_BAND_POLICY,
    BAND_TRANSITION_POLICY,
    ALERTS_POLICY,
    RECONCILIATION_POLICY,
)
# reject_records: 측정/리서치(90-180일). ``<market>_<date>.jsonl``(separator="_"·별도 dir
# measurement_reject_records). owner 결정=gzip 압축(dep-free·가역)·180d後 cutoff 삭제. parquet 롤업은 후속
# (pyarrow dep). DEFAULT_POLICIES 와 별개(다른 dir) — run_retention 이 reject_dir 에 따로 적용.
REJECT_POLICY = RetentionPolicy(
    stem="KR", compress_after_days=90, delete_after_days=180, separator="_"
)
# first5m_volume(S01-Q3): future v2 RVOL(첫5분 거래량 14d warm-up) 측정 원장. 무한 보존·90d 後 gzip 압축만
# (rolling 14d warm-up 이 최근 미압축 파티션만 읽음 → 압축이 계산에 무영향·trade_events 동형 삭제 금지).
# 별도 dir(shared/first5m_volume·모드 무관·factor_snapshots/reject 선례) — DEFAULT_POLICIES(모드 log_dir) 밖.
FIRST5M_VOLUME_POLICY = RetentionPolicy(
    stem="first5m_volume", compress_after_days=90, delete_after_days=None
)


@dataclass(frozen=True)
class PartitionFile:
    """한 날짜파티션 파일의 retention 판단 입력(순수). I/O 층(run_retention)이 os.stat 으로 채운다."""

    path: Path
    file_date: date       # 파일명에서 파싱한 파티션 날짜
    mtime_date: date      # 마지막 수정 시각의 (KST) 날짜 — 활성 가드용
    compressed: bool      # .gz 여부


@dataclass(frozen=True)
class RetentionAction:
    path: Path
    op: RetentionOp
    reason: str


def _partition_re(stem: str, separator: str = "-") -> re.Pattern[str]:
    # <stem><sep>YYYY-MM-DD.jsonl[.gz] — legacy <stem>.jsonl 은 sep 부재로 미매칭(닫힘 판정 불가→미접촉).
    return re.compile(
        rf"^{re.escape(stem)}{re.escape(separator)}(\d{{4}}-\d{{2}}-\d{{2}})\.jsonl(\.gz)?$"
    )


def parse_partition_file(
    path: Path, stem: str, mtime_date: date, *, separator: str = "-"
) -> PartitionFile | None:
    """파일명이 ``<stem><sep><date>.jsonl[.gz]`` 면 PartitionFile, 아니면 None(legacy/무관 파일 미접촉)."""
    m = _partition_re(stem, separator).match(path.name)
    if m is None:
        return None
    try:
        file_date = date.fromisoformat(m.group(1))
    except ValueError:
        return None  # 형식상 매칭됐으나 비현실 날짜(예: 2026-13-99) — 미접촉(보수)
    return PartitionFile(
        path=path, file_date=file_date, mtime_date=mtime_date, compressed=m.group(2) is not None
    )


def plan_file(pf: PartitionFile, policy: RetentionPolicy, *, today: date) -> RetentionAction:
    """한 파티션 파일의 retention 액션(순수·결정론). 활성 가드 → cutoff 삭제 → 압축 → 유지 순."""
    # 활성 가드(2중): 오늘 파티션 / 최근 기록 — 절대 미접촉.
    if pf.file_date >= today or pf.mtime_date >= today:
        return RetentionAction(pf.path, RetentionOp.SKIP_ACTIVE, "active (today partition or recently written)")
    age_days = (today - pf.file_date).days
    # cutoff 삭제(클래스별·trade_events 는 delete_after_days=None → 절대 미진입).
    if policy.delete_after_days is not None and age_days >= policy.delete_after_days:
        return RetentionAction(pf.path, RetentionOp.DELETE, f"age {age_days}d >= delete_after {policy.delete_after_days}d")
    if pf.compressed:
        return RetentionAction(pf.path, RetentionOp.SKIP_COMPRESSED, "already gzip-compressed")
    if age_days >= policy.compress_after_days:
        return RetentionAction(pf.path, RetentionOp.COMPRESS, f"age {age_days}d >= compress_after {policy.compress_after_days}d")
    return RetentionAction(pf.path, RetentionOp.KEEP, f"age {age_days}d within retention window")


def plan_partition_dir(
    files: list[PartitionFile], policy: RetentionPolicy, *, today: date
) -> list[RetentionAction]:
    """한 파티션 디렉토리·한 정책의 모든 파일에 대한 액션 리스트(결정론·path 정렬).

    안전 불변식 재확인: 정책이 영구 보존(delete_after_days=None)이면 DELETE 액션이 하나도 없어야 한다
    (trade_events 삭제 금지의 코드-레벨 집행·날조 방지)."""
    actions = [plan_file(pf, policy, today=today) for pf in sorted(files, key=lambda f: f.path.name)]
    if policy.delete_after_days is None:
        assert not any(a.op is RetentionOp.DELETE for a in actions), (
            f"policy {policy.stem!r} 영구 보존(delete_after_days=None)인데 DELETE 액션 생성 — 불변식 위반"
        )
    return actions


__all__ = [
    "ALERTS_POLICY",
    "BAND_TRANSITION_POLICY",
    "DEFAULT_POLICIES",
    "FIRST5M_VOLUME_POLICY",
    "RECONCILIATION_POLICY",
    "REJECT_POLICY",
    "RISK_SCORE_POLICY",
    "RVOL_BAND_POLICY",
    "TRADE_EVENTS_POLICY",
    "PartitionFile",
    "RetentionAction",
    "RetentionOp",
    "RetentionPolicy",
    "parse_partition_file",
    "plan_file",
    "plan_partition_dir",
]
