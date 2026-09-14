"""날짜파티션 로그 파일명 + span-glob 공통 헬퍼 (flow D4 — 모든 로그 클래스 1소스).

append-only jsonl 로그를 ``<stem>-YYYY-MM-DD.jsonl`` 날짜파티션으로 쓰면 닫힌 날짜=immutable →
클래스별 안전 압축/cutoff(retention)가 가능해진다(단일 누적 파일은 일부삭제·활성 압축 불가). 이 모듈은
파일명 규약과 span-glob 을 **1소스**로 둔다(trade_events·risk_score·rvol_band·alerts·reconciliation 공용).

- ``dated_log_filename(stem, session_date)``: None=legacy ``<stem>.jsonl``(byte-identical default),
  YYYY-MM-DD=``<stem>-<date>.jsonl``. date 포맷 검증 fail-loud(경로 주입 차단).
- ``dated_log_partition_paths(dir, stem)``: legacy 단일 + ``<stem>-*.jsonl``(결정론 정렬·.gz 미포함=raw-only).
  swing/cross-day 페어링·rolling-window 이력은 전 파티션 span 으로 보존(reader 가 합쳐 읽는다).
"""
from __future__ import annotations

import re
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.markets.kr.calendar.market_session import KST
from stockbot.shared.utils.atomic_json import append_jsonl, utc_now_iso

_DATE_RE = re.compile(r"\d{4}-\d{2}-\d{2}")
_KST = KST  # canonical tz SSOT(market_session.py) — 리터럴 재선언 금지


def dated_log_filename(stem: str, session_date: str | None) -> str:
    """``None`` → legacy ``<stem>.jsonl``(전환 前 byte-identical); ``YYYY-MM-DD`` → ``<stem>-<date>.jsonl``.

    잘못된 date(오포맷·경로 주입)는 fail-loud(파일명 무결성·hidden-clock 금지)."""
    if session_date is None:
        return f"{stem}.jsonl"
    d = session_date.strip()
    if not _DATE_RE.fullmatch(d):
        raise ValueError(f"session_date must be YYYY-MM-DD, got {session_date!r}")
    return f"{stem}-{d}.jsonl"


def dated_log_glob(stem: str) -> str:
    """날짜파티션 span-glob 패턴(legacy ``<stem>.jsonl`` 은 하이픈 부재로 미매칭=이중집계 차단)."""
    return f"{stem}-*.jsonl"


def dated_log_partition_paths(log_dir: str | Path, stem: str) -> list[Path]:
    """파티션 디렉토리의 ``<stem>`` 파일들 — legacy 단일 + 날짜파티션, 결정론 정렬(legacy 먼저→날짜 오름차순).

    ``build_*`` reader/멱등 dedup 이 전 파티션을 합쳐 읽으므로 전환 중 orphan 0. .gz(압축본)은 미포함
    (raw-only·아카이브) — retention 이 닫힌 날짜를 gzip 하면 live read 에서 빠지나 물리 보존(gunzip 복구)."""
    d = Path(log_dir)
    if not d.is_dir():
        return []
    paths: list[Path] = []
    legacy = d / f"{stem}.jsonl"
    if legacy.is_file():
        paths.append(legacy)
    paths.extend(sorted(p for p in d.glob(dated_log_glob(stem)) if p.is_file()))
    return paths


def kst_partition_date(at_utc: str) -> str | None:
    """UTC ISO ts → KST ``YYYY-MM-DD`` 파티션 키. 파싱 불가/naive → None(legacy fallback·날조 금지).

    record 자체 timestamp 로 파티션을 자기-라우팅(per-tick bind 불요·cross-midnight 자동 정확)할 때 쓴다
    — alerts/reconciliation 처럼 write 시점 ts 를 가진 audit 로그. KR 세션(UTC 00-06h)엔 KST 캘린더일=거래일."""
    try:
        dt = datetime.fromisoformat(at_utc)
    except (ValueError, TypeError):
        return None
    if dt.tzinfo is None:
        return None
    return dt.astimezone(_KST).strftime("%Y-%m-%d")


def dated_partition_path(base_log: Path, at_utc: str) -> Path:
    """``<dir>/<stem>.jsonl`` 기준 경로 + write-시점 UTC ts → ``<dir>/<stem>-<KST date>.jsonl``.

    ts 파싱 불가 시 legacy ``<stem>.jsonl``(fallback·날조 금지). record-ts 자기-라우팅으로 per-tick bind 없이
    cross-midnight 정확(각 record 가 자기 날짜 파티션으로)."""
    return base_log.parent / dated_log_filename(base_log.stem, kst_partition_date(at_utc))


def append_dated_jsonl(base_log: Path, record: dict[str, Any]) -> None:
    """write-시점 ``at_utc`` 를 stamp(없으면)하고 그 KST 날짜 파티션으로 append(자기-라우팅·per-tick bind 불요).

    audit 로그(alerts/reconciliation 등) 공용 — 닫힌 날짜 immutable → retention. record 에 이미 at_utc 가
    있으면 그걸 파티션 키로(중복 stamp 안 함). I/O 오류 처리는 호출부 책임(이 함수는 append_jsonl 위임)."""
    at = str(record.get("at_utc") or utc_now_iso())
    out = record if "at_utc" in record else {"at_utc": at, **record}
    append_jsonl(dated_partition_path(base_log, at), out)


__all__ = [
    "append_dated_jsonl",
    "dated_log_filename",
    "dated_log_glob",
    "dated_log_partition_paths",
    "dated_partition_path",
    "kst_partition_date",
]
