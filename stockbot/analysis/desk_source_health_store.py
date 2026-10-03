"""Cross-process refresh leases and durable desk source health."""

from __future__ import annotations

import sqlite3
from collections.abc import Iterator
from contextlib import contextmanager
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any


def _utc_iso(value: datetime) -> str:
    if value.tzinfo is None:
        value = value.replace(tzinfo=UTC)
    return value.astimezone(UTC).isoformat()


def _age_seconds(then: str | None, now: datetime) -> float | None:
    if not then:
        return None
    try:
        parsed = datetime.fromisoformat(then.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return max(0.0, round((now.astimezone(UTC) - parsed.astimezone(UTC)).total_seconds(), 3))


# 결과가 "실데이터를 실었는가"의 어휘.  설계된 정직 blank(UNAVAILABLE_NO_APPROVED_MODEL 등)와
# 자격증명 미배선(UNAVAILABLE_NO_CREDENTIALS)은 예외가 아니라 **정상 종료**지만 데이터는 없다.
# 이런 결과에 last_success_at 을 찍으면 화면 age_s 가 0 이 되어 "방금 실데이터를 받았다"고 거짓말한다.
_BLANK_STATUS_PREFIXES = ("UNAVAILABLE", "UNSUPPORTED", "NOT_", "MISSING", "SKIPPED", "DISABLED")
_BLANK_STATUSES = frozenset({"EMPTY", "PENDING", "NO_DATA", "NONE", "BLANK"})

LEASE_EXPIRED_ERROR_CODE = "SOURCE_LEASE_EXPIRED"


def is_data_bearing_status(status: str | None) -> bool:
    """True 면 이번 결과가 실데이터를 실었다는 뜻(=``last_success_at`` 갱신 자격).

    PARTIAL 은 일부 하위 소스가 실패했어도 행이 실제로 들어온 상태라 data-bearing 이다.  대신
    ``status`` 컬럼이 PARTIAL 로 남아 화면이 열화를 볼 수 있다.
    """
    normalized = str(status or "").strip().upper()
    if not normalized or normalized in _BLANK_STATUSES:
        return False
    return not normalized.startswith(_BLANK_STATUS_PREFIXES)


class DeskSourceHealthStore:
    """Serialize source refreshes across runner and analysis-worker processes."""

    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with self._connect() as connection:
            connection.executescript(
                """
                CREATE TABLE IF NOT EXISTS desk_source_health (
                  source TEXT PRIMARY KEY,
                  status TEXT NOT NULL,
                  last_attempt_at TEXT,
                  last_success_at TEXT,
                  row_count INTEGER,
                  error_code TEXT,
                  error TEXT,
                  next_retry_at TEXT,
                  lease_until TEXT,
                  updated_at_utc TEXT NOT NULL
                );
                """
            )
            # fencing token 은 후행 추가 컬럼이다.  기존 DB 는 ALTER 로 승계하고 토큰 0 에서 시작해
            # 다음 claim 이 1 을 발급한다(좀비 프로세스가 들고 있던 "토큰 없음"은 어떤 claim 과도
            # 일치하지 않아 자동으로 무효가 된다).
            columns = {
                str(row["name"])
                for row in connection.execute("PRAGMA table_info(desk_source_health)")
            }
            if "lease_token" not in columns:
                connection.execute(
                    "ALTER TABLE desk_source_health ADD COLUMN lease_token INTEGER NOT NULL DEFAULT 0"
                )

    @contextmanager
    def _connect(self) -> Iterator[sqlite3.Connection]:
        """연결 하나 = 호출 하나. 블록이 끝나면 커밋/롤백 뒤 **연결을 닫는다**.

        ``sqlite3.Connection`` 의 ``with`` 는 트랜잭션만 끝내고 연결은 닫지 않으며, 연결의 문장
        캐시가 연결 자신을 참조하는 순환이라 참조 카운트로도 풀리지 않는다 — 순환 GC 전까지 파일
        핸들이 남아 refresh 축 수만큼 쌓인다(맥 기본 fd 한도 256 에서 ``unable to open database file``).
        """
        connection = sqlite3.connect(self.path, timeout=10.0, isolation_level=None)
        try:
            connection.row_factory = sqlite3.Row
            connection.execute("PRAGMA journal_mode=WAL")
            connection.execute("PRAGMA busy_timeout=10000")
            with connection:
                yield connection
        finally:
            connection.close()

    def claim(
        self,
        source: str,
        *,
        now: datetime,
        lease_seconds: int = 300,
        force_due: bool = False,
    ) -> int | None:
        """Atomically claim a due source and return that lease's fencing token.

        반환 = 이번 lease 의 토큰(1 부터 증가) 또는 ``None``(다른 프로세스가 점유 중이거나 아직
        cadence 가 안 됨). ``force_due`` 는 앱 시작 1회처럼 cadence 만 건너뛰며, 살아 있는 다른
        lease 는 항상 존중한다. 토큰은 ``succeed``/``fail`` 이 요구한다 — lease 가 만료돼 다른
        프로세스가 재claim 한 뒤 좀비가 결과를 쓰면 그 쓰기는 0행으로 기각된다.
        마지막 성공 상태는 건드리지 않는다.
        """
        now_iso = _utc_iso(now)
        lease_until = _utc_iso(now + timedelta(seconds=max(1, lease_seconds)))
        with self._connect() as connection:
            connection.execute("BEGIN IMMEDIATE")
            row = connection.execute(
                "SELECT next_retry_at, lease_until, lease_token FROM desk_source_health WHERE source=?",
                (source,),
            ).fetchone()
            if row is not None and (
                (row["lease_until"] and row["lease_until"] > now_iso)
                or (
                    not force_due
                    and row["next_retry_at"]
                    and row["next_retry_at"] > now_iso
                )
            ):
                connection.execute("COMMIT")
                return None
            token = 1 if row is None else int(row["lease_token"] or 0) + 1
            connection.execute(
                """
                INSERT INTO desk_source_health (
                  source, status, last_attempt_at, lease_until, lease_token, updated_at_utc
                ) VALUES (?, 'RUNNING', ?, ?, ?, ?)
                ON CONFLICT(source) DO UPDATE SET
                  status='RUNNING', last_attempt_at=excluded.last_attempt_at,
                  lease_until=excluded.lease_until, lease_token=excluded.lease_token,
                  updated_at_utc=excluded.updated_at_utc
                """,
                (source, now_iso, lease_until, token, now_iso),
            )
            connection.execute("COMMIT")
        return token

    def succeed(
        self,
        source: str,
        *,
        now: datetime,
        cadence_seconds: int,
        token: int,
        row_count: int | None = None,
        status: str = "OK",
    ) -> bool:
        """Record a completed attempt.  ``False`` = 이 lease 가 더는 내 것이 아니라 기록이 기각됨.

        ``last_success_at`` 은 결과가 실데이터를 실었을 때만 전진한다(``is_data_bearing_status``).
        설계된 정직 blank 는 실패가 아니므로 ``next_retry_at`` 은 그대로 cadence 를 따르고
        (재시도 폭주 금지) 오류 필드도 세우지 않는다 — 대신 ``status`` 와 옛 ``last_success_at``
        이 남아 화면이 "언제 마지막으로 실데이터가 있었는지"를 그대로 읽는다.
        """
        now_iso = _utc_iso(now)
        next_retry = _utc_iso(now + timedelta(seconds=max(1, cadence_seconds)))
        with self._connect() as connection:
            cursor = connection.execute(
                """
                UPDATE desk_source_health SET
                  status=?,
                  last_success_at=CASE WHEN ? THEN ? ELSE last_success_at END,
                  row_count=?, error_code=NULL, error=NULL,
                  next_retry_at=?, lease_until=NULL, updated_at_utc=?
                WHERE source=? AND lease_token=?
                """,
                (
                    status,
                    1 if is_data_bearing_status(status) else 0,
                    now_iso,
                    row_count,
                    next_retry,
                    now_iso,
                    source,
                    int(token),
                ),
            )
            return cursor.rowcount == 1

    def fail(
        self,
        source: str,
        *,
        now: datetime,
        error: str,
        token: int,
        retry_seconds: int = 60,
        error_code: str = "SOURCE_REFRESH_ERROR",
    ) -> bool:
        """Record a failed attempt.  ``False`` = lease 상실로 기록이 기각됨(호출부가 로그로 알린다)."""
        now_iso = _utc_iso(now)
        next_retry = _utc_iso(now + timedelta(seconds=max(1, retry_seconds)))
        with self._connect() as connection:
            cursor = connection.execute(
                """
                UPDATE desk_source_health SET
                  status='ERROR', error_code=?, error=?, next_retry_at=?, lease_until=NULL,
                  updated_at_utc=? WHERE source=? AND lease_token=?
                """,
                (error_code, error, next_retry, now_iso, source, int(token)),
            )
            return cursor.rowcount == 1

    def snapshot(self, *, now: datetime) -> dict[str, Any]:
        """Operator view.  additive 필드만 늘린다 — 스키마는 계속 ``desk_source_health.v1``.

        ``age_s`` = 마지막 **실데이터** 성공 이후 경과, ``attempt_age_s`` = 마지막 **시도** 이후
        경과.  둘을 분리해야 "방금 돌았지만 데이터는 여전히 없음"이 화면에서 구분된다.
        lease 가 만료됐는데 RUNNING 으로 남은 행은 프로세스가 죽은 것이므로 ``stalled`` 로 드러낸다.
        """
        now_iso = _utc_iso(now)
        with self._connect() as connection:
            rows = connection.execute(
                "SELECT * FROM desk_source_health ORDER BY source"
            ).fetchall()
        sources: dict[str, dict[str, Any]] = {}
        for row in rows:
            values = dict(row)
            values.pop("updated_at_utc", None)
            values.pop("lease_token", None)
            lease_until = values.get("lease_until")
            values["age_s"] = _age_seconds(values.get("last_success_at"), now)
            values["attempt_age_s"] = _age_seconds(values.get("last_attempt_at"), now)
            stalled = str(values.get("status") or "") == "RUNNING" and not (
                lease_until and str(lease_until) > now_iso
            )
            values["stalled"] = stalled
            if stalled:
                values["error_code"] = values.get("error_code") or LEASE_EXPIRED_ERROR_CODE
                values["error"] = values.get("error") or (
                    "refresh 프로세스가 lease 만료 후에도 RUNNING 으로 남아 있습니다"
                )
            sources[str(values["source"])] = values
        return {
            "schema": "desk_source_health.v1",
            "updated_at_utc": _utc_iso(now),
            "sources": sources,
        }


__all__ = ["LEASE_EXPIRED_ERROR_CODE", "DeskSourceHealthStore", "is_data_bearing_status"]
